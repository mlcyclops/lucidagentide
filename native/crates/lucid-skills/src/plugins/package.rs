// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The package gates that need no disk and no system: the port of `verifyPluginEntries`, the signature and hash
//! checks and the offered add-on index of `harness/plugins/package.ts`, and `harness/plugins/publisher_key.ts`.

use std::collections::HashSet;

use base64::Engine as _;
use base64::alphabet;
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig};
use lucid_base::unzip::Unpacked;
use lucid_session::util::js_trim;
use ring::signature::{ED25519, UnparsedPublicKey};
use serde_json::Value;
use sha2::{Digest as _, Sha256};

use super::manifest::{
    Files, Manifest, PLUGIN_MANIFEST, PLUGIN_SIGNATURE, Tier, safe_rel_path, valid_id, valid_sha,
    valid_version, validate,
};
use crate::js::hex;

/// base64 DER SPKI of the publisher's Ed25519 public key (`PLUGIN_PUBLISHER_SPKI_B64`). A source constant on
/// purpose: no file or variable can add a publisher.
const PUBLISHER_SPKI_B64: &str = "MCowBQYDK2VwAyEArNtRnkfcASRcd/drmTVEwOmoH3cwIK7GXSRuPdf3Hpw=";

/// The DER before the 32 bytes of an Ed25519 public key in an SPKI.
const SPKI_ED25519: [u8; 12] = [
    0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
];

/// Lowercase hex SHA-256.
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

/// A publisher key the installer accepts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustedKey {
    /// Shown with an install.
    pub id: String,
    key: [u8; 32],
}

impl TrustedKey {
    /// The key in the DER SPKI of an Ed25519 public key, or `None` for anything else.
    pub fn from_spki_der(id: impl Into<String>, der: &[u8]) -> Option<Self> {
        let key = der.strip_prefix(&SPKI_ED25519)?.try_into().ok()?;
        Some(Self { id: id.into(), key })
    }
}

/// `pluginKeyId`: the stable short id of a publisher key.
pub fn plugin_key_id(spki_der: &[u8]) -> String {
    let digest = sha256_hex(spki_der);
    format!("lucid-plugin-{}", digest.get(..16).unwrap_or_default())
}

/// `trustedPluginKeys`: the keys built into LUCID. Empty would refuse every premium plugin.
pub fn trusted_plugin_keys() -> Vec<TrustedKey> {
    base64::engine::general_purpose::STANDARD
        .decode(PUBLISHER_SPKI_B64)
        .ok()
        .and_then(|der| TrustedKey::from_spki_der(plugin_key_id(&der), &der))
        .into_iter()
        .collect()
}

/// Which gate refused a package.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS type")]
pub enum Gate {
    /// The archive, the manifest or the unpack.
    Manifest,
    /// A file's SHA-256.
    Hash,
    /// The publisher signature.
    Signature,
    /// A Windows program's signature.
    Authenticode,
    /// The scanner.
    Scan,
    /// The download.
    Download,
    /// The rules of an install from a file.
    Private,
}

impl Gate {
    /// The word the routes and logs use.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Manifest => "manifest",
            Self::Hash => "hash",
            Self::Signature => "signature",
            Self::Authenticode => "authenticode",
            Self::Scan => "scan",
            Self::Download => "download",
            Self::Private => "private",
        }
    }
}

/// A refused package.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct Refusal {
    /// Where.
    pub gate: Gate,
    /// Why, in the TypeScript's words.
    pub reason: String,
}

impl Refusal {
    pub(crate) fn new(gate: Gate, reason: impl Into<String>) -> Self {
        Self {
            gate,
            reason: reason.into(),
        }
    }
}

/// A package that passed [`verify_entries`].
#[derive(Debug, Clone, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct Verified {
    /// Validated, with `files`.
    pub manifest: Manifest,
    /// A trusted publisher signed it.
    pub signed: bool,
    /// Which one.
    pub key_id: Option<String>,
}

/// The payload of a package: every entry but the manifest and the signature.
pub fn payload(entries: &[Unpacked]) -> impl Iterator<Item = &Unpacked> {
    entries
        .iter()
        .filter(|e| e.name != PLUGIN_MANIFEST && e.name != PLUGIN_SIGNATURE)
}

/// `payloadHashProblem` over names and the hex SHA-256 of their bytes: every file matches its entry in `files`,
/// none is unlisted and none is missing. `listed` is the paths of `files` in the order JavaScript gives them.
pub(crate) fn hash_problem<'a>(
    manifest: &Manifest,
    present: impl Iterator<Item = (&'a str, String)>,
) -> Option<String> {
    let mut seen = HashSet::new();
    for (name, sha) in present {
        let Some(want) = manifest.files.get(name) else {
            return Some(format!(
                "{name} is in the package but not in the signed file list"
            ));
        };
        if sha != *want {
            return Some(format!(
                "{name} does not match its sha256 (tampered or corrupt)"
            ));
        }
        seen.insert(name);
    }
    manifest
        .files_in_order()
        .into_iter()
        .find(|p| !seen.contains(p))
        .map(|p| format!("{p} is listed but missing from the package"))
}

/// `verifyPluginSignature`: a base64 signature over the canonical manifest. Gives the id of the key that
/// signed, and refuses for everything else.
///
/// # Errors
/// Why, in the TypeScript's words.
pub fn verify_signature(
    manifest: &Manifest,
    signature: &str,
    trusted: &[TrustedKey],
) -> Result<String, &'static str> {
    let sig = js_trim(signature);
    if sig.is_empty() {
        return Err("the signature file is empty");
    }
    let body = sig.trim_end_matches('=');
    let base64_char = |b: u8| b.is_ascii_alphanumeric() || b == b'+' || b == b'/';
    if body.is_empty() || sig.len() - body.len() > 2 || !body.bytes().all(base64_char) {
        return Err("the signature is not base64");
    }
    if trusted.is_empty() {
        return Err("no trusted plugin publisher key is built into this IDE");
    }
    let raw = lenient_base64(body);
    let data = manifest.canonical_bytes();
    trusted
        .iter()
        .find(|k| {
            UnparsedPublicKey::new(&ED25519, k.key)
                .verify(&data, &raw)
                .is_ok()
        })
        .map(|k| k.id.clone())
        .ok_or("the signature does not match the LUCID plugin publisher key")
}

/// `Buffer.from(s, "base64")` for characters of the alphabet: a single left over character and spare bits count
/// for nothing.
fn lenient_base64(body: &str) -> Vec<u8> {
    let engine = GeneralPurpose::new(
        &alphabet::STANDARD,
        GeneralPurposeConfig::new()
            .with_decode_allow_trailing_bits(true)
            .with_decode_padding_mode(base64::engine::DecodePaddingMode::RequireNone),
    );
    let whole = if body.len() % 4 == 1 {
        body.get(..body.len() - 1).unwrap_or_default()
    } else {
        body
    };
    engine.decode(whole).unwrap_or_default()
}

/// The `id` the manifest of `entries` declares, when it is a plugin id. For a file that names no catalog id.
pub(crate) fn declared_id(entries: &[Unpacked]) -> Option<String> {
    let manifest = entries.iter().find(|e| e.name == PLUGIN_MANIFEST)?;
    let raw = lucid_base::json::parse(&String::from_utf8_lossy(&manifest.data)).ok()?;
    let id = raw.get("id")?.as_str()?;
    valid_id(id).then(|| id.to_owned())
}

/// `verifyPluginEntries`: the manifest, the paths, every file's hash, then the signature (required for premium,
/// and one that is there must verify). `expect_id` is the id asked for, so a valid package of another plugin
/// is refused.
///
/// # Errors
/// The first gate that refuses.
pub fn verify_entries(
    entries: &[Unpacked],
    expect_id: &str,
    trusted: &[TrustedKey],
) -> Result<Verified, Refusal> {
    let manifest_gate = |reason: String| Refusal::new(Gate::Manifest, reason);
    let mut seen = HashSet::new();
    for e in entries {
        if !safe_rel_path(&e.name) {
            return Err(manifest_gate(format!(
                "unsafe path in package: {}",
                serde_json::to_string(&e.name).unwrap_or_default()
            )));
        }
        if !seen.insert(e.name.to_lowercase()) {
            return Err(manifest_gate(format!(
                "duplicate path in package: {}",
                e.name
            )));
        }
    }
    let Some(file) = entries.iter().find(|e| e.name == PLUGIN_MANIFEST) else {
        return Err(manifest_gate(format!(
            "the package has no {PLUGIN_MANIFEST} at its root"
        )));
    };
    let raw: Value = lucid_base::json::parse(&String::from_utf8_lossy(&file.data))
        .map_err(|_| manifest_gate(format!("{PLUGIN_MANIFEST} is not valid JSON")))?;
    let manifest = validate(raw, Files::Required).map_err(manifest_gate)?;
    if manifest.id != expect_id {
        return Err(manifest_gate(format!(
            "package id \"{}\" does not match the requested plugin \"{expect_id}\"",
            manifest.id
        )));
    }
    let hashed = payload(entries).map(|e| (e.name.as_str(), sha256_hex(&e.data)));
    if let Some(problem) = hash_problem(&manifest, hashed) {
        return Err(Refusal::new(Gate::Hash, problem));
    }
    let Some(signature) = entries.iter().find(|e| e.name == PLUGIN_SIGNATURE) else {
        if manifest.tier == Tier::Premium {
            return Err(Refusal::new(
                Gate::Signature,
                "premium plugins must be signed; this package has no signature",
            ));
        }
        return Ok(Verified {
            manifest,
            signed: false,
            key_id: None,
        });
    };
    let key_id = verify_signature(
        &manifest,
        &String::from_utf8_lossy(&signature.data),
        trusted,
    )
    .map_err(|reason| Refusal::new(Gate::Signature, reason))?;
    Ok(Verified {
        manifest,
        signed: true,
        key_id: Some(key_id),
    })
}

/// The index of the add-on packages a build offers, beside them.
pub const ADDONS_INDEX: &str = "index.json";

/// One offered add-on.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct OfferedAddon {
    /// Its plugin id.
    pub id: String,
    /// Its version.
    pub version: String,
    /// `<id>-<version>.lplugin.zip`, beside the index.
    pub file: String,
    /// Of that file.
    pub sha256: String,
}

/// `parseOfferedIndex`: anything but an array offers nothing, and a bad row is dropped. A file name is exactly
/// `<id>-<version>.lplugin.zip`, never a path. A repeated id keeps its first row.
pub fn parse_offered_index(raw: &Value) -> Vec<OfferedAddon> {
    let mut out: Vec<OfferedAddon> = Vec::new();
    for row in raw.as_array().into_iter().flatten() {
        let field = |name: &str| row.get(name).and_then(Value::as_str);
        let (Some(id), Some(version), Some(file), Some(sha256)) = (
            field("id"),
            field("version"),
            field("file"),
            field("sha256"),
        ) else {
            continue;
        };
        if !valid_id(id)
            || !valid_version(version)
            || file != format!("{id}-{version}.lplugin.zip")
            || !valid_sha(sha256)
            || out.iter().any(|o| o.id == id)
        {
            continue;
        }
        out.push(OfferedAddon {
            id: id.to_owned(),
            version: version.to_owned(),
            file: file.to_owned(),
            sha256: sha256.to_owned(),
        });
    }
    out
}
