// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The skill publish seam (port of `desktop/skill_publish.ts`, P-SKILLREG.2, ADR-0102): codified skills
//! are published as versioned, optionally signed artifacts. Only the local publisher ships here; remote
//! publishers implement [`RegistryPublisher`] and register in [`RemotePublishers`].
//!
//! Fail-safe: a missing or panicking publisher yields a failed or no-op receipt. Publishing never makes
//! a skill trusted or installed: trust is established by the reader (signature, scan, install). An
//! unsigned artifact is stored but the signature-gated reader will not install it.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{MAIN_SEPARATOR, Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use lucid_base::path_guard::path_within;
use lucid_policy::json::Value;
use lucid_session::util::{cmp_utf16, home_dir, len_utf16, slice_utf16};
use serde::Serialize;
use sha2::{Digest as _, Sha256};

use crate::kgw_assets::device_name;
use crate::registry_dir::{Folder, Missing};
use crate::{js, real_file};

const MANIFEST: &str = "artifact.json";
const SKILL: &str = "SKILL.md";
/// The largest `SKILL.md` or resource read back.
const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;
/// The largest `artifact.json` read back.
const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
/// The most resource bytes read back for one artifact.
const MAX_RESOURCES_BYTES: u64 = 64 * 1024 * 1024;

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

/// An artifact from a codified skill: the content digest and, with a signer, its signature.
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
    SkillArtifact {
        name: name.to_owned(),
        version: version.to_owned(),
        content: content.to_owned(),
        digest,
        signature,
        key_id,
        resources,
    }
}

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
fn valid_name(slug: &str) -> bool {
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
fn windows_keeps(path: &str) -> bool {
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

/// `root` made absolute and normal, as text: what [`inside`] builds on.
fn absolute(root: &Path) -> Option<String> {
    let root = std::path::absolute(root)
        .ok()?
        .into_os_string()
        .into_string()
        .ok()?;
    path_within(&root, &root)
}

/// `rel` under `dir`, only when it stays strictly inside.
fn inside(dir: &str, rel: &str) -> Option<String> {
    path_within(dir, &format!("{dir}{MAIN_SEPARATOR}{rel}")).filter(|p| p != dir)
}

/// The files of a resource list, by their path below the version's folder.
type Files<'a> = Vec<(PathBuf, &'a SkillResource)>;

/// What [`load_from_local_registry`] would read is within its bounds.
fn loads_back(content: &str, files: &Files<'_>, manifest: &[u8]) -> bool {
    let len = |n: usize| u64::try_from(n).unwrap_or(u64::MAX);
    // Every listing of a path reads what was written to it last.
    let sizes: HashMap<&Path, u64> = files
        .iter()
        .map(|(at, r)| (at.as_path(), len(r.content.len())))
        .collect();
    len(content.len()) <= MAX_FILE_BYTES
        && len(manifest.len()) <= MAX_MANIFEST_BYTES
        && sizes.values().all(|&n| n <= MAX_FILE_BYTES)
        && files
            .iter()
            .filter_map(|(at, _)| sizes.get(at.as_path()))
            .fold(0, |total: u64, &n| total.saturating_add(n))
            <= MAX_RESOURCES_BYTES
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Manifest<'a> {
    name: &'a str,
    version: &'a str,
    digest: &'a str,
    signature: &'a str,
    key_id: &'a str,
    resources: &'a [&'a str],
    published_at: String,
}

fn now_iso() -> String {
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

/// The default publisher: `<root>/<name>/<version>/{SKILL.md, artifact.json, res/…}`.
#[derive(Debug)]
pub struct LocalRegistryPublisher {
    root: PathBuf,
    counters: Mutex<Counters>,
}

impl LocalRegistryPublisher {
    /// A publisher writing under `root`.
    #[must_use]
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            counters: Mutex::default(),
        }
    }

    fn counters(&self) -> std::sync::MutexGuard<'_, Counters> {
        self.counters.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Writes the files, the manifest last, into real folders of the registry `root`. `dir` is the
    /// version's folder. Nothing is written for a skill that would not load back.
    fn write(a: &SkillArtifact, root: &str, dir: &str) -> io::Result<()> {
        let mut names = [a.name.as_str(), a.version.as_str()]
            .into_iter()
            .chain(a.resources.iter().map(|r| r.path.as_str()));
        if cfg!(windows) && !names.all(windows_keeps) {
            return Err(io::Error::other(
                "a name or resource path that Windows cannot keep",
            ));
        }
        let res = format!("{dir}{MAIN_SEPARATOR}res");
        // A path leading out of `res` is left out.
        let files: Files<'_> = a
            .resources
            .iter()
            .filter(|r| !r.path.is_empty())
            .filter_map(|r| {
                let dest = inside(&res, &r.path)?;
                Some((Path::new(&dest).strip_prefix(dir).ok()?.to_path_buf(), r))
            })
            .collect();
        let paths: Vec<&str> = files.iter().map(|(_, r)| r.path.as_str()).collect();
        let manifest = Manifest {
            name: &a.name,
            version: &a.version,
            digest: &a.digest,
            signature: a.signature.as_deref().unwrap_or(""),
            key_id: a.key_id.as_deref().unwrap_or(""),
            resources: &paths,
            published_at: now_iso(),
        };
        let json = serde_json::to_vec_pretty(&manifest)?;
        if !loads_back(&a.content, &files, &json) {
            return Err(io::Error::other(
                "the skill is over the registry's size limits",
            ));
        }
        fs::create_dir_all(root)?;
        let below = Path::new(dir)
            .strip_prefix(root)
            .map_err(io::Error::other)?;
        let version = Folder::root(Path::new(root))?.walk(below, Missing::Create)?;
        version.replace(OsStr::new(SKILL), a.content.as_bytes())?;
        for (at, r) in &files {
            let (Some(folder), Some(name)) = (at.parent(), at.file_name()) else {
                return Err(io::Error::from(io::ErrorKind::InvalidInput));
            };
            version
                .walk(folder, Missing::Create)?
                .replace(name, r.content.as_bytes())?;
        }
        version.replace(OsStr::new(MANIFEST), &json)
    }
}

impl RegistryPublisher for LocalRegistryPublisher {
    fn name(&self) -> &'static str {
        "local"
    }

    fn kind(&self) -> &'static str {
        "local-folder"
    }

    fn publish(&self, a: &SkillArtifact) -> PublishReceipt {
        let refuse = |why: &str| {
            self.counters().failed += 1;
            receipt(a, self.name(), Err(why.to_owned()))
        };
        if !valid_name(&a.name) || !valid_version(&a.version) {
            return refuse("invalid skill name or version");
        }
        let below = format!("{}{MAIN_SEPARATOR}{}", a.name, a.version);
        let target = absolute(&self.root).and_then(|root| {
            let dir = inside(&root, &below)?;
            Some((root, dir))
        });
        let Some((root, dir)) = target else {
            return refuse("unsafe publish path");
        };
        let written = {
            let _one = REGISTRY.lock().unwrap_or_else(PoisonError::into_inner);
            Self::write(a, &root, &dir)
        };
        let mut counters = self.counters();
        match written {
            Ok(()) => {
                counters.published += 1;
                counters.last_error = None;
                receipt(a, self.name(), Ok(dir))
            }
            Err(e) => {
                let why = slice_utf16(&e.to_string(), 200).to_owned();
                counters.failed += 1;
                counters.last_error = Some(why.clone());
                receipt(a, self.name(), Err(why))
            }
        }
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
    /// Base64 Ed25519 over the content, "" when unsigned.
    pub signature: String,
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

/// A regular file of an open registry folder, decoded lossily as Node's `readFileSync(.., "utf8")`.
fn read_text(folder: &Folder, name: &OsStr, max: u64) -> io::Result<String> {
    let bytes = real_file::read_capped(folder.open(name)?, max)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// The lexically latest entry of `dir`.
fn latest(dir: &str) -> Option<String> {
    fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .max_by(|a, b| cmp_utf16(a, b))
}

/// A published artifact of the local registry. No `version` means the lexically latest. `None` when it
/// is not there, any file it lists cannot be read from a real folder of the registry, or it is over the
/// size bounds: never a part of one.
#[must_use]
pub fn load_from_local_registry(
    name: &str,
    version: Option<&str>,
    root: &Path,
) -> Option<RegistrySkillArtifact> {
    let root = absolute(root)?;
    let skill_dir = inside(&root, name)?;
    let _one = REGISTRY.lock().unwrap_or_else(PoisonError::into_inner);
    let version = match version {
        Some(v) => v.to_owned(),
        None => latest(&skill_dir)?,
    };
    if version.is_empty() {
        return None;
    }
    let dir = inside(&skill_dir, &version)?;
    let below = Path::new(&dir).strip_prefix(&root).ok()?;
    let folder = Folder::root(Path::new(&root))
        .ok()?
        .walk(below, Missing::Refuse)
        .ok()?;
    let file = |name: &str, max| read_text(&folder, OsStr::new(name), max).ok();
    let content = file(SKILL, MAX_FILE_BYTES)?;
    let manifest = Value::parse(&file(MANIFEST, MAX_MANIFEST_BYTES)?).ok()?;
    let text = |k| {
        manifest
            .get(k)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned()
    };
    let res = format!("{dir}{MAIN_SEPARATOR}res");
    let mut resources = Vec::new();
    let mut total: u64 = 0;
    let listed = match manifest.get("resources") {
        Some(Value::Array(a)) => a.as_slice(),
        _ => &[],
    };
    for rel in listed.iter().filter_map(Value::as_str) {
        if cfg!(windows) && !windows_keeps(rel) {
            return None;
        }
        let src = inside(&res, rel)?;
        let src = Path::new(&src).strip_prefix(&dir).ok()?;
        let at = folder.walk(src.parent()?, Missing::Refuse).ok()?;
        let content = read_text(&at, src.file_name()?, MAX_FILE_BYTES).ok()?;
        total = total.saturating_add(u64::try_from(content.len()).unwrap_or(u64::MAX));
        if total > MAX_RESOURCES_BYTES {
            return None;
        }
        resources.push(SkillResource {
            path: rel.to_owned(),
            content,
        });
    }
    Some(RegistrySkillArtifact {
        name: name.to_owned(),
        registry_ref: format!("local:{name}:{version}"),
        content,
        signature: text("signature"),
        key_id: text("keyId"),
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
#[derive(Default)]
pub struct PublishDispatcher {
    publishers: Vec<Arc<dyn RegistryPublisher>>,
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
        Self { publishers }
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

/// The active publishers: the local one unless publishing is disabled, and each declared remote that
/// has a registered publisher.
#[must_use]
pub fn publishers_for(
    config: Option<&SkillRegistryConfig>,
    remotes: &RemotePublishers,
) -> Vec<Arc<dyn RegistryPublisher>> {
    if config.is_some_and(|c| c.enabled == Some(false)) {
        return Vec::new();
    }
    let root = config
        .and_then(|c| c.local_root.as_deref())
        .filter(|r| !r.is_empty())
        .map(PathBuf::from)
        .or_else(default_local_root);
    let local =
        root.map(|r| -> Arc<dyn RegistryPublisher> { Arc::new(LocalRegistryPublisher::new(r)) });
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
    use super::windows_keeps;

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
