// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The skill publish seam (port of `desktop/skill_publish.ts`, P-SKILLREG.2, ADR-0102): codified skills
//! are published as versioned, optionally signed artifacts. Only the local publisher ships here; remote
//! publishers implement [`RegistryPublisher`] and register in [`RemotePublishers`].
//!
//! Fail-safe: a missing or panicking publisher yields a failed or no-op receipt. Publishing never makes
//! a skill trusted or installed: trust is established by the reader (signature, scan, install). An
//! unsigned artifact is stored but the signature-gated reader will not install it.
//!
//! A registry holds only real folders and regular files. A version is built beside the published one and
//! swapped in, under the common `skills` lock, so a refused publish leaves the earlier one as it was.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use icu_normalizer::ComposingNormalizerBorrowed;
use lucid_base::atomic_file::with_retry;
use lucid_policy::json::Value;
use lucid_session::util::{cmp_utf16, home_dir, js_num, len_utf16, slice_utf16};
use regex::Regex;
use serde::Serialize;
use sha2::{Digest as _, Sha256};

use crate::kgw_assets::device_name;
use crate::registry_dir::{Folder, Missing};
use crate::{js, lock, real_file};

const MANIFEST: &str = "artifact.json";
const SKILL: &str = "SKILL.md";
/// The largest `SKILL.md` or `artifact.json`, written or read.
pub(crate) const MAX_TEXT_BYTES: usize = 2 * 1024 * 1024;
/// The largest resource.
const MAX_RESOURCE_BYTES: usize = 32 * 1024 * 1024;
/// The most resource bytes of one artifact.
const MAX_RESOURCES_BYTES: usize = 128 * 1024 * 1024;
/// How long a publish waits for another engine's write.
pub(crate) const LOCK_WAIT: Duration = Duration::from_secs(10);
/// First parts of a resource path that would take the place of a registry file, in [`path_key`] form.
const RESERVED: [&str; 3] = ["skill.md", "artifact.json", ".lucid-registry.json"];

/// Publishes and loads take turns, as in the single-threaded TS: a load sees one publish whole.
static REGISTRY: Mutex<()> = Mutex::new(());

/// A file that ships with a skill.
#[derive(Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the TS shape")]
pub struct SkillResource {
    /// Relative to the skill's `res` folder.
    pub path: String,
    /// The text.
    pub content: String,
}

impl fmt::Debug for SkillResource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SkillResource")
            .field("path", &self.path)
            .field("content_len", &self.content.len())
            .finish()
    }
}

/// What a signer returns.
#[derive(Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the TS shape")]
pub struct SkillSignature {
    /// Base64 Ed25519 over the content.
    pub signature: String,
    /// Which key signed.
    pub key_id: String,
}

impl fmt::Debug for SkillSignature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SkillSignature")
            .field("key_id", &self.key_id)
            .finish_non_exhaustive()
    }
}

/// A publishable skill.
#[derive(Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the TS shape")]
pub struct SkillArtifact {
    /// Slug.
    pub name: String,
    /// Version.
    pub version: String,
    /// The `SKILL.md` body.
    pub content: String,
    /// sha256 of the content, hex.
    pub digest: String,
    /// Set when a signing key is configured.
    pub signature: Option<String>,
    /// Which key signed.
    pub key_id: Option<String>,
    /// The same key over [`manifest_signing_text`]: `SKILL.md` and every resource.
    pub manifest_signature: Option<String>,
    /// Scripts, references and assets.
    pub resources: Vec<SkillResource>,
}

impl fmt::Debug for SkillArtifact {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SkillArtifact")
            .field("name", &self.name)
            .field("version", &self.version)
            .field("digest", &self.digest)
            .field("signed", &self.signature.is_some())
            .field("content_len", &self.content.len())
            .field("resources", &self.resources.len())
            .finish_non_exhaustive()
    }
}

/// An artifact from a codified skill: the content digest and, with a signer, its two signatures.
#[must_use]
pub fn build_skill_artifact(
    name: &str,
    version: &str,
    content: &str,
    resources: Vec<SkillResource>,
    sign: Option<&dyn Fn(&str) -> SkillSignature>,
) -> SkillArtifact {
    let digest = js::hex(&Sha256::digest(content.as_bytes()));
    let (signature, key_id) = match sign.map(|s| s(content)) {
        Some(s) => (Some(s.signature), Some(s.key_id)),
        None => (None, None),
    };
    let manifest_signature =
        sign.map(|s| s(&manifest_signing_text(name, version, content, &resources)).signature);
    SkillArtifact {
        name: name.to_owned(),
        version: version.to_owned(),
        content: content.to_owned(),
        digest,
        signature,
        key_id,
        manifest_signature,
        resources,
    }
}

/// One resource in the signed list and in `artifact.json`: its path under `res`, size in UTF-8 bytes and
/// SHA-256.
#[derive(Debug, Serialize)]
struct FileEntry<'a> {
    path: &'a str,
    size: usize,
    sha256: String,
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    js::hex(&Sha256::digest(bytes))
}

/// Sorted by path in UTF-16 code unit order.
fn file_entries(resources: &[SkillResource]) -> Vec<FileEntry<'_>> {
    let mut entries: Vec<FileEntry<'_>> = resources
        .iter()
        .map(|r| FileEntry {
            path: &r.path,
            size: r.content.len(),
            sha256: sha256_hex(r.content.as_bytes()),
        })
        .collect();
    entries.sort_by(|a, b| cmp_utf16(a.path, b.path));
    entries
}

/// The exact text the manifest signature signs: JSON with this key order and no spaces, so no path can
/// stand for two entries. Ed25519 signs these bytes, ECDSA P-256 their SHA-256.
#[must_use]
pub fn manifest_signing_text(
    name: &str,
    version: &str,
    content: &str,
    resources: &[SkillResource],
) -> String {
    #[derive(Serialize)]
    struct Skill {
        size: usize,
        sha256: String,
    }
    #[derive(Serialize)]
    struct Text<'a> {
        format: &'a str,
        name: &'a str,
        version: &'a str,
        skill: Skill,
        resources: Vec<FileEntry<'a>>,
    }
    serde_json::to_string(&Text {
        format: "lucid-skill-manifest-v1",
        name,
        version,
        skill: Skill {
            size: content.len(),
            sha256: sha256_hex(content.as_bytes()),
        },
        resources: file_entries(resources),
    })
    .unwrap_or_default() // strings and numbers only: it cannot fail
}

/// The form two paths share when one file system may store them as one file: compatibility forms, case,
/// final sigma and sharp s.
fn path_key(path: &str) -> String {
    ComposingNormalizerBorrowed::new_nfkc()
        .normalize(path)
        .to_lowercase()
        .replace('\u{3c2}', "\u{3c3}")
        .replace('\u{df}', "ss")
}

static DEVICE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"^(con|prn|aux|nul|com[0-9]|lpt[0-9]|conin\$|conout\$)(\..*)?$").ok()
});
static HIDDEN: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"[\\:\x00-\x1f\x7f\x{fffd}\p{Cf}]").ok());

/// Whether `path` is well-formed text of plain relative segments: no empty, `.` or `..` part, backslash,
/// colon, control or format character, device name, or part over 200 bytes or ending in a dot or space,
/// and a first part that names no registry file.
#[must_use]
pub fn safe_resource_path(path: &str) -> bool {
    // A pattern that did not compile refuses everything.
    let is = |re: &LazyLock<Option<Regex>>, s: &str| re.as_ref().is_none_or(|re| re.is_match(s));
    if path.is_empty() || len_utf16(path) > 400 || is(&HIDDEN, path) {
        return false;
    }
    let first = path.split('/').next().unwrap_or("");
    !RESERVED.contains(&path_key(first).as_str())
        && path.split('/').all(|part| {
            !matches!(part, "" | "." | "..")
                && !part.ends_with(['.', ' '])
                && !is(&DEVICE, &path_key(part))
                && part.len() <= 200
        })
}

/// Why these resource paths cannot be written as one tree: two that may be one file, or one that is also the
/// folder of another.
#[must_use]
pub fn resource_tree_problem(paths: &[&str]) -> Option<String> {
    let mut keys = HashSet::new();
    for path in paths {
        if !keys.insert(path_key(path)) {
            return Some(format!(
                "two resources may share one file: \"{}\"",
                slice_utf16(path, 80)
            ));
        }
    }
    keys.iter().find_map(|key| {
        key.match_indices('/')
            .filter_map(|(at, _)| key.get(..at))
            .find(|folder| keys.contains(*folder))
            .map(|folder| {
                format!(
                    "a resource is also the folder of another: \"{}\"",
                    slice_utf16(folder, 80)
                )
            })
    })
}

/// The organization's policy file, as publishing asks it.
#[derive(Debug, Clone, Copy)]
#[expect(clippy::exhaustive_enums, reason = "usable or not")]
pub enum PolicyFile<'a> {
    /// It is there and cannot be used.
    Damaged,
    /// Its `skillRegistry` key; `None` with no key or no file.
    SkillRegistry(Option<&'a Value>),
}

/// Why the organization's policy refuses publishing. Anything but an absent `enabled` or `true` refuses.
#[must_use]
pub fn publish_refusal(policy: PolicyFile<'_>) -> Option<&'static str> {
    let PolicyFile::SkillRegistry(skill_registry) = policy else {
        return Some("your organization's policy file cannot be read, so publishing is off");
    };
    match skill_registry {
        None => None,
        Some(registry) if !registry.is_object() => {
            Some("your organization's skill registry policy cannot be read, so publishing is off")
        }
        Some(registry) => match registry.get("enabled") {
            None | Some(Value::Bool(true)) => None,
            Some(_) => Some("publishing is turned off by your organization's policy"),
        },
    }
}

/// Asks the organization's policy at the moment of a publish: why it is refused, if it is.
pub type PublishPolicy = Arc<dyn Fn() -> Option<String> + Send + Sync>;

/// How one publish went.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[expect(
    clippy::exhaustive_structs,
    reason = "remote publishers build receipts"
)]
pub struct PublishReceipt {
    /// Published.
    pub ok: bool,
    /// Which publisher.
    pub publisher: String,
    /// The skill.
    pub name: String,
    /// Its version.
    pub version: String,
    /// Its digest.
    pub digest: String,
    /// The artifact carried a signature.
    pub signed: bool,
    /// Where it went.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    /// Why not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// A publisher's counters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[expect(clippy::exhaustive_structs, reason = "remote publishers build it")]
pub struct PublisherStatus {
    /// Publisher name.
    pub name: String,
    /// Publisher kind.
    pub kind: String,
    /// Usable.
    pub ready: bool,
    /// Artifacts published.
    pub published: u64,
    /// Publishes failed.
    pub failed: u64,
    /// The last failure.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

/// A publish target. `publish` is best effort and reports failure in the receipt.
pub trait RegistryPublisher: Send + Sync {
    /// Target name.
    fn name(&self) -> &str;
    /// Target kind.
    fn kind(&self) -> &str;
    /// Publishes one artifact.
    fn publish(&self, artifact: &SkillArtifact) -> PublishReceipt;
    /// Counters.
    fn status(&self) -> PublisherStatus;
}

/// The receipt of `publisher` for `a`.
fn receipt(a: &SkillArtifact, publisher: &str, result: Result<String, String>) -> PublishReceipt {
    let (ok, location, reason) = match result {
        Ok(location) => (true, Some(location), None),
        Err(reason) => (false, None, Some(reason)),
    };
    PublishReceipt {
        ok,
        publisher: publisher.to_owned(),
        name: a.name.clone(),
        version: a.version.clone(),
        digest: a.digest.clone(),
        signed: a.signature.as_deref().is_some_and(|s| !s.is_empty()),
        location,
        reason,
    }
}

/// `^[a-z0-9]+(?:-[a-z0-9]+)*$`.
pub(crate) fn valid_name(slug: &str) -> bool {
    slug.split('-')
        .all(|w| !w.is_empty() && w.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9')))
}

/// `^[A-Za-z0-9][\w.-]*$`.
fn valid_version(version: &str) -> bool {
    version.starts_with(|c: char| c.is_ascii_alphanumeric())
        && version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

/// Windows keeps every part of `path` as it is written: no character it refuses or reads as a drive or
/// a stream, no dot or space at the end that it drops, no device name, none over 255 UTF-16 units.
pub(crate) fn windows_keeps(path: &str) -> bool {
    path.split(['/', '\\'])
        .filter(|part| !matches!(*part, "" | "." | ".."))
        .all(|part| {
            !part.ends_with(['.', ' '])
                && !part.contains(|c| {
                    matches!(c, '\0'..='\u{1f}' | '<' | '>' | ':' | '"' | '|' | '?' | '*')
                })
                && !device_name(part)
                && len_utf16(part) <= 255
        })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Manifest<'a> {
    name: &'a str,
    version: &'a str,
    digest: &'a str,
    signature: &'a str,
    #[serde(rename = "manifestSignature")]
    second_signature: &'a str,
    key_id: &'a str,
    resources: Vec<&'a str>,
    files: Vec<FileEntry<'a>>,
    published_at: String,
}

pub(crate) fn now_iso() -> String {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    js::iso_from_ms(i64::try_from(ms).unwrap_or(0))
}

/// The default store of the local registry, `~/.omp/skill-registry`.
#[must_use]
pub fn default_local_root() -> Option<PathBuf> {
    Some(home_dir()?.join(".omp").join("skill-registry"))
}

#[derive(Debug, Default)]
struct Counters {
    published: u64,
    failed: u64,
    last_error: Option<String>,
}

/// Why `a` cannot be published whole, checked before anything is written.
fn refusal(a: &SkillArtifact) -> Option<String> {
    if !valid_name(&a.name) || !valid_version(&a.version) {
        return Some("invalid skill name or version".into());
    }
    if let Some(bad) = a.resources.iter().find(|r| !safe_resource_path(&r.path)) {
        return Some(format!(
            "resource path \"{}\" must be a plain relative path under res",
            slice_utf16(&bad.path, 80)
        ));
    }
    let paths: Vec<&str> = a.resources.iter().map(|r| r.path.as_str()).collect();
    if let Some(problem) = resource_tree_problem(&paths) {
        return Some(problem);
    }
    let mut names = [a.name.as_str(), a.version.as_str()]
        .into_iter()
        .chain(paths);
    if cfg!(windows) && !names.all(windows_keeps) {
        return Some("a name or resource path that Windows cannot keep".into());
    }
    if a.content.len() > MAX_TEXT_BYTES {
        return Some("SKILL.md is over the 2 MiB limit".into());
    }
    if let Some(big) = a
        .resources
        .iter()
        .find(|r| r.content.len() > MAX_RESOURCE_BYTES)
    {
        return Some(format!(
            "resource \"{}\" is over the 32 MiB limit",
            slice_utf16(&big.path, 80)
        ));
    }
    let total = a.resources.iter().map(|r| r.content.len()).sum::<usize>();
    (total > MAX_RESOURCES_BYTES)
        .then(|| "the extra files are over the 128 MiB limit together".into())
}

fn linked() -> io::Error {
    io::Error::other("the registry folder holds a link or a file where a folder belongs")
}

/// Six random bytes, hex: the tag of a folder being built or replaced.
pub(crate) fn tag() -> io::Result<String> {
    let mut random = [0; 6];
    getrandom::fill(&mut random).map_err(io::Error::other)?;
    Ok(js::hex(&random))
}

/// Puts the folder `fresh` in the place of `dir`, which goes to `aside` when it is there. A failure leaves
/// `dir` as it was. Whether something was moved aside.
pub(crate) fn swap_in(fresh: &Path, dir: &Path, aside: &Path) -> io::Result<bool> {
    let had = dir.symlink_metadata().is_ok();
    if had {
        with_retry(|| fs::rename(dir, aside))?;
    }
    if let Err(e) = with_retry(|| fs::rename(fresh, dir)) {
        if had {
            let _ = with_retry(|| fs::rename(aside, dir)); // reported by the error below
        }
        return Err(e);
    }
    Ok(had)
}

/// The default publisher: `<root>/<name>/<version>/{SKILL.md, artifact.json, res/…}`.
pub struct LocalRegistryPublisher {
    root: PathBuf,
    policy: PublishPolicy,
    counters: Mutex<Counters>,
}

impl fmt::Debug for LocalRegistryPublisher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LocalRegistryPublisher")
            .field("root", &self.root)
            .finish_non_exhaustive()
    }
}

impl LocalRegistryPublisher {
    /// A publisher writing under `root`, with no organization policy. [`Self::with_policy`] adds one.
    #[must_use]
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            policy: Arc::new(|| None),
            counters: Mutex::default(),
        }
    }

    /// Asks `policy` before every publish.
    #[must_use]
    pub fn with_policy(mut self, policy: PublishPolicy) -> Self {
        self.policy = policy;
        self
    }

    fn counters(&self) -> std::sync::MutexGuard<'_, Counters> {
        self.counters.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Builds the version's folder beside the published one and swaps it in. Gives that folder.
    fn write(a: &SkillArtifact, root: &Path) -> io::Result<PathBuf> {
        let manifest = serde_json::to_vec_pretty(&Manifest {
            name: &a.name,
            version: &a.version,
            digest: &a.digest,
            signature: a.signature.as_deref().unwrap_or(""),
            second_signature: a.manifest_signature.as_deref().unwrap_or(""),
            key_id: a.key_id.as_deref().unwrap_or(""),
            resources: a.resources.iter().map(|r| r.path.as_str()).collect(),
            files: file_entries(&a.resources),
            published_at: now_iso(),
        })?;
        if manifest.len() > MAX_TEXT_BYTES {
            return Err(io::Error::other(
                "the list of extra files is over the 2 MiB manifest limit",
            ));
        }
        create_private_dirs(root)?;
        // The lock lies beside the registry folder: inside it, `locks` would be a skill name.
        let beside = root.parent().unwrap_or(root);
        let _lock = lock::writer(beside, lock::SKILLS_WRITE, LOCK_WAIT)?;
        let skill = Folder::root(root)
            .and_then(|r| r.walk(Path::new(&a.name), Missing::Create))
            .map_err(|_| linked())?;
        let dir = root.join(&a.name).join(&a.version);
        for level in [&dir, &dir.join("res")] {
            if level.symlink_metadata().is_ok_and(|m| !m.is_dir()) {
                return Err(linked());
            }
        }
        let tag = tag()?;
        let fresh_name = format!(".{}.{tag}.new", a.version);
        let fresh = dir.with_file_name(&fresh_name);
        let old = dir.with_file_name(format!(".{}.{tag}.old", a.version));
        let written = skill
            .walk(Path::new(&fresh_name), Missing::Create)
            .and_then(|version| {
                for r in &a.resources {
                    let at = Path::new("res").join(&r.path);
                    let (Some(folder), Some(name)) = (at.parent(), at.file_name()) else {
                        return Err(io::Error::from(io::ErrorKind::InvalidInput));
                    };
                    version
                        .walk(folder, Missing::Create)?
                        .replace(name, r.content.as_bytes())?;
                }
                version.replace(OsStr::new(SKILL), a.content.as_bytes())?;
                version.replace(OsStr::new(MANIFEST), &manifest)
            })
            .and_then(|()| swap_in(&fresh, &dir, &old));
        match written {
            Ok(had) => {
                if had {
                    let _ = fs::remove_dir_all(&old); // a leftover hidden folder is never loaded
                }
                Ok(dir)
            }
            Err(e) => {
                let _ = fs::remove_dir_all(&fresh); // may not have been made
                Err(e)
            }
        }
    }
}

fn create_private_dirs(path: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(path)
}

impl RegistryPublisher for LocalRegistryPublisher {
    fn name(&self) -> &'static str {
        "local"
    }

    fn kind(&self) -> &'static str {
        "local-folder"
    }

    fn publish(&self, a: &SkillArtifact) -> PublishReceipt {
        let written = if let Some(why) = (self.policy)().or_else(|| refusal(a)) {
            Err(why)
        } else {
            let _one = REGISTRY.lock().unwrap_or_else(PoisonError::into_inner);
            std::path::absolute(&self.root)
                .and_then(|root| Self::write(a, &root))
                .map_err(|e| slice_utf16(&e.to_string(), 200).to_owned())
        };
        let mut counters = self.counters();
        match &written {
            Ok(_) => {
                counters.published += 1;
                counters.last_error = None;
            }
            Err(why) => {
                counters.failed += 1;
                counters.last_error = Some(why.clone());
            }
        }
        receipt(
            a,
            self.name(),
            written.map(|dir| dir.to_string_lossy().into_owned()),
        )
    }

    fn status(&self) -> PublisherStatus {
        let c = self.counters();
        PublisherStatus {
            name: self.name().to_owned(),
            kind: self.kind().to_owned(),
            ready: true,
            published: c.published,
            failed: c.failed,
            last_error: c.last_error.clone(),
        }
    }
}

/// The reader's install unit (`RegistrySkillArtifact` of `desktop/skills_registry.ts`).
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct RegistrySkillArtifact {
    /// Skill name.
    pub name: String,
    /// Version.
    pub version: String,
    /// The signed `SKILL.md` body.
    pub content: String,
    /// Base64 over the content, "" when unsigned.
    pub signature: String,
    /// Base64 over [`manifest_signing_text`], "" when absent.
    pub manifest_signature: String,
    /// Which key signed, "" when unknown.
    pub key_id: String,
    /// Provenance.
    pub registry_ref: String,
    /// Files that ship with it.
    pub resources: Vec<SkillResource>,
}

impl fmt::Debug for RegistrySkillArtifact {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RegistrySkillArtifact")
            .field("registry_ref", &self.registry_ref)
            .field("signed", &!self.signature.is_empty())
            .field("content_len", &self.content.len())
            .field("resources", &self.resources.len())
            .finish_non_exhaustive()
    }
}

/// The bytes of a regular file of an open registry folder.
fn read_file(folder: &Folder, name: &OsStr, max: usize) -> Option<Vec<u8>> {
    let max = u64::try_from(max).unwrap_or(u64::MAX);
    real_file::read_capped(folder.open(name).ok()?, max).ok()
}

/// The latest version folder of `skill` that has a manifest.
fn latest(skill: &Path) -> Option<String> {
    fs::read_dir(skill)
        .ok()?
        .filter_map(Result::ok)
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|v| valid_version(v))
        .filter(|v| {
            let manifest = skill.join(v).join(MANIFEST);
            manifest.symlink_metadata().is_ok_and(|m| m.is_file())
        })
        .max_by(|a, b| cmp_utf16(a, b))
}

/// The files `manifest` lists under `res`: each a regular file whose size and SHA-256 match its entry, or
/// none of them.
fn load_resources(
    folder: &Folder,
    manifest: &Value,
    listed: &[&str],
) -> Option<Vec<SkillResource>> {
    let entries: HashMap<&str, &Value> = manifest
        .get("files")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|e| Some((e.get("path")?.as_str()?, e)))
        .collect();
    let mut total = 0;
    let mut resources = Vec::with_capacity(listed.len());
    for &path in listed {
        let entry = entries.get(path)?;
        let size = entry.get("size")?.as_f64()?;
        let sha256 = entry.get("sha256")?.as_str()?;
        let at = Path::new("res").join(path);
        let parent = folder.walk(at.parent()?, Missing::Refuse).ok()?;
        let bytes = read_file(&parent, at.file_name()?, MAX_RESOURCE_BYTES)?;
        total += bytes.len();
        let as_listed = js_num(size) == bytes.len().to_string() && sha256_hex(&bytes) == sha256;
        if !as_listed || total > MAX_RESOURCES_BYTES {
            return None;
        }
        resources.push(SkillResource {
            path: path.to_owned(),
            content: String::from_utf8(bytes).ok()?, // extra files are UTF-8 text
        });
    }
    Some(resources)
}

/// A published artifact of the local registry. No `version` means the latest one with a manifest. `None`
/// when it is not there, a field of its manifest has the wrong type, or any file it lists is missing, not a
/// regular file below real folders, changed or over the size limits: never a part of one.
#[must_use]
pub fn load_from_local_registry(
    name: &str,
    version: Option<&str>,
    root: &Path,
) -> Option<RegistrySkillArtifact> {
    if !valid_name(name) {
        return None;
    }
    let root = std::path::absolute(root).ok()?;
    let _one = REGISTRY.lock().unwrap_or_else(PoisonError::into_inner);
    // The lock a publisher swaps under, so another engine's swap is never seen half done. A registry whose
    // parent cannot hold the lock is read without it.
    let beside = root.parent().unwrap_or(&root);
    let _lock = root
        .is_dir()
        .then(|| lock::writer(beside, lock::SKILLS_WRITE, LOCK_WAIT).ok())
        .flatten();
    let skill = Folder::root(&root)
        .ok()?
        .walk(Path::new(name), Missing::Refuse)
        .ok()?;
    let version = match version {
        Some(v) => v.to_owned(),
        None => latest(&root.join(name))?,
    };
    if !valid_version(&version) {
        return None;
    }
    let folder = skill.walk(Path::new(&version), Missing::Refuse).ok()?;
    let content = read_file(&folder, OsStr::new(SKILL), MAX_TEXT_BYTES)?;
    let manifest = read_file(&folder, OsStr::new(MANIFEST), MAX_TEXT_BYTES)?;
    let manifest = Value::parse(&String::from_utf8_lossy(&manifest)).ok()?;
    if !matches!(manifest, Value::Object(_) | Value::Array(_)) {
        return None;
    }
    // A field with the wrong type means no artifact; `null` counts as absent.
    let text = |key| match manifest.get(key) {
        None | Some(Value::Null) => Some(String::new()),
        Some(Value::String(s)) => Some(s.clone()),
        Some(_) => None,
    };
    let list = |key| match manifest.get(key) {
        None | Some(Value::Null) => Some(None),
        Some(Value::Array(a)) => Some(Some(a.as_slice())),
        Some(_) => None,
    };
    let (signature, key_id) = (text("signature")?, text("keyId")?);
    let manifest_signature = text("manifestSignature")?;
    let listed: Vec<&str> = list("resources")?
        .unwrap_or_default()
        .iter()
        .map(Value::as_str)
        .collect::<Option<_>>()?;
    if !listed.iter().all(|p| safe_resource_path(p)) || resource_tree_problem(&listed).is_some() {
        return None;
    }
    let resources = if list("files")?.is_none() && manifest_signature.is_empty() {
        // Published without the list of files: none is read, and the installer leaves the named ones out.
        let named = |path: &str| SkillResource {
            path: path.to_owned(),
            content: String::new(),
        };
        listed.into_iter().map(named).collect()
    } else {
        load_resources(&folder, &manifest, &listed)?
    };
    Some(RegistrySkillArtifact {
        name: name.to_owned(),
        registry_ref: format!("local:{name}:{version}"),
        content: String::from_utf8_lossy(&content).into_owned(),
        signature,
        manifest_signature,
        key_id,
        version,
        resources,
    })
}

fn panic_words(panic: &(dyn std::any::Any + Send)) -> &str {
    panic
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| panic.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("unknown")
}

/// Fans one artifact out to publishers.
pub struct PublishDispatcher {
    publishers: Vec<Arc<dyn RegistryPublisher>>,
    policy: PublishPolicy,
}

impl Default for PublishDispatcher {
    fn default() -> Self {
        Self::new(Vec::new())
    }
}

impl fmt::Debug for PublishDispatcher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list()
            .entries(self.publishers.iter().map(|p| p.name()))
            .finish()
    }
}

impl PublishDispatcher {
    /// A dispatcher over `publishers`.
    #[must_use]
    pub fn new(publishers: Vec<Arc<dyn RegistryPublisher>>) -> Self {
        Self {
            publishers,
            policy: Arc::new(|| None),
        }
    }

    /// Asks `policy` before every publish: a refusal reaches no publisher, remote ones included.
    #[must_use]
    pub fn with_policy(mut self, policy: PublishPolicy) -> Self {
        self.policy = policy;
        self
    }

    /// Replaces the publishers.
    pub fn set_publishers(&mut self, publishers: Vec<Arc<dyn RegistryPublisher>>) {
        self.publishers = publishers;
    }

    /// Every publisher's counters.
    #[must_use]
    pub fn statuses(&self) -> Vec<PublisherStatus> {
        self.publishers
            .iter()
            .map(|p| {
                catch_unwind(AssertUnwindSafe(|| p.status())).unwrap_or_else(|_| PublisherStatus {
                    name: p.name().to_owned(),
                    kind: p.kind().to_owned(),
                    ready: false,
                    published: 0,
                    failed: 0,
                    last_error: Some("status() threw".into()),
                })
            })
            .collect()
    }

    /// Publishes to `targets` (every publisher for `None`). A target with no publisher is a no-op
    /// receipt, and a panicking publisher is a failed one.
    #[must_use]
    pub fn publish(&self, a: &SkillArtifact, targets: Option<&[&str]>) -> Vec<PublishReceipt> {
        let run = |p: &Arc<dyn RegistryPublisher>| {
            catch_unwind(AssertUnwindSafe(|| p.publish(a))).unwrap_or_else(|panic| {
                let why = format!("publisher threw: {}", panic_words(panic.as_ref()));
                receipt(a, p.name(), Err(why))
            })
        };
        if let Some(why) = (self.policy)() {
            let refused = |name: &str| receipt(a, name, Err(why.clone()));
            return match targets {
                Some(targets) => targets.iter().map(|t| refused(t)).collect(),
                None => self.publishers.iter().map(|p| refused(p.name())).collect(),
            };
        }
        let Some(targets) = targets else {
            return self.publishers.iter().map(run).collect();
        };
        targets
            .iter()
            .map(|t| {
                self.publishers.iter().find(|p| p.name() == *t).map_or_else(
                    || receipt(a, t, Err("no publisher configured for target".into())),
                    run,
                )
            })
            .collect()
    }
}

/// The remote publishers registered at start (empty in this repository: local only).
#[derive(Default)]
pub struct RemotePublishers(HashMap<String, Arc<dyn RegistryPublisher>>);

impl fmt::Debug for RemotePublishers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.0.keys()).finish()
    }
}

impl RemotePublishers {
    /// Registers a publisher under its name.
    pub fn register(&mut self, publisher: Arc<dyn RegistryPublisher>) {
        self.0.insert(publisher.name().to_owned(), publisher);
    }
}

/// A declared remote target.
#[derive(Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the managed config shape")]
pub struct RemoteTarget {
    /// Publisher name.
    pub name: String,
    /// Publisher kind.
    pub kind: String,
    /// Where it publishes.
    pub endpoint: Option<String>,
}

/// The endpoint may carry a credential.
impl fmt::Debug for RemoteTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RemoteTarget")
            .field("name", &self.name)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

/// `ManagedSkillRegistry` of `desktop/managed_config.ts`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the managed config shape")]
pub struct SkillRegistryConfig {
    /// `Some(false)` disables publishing.
    pub enabled: Option<bool>,
    /// The local registry's store.
    pub local_root: Option<String>,
    /// Declared remote targets.
    pub remotes: Vec<RemoteTarget>,
}

/// The active publishers: the local one and each declared remote that has a registered publisher; none when
/// publishing is off.
#[must_use]
pub fn publishers_for(
    config: Option<&SkillRegistryConfig>,
    remotes: &RemotePublishers,
    policy: &PublishPolicy,
) -> Vec<Arc<dyn RegistryPublisher>> {
    if config.is_some_and(|c| c.enabled == Some(false)) || policy().is_some() {
        return Vec::new();
    }
    let root = config
        .and_then(|c| c.local_root.as_deref())
        .filter(|r| !r.is_empty())
        .map(PathBuf::from)
        .or_else(default_local_root);
    let local = root.map(|r| -> Arc<dyn RegistryPublisher> {
        Arc::new(LocalRegistryPublisher::new(r).with_policy(Arc::clone(policy)))
    });
    let declared = config.map_or(&[][..], |c| c.remotes.as_slice());
    local
        .into_iter()
        .chain(
            declared
                .iter()
                .filter_map(|r| remotes.0.get(&r.name).cloned()),
        )
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reader_waits_for_a_swap_another_engine_has_under_way() {
        let base = std::env::temp_dir().join(format!("lucid-swap-{}", tag().unwrap()));
        let root = base.join("registry");
        let publisher = LocalRegistryPublisher::new(root.clone());
        let a = build_skill_artifact("s", "1.0.0", "body", Vec::new(), None);
        assert!(publisher.publish(&a).ok);
        // Another engine is between its two renames: the version is aside, under its lock.
        let held = lock::writer(&base, lock::SKILLS_WRITE, LOCK_WAIT).unwrap();
        let dir = root.join("s").join("1.0.0");
        let aside = root.join("s").join(".1.0.0.x.old");
        fs::rename(&dir, &aside).unwrap();
        let reader = std::thread::spawn(move || {
            load_from_local_registry("s", None, &root).map(|r| r.version)
        });
        std::thread::sleep(Duration::from_millis(300));
        fs::rename(&aside, &dir).unwrap();
        drop(held);
        assert_eq!(reader.join().unwrap().as_deref(), Some("1.0.0"));
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn the_names_windows_keeps_as_written() {
        let long = "n".repeat(255);
        for kept in [
            "a",
            "scripts/run.sh",
            "a//b/./c",
            "x/../y",
            "/abs",
            "refs\\é🦀.md",
            ".con",
            "com10",
            &long,
        ] {
            assert!(windows_keeps(kept), "{kept}");
        }
        let longer = "n".repeat(256);
        for changed in [
            "q\"uote",
            "a:b",
            "C:/x",
            "a<b",
            "a|b",
            "a?",
            "a*",
            "tab\there",
            "dot.",
            "space ",
            "...",
            "nul",
            "sub/AUX.md",
            "com1 .txt",
            "a./b",
            &longer,
        ] {
            assert!(!windows_keeps(changed), "{changed}");
        }
    }
}
