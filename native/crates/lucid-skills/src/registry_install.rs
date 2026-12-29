// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The registry reader (port of `desktop/skills_registry.ts`, P-SKILLREG.1, ADR-0098): verify the publisher's
//! signature, scan `SKILL.md` and every file through the gate, then install into the workspace's
//! `.omp/skills` with a provenance marker. Any failure installs nothing.
//!
//! Stricter than the original: a skill's extra files are installed only when a second signature,
//! `manifestSignature`, covers name, version, `SKILL.md` and the full list of files
//! ([`manifest_signing_text`]); without it `SKILL.md` alone is installed and the card says so.

use std::collections::HashMap;
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use base64::Engine as _;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use lucid_policy::json::Value;
use lucid_session::util::{home_dir, js_trim};
use ring::signature::{ECDSA_P256_SHA256_ASN1, ED25519, UnparsedPublicKey};
use serde::ser::SerializeMap as _;
use serde::{Serialize, Serializer};

use crate::gov::{REGISTRY_MARKER, TrustLabel};
use crate::host::{Block, SkillsHost};
use crate::skill_publish::{
    LOCK_WAIT, SkillResource, manifest_signing_text, now_iso, resource_tree_problem,
    safe_resource_path, sha256_hex, swap_in, tag, valid_name, windows_keeps,
};
use crate::values::text;
use crate::{lock, real_file};

/// The largest marker read.
const MAX_MARKER_BYTES: u64 = 1024 * 1024;
/// The largest file compared with the marker.
const MAX_INSTALLED_BYTES: u64 = 64 * 1024 * 1024;
/// Files a file manager leaves in any folder it shows.
const DESKTOP_LITTER: [&str; 3] = [".DS_Store", "Thumbs.db", "desktop.ini"];

#[derive(Debug, Clone, PartialEq, Eq)]
enum PublicKey {
    Ed25519(Vec<u8>),
    P256(Vec<u8>),
    /// Another kind of key: not used.
    Other,
}

/// A key the workstation trusts for registry signatures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustedKey {
    id: String,
    key: PublicKey,
}

/// Base64 the way Node's `Buffer.from` reads it: either alphabet, anything else skipped, padding optional.
fn base64(s: &str) -> Option<Vec<u8>> {
    const LENIENT: GeneralPurpose = GeneralPurpose::new(
        &base64::alphabet::STANDARD,
        GeneralPurposeConfig::new()
            .with_decode_padding_mode(DecodePaddingMode::Indifferent)
            .with_decode_allow_trailing_bits(true),
    );
    let mut clean: String = s
        .chars()
        .take_while(|&c| c != '=')
        .filter_map(|c| match c {
            '-' => Some('+'),
            '_' => Some('/'),
            c => (c.is_ascii_alphanumeric() || matches!(c, '+' | '/')).then_some(c),
        })
        .collect();
    if clean.len() % 4 == 1 {
        clean.pop();
    }
    LENIENT.decode(clean).ok()
}

/// The key in a DER `SubjectPublicKeyInfo`: an Ed25519 key, or an uncompressed P-256 point.
fn public_key(der: &[u8]) -> Option<PublicKey> {
    const ED25519_PREFIX: &[u8] = b"\x30\x2a\x30\x05\x06\x03\x2b\x65\x70\x03\x21\x00";
    const P256_PREFIX: &[u8] =
        b"\x30\x59\x30\x13\x06\x07\x2a\x86\x48\xce\x3d\x02\x01\x06\x08\x2a\x86\x48\xce\x3d\x03\x01\x07\x03\x42\x00";
    if let Some(key) = der.strip_prefix(ED25519_PREFIX).filter(|k| k.len() == 32) {
        return Some(PublicKey::Ed25519(key.to_vec()));
    }
    if let Some(key) = der.strip_prefix(P256_PREFIX).filter(|k| k.len() == 65) {
        return Some(PublicKey::P256(key.to_vec()));
    }
    (der.first() == Some(&0x30)).then_some(PublicKey::Other)
}

/// The keys of a JSON array of `{ id, spki }`; none when it is not one.
#[must_use]
pub fn trusted_keys(json: &str) -> Vec<TrustedKey> {
    let Ok(Value::Array(entries)) = Value::parse(json) else {
        return Vec::new();
    };
    entries
        .iter()
        .filter_map(|entry| {
            Some(TrustedKey {
                id: entry.get("id")?.as_str()?.to_owned(),
                key: public_key(&base64(entry.get("spki")?.as_str()?)?)?,
            })
        })
        .collect()
}

/// The trusted keys of this workstation: `LUCID_SKILL_REGISTRY_KEYS`, else the file
/// `LUCID_SKILL_REGISTRY_KEYS_PATH` names, else `~/.omp/lucid-registry-keys.json`.
#[must_use]
pub fn load_trusted_keys() -> Vec<TrustedKey> {
    let set = |name| std::env::var(name).ok().filter(|v| !v.is_empty());
    if let Some(json) = set("LUCID_SKILL_REGISTRY_KEYS") {
        return trusted_keys(&json);
    }
    let path = set("LUCID_SKILL_REGISTRY_KEYS_PATH")
        .map(PathBuf::from)
        .or_else(|| Some(home_dir()?.join(".omp").join("lucid-registry-keys.json")));
    path.and_then(|p| fs::read_to_string(p).ok())
        .map_or_else(Vec::new, |json| trusted_keys(&json))
}

/// The id of the trusted key that signed `message`, or why none did.
///
/// # Errors
/// The reason: unsigned, no trusted key, or a signature no trusted key made.
pub fn verify_signature<'a>(
    message: &str,
    signature: &str,
    trusted: &'a [TrustedKey],
) -> Result<&'a str, String> {
    if signature.is_empty() {
        return Err("unsigned artifact".into());
    }
    if trusted.is_empty() {
        return Err("no trusted registry keys configured".into());
    }
    let signature = base64(signature).ok_or("malformed signature")?;
    let message = message.as_bytes();
    let mut unused = 0;
    for TrustedKey { id, key } in trusted {
        let verified = match key {
            PublicKey::Ed25519(k) => UnparsedPublicKey::new(&ED25519, k)
                .verify(message, &signature)
                .is_ok(),
            PublicKey::P256(k) => UnparsedPublicKey::new(&ECDSA_P256_SHA256_ASN1, k)
                .verify(message, &signature)
                .is_ok(),
            PublicKey::Other => {
                unused += 1;
                false
            }
        };
        if verified {
            return Ok(id);
        }
    }
    let note = if unused == 0 {
        String::new()
    } else {
        format!(" (trusted keys that are neither Ed25519 nor ECDSA P-256 are not used: {unused})")
    };
    Err(format!(
        "signature does not match any trusted registry key{note}"
    ))
}

/// How an install went (`RegistryInstallResult`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct InstallResult {
    /// Installed.
    pub ok: bool,
    /// The skill's name.
    pub name: String,
    /// Installed.
    pub installed: bool,
    /// Where it stopped: `validate`, `signature`, `scan`, `write` or `done`.
    pub stage: &'static str,
    /// The installed `SKILL.md`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The label it has.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trust: Option<TrustLabel>,
    /// The signing key.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_id: Option<String>,
    /// Scan findings.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub findings: Option<u64>,
    /// Why not, or what the user should know.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl InstallResult {
    fn stopped(name: &str, stage: &'static str, reason: impl Into<String>) -> Self {
        Self {
            ok: false,
            name: name.to_owned(),
            installed: false,
            stage,
            path: None,
            trust: None,
            key_id: None,
            findings: None,
            reason: Some(reason.into()),
        }
    }
}

/// The card's line for a skill whose extra files were left out.
#[must_use]
pub fn left_out_note(n: usize) -> String {
    let (files, were) = if n == 1 {
        ("file", "was")
    } else {
        ("files", "were")
    };
    format!(
        "{n} extra {files} of this skill {were} not installed: its signature covers SKILL.md only. Ask the publisher to sign the list of files and publish it again."
    )
}

/// The card's line for a skill installed over a folder that held something else.
#[must_use]
pub fn replaced_note(folder: &str) -> String {
    format!("What this skill's folder held before is kept at {folder}.")
}

fn resources(offered: &[Value]) -> Vec<SkillResource> {
    offered
        .iter()
        .map(|r| SkillResource {
            path: text(r.get("path")),
            content: text(r.get("content")),
        })
        .collect()
}

/// The files to install and how many the artifact lists that stay out, or the stage and why nothing installs.
fn signed_files(
    artifact: &Value,
    name: &str,
    version: &str,
    content: &str,
    key_id: &str,
    trusted: &[TrustedKey],
) -> Result<(Vec<SkillResource>, usize), (&'static str, String)> {
    let offered = match artifact.get("resources") {
        None | Some(Value::Null) => &[][..],
        Some(Value::Array(a)) => a.as_slice(),
        Some(_) => return Err(("validate", "the skill's resources are not a list".into())),
    };
    let signature = match artifact.get("manifestSignature") {
        None | Some(Value::Null) => "",
        Some(Value::String(signature)) => signature,
        Some(_) => {
            return Err((
                "signature",
                "the signature over the list of files is not text; ask the publisher to publish the skill again".into(),
            ));
        }
    };
    let files = resources(offered);
    if signature.is_empty() {
        return Ok((Vec::new(), files.len()));
    }
    let signed = manifest_signing_text(name, version, content, &files);
    if verify_signature(&signed, signature, trusted) != Ok(key_id) {
        return Err((
            "signature",
            "the signed list of files does not match this skill; ask the publisher to publish it again".into(),
        ));
    }
    // A path must have been given as text, not merely read as it. On Windows a path it would not keep as
    // written (a device name among them) is refused too.
    let plain = |r: &Value| {
        r.get("path")
            .and_then(Value::as_str)
            .is_some_and(|p| safe_resource_path(p) && (!cfg!(windows) || windows_keeps(p)))
    };
    if !offered.iter().all(plain) {
        return Err((
            "validate",
            "a file path of this skill is not a plain path inside its folder".into(),
        ));
    }
    let paths: Vec<&str> = files.iter().map(|r| r.path.as_str()).collect();
    match resource_tree_problem(&paths) {
        Some(problem) => Err(("validate", problem)),
        None => Ok((files, 0)),
    }
}

/// Runs the gate over `SKILL.md` and every file: the number of findings, or the result that stops the install.
fn gate(
    name: &str,
    content: &str,
    files: &[SkillResource],
    host: &dyn SkillsHost,
) -> Result<u64, Box<InstallResult>> {
    let record = |findings: String, reason: String| {
        host.record_block(&Block {
            tool: "skill_registry_install",
            severity: "high",
            findings,
            reason,
        });
    };
    let mut findings = 0;
    for scanned in std::iter::once(content).chain(files.iter().map(|r| r.content.as_str())) {
        let decision = match host.scan(scanned) {
            Ok(decision) => decision,
            Err(why) => {
                record(
                    "scanner-unavailable".into(),
                    format!("registry skill \"{name}\" blocked: scanner unavailable"),
                );
                let why = format!("scanner unavailable: {why}");
                return Err(Box::new(InstallResult {
                    trust: Some(TrustLabel::Quarantined),
                    ..InstallResult::stopped(name, "scan", why)
                }));
            }
        };
        findings += decision.findings;
        if decision.block {
            record(
                decision.findings.to_string(),
                format!(
                    "registry skill \"{name}\" blocked at the gate: {}",
                    decision.reason
                ),
            );
            return Err(Box::new(InstallResult {
                trust: Some(decision.trust),
                findings: Some(findings),
                ..InstallResult::stopped(name, "scan", decision.reason)
            }));
        }
    }
    Ok(findings)
}

/// Verifies, scans and installs `artifact` into `<workspace>/.omp/skills/<name>`. It is shown `untrusted`
/// until a re-scan certifies it.
#[must_use]
pub fn install_registry_skill(
    artifact: &Value,
    workspace: &Path,
    trusted: &[TrustedKey],
    host: &dyn SkillsHost,
) -> InstallResult {
    let name = js_trim(&text(artifact.get("name"))).to_owned();
    let name = name.as_str();
    let stopped = |stage, reason: &str| InstallResult::stopped(name, stage, reason);
    let record = |findings: &str, reason: String| {
        host.record_block(&Block {
            tool: "skill_registry_install",
            severity: "high",
            findings: findings.to_owned(),
            reason,
        });
    };
    let refused = |reason: &str| {
        record(
            "signature",
            format!("registry skill \"{name}\" rejected: {reason}"),
        );
        stopped("signature", reason)
    };
    if !valid_name(name) {
        return stopped("validate", "invalid skill name (must be kebab-case)");
    }
    let Some(content) = artifact
        .get("content")
        .and_then(Value::as_str)
        .filter(|c| !js_trim(c).is_empty())
    else {
        return stopped("validate", "empty skill content");
    };
    let key_id = match verify_signature(content, &text(artifact.get("signature")), trusted) {
        Ok(id) => id,
        Err(why) => return refused(&why),
    };
    let version = text(artifact.get("version"));
    let (files, left_out) = match signed_files(artifact, name, &version, content, key_id, trusted) {
        Ok(files) => files,
        Err(("signature", why)) => return refused(&why),
        Err((stage, why)) => return stopped(stage, &why),
    };
    let findings = match gate(name, content, &files, host) {
        Ok(findings) => findings,
        Err(stop) => return *stop,
    };
    let marker = Marker {
        registry_ref: &text(artifact.get("registryRef")),
        version: &version,
        key_id,
        digest_sha256: &sha256_hex(content.as_bytes()),
        installed_at: now_iso(),
        files: Hashes(content, &files),
        files_left_out: (left_out > 0).then_some(left_out),
        replaced_folder: None,
    };
    match write(workspace, name, content, &files, marker) {
        Ok((path, kept)) => {
            let mut notes = Vec::new();
            if left_out > 0 {
                notes.push(left_out_note(left_out));
            }
            notes.extend(kept.as_deref().map(replaced_note));
            InstallResult {
                ok: true,
                name: name.to_owned(),
                installed: true,
                stage: "done",
                path: Some(path.to_string_lossy().into_owned()),
                trust: Some(TrustLabel::Untrusted),
                key_id: Some(key_id.to_owned()),
                findings: Some(findings),
                reason: (!notes.is_empty()).then(|| notes.join(" ")),
            }
        }
        Err(e) => stopped("write", &format!("install failed: {e}")),
    }
}

/// The SHA-256 of every installed file, by path, `SKILL.md` first.
struct Hashes<'a>(&'a str, &'a [SkillResource]);

impl Serialize for Hashes<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry("SKILL.md", &sha256_hex(self.0.as_bytes()))?;
        for r in self.1 {
            map.serialize_entry(&r.path, &sha256_hex(r.content.as_bytes()))?;
        }
        map.end()
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Marker<'a> {
    registry_ref: &'a str,
    version: &'a str,
    key_id: &'a str,
    #[serde(rename = "digestSha256")]
    digest_sha256: &'a str,
    installed_at: String,
    files: Hashes<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    files_left_out: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    replaced_folder: Option<String>,
}

/// The folder `segs` below `base`, made one level at a time; every level a real folder.
pub(crate) fn real_folder(base: &Path, segs: &[&str]) -> io::Result<PathBuf> {
    let not_real = || io::Error::from(io::ErrorKind::NotADirectory);
    let mut at = base.to_path_buf();
    if !at.symlink_metadata()?.is_dir() {
        return Err(not_real());
    }
    for seg in segs {
        at.push(seg);
        match fs::create_dir(&at) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
            _ => {}
        }
        if !at.symlink_metadata()?.is_dir() {
            return Err(not_real());
        }
    }
    Ok(at)
}

fn new_file(path: &Path, data: &[u8]) -> io::Result<()> {
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?
        .write_all(data)
}

/// Builds the skill's folder beside the old one and swaps it in. Gives the installed `SKILL.md` and, when the
/// old folder held something a registry install did not write, where it is kept.
fn write(
    workspace: &Path,
    name: &str,
    content: &str,
    files: &[SkillResource],
    mut marker: Marker<'_>,
) -> io::Result<(PathBuf, Option<String>)> {
    fs::create_dir_all(workspace)?;
    let workspace = real_file::real_path(workspace)?;
    let root = real_folder(&workspace, &[".omp", "skills"]).map_err(|_| {
        io::Error::other(
            "the workspace's .omp/skills is not a real folder, so nothing was installed",
        )
    })?;
    let _lock = lock::writer(&workspace.join(".omp"), lock::SKILLS_WRITE, LOCK_WAIT)?;
    let skill = root.join(name);
    let tag = tag()?;
    let fresh = root.join(format!(".{name}.{tag}.new"));
    let had = skill.symlink_metadata().is_ok();
    let keep = had && !only_registry_files(&skill);
    let kept = Path::new(".omp")
        .join("skills-replaced")
        .join(format!("{name}.{tag}"));
    let away = if keep {
        real_folder(&workspace, &[".omp", "skills-replaced"]).map_err(|_| {
            io::Error::other(
                "the workspace's .omp/skills-replaced is not a real folder, so the earlier folder cannot be kept",
            )
        })?;
        marker.replaced_folder = Some(kept.to_string_lossy().into_owned());
        workspace.join(&kept)
    } else {
        root.join(format!(".{name}.{tag}.old"))
    };
    let kept = marker.replaced_folder.clone();
    let written = fs::create_dir(&fresh)
        .and_then(|()| new_file(&fresh.join("SKILL.md"), content.as_bytes()))
        .and_then(|()| {
            files.iter().try_for_each(|r| {
                let to = fresh.join(&r.path);
                to.parent().map_or(Ok(()), fs::create_dir_all)?;
                new_file(&to, r.content.as_bytes())
            })
        })
        .and_then(|()| {
            let json = serde_json::to_vec_pretty(&marker)?;
            new_file(&fresh.join(REGISTRY_MARKER), &json)
        })
        .and_then(|()| swap_in(&fresh, &skill, &away));
    if let Err(e) = written {
        let _ = fs::remove_dir_all(&fresh); // may not have been made
        return Err(e);
    }
    if had && !keep {
        let _ = fs::remove_dir_all(&away); // a leftover hidden folder is never discovered
    }
    Ok((skill.join("SKILL.md"), kept))
}

/// Whether `dir` is a real folder holding only what a registry install wrote, unchanged: its marker and the
/// files the marker lists with their SHA-256.
fn only_registry_files(dir: &Path) -> bool {
    let read =
        |path: &Path, max| real_file::open(path).and_then(|f| real_file::read_capped(f, max));
    if !dir.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return false;
    }
    let Ok(marker) = read(&dir.join(REGISTRY_MARKER), MAX_MARKER_BYTES) else {
        return false;
    };
    let Ok(marker) = Value::parse(&String::from_utf8_lossy(&marker)) else {
        return false;
    };
    let Some(Value::Object(files)) = marker.get("files") else {
        return false;
    };
    let listed: HashMap<&str, &str> = files
        .iter()
        .filter_map(|(path, hash)| Some((path.as_str(), hash.as_str()?)))
        .collect();
    let mut folders = vec![(dir.to_path_buf(), String::new())];
    while let Some((at, rel)) = folders.pop() {
        let Ok(entries) = fs::read_dir(at) else {
            return false;
        };
        for entry in entries {
            let Ok((entry, kind)) = entry.and_then(|e| e.file_type().map(|k| (e, k))) else {
                return false;
            };
            let Ok(file_name) = entry.file_name().into_string() else {
                return false;
            };
            let path = if rel.is_empty() {
                file_name.clone()
            } else {
                format!("{rel}/{file_name}")
            };
            if kind.is_dir() {
                folders.push((entry.path(), path));
                continue;
            }
            if DESKTOP_LITTER.contains(&file_name.as_str()) || path == REGISTRY_MARKER {
                continue;
            }
            let unchanged = listed.get(path.as_str()).is_some_and(|want| {
                kind.is_file()
                    && read(&entry.path(), MAX_INSTALLED_BYTES)
                        .is_ok_and(|bytes| sha256_hex(&bytes) == *want)
            });
            if !unchanged {
                return false;
            }
        }
    }
    true
}
