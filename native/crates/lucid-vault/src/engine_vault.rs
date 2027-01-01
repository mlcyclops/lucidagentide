// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The sealed file that holds every secret of the engine (port of `engine_vault.ts`, ADR-0472, ADR-0474).
//!
//! # Files
//!
//! One vault is one directory, user-only (0700), beside the settings file ([`engine_vault_dir`]). Several
//! engines share it: the installed app, a dev engine, fleet lanes, the TypeScript engine and this one.
//!
//! | File | Holds |
//! | --- | --- |
//! | `secrets.v1.json` | the sealed entries, format v1 or v2 (the name never changed) |
//! | `secrets.v1.json.unreadable-<ms>` | a former file this account's key could not open, byte for byte; [`EngineVault::status`] names every one |
//! | `secrets.v1.json.<pid>.<random>.tmp` | a write in progress, or left by a crash: ciphertext only |
//! | `secrets.lock` | who is writing ([`with_file_lock`]) |
//! | `master.lock` | who is creating the master key |
//! | `*.lock.takeover` | empty; made when a dead owner's lock was taken over |
//! | `master.dpapi` | Windows only: the master key, encrypted by DPAPI |
//!
//! # Format
//!
//! `{"v","alg":"A256GCM","kid","iv","tag","ct"}`, binary fields in base64: AES-256-GCM with a fresh random
//! 12-byte `iv` per write. `kid` is the first 16 hex digits of SHA-256(master key).
//!
//! - **v1**: the plaintext is `{ref: value}`, the associated data `lucid-engine-vault-v1`. Read only; its
//!   entries get metadata made up from the ref, and the first write that changes something makes it v2.
//! - **v2**: the plaintext is `{"entries": {ref: {metadata.., "value"}}}`, the associated data
//!   `lucid-engine-vault-v2`, so a v2 record relabeled v1 does not open.
//! - Any other `v` or `alg`: another build owns it. It does not open here and is never touched.
//!
//! # Keys
//!
//! One random 32-byte master key per directory, kept by the operating system for the current user
//! ([`OsKeyStore`]) and in this process's memory once read. It is created on the first write, and only when
//! the store says there is no record and the directory holds no sealed data; the directory is listed and
//! both locks are looked at again directly before it is made. [`EngineVault::derived_key`] gives other parts
//! of the engine keys of their own, never this one.
//!
//! # Locks
//!
//! `secrets.lock` covers every read-change-write; a change is computed from what is on disk inside the lock,
//! so no engine drops what another wrote. `master.lock` covers looking for and creating the master key. It
//! is only taken inside `secrets.lock`. A dead owner's lock is taken over after [`LockOptions::stale`], and
//! a writer waits longer than that ([`LockOptions::wait`]). Reads take no lock: a file is replaced whole, by
//! rename.
//!
//! # A crash at each step of a write
//!
//! 1. After `secrets.lock` is made: nothing changed.
//! 2. After the master key is created: an unused key, used by the next write.
//! 3. While the temporary file is written, synced or checked: the old file stands. A `.tmp` file stays until
//!    a write that comes 30 seconds later or more.
//! 4. After an unopenable file got its side name, before the new one took its name: the file is under both
//!    names and is still reported as not opening. Where the file system has no hard links it is moved
//!    instead, and [`EngineVault::status`] names it.
//! 5. After the rename: the new file stands, whole; it was opened and compared before the rename. A file set
//!    aside is named by [`EngineVault::status`], also when the write never returned to say so.
//! 6. Before the directory is synced: after a power cut either file, whole. The write has not returned yet,
//!    so the caller still has its own copy.
//!
//! A file with a changed byte, a cut file and a file under another key do not open and are reported by
//! [`EngineVault::read`], which changes nothing. A write that stores something sets such a file aside: the
//! new file is made and checked first, the old one gets its side name directly before the new one takes its
//! name, and loses it again if that fails. A write is refused, and the file left where it is, when the format
//! is unknown, when a field is not base64, when the content was authenticated but is not understood, when
//! the master key is missing or unreadable, and when a policy refuses the cryptography.
//!
//! A writer whose lock file no longer carries its token when the new file is ready writes nothing, and one
//! that has lost a lock when a master key is about to be made makes none.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use lucid_base::atomic_file::{is_temp_name, with_retry, write_atomic_with};
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::cred_vault::{AuthKind, derive_last4};
use crate::files::{file_id, open_no_follow, open_regular, read_bounded, read_open};
use crate::fips_crypto::{CryptoError, FipsCrypto, IV_LEN, TAG_LEN, wipe};
use crate::js;
use crate::secret_fallback::resolve;
pub use crate::vault_types::{Secret, VaultKey, VaultKind, VaultSource, is_env_name};

mod key_store;
use key_store::NOT_ANSWERED;
mod lock;
mod start_mark;

#[cfg(windows)]
pub use key_store::dpapi;
pub use key_store::{
    KeychainStore, LibsecretStore, MasterMiss, MasterRead, OsKeyStore, VaultBackendKind,
};
use lock::{Held, with_held_lock};
pub use lock::{LockOptions, with_file_lock};

/// Associated data of a v1 record, and the DPAPI entropy. Never changes: every existing key is bound to it.
pub const VAULT_AAD: &str = "lucid-engine-vault-v1";
/// Associated data of a v2 record.
pub const VAULT_AAD_V2: &str = "lucid-engine-vault-v2";
/// The sealed file.
pub const SECRETS_FILE: &str = "secrets.v1.json";
/// The newest format this build reads.
pub const VAULT_FORMAT_MAX: u32 = 2;
/// Set in the environment, names the vault directory.
pub const VAULT_DIR_ENV: &str = "LUCID_ENGINE_VAULT_DIR";
const ALG: &str = "A256GCM";
/// Larger files are neither read nor written.
const MAX_VAULT_BYTES: u64 = 64 * 1024 * 1024;

/// The vault directory of a settings file: `dir_env` ([`VAULT_DIR_ENV`]) when set, else beside the file, so
/// an isolated settings file has an isolated vault.
pub fn engine_vault_dir(settings_file: &Path, dir_env: Option<&OsStr>) -> PathBuf {
    match dir_env.filter(|d| !d.is_empty()) {
        Some(dir) => resolve(Path::new(dir)),
        None => resolve(
            &settings_file
                .parent()
                .unwrap_or(Path::new("."))
                .join("lucid-engine-vault"),
        ),
    }
}

// ---- errors ----

/// Why the vault was not opened or not written.
#[derive(Debug)]
#[non_exhaustive]
pub enum VaultError {
    /// This platform has no key store.
    NoBackend,
    /// The cryptography was refused by policy or failed. Says nothing about the file.
    Crypto(CryptoError),
    /// The file's format version is newer than [`VAULT_FORMAT_MAX`].
    FormatTooNew(String),
    /// The file names a format or algorithm no build this one knows of wrote.
    UnknownFormat,
    /// The file is not a sealed record.
    NotARecord,
    /// The file was sealed under another master key.
    WrongKey {
        /// Key id in the file.
        file: String,
        /// Key id of this account's key.
        ours: String,
    },
    /// The nonce or tag has the wrong length.
    Malformed,
    /// The file was altered or cut.
    Tampered,
    /// The content is authentic but not what this build understands.
    NotUnderstood(&'static str),
    /// Sealed data is there but its master key record is not.
    MasterMissing(String),
    /// The master key is not in hand.
    Master(MasterMiss),
    /// The lock could not be had.
    Lock(String),
    /// An empty secret for this ref.
    EmptyValue(String),
    /// The vault would be larger than this build reads.
    TooLarge,
    /// What was written does not open to what was sealed; the old file stands.
    NotReadBack,
    /// Refused by the store above; the text says why.
    Refused(String),
    /// The file system failed at the named step.
    Io(&'static str, io::Error),
    /// The write failed after the file that did not open had been given its side name.
    AfterSetAside {
        /// Where that file is now.
        kept: PathBuf,
        /// Whether what the write stores is in the vault: the new file has the name and only a step after
        /// that failed, which a power cut may still undo. `false`: the new secrets are not stored.
        stored: bool,
        /// What failed.
        why: Box<VaultError>,
    },
}

impl VaultError {
    /// The file cannot be opened with this account's key, now or later: a write may set it aside.
    fn may_set_aside(&self) -> bool {
        matches!(
            self,
            Self::NotARecord | Self::WrongKey { .. } | Self::Malformed | Self::Tampered
        )
    }
}

impl fmt::Display for VaultError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoBackend => {
                // The name Node gives the system, as TypeScript says it.
                let system = match std::env::consts::OS {
                    "macos" => "darwin",
                    "windows" => "win32",
                    other => other,
                };
                write!(f, "no OS vault backend on {system}")
            }
            Self::Crypto(CryptoError::FipsRequired(why)) => {
                write!(f, "FIPS mode refused the operation: {why}")
            }
            Self::Crypto(e) => e.fmt(f),
            Self::FormatTooNew(v) => write!(
                f,
                "{SECRETS_FILE} was written by a newer LUCID build (vault format v{v}; this build reads up to v{VAULT_FORMAT_MAX}): it is left untouched and this build refuses to write to it; update LUCID"
            ),
            Self::UnknownFormat => write!(
                f,
                "{SECRETS_FILE} is in a format this LUCID build does not know: it is left untouched and this build refuses to write to it"
            ),
            Self::NotARecord => f.write_str("not a v1 or v2 sealed secrets record"),
            Self::WrongKey { file, ours } => write!(
                f,
                "sealed under a different master key (kid {file}, this account's key is {ours})"
            ),
            Self::Malformed => f.write_str("malformed iv or tag"),
            Self::Tampered => {
                f.write_str("authentication failed (the record was altered or truncated)")
            }
            Self::NotUnderstood(what) => write!(f, "the sealed content is not understood: {what}"),
            Self::MasterMissing(files) => write!(
                f,
                "{MASTER_MISSING} ({files}): a new master key is never minted over sealed data; restore the OS key record, or move those files out of the directory to start an empty vault (ADR-0474)"
            ),
            Self::Master(miss) => {
                write!(f, "the vault master key is {}", miss.as_str())?;
                miss.detail().map_or(Ok(()), |d| write!(f, " ({d})"))
            }
            Self::Lock(why) | Self::Refused(why) => f.write_str(why),
            Self::EmptyValue(reference) => {
                write!(f, "refusing to store an empty value for {reference}")
            }
            Self::TooLarge => f.write_str("the vault would be too large"),
            Self::NotReadBack => f.write_str("the vault did not read back what was written"),
            Self::Io(step, e) => write!(f, "cannot {step} ({e})"),
            Self::AfterSetAside { kept, stored, why } => write!(
                f,
                "{why}; the new secrets are {}stored; the vault that did not open is kept as {}",
                if *stored { "" } else { "not " },
                kept.display()
            ),
        }
    }
}

impl std::error::Error for VaultError {}

impl From<CryptoError> for VaultError {
    fn from(e: CryptoError) -> Self {
        Self::Crypto(e)
    }
}

const MASTER_MISSING: &str = "master key missing for an existing vault";

// ---- entries ----

/// What the UI may see of an entry. Never the value. Times are epoch ms, as JS numbers.
#[derive(Clone, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS interface")]
pub struct VaultEntryMeta {
    /// The entry's name (TS `ref`).
    pub reference: String,
    /// Shown to the user.
    pub label: String,
    /// What it holds.
    pub kind: VaultKind,
    /// How it came in.
    pub source: VaultSource,
    /// The workspace it is limited to (TS `scope.workspace`).
    pub workspace: Option<String>,
    /// The environment variable it is for.
    pub env_name: Option<String>,
    /// Of a git token: the host, and port, it was saved for, in lower case. The token goes nowhere else.
    pub host: Option<String>,
    /// When it was first stored.
    pub added_at: f64,
    /// When it last changed.
    pub updated_at: f64,
    /// When its value was last replaced.
    pub rotated_at: Option<f64>,
    /// Hard expiry.
    pub expires_at: Option<f64>,
    /// Rotate every N days.
    pub rotation_interval_days: Option<f64>,
    /// The last four characters of a secret of twelve or more.
    pub last4: Option<String>,
}

impl fmt::Debug for VaultEntryMeta {
    /// Without `last4`, which is part of the secret.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VaultEntryMeta")
            .field("reference", &self.reference)
            .field("kind", &self.kind)
            .field("source", &self.source)
            .field("updated_at", &self.updated_at)
            .finish_non_exhaustive()
    }
}

/// An entry with its secret.
#[derive(Clone, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS interface")]
pub struct VaultEntry {
    /// Everything but the secret.
    pub meta: VaultEntryMeta,
    /// The secret.
    pub value: Secret,
    /// What another build wrote into the stored entry and this one cannot read, by name: the fields it does not know,
    /// and a `kind`, `source` or `scope` whose stored value it does not know (`meta` then has the default). A write
    /// keeps them as they are while the value stays and drops them with a new value; one that sets such a field
    /// drops its stored value. Nothing else reads them.
    pub other: BTreeMap<String, Value>,
}

impl fmt::Debug for VaultEntry {
    /// The names in `other`, not what they hold.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VaultEntry")
            .field("meta", &self.meta)
            .field("value", &self.value)
            .field("other", &self.other.keys())
            .finish()
    }
}

/// The fields of a stored entry that this build knows ([`EntryOut`]).
const ENTRY_FIELDS: [&str; 14] = [
    "ref",
    "label",
    "kind",
    "source",
    "addedAt",
    "updatedAt",
    "value",
    "scope",
    "envName",
    "host",
    "rotatedAt",
    "expiresAt",
    "rotationIntervalDays",
    "last4",
];

/// What a stored entry holds that this build cannot read: the fields beside [`ENTRY_FIELDS`], and a `kind`, a
/// `source` or a `scope` with a value it does not know.
fn unknown_fields(entry: &Map<String, Value>) -> BTreeMap<String, Value> {
    let known = |name: &str, value: &Value| match name {
        "kind" => value.as_str().and_then(VaultKind::from_name).is_some(),
        "source" => value.as_str().and_then(VaultSource::from_name).is_some(),
        // `{}` or `{"workspace": <text>}`.
        "scope" => value.as_object().is_some_and(|scope| {
            scope
                .iter()
                .all(|(key, v)| key == "workspace" && v.is_string())
        }),
        name => ENTRY_FIELDS.contains(&name),
    };
    entry
        .iter()
        .filter(|(name, value)| !known(name, value))
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect()
}

/// Every entry by ref.
pub type VaultEntries = BTreeMap<String, VaultEntry>;

/// Metadata to set. `None` keeps what is stored, or takes the default for a new ref, and so does an
/// `env_name` that names no variable. Any other value that is not valid (a time that is not a number, an
/// empty text) replaces the stored one by the default.
#[derive(Debug, Clone, Default, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS type")]
pub struct VaultMetaPatch {
    /// What it holds.
    pub kind: Option<VaultKind>,
    /// Shown to the user.
    pub label: Option<String>,
    /// How it came in.
    pub source: Option<VaultSource>,
    /// The workspace it is limited to.
    pub workspace: Option<String>,
    /// The environment variable it is for.
    pub env_name: Option<String>,
    /// Of a git token: the host it was saved for. It belongs to the value: a write of another value that
    /// names none removes it.
    pub host: Option<String>,
    /// When it was first stored.
    pub added_at: Option<f64>,
    /// When it last changed.
    pub updated_at: Option<f64>,
    /// When its value was last replaced.
    pub rotated_at: Option<f64>,
    /// Hard expiry.
    pub expires_at: Option<f64>,
    /// Rotate every N days.
    pub rotation_interval_days: Option<f64>,
}

impl VaultMetaPatch {
    /// `{...base, ...self}`.
    fn over(self, base: VaultMetaPatch) -> VaultMetaPatch {
        VaultMetaPatch {
            kind: self.kind.or(base.kind),
            label: self.label.or(base.label),
            source: self.source.or(base.source),
            workspace: self.workspace.or(base.workspace),
            env_name: self.env_name.filter(|n| is_env_name(n)).or(base.env_name),
            host: self.host.or(base.host),
            added_at: self.added_at.or(base.added_at),
            updated_at: self.updated_at.or(base.updated_at),
            rotated_at: self.rotated_at.or(base.rotated_at),
            expires_at: self.expires_at.or(base.expires_at),
            rotation_interval_days: self.rotation_interval_days.or(base.rotation_interval_days),
        }
    }

    /// The metadata fields of a JSON entry. A field of the wrong type is present but not valid; an unknown
    /// source reads as `fallback`.
    pub(crate) fn from_json(entry: &Map<String, Value>, fallback: VaultSource) -> VaultMetaPatch {
        let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
        let time = |k: &str| entry.get(k).map(|v| v.as_f64().unwrap_or(f64::NAN));
        VaultMetaPatch {
            kind: entry
                .get("kind")
                .and_then(Value::as_str)
                .and_then(VaultKind::from_name),
            label: entry.get("label").map(text),
            source: entry.get("source").map(|s| {
                s.as_str()
                    .and_then(VaultSource::from_name)
                    .unwrap_or(fallback)
            }),
            workspace: entry.get("scope").map(|s| text(&s["workspace"])),
            env_name: entry.get("envName").map(text),
            host: entry.get("host").map(text),
            added_at: time("addedAt"),
            // `patch.updatedAt ?? now`: null is "not given" here only.
            updated_at: time("updatedAt").filter(|_| !entry["updatedAt"].is_null()),
            rotated_at: time("rotatedAt"),
            expires_at: time("expiresAt"),
            rotation_interval_days: time("rotationIntervalDays"),
        }
    }
}

impl From<&VaultEntryMeta> for VaultMetaPatch {
    fn from(m: &VaultEntryMeta) -> Self {
        VaultMetaPatch {
            kind: Some(m.kind),
            label: Some(m.label.clone()),
            source: Some(m.source),
            workspace: m.workspace.clone(),
            env_name: m.env_name.clone(),
            host: m.host.clone(),
            added_at: Some(m.added_at),
            updated_at: Some(m.updated_at),
            rotated_at: m.rotated_at,
            expires_at: m.expires_at,
            rotation_interval_days: m.rotation_interval_days,
        }
    }
}

/// The last four characters for the UI, never of a secret shorter than twelve.
pub fn vault_last4(value: &str, kind: VaultKind) -> Option<String> {
    if value.encode_utf16().take(12).count() < 12 {
        return None;
    }
    let pem = (kind == VaultKind::Pem).then_some(AuthKind::Pem);
    Some(derive_last4(value, pem))
}

/// What a ref says about its entry when nothing else does.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct InferredMeta {
    /// Kind by prefix.
    pub kind: VaultKind,
    /// Label by prefix.
    pub label: String,
    /// The variable in a `key:` or `ws:` ref.
    pub env_name: Option<String>,
}

/// The defaults a ref implies (`inferMeta`).
pub fn infer_meta(reference: &str) -> InferredMeta {
    let meta = |kind, label: &str, env: Option<&str>| InferredMeta {
        kind,
        label: label.to_owned(),
        env_name: env.map(str::to_owned),
    };
    if let Some(env) = reference.strip_prefix("key:") {
        return meta(VaultKind::Apikey, env, Some(env).filter(|e| is_env_name(e)));
    }
    if reference.starts_with("account:") {
        return meta(VaultKind::Apikey, reference, None);
    }
    if reference.starts_with("mcp:") {
        return meta(VaultKind::Bearer, reference, None);
    }
    // Also the name a save gives a new TURN credential: `turn:credential@<8 hex digits>`.
    if reference == "turn:credential" || reference.starts_with("turn:credential@") {
        return meta(VaultKind::Password, "TURN credential", None);
    }
    if reference.starts_with("oauth:") {
        return meta(VaultKind::Oauth, reference, None);
    }
    if let Some((hash, env)) = reference
        .strip_prefix("ws:")
        .and_then(|r| r.split_once(':'))
        && hash.len() == 16
        && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        && is_env_name(env)
    {
        return meta(VaultKind::Apikey, env, Some(env));
    }
    meta(VaultKind::Other, reference, None)
}

/// A host a git token can be saved for: a name or address, with a port or without.
pub fn is_saved_host(s: &str) -> bool {
    let (name, port) = s.split_once(':').map_or((s, None), |(n, p)| (n, Some(p)));
    s.len() <= 260
        && !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        && port.is_none_or(|p| (1..=5).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit()))
}

/// Builds one entry, every field valid (`canonEntry`). `other` is taken as it is.
fn canonical(
    reference: &str,
    value: &Secret,
    m: VaultMetaPatch,
    fallback_at: f64,
    fallback_source: VaultSource,
    other: BTreeMap<String, Value>,
) -> VaultEntry {
    let finite = |n: Option<f64>| n.filter(|n| n.is_finite());
    let inferred = infer_meta(reference);
    let kind = m.kind.unwrap_or(inferred.kind);
    let added_at = finite(m.added_at).unwrap_or(fallback_at);
    // What is left out reads back as the default, so only what survives a round trip counts as given.
    let label = m
        .label
        .map(|l| js::utf16_head(&l, 200).to_owned())
        .filter(|l| !crate::js_trim(l).is_empty())
        .unwrap_or(inferred.label);
    let env_name = m.env_name.filter(|n| is_env_name(n)).or(inferred.env_name);
    VaultEntry {
        meta: VaultEntryMeta {
            reference: reference.to_owned(),
            label,
            kind,
            source: m.source.unwrap_or(fallback_source),
            workspace: m.workspace.filter(|w| !w.is_empty()),
            env_name,
            host: m
                .host
                .filter(|h| is_saved_host(h))
                .map(|h| h.to_ascii_lowercase()),
            added_at,
            updated_at: finite(m.updated_at).unwrap_or(added_at),
            rotated_at: finite(m.rotated_at),
            expires_at: finite(m.expires_at),
            rotation_interval_days: finite(m.rotation_interval_days).filter(|d| *d > 0.0),
            last4: vault_last4(value.expose(), kind).filter(|l| !l.is_empty()),
        },
        value: value.clone(),
        other,
    }
}

// ---- sealing ----

#[derive(Serialize)]
struct ScopeOut<'a> {
    workspace: &'a str,
}

/// A field as it was stored, or as this build writes it.
#[derive(Serialize)]
#[serde(untagged)]
enum AsStored<'a, T> {
    Stored(&'a Value),
    Ours(T),
}

/// The fields of an entry that this build does not know, without the stored values of those it does.
struct Unknown<'a>(&'a BTreeMap<String, Value>);

impl Serialize for Unknown<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let unknown = |(name, _): &(&String, &Value)| !ENTRY_FIELDS.contains(&name.as_str());
        serializer.collect_map(self.0.iter().filter(unknown))
    }
}

/// An entry as JSON: the TS fields in the TS order, absent ones left out, then the fields this build does not know.
/// A `kind`, `source` or `scope` in `other` is written in place of the entry's own.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct EntryOut<'a> {
    r#ref: &'a str,
    label: &'a str,
    kind: AsStored<'a, &'static str>,
    source: AsStored<'a, &'static str>,
    added_at: Value,
    updated_at: Value,
    value: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    scope: Option<AsStored<'a, ScopeOut<'a>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    env_name: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    host: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rotated_at: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    expires_at: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rotation_interval_days: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    last4: Option<&'a str>,
    #[serde(flatten)]
    other: Unknown<'a>,
}

impl<'a> From<&'a VaultEntry> for EntryOut<'a> {
    fn from(e: &'a VaultEntry) -> Self {
        EntryOut::new(e, &e.other)
    }
}

impl<'a> EntryOut<'a> {
    /// The entry as this build reads it: its own `kind`, `source` and `scope`, for a backup that this build can
    /// restore.
    pub(crate) fn as_read(e: &'a VaultEntry) -> Self {
        static NONE: BTreeMap<String, Value> = BTreeMap::new();
        EntryOut::new(e, &NONE)
    }

    /// `stored`: where a `kind`, `source` or `scope` to write in place of the entry's own is looked for.
    fn new(e: &'a VaultEntry, stored: &'a BTreeMap<String, Value>) -> Self {
        let m = &e.meta;
        let stored = |name: &str| stored.get(name);
        EntryOut {
            r#ref: &m.reference,
            label: &m.label,
            kind: stored("kind").map_or(AsStored::Ours(m.kind.as_str()), AsStored::Stored),
            source: stored("source").map_or(AsStored::Ours(m.source.as_str()), AsStored::Stored),
            added_at: js::number_value(m.added_at),
            updated_at: js::number_value(m.updated_at),
            value: e.value.expose(),
            scope: stored("scope").map(AsStored::Stored).or_else(|| {
                let workspace = m.workspace.as_deref()?;
                Some(AsStored::Ours(ScopeOut { workspace }))
            }),
            env_name: m.env_name.as_deref(),
            host: m.host.as_deref(),
            rotated_at: m.rotated_at.map(js::number_value),
            expires_at: m.expires_at.map(js::number_value),
            rotation_interval_days: m.rotation_interval_days.map(js::number_value),
            last4: m.last4.as_deref(),
            other: Unknown(&e.other),
        }
    }
}

/// The first 16 hex digits of SHA-256(key): tells a wrong key from a damaged file.
fn kid(crypto: &FipsCrypto, key: &VaultKey) -> Result<String, CryptoError> {
    Ok(js::hex(&crypto.sha256(key.expose())?[..8]))
}

fn seal(
    crypto: &FipsCrypto,
    key: &VaultKey,
    version: u32,
    content: &impl Serialize,
) -> Result<Value, VaultError> {
    let mut iv = [0u8; IV_LEN];
    crypto.random(&mut iv)?;
    let mut plain = serde_json::to_vec(content)
        .map_err(|_| VaultError::NotUnderstood("the entries cannot be written as JSON"))?;
    let aad = if version == 2 {
        VAULT_AAD_V2
    } else {
        VAULT_AAD
    };
    let sealed = crypto.aes_gcm_encrypt(key.expose(), &iv, &plain, aad.as_bytes());
    wipe(&mut plain);
    let sealed = sealed?;
    Ok(json!({
        "v": version,
        "alg": ALG,
        "kid": kid(crypto, key)?,
        "iv": js::to_base64(&iv),
        "tag": js::to_base64(&sealed.tag),
        "ct": js::to_base64(&sealed.ct),
    }))
}

/// Seals a v1 record. The engine writes v2 only; tests and tools make the format of older vaults with this.
///
/// # Errors
/// [`VaultError::Crypto`].
pub fn seal_secrets(
    crypto: &FipsCrypto,
    key: &VaultKey,
    secrets: &BTreeMap<String, String>,
) -> Result<Value, VaultError> {
    seal(crypto, key, 1, secrets)
}

/// Seals a v2 record.
///
/// # Errors
/// [`VaultError::Crypto`].
pub fn seal_entries(
    crypto: &FipsCrypto,
    key: &VaultKey,
    entries: &VaultEntries,
) -> Result<Value, VaultError> {
    let out: BTreeMap<&str, EntryOut<'_>> = entries
        .iter()
        .map(|(r, e)| (r.as_str(), EntryOut::from(e)))
        .collect();
    seal(crypto, key, 2, &BTreeMap::from([("entries", out)]))
}

/// An opened record.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct OpenedVault {
    /// Format version of the record, 1 or 2.
    pub version: u32,
    /// Its entries.
    pub entries: VaultEntries,
}

/// Whether a text held unpaired surrogate escapes, which JavaScript can hold and Rust cannot. They read as
/// U+FFFD. That is fine for a label, but it would change a secret.
#[derive(Clone, Copy)]
pub(crate) struct Repaired(bool);

impl Repaired {
    /// A secret of that text; `None` when it may not be the one that was stored.
    pub(crate) fn secret(self, text: String) -> Option<Secret> {
        let secret = Secret::from(text);
        (!self.0 || !secret.expose().contains('\u{fffd}')).then_some(secret)
    }
}

/// The JSON of an authenticated plaintext.
pub(crate) fn content(plain: &[u8]) -> Result<(Value, Repaired), VaultError> {
    let text = std::str::from_utf8(plain).map_err(|_| VaultError::NotUnderstood("not UTF-8"))?;
    match serde_json::from_str(text) {
        Ok(v) => Ok((v, Repaired(false))),
        Err(_) => lucid_base::json::parse(text)
            .map(|v| (v, Repaired(true)))
            .map_err(|_| VaultError::NotUnderstood("not JSON")),
    }
}

/// Opens a sealed v1 or v2 record. v1 entries get metadata stamped `upgrade_at`.
///
/// # Errors
/// [`VaultError`]: an unknown format before the key is looked at, then a wrong key, then a changed record.
pub fn open_vault(
    crypto: &FipsCrypto,
    key: &VaultKey,
    sealed: &Value,
    upgrade_at: f64,
) -> Result<OpenedVault, VaultError> {
    let version = &sealed["v"];
    let number = version.as_f64();
    if let Some(v) = number
        && v.fract() == 0.0
        && v > f64::from(VAULT_FORMAT_MAX)
    {
        return Err(VaultError::FormatTooNew(js::number_text(v)));
    }
    let v2 = number == Some(2.0);
    let known = v2 || number == Some(1.0);
    let text = |k: &str| sealed[k].as_str();
    let unknown_alg = sealed.get("alg").is_some_and(|a| a != ALG);
    if (!known && sealed.get("v").is_some()) || unknown_alg {
        return Err(VaultError::UnknownFormat);
    }
    let (true, Some(_), Some(file_kid), Some(iv), Some(tag), Some(ct)) = (
        known,
        text("alg"),
        text("kid"),
        text("iv"),
        text("tag"),
        text("ct"),
    ) else {
        return Err(VaultError::NotARecord);
    };
    let ours = kid(crypto, key)?;
    if file_kid != ours {
        return Err(VaultError::WrongKey {
            file: js::utf16_head(file_kid, 16).to_owned(),
            ours,
        });
    }
    // Node's decoder skips what this one rejects, so such a file is not called damaged: it is never moved.
    let part =
        |s: &str| js::from_base64(s).ok_or(VaultError::NotUnderstood("a field is not base64"));
    let (iv, tag, ct) = (part(iv)?, part(tag)?, part(ct)?);
    if iv.len() != IV_LEN || tag.len() != TAG_LEN {
        return Err(VaultError::Malformed);
    }
    let aad = if v2 { VAULT_AAD_V2 } else { VAULT_AAD };
    let mut plain = crypto
        .aes_gcm_decrypt(key.expose(), &iv, &ct, &tag, aad.as_bytes())
        .map_err(|e| match e {
            CryptoError::Auth => VaultError::Tampered,
            other => VaultError::Crypto(other),
        })?;
    let parsed = content(&plain);
    wipe(&mut plain);
    let (parsed, repaired) = parsed?;
    let Value::Object(mut parsed) = parsed else {
        return Err(VaultError::NotUnderstood("not a map"));
    };
    let map = if v2 {
        match parsed.shift_remove("entries") {
            Some(Value::Object(m)) => m,
            _ => return Err(VaultError::NotUnderstood("no entries map")),
        }
    } else {
        parsed
    };
    let mut entries = VaultEntries::new();
    for (reference, entry) in map {
        let (value, meta, other) = match entry {
            Value::String(s) if !v2 => (s, VaultMetaPatch::default(), BTreeMap::new()),
            Value::Object(mut e) if v2 => match e.shift_remove("value") {
                Some(Value::String(s)) => (
                    s,
                    VaultMetaPatch::from_json(&e, VaultSource::MigratedSettings),
                    unknown_fields(&e),
                ),
                _ => return Err(VaultError::NotUnderstood("an entry has no string value")),
            },
            _ => return Err(VaultError::NotUnderstood("an entry has no string value")),
        };
        let value = repaired
            .secret(value)
            .ok_or(VaultError::NotUnderstood("a value is not valid Unicode"))?;
        let entry = canonical(
            &reference,
            &value,
            meta,
            upgrade_at,
            VaultSource::MigratedSettings,
            other,
        );
        entries.insert(reference, entry);
    }
    Ok(OpenedVault {
        version: if v2 { 2 } else { 1 },
        entries,
    })
}

// ---- status ----

/// Where secrets are kept: sealed under an operating system key, or in the user-only settings file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
pub enum VaultCustody {
    /// Sealed; the key is in this store.
    Backend(VaultBackendKind),
    /// No key store is usable.
    PlaintextFile,
}

impl VaultCustody {
    /// The TS string literal.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Backend(kind) => kind.as_str(),
            Self::PlaintextFile => "plaintext-file",
        }
    }
}

/// Whether the vault can be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
pub enum VaultState {
    /// Secrets are, or on the next write will be, sealed.
    Ok,
    /// No key store; nothing is lost.
    Unavailable,
    /// Sealed data is there and cannot be opened.
    Unreadable,
}

impl VaultState {
    /// The TS string literal.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Unavailable => "unavailable",
            Self::Unreadable => "unreadable",
        }
    }
}

/// Custody of a vault, for Settings and the logs.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct VaultStatus {
    /// Where secrets are kept.
    pub custody: VaultCustody,
    /// Whether that works.
    pub state: VaultState,
    /// Why not.
    pub detail: Option<String>,
    /// The names of every file in the vault directory that a write set aside because it did not open, in
    /// name order, whatever the state is. Nothing chooses one or puts it back.
    pub set_aside_files: Vec<String>,
    /// The vault directory, where they are.
    pub vault_dir: PathBuf,
}

// ---- the vault ----

/// What [`EngineVault::read`] found.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct VaultRead {
    /// A sealed file is on disk.
    pub exists: bool,
    /// Its entries; empty when there is no file or it does not open.
    pub entries: Arc<VaultEntries>,
    /// Its format version, when it opened.
    pub version: Option<u32>,
    /// The file is there and does not open: leave it alone.
    pub problem: Option<String>,
}

impl VaultRead {
    /// Whether the vault does not open only because the keyring has not answered yet.
    #[must_use]
    pub fn waits_for_keyring(&self) -> bool {
        self.problem.as_deref() == Some(NOT_ANSWERED)
    }
}

/// A change: refs to set and refs to delete. Every other ref keeps what the vault holds.
#[derive(Debug, Clone, Default)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS interface")]
pub struct VaultDelta {
    /// New values by ref.
    pub set: BTreeMap<String, Secret>,
    /// Refs to delete.
    pub del: Vec<String>,
    /// Metadata of refs in `set`.
    pub meta: BTreeMap<String, VaultMetaPatch>,
    /// The source of a new ref whose metadata names none; [`VaultSource::Typed`] when `None`.
    pub source: Option<VaultSource>,
}

/// What a write left in the vault.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct VaultWritten {
    /// Every entry now in the vault.
    pub entries: Arc<VaultEntries>,
    /// A file that did not open was kept under this name and the vault started anew: tell the user.
    pub set_aside: Option<PathBuf>,
}

/// What a write does with a file this account's key does not open.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unopenable {
    SetAside,
    Refuse,
}

/// What becomes of the file a write replaces.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Old {
    Replaced,
    SetAside,
}

/// Identifies the bytes of a file without reading them: it is only ever replaced whole.
#[derive(Clone, Copy, PartialEq, Eq)]
struct FileSig {
    modified: Option<SystemTime>,
    len: u64,
    id: Option<(u64, u64)>,
}

impl FileSig {
    fn of(file: &fs::File, meta: &fs::Metadata) -> FileSig {
        FileSig {
            modified: meta.modified().ok(),
            len: meta.len(),
            id: file_id(file, meta),
        }
    }
}

#[derive(Default)]
struct Cache {
    /// The key once read. A miss is kept for a while, and only for the file it was seen with: once another
    /// engine makes a vault, an old "absent" must not hide it.
    master: Option<(MasterRead, Instant, Option<FileSig>)>,
    opened: Option<(FileSig, String, u32, Arc<VaultEntries>)>,
    /// A file this key does not open.
    failed: Option<(FileSig, String, String)>,
}

/// One vault directory. Methods block, on other engines' locks and on the operating system's key store,
/// which may ask the user: never call them on a UI thread.
pub struct EngineVault {
    dir: PathBuf,
    crypto: Arc<FipsCrypto>,
    store: OnceLock<Option<Box<dyn OsKeyStore>>>,
    cache: Mutex<Cache>,
    /// Gives the new file the vault's name, and syncs the directory afterwards. A test makes them fail.
    rename: fn(&Path, &Path) -> io::Result<()>,
    sync: fn(&Path) -> io::Result<()>,
}

impl fmt::Debug for EngineVault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EngineVault")
            .field("dir", &self.dir)
            .finish_non_exhaustive()
    }
}

impl EngineVault {
    /// The vault in `dir` with this machine's key store and cryptography. A key store that does not answer within a
    /// second is asked on in the background, and the vault is unreadable until it has.
    pub fn system(dir: &Path) -> EngineVault {
        EngineVault {
            dir: resolve(dir),
            crypto: Arc::clone(FipsCrypto::system()),
            store: OnceLock::new(),
            cache: Mutex::default(),
            rename: |from, to| fs::rename(from, to),
            sync: sync_dir,
        }
    }

    /// The vault in `dir` with a given key store; `None` is a platform without one.
    pub fn with_store(
        dir: &Path,
        crypto: Arc<FipsCrypto>,
        store: Option<Box<dyn OsKeyStore>>,
    ) -> EngineVault {
        EngineVault {
            dir: resolve(dir),
            crypto,
            store: OnceLock::from(store),
            cache: Mutex::default(),
            rename: |from, to| fs::rename(from, to),
            sync: sync_dir,
        }
    }

    /// The directory.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The cryptography in use.
    pub fn crypto(&self) -> &Arc<FipsCrypto> {
        &self.crypto
    }

    fn cache(&self) -> MutexGuard<'_, Cache> {
        // Every field is replaced whole, so a panic cannot leave one half changed.
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn file(&self) -> PathBuf {
        self.dir.join(SECRETS_FILE)
    }

    fn store(&self) -> Result<Option<&dyn OsKeyStore>, CryptoError> {
        if self.store.get().is_none() {
            // The record is named after the directory, as the TypeScript names it.
            let hash = self.crypto.sha256(self.dir.to_string_lossy().as_bytes())?;
            let account = format!("master-v1-{}", js::hex(&hash[..8]));
            // Another thread may have been faster; both made the same store.
            let _ = self.store.set(key_store::system_store(&self.dir, &account));
        }
        Ok(self.store.get().and_then(Option::as_deref))
    }

    /// The master key for reading, from memory where that is safe.
    fn master_for_read(&self, store: &dyn OsKeyStore, sig: Option<FileSig>) -> MasterRead {
        if let Some((read, at, seen)) = &self.cache().master {
            let ttl = Duration::from_secs(match read {
                Err(MasterMiss::Absent) => 5,
                Err(miss) if miss.is_silent() => 0,
                _ => 30,
            });
            if read.is_ok() || (*seen == sig && at.elapsed() < ttl) {
                return read.clone();
            }
        }
        let read = store.read();
        self.cache().master = Some((read.clone(), Instant::now(), sig));
        read
    }

    /// Opens the vault. Creates and changes nothing. Entries of an unchanged file come from memory.
    pub fn read(&self) -> VaultRead {
        let problem = |problem: String| VaultRead {
            exists: true,
            problem: Some(problem),
            ..VaultRead::default()
        };
        let (file, meta) = match with_retry(|| open_regular(&self.file())) {
            Ok(opened) => opened,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return VaultRead::default(),
            Err(e) => return problem(format!("{SECRETS_FILE} cannot be read ({e})")),
        };
        match self.read_file(file, &meta) {
            Ok(read) => read,
            Err(e) => problem(e.to_string()),
        }
    }

    fn read_file(&self, file: fs::File, meta: &fs::Metadata) -> Result<VaultRead, VaultError> {
        let store = self.store()?.ok_or(VaultError::NoBackend)?;
        let sig = FileSig::of(&file, meta);
        let mut master = self.master_for_read(store, Some(sig));
        if let Ok(key) = &master {
            // Asked every time, so a policy that starts to require FIPS is not passed by from memory.
            let id = kid(&self.crypto, key)?;
            let cache = self.cache();
            if let Some((s, k, version, entries)) = &cache.opened
                && (*s, k) == (sig, &id)
            {
                return Ok(VaultRead {
                    exists: true,
                    entries: Arc::clone(entries),
                    version: Some(*version),
                    problem: None,
                });
            }
            if let Some((s, k, why)) = &cache.failed
                && (*s, k) == (sig, &id)
            {
                return Err(VaultError::Refused(why.clone()));
            }
        }
        let bytes = read_open(file, MAX_VAULT_BYTES)
            .map_err(|e| VaultError::Refused(format!("{SECRETS_FILE} cannot be read ({e})")))?;
        let sealed = parse_record(&bytes);
        let modified = sig.modified.map_or_else(js::now_ms, js::epoch_ms);
        let mut second = false;
        loop {
            let key = match &master {
                Ok(key) => key,
                Err(MasterMiss::Absent) => {
                    return Err(VaultError::Refused(
                        "the master key for this vault is missing".to_owned(),
                    ));
                }
                Err(miss) if miss.is_silent() => {
                    return Err(VaultError::Refused(NOT_ANSWERED.to_owned()));
                }
                Err(miss) => {
                    return Err(VaultError::Refused(format!(
                        "the master key could not be read ({})",
                        miss.detail().unwrap_or(miss.as_str())
                    )));
                }
            };
            match open_vault(&self.crypto, key, &sealed, modified) {
                Ok(opened) => {
                    let entries = Arc::new(opened.entries);
                    let id = kid(&self.crypto, key)?;
                    self.cache().opened = Some((sig, id, opened.version, Arc::clone(&entries)));
                    return Ok(VaultRead {
                        exists: true,
                        entries,
                        version: Some(opened.version),
                        problem: None,
                    });
                }
                Err(
                    e @ (VaultError::Crypto(_)
                    | VaultError::FormatTooNew(_)
                    | VaultError::UnknownFormat),
                ) => return Err(e),
                // The key in memory may be an old one: another engine replaced the vault. Asked once more.
                Err(_) if !second => {
                    second = true;
                    self.cache().master = None;
                    master = self.master_for_read(store, Some(sig));
                }
                Err(e) => {
                    let why = format!("{SECRETS_FILE} could not be decrypted: {e}");
                    let id = kid(&self.crypto, key)?;
                    self.cache().failed = Some((sig, id, why.clone()));
                    return Err(VaultError::Refused(why));
                }
            }
        }
    }

    /// Applies a change. See [`EngineVault::mutate`].
    ///
    /// # Errors
    /// As [`EngineVault::mutate`].
    pub fn update(&self, delta: VaultDelta) -> Result<VaultWritten, VaultError> {
        self.mutate(|_| delta)
    }

    /// Applies the change `plan` computes from what the vault holds, all under `secrets.lock`. A change that
    /// changes nothing writes nothing. Creates the master key when the directory holds no sealed data.
    ///
    /// # Errors
    /// [`VaultError`]. The caller may drop its own copy of a secret only after `Ok`. The vault holds what it
    /// held before, with one exception: when only the sync of the directory failed (`cannot sync the vault
    /// directory`), the new file is already in place.
    pub fn mutate(
        &self,
        plan: impl FnOnce(&VaultEntries) -> VaultDelta,
    ) -> Result<VaultWritten, VaultError> {
        self.locked(Unopenable::SetAside, plan)
    }

    /// [`EngineVault::mutate`] for a change that only makes sense in the vault as it is: a file that does
    /// not open refuses instead of being set aside.
    ///
    /// # Errors
    /// As [`EngineVault::mutate`].
    pub fn mutate_readable(
        &self,
        plan: impl FnOnce(&VaultEntries) -> VaultDelta,
    ) -> Result<VaultWritten, VaultError> {
        self.locked(Unopenable::Refuse, plan)
    }

    pub(crate) fn locked(
        &self,
        unopenable: Unopenable,
        plan: impl FnOnce(&VaultEntries) -> VaultDelta,
    ) -> Result<VaultWritten, VaultError> {
        let store = self.store()?.ok_or(VaultError::NoBackend)?;
        self.make_dir()?;
        with_held_lock(
            &self.dir.join("secrets.lock"),
            LockOptions::default(),
            |lock| self.mutate_locked(store, lock, unopenable, plan),
        )
    }

    fn make_dir(&self) -> Result<(), VaultError> {
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        // Recursive: every folder made on the way is user-only too.
        builder
            .recursive(true)
            .create(&self.dir)
            .map_err(|e| VaultError::Io("make the vault directory", e))
    }

    /// The master key, created when `store` has none and no sealed data is in the directory. Asked of the
    /// store itself, never of memory. Runs inside `secrets.lock`, which is `lock`.
    fn master_for_write(
        &self,
        store: &dyn OsKeyStore,
        lock: &Held<'_>,
    ) -> Result<VaultKey, VaultError> {
        let sealed = sealed_files_in(&self.dir)?;
        let may_create = sealed.is_empty();
        let read = master_key(store, &self.dir, &self.crypto, may_create, &|| {
            lock.still_ours()
        })?;
        self.cache().master = None;
        match read {
            Ok(key) => {
                self.cache().master = Some((Ok(key.clone()), Instant::now(), None));
                Ok(key)
            }
            Err(MasterMiss::Absent) if !sealed.is_empty() => {
                Err(VaultError::MasterMissing(sealed.join(", ")))
            }
            Err(miss) => Err(VaultError::Master(miss)),
        }
    }

    fn mutate_locked(
        &self,
        store: &dyn OsKeyStore,
        lock: &Held<'_>,
        unopenable: Unopenable,
        plan: impl FnOnce(&VaultEntries) -> VaultDelta,
    ) -> Result<VaultWritten, VaultError> {
        let key = self.master_for_write(store, lock)?;
        let file = self.file();
        let now = js::now_ms();
        let prior = match with_retry(|| read_bounded(&file, MAX_VAULT_BYTES)) {
            Ok((bytes, _)) => Some(bytes),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(VaultError::Io("read the vault", e)),
        };
        let mut old = Old::Replaced;
        let mut current = VaultEntries::new();
        if let Some(bytes) = &prior {
            match open_vault(&self.crypto, &key, &parse_record(bytes), now) {
                Ok(opened) => current = opened.entries,
                Err(e) if e.may_set_aside() && unopenable == Unopenable::SetAside => {
                    old = Old::SetAside;
                }
                Err(e) => return Err(e),
            }
        }
        let next = apply(&current, plan(&current), now)?;
        // An unopenable file leaves `current` empty, so a change that stores nothing ends here and moves it not.
        if next == current && (next.is_empty() || prior.is_some()) {
            return Ok(VaultWritten {
                entries: Arc::new(next),
                set_aside: None,
            });
        }
        let set_aside = self.write(&file, lock, &key, &next, now, old)?;
        Ok(VaultWritten {
            entries: Arc::new(next),
            set_aside,
        })
    }

    /// Replaces the file by `next`. The new file is opened and compared before it takes the name. With
    /// [`Old::SetAside`] the old file is kept, and where is returned.
    fn write(
        &self,
        file: &Path,
        lock: &Held<'_>,
        key: &VaultKey,
        next: &VaultEntries,
        now: f64,
        old: Old,
    ) -> Result<Option<PathBuf>, VaultError> {
        let sealed = seal_entries(&self.crypto, key, next)?;
        let text = serde_json::to_vec_pretty(&sealed)
            .map_err(|_| VaultError::NotUnderstood("the record cannot be written as JSON"))?;
        if u64::try_from(text.len()).map_or(true, |n| n > MAX_VAULT_BYTES) {
            return Err(VaultError::TooLarge);
        }
        remove_old_temps(&self.dir);
        let (mut checked, mut lost, mut kept) = (false, false, None);
        let written = write_atomic_with(file, &text, |from, to| {
            if !checked {
                let (bytes, _) = read_bounded(from, MAX_VAULT_BYTES)?;
                let back = open_vault(&self.crypto, key, &parse_record(&bytes), now);
                if !back.is_ok_and(|b| b.entries == *next) {
                    return Err(io::Error::from(io::ErrorKind::InvalidData));
                }
                checked = true;
            }
            if !lock.still_ours() {
                lost = true;
                return Err(io::Error::other("the lock was lost"));
            }
            swap(from, to, old, &mut kept, self.rename)
        });
        let stored = written.is_ok();
        let done = match written {
            Ok(_) => {
                (self.sync)(&self.dir).map_err(|e| VaultError::Io("sync the vault directory", e))
            }
            Err(_) if lost => Err(VaultError::Lock(format!(
                "lock {}: no longer held by this writer, nothing was written",
                self.dir.join("secrets.lock").display()
            ))),
            Err(e) if e.kind() == io::ErrorKind::InvalidData => Err(VaultError::NotReadBack),
            Err(e) => Err(VaultError::Io("write the vault", e)),
        };
        match (done, kept) {
            (Ok(()), kept) => Ok(kept),
            (Err(why), Some(kept)) => Err(VaultError::AfterSetAside {
                kept,
                stored,
                why: Box::new(why),
            }),
            (Err(why), None) => Err(why),
        }
    }

    /// Custody of the vault, and every file that was set aside in it.
    pub fn status(&self) -> VaultStatus {
        let (custody, state, detail) = self.custody();
        // Listed each time: a write that was stopped could tell nobody.
        let set_aside_files = sealed_files_in(&self.dir)
            .unwrap_or_default()
            .into_iter()
            .filter(|name| name != SECRETS_FILE)
            .collect();
        VaultStatus {
            custody,
            state,
            detail,
            set_aside_files,
            vault_dir: self.dir.clone(),
        }
    }

    /// Where secrets are kept, whether that works, and why not.
    fn custody(&self) -> (VaultCustody, VaultState, Option<String>) {
        let status = |custody, state, detail| (custody, state, detail);
        let store = match self.store() {
            Ok(store) => store,
            Err(e) => {
                return status(
                    VaultCustody::PlaintextFile,
                    VaultState::Unreadable,
                    Some(VaultError::from(e).to_string()),
                );
            }
        };
        let custody = store.map_or(VaultCustody::PlaintextFile, |s| {
            VaultCustody::Backend(s.kind())
        });
        let read = self.read();
        if read.problem.is_some() {
            return status(custody, VaultState::Unreadable, read.problem);
        }
        let Some(store) = store else {
            return status(
                custody,
                VaultState::Unavailable,
                Some(VaultError::NoBackend.to_string()),
            );
        };
        if read.exists {
            return status(custody, VaultState::Ok, None);
        }
        match self.master_for_read(store, None) {
            Ok(_) => status(custody, VaultState::Ok, None),
            // Set-aside files without their key: a write would be refused.
            Err(MasterMiss::Absent) => match sealed_files_in(&self.dir) {
                Ok(files) if files.is_empty() => status(custody, VaultState::Ok, None),
                Ok(files) => status(
                    custody,
                    VaultState::Unreadable,
                    Some(format!("{MASTER_MISSING} ({})", files.join(", "))),
                ),
                Err(e) => status(custody, VaultState::Unreadable, Some(e.to_string())),
            },
            // A key store that refuses or is silent: nothing is kept in plain text meanwhile.
            Err(MasterMiss::Unreadable(why)) => status(custody, VaultState::Unreadable, Some(why)),
            Err(miss) => status(
                VaultCustody::PlaintextFile,
                VaultState::Unavailable,
                Some(
                    miss.detail()
                        .map_or_else(|| format!("master key {}", miss.as_str()), str::to_owned),
                ),
            ),
        }
    }

    /// A 32-byte key for one engine-internal `purpose`, derived from the master key and never stored
    /// (ADR-0483). `None` when there is no key store or no master key.
    ///
    /// # Errors
    /// [`VaultError`] when the directory, the lock or the cryptography fails.
    pub fn derived_key(&self, purpose: &str) -> Result<Option<VaultKey>, VaultError> {
        let Some(store) = self.store()? else {
            return Ok(None);
        };
        self.make_dir()?;
        let master = with_held_lock(
            &self.dir.join("secrets.lock"),
            LockOptions::default(),
            |lock| match self.master_for_write(store, lock) {
                Ok(key) => Ok(Some(key)),
                Err(VaultError::Master(_) | VaultError::MasterMissing(_)) => Ok(None),
                Err(e) => Err(e),
            },
        )?;
        let Some(master) = master else {
            return Ok(None);
        };
        let label = format!("lucid-engine-vault-derived-key-v1:{purpose}");
        let key = self.crypto.hmac_sha256(master.expose(), label.as_bytes())?;
        Ok(Some(VaultKey::from(key)))
    }
}

/// The record in a file's bytes, `Null` when they are not JSON.
fn parse_record(bytes: &[u8]) -> Value {
    lucid_base::json::parse(&String::from_utf8_lossy(bytes)).unwrap_or(Value::Null)
}

/// `current` with `delta` applied. A ref whose value and metadata come out equal keeps its `updated_at`.
fn apply(
    current: &VaultEntries,
    mut delta: VaultDelta,
    now: f64,
) -> Result<VaultEntries, VaultError> {
    let source = delta.source.unwrap_or(VaultSource::Typed);
    let mut next = current.clone();
    for reference in &delta.del {
        next.remove(reference);
    }
    for (reference, value) in delta.set {
        if value.expose().is_empty() {
            return Err(VaultError::EmptyValue(reference));
        }
        let previous = current.get(&reference);
        let mut patch = delta.meta.remove(&reference).unwrap_or_default();
        if patch.host.is_none() && previous.is_some_and(|p| p.value != value) {
            // The host belongs to the value.
            patch.host = Some(String::new());
        }
        let updated_at = patch.updated_at;
        let named = (patch.kind, patch.source, patch.workspace.clone());
        let base = previous.map_or_else(
            || VaultMetaPatch {
                source: Some(source),
                added_at: Some(now),
                ..VaultMetaPatch::default()
            },
            |p| VaultMetaPatch::from(&p.meta),
        );
        let merged = VaultMetaPatch {
            updated_at: Some(previous.map_or(now, |p| p.meta.updated_at)),
            ..patch.over(base)
        };
        // What this build cannot read of an entry belongs to its value, as the host does. A stored field that this
        // write sets anew goes.
        let mut other = previous
            .filter(|p| p.value == value)
            .map(|p| p.other.clone())
            .unwrap_or_default();
        if let Some(p) = previous {
            let workspace = named.2.map(|w| Some(w).filter(|w| !w.is_empty()));
            let set = [
                ("kind", named.0.is_some_and(|kind| kind != p.meta.kind)),
                ("source", named.1.is_some_and(|s| s != p.meta.source)),
                ("scope", workspace.is_some_and(|w| w != p.meta.workspace)),
            ];
            for (name, _) in set.iter().filter(|(_, set)| *set) {
                other.remove(*name);
            }
        }
        let mut entry = canonical(
            &reference,
            &value,
            merged.clone(),
            now,
            source,
            other.clone(),
        );
        if previous != Some(&entry) {
            let stamped = VaultMetaPatch {
                updated_at: Some(updated_at.unwrap_or(now)),
                ..merged
            };
            entry = canonical(&reference, &value, stamped, now, source, other);
        }
        next.insert(reference, entry);
    }
    Ok(next)
}

/// Names of the sealed files in `dir`: the vault and every one set aside. Only a missing directory counts
/// as none; any other failure is an error, since a key must never be made on a guess.
fn sealed_files_in(dir: &Path) -> Result<Vec<String>, VaultError> {
    let failed = |e| VaultError::Io("list the vault directory", e);
    let listing = match fs::read_dir(dir) {
        Ok(listing) => listing,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(failed(e)),
    };
    let mut names = Vec::new();
    for entry in listing {
        let name = entry.map_err(failed)?.file_name();
        let name = name.to_string_lossy();
        let rest = name.strip_prefix(SECRETS_FILE);
        if rest.is_some_and(|r| r.is_empty() || r.starts_with(".unreadable-")) {
            names.push(name.into_owned());
        }
    }
    names.sort();
    Ok(names)
}

/// Removes what writes that were stopped left behind: ciphertext under the name [`write_atomic_with`] gives
/// it, and only when it is as old as a lock that may be taken over. Runs inside `secrets.lock`. Best effort.
fn remove_old_temps(dir: &Path) {
    let is_ours = |name: &str| is_temp_name(name, SECRETS_FILE);
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        if !entry.file_name().to_str().is_some_and(is_ours) {
            continue;
        }
        let age = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|at| at.elapsed().ok());
        if age.is_some_and(|age| age > LockOptions::default().stale) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// The step that gives the new file `from` the name `to`. With [`Old::SetAside`] the file there is moved
/// aside directly before, and moved back if the step fails. `kept` names it while it is away.
fn swap(
    from: &Path,
    to: &Path,
    old: Old,
    kept: &mut Option<PathBuf>,
    rename: fn(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    let mut linked = false;
    if old == Old::SetAside && kept.is_none() {
        let (aside, second_name) = set_file_aside(to)?;
        (*kept, linked) = (Some(aside), second_name);
    }
    let renamed = rename(from, to);
    if renamed.is_err()
        && let Some(aside) = kept
    {
        let undone = if linked {
            // The side name goes only while `to` still names the same file: else it is the only one.
            same_file(to, aside) && fs::remove_file(&*aside).is_ok()
        } else {
            // Never over a file that took the name meanwhile.
            to.symlink_metadata().is_err() && with_retry(|| fs::rename(&*aside, to)).is_ok()
        };
        if undone {
            *kept = None;
        }
    }
    renamed
}

/// Two names of one file. No when that cannot be told.
fn same_file(a: &Path, b: &Path) -> bool {
    let id = |path: &Path| {
        let file = open_no_follow(path, fs::OpenOptions::new().read(true)).ok()?;
        file_id(&file, &file.metadata().ok()?)
    };
    id(a).is_some_and(|a| id(b) == Some(a))
}

/// Gives a file that does not open a free `.unreadable-<ms>` name (`-1`, `-2` after it when taken): a second name for the same bytes, so
/// `file` is never without one, or by a rename where the file system has no hard links. Says whether `file`
/// still has its name.
fn set_file_aside(file: &Path) -> io::Result<(PathBuf, bool)> {
    let mut base = file.as_os_str().to_owned();
    base.push(format!(".unreadable-{}", crate::trunc_i64(js::now_ms())));
    let mut n = 0;
    loop {
        let mut name = base.clone();
        if n > 0 {
            name.push(format!("-{n}"));
        }
        let aside = PathBuf::from(name);
        // Inside `secrets.lock` nobody else makes such a name between this look and what follows.
        if aside.symlink_metadata().is_err() {
            match fs::hard_link(file, &aside) {
                Ok(()) => return Ok((aside, true)),
                // Taken since the look: the next name.
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(_) => {
                    with_retry(|| fs::rename(file, &aside))?;
                    return Ok((aside, false));
                }
            }
        }
        n += 1;
    }
}

/// Makes a rename in `dir` survive a power cut, where the file system can.
fn sync_dir(dir: &Path) -> io::Result<()> {
    if cfg!(not(unix)) {
        return Ok(());
    }
    match fs::File::open(dir)?.sync_all() {
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::InvalidInput | io::ErrorKind::Unsupported
            ) =>
        {
            Ok(())
        }
        synced => synced,
    }
}

/// Reads the master key, creating it when there is no record and `may_create`. Creation runs under
/// `master.lock` and reads the record again, so two engines starting at once agree on one key.
///
/// # Errors
/// [`VaultError`] when the lock or the random source fails, when sealed data appeared in `dir` or the lock
/// was lost before the key was made. A key that is not there or not readable is the inner [`MasterMiss`].
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "mirrors the TS option `mayCreate`"
)]
pub fn ensure_master_key(
    store: &dyn OsKeyStore,
    dir: &Path,
    crypto: &FipsCrypto,
    may_create: bool,
) -> Result<MasterRead, VaultError> {
    master_key(store, dir, crypto, may_create, &|| true)
}

/// [`ensure_master_key`] for a caller inside `secrets.lock`: `still_held` says whether it still is.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "mirrors the TS option `mayCreate`"
)]
fn master_key(
    store: &dyn OsKeyStore,
    dir: &Path,
    crypto: &FipsCrypto,
    may_create: bool,
    still_held: &dyn Fn() -> bool,
) -> Result<MasterRead, VaultError> {
    let first = store.read();
    if !may_create || !matches!(first, Err(MasterMiss::Absent)) {
        return Ok(first);
    }
    with_held_lock(&dir.join("master.lock"), LockOptions::default(), |lock| {
        let read = store.read();
        if !matches!(read, Err(MasterMiss::Absent)) {
            return Ok(read);
        }
        let mut bytes = [0u8; 32];
        crypto.random(&mut bytes)?;
        let key = VaultKey::from(bytes);
        wipe(&mut bytes);
        // Both looked at directly before the key is made.
        let sealed = sealed_files_in(dir)?;
        if !sealed.is_empty() {
            return Err(VaultError::Refused(format!(
                "sealed data appeared while a master key was about to be made ({}): no key was made",
                sealed.join(", ")
            )));
        }
        if !(lock.still_ours() && still_held()) {
            return Err(VaultError::Lock(format!(
                "lock {}: no longer held by this writer, no master key was made",
                dir.display()
            )));
        }
        let created = store.create(&key);
        let kind = store.kind().as_str();
        if !created {
            return Ok(Err(MasterMiss::Unavailable(format!(
                "{kind} refused to store a new master key"
            ))));
        }
        // What the store holds, not our copy, is what everyone else will read.
        Ok(match store.read() {
            Err(MasterMiss::Absent) => Err(MasterMiss::Unavailable(format!(
                "{kind} stored the master key but cannot read it back"
            ))),
            stored => stored,
        })
    })
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering::SeqCst;

    use super::*;
    use crate::fips_crypto::testing::breakable;

    struct Fixed;

    impl OsKeyStore for Fixed {
        fn kind(&self) -> VaultBackendKind {
            VaultBackendKind::Dpapi
        }
        fn read(&self) -> MasterRead {
            Ok(VaultKey::from([7; 32]))
        }
        fn create(&self, _: &VaultKey) -> bool {
            false
        }
    }

    fn change(value: &str) -> VaultDelta {
        VaultDelta {
            set: BTreeMap::from([("a".to_owned(), Secret::from(value))]),
            ..VaultDelta::default()
        }
    }

    #[test]
    fn a_rename_that_fails_puts_the_old_file_back() {
        let dir = std::env::temp_dir().join(format!("lucid-swap-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("dir");
        let file = dir.join(SECRETS_FILE);
        fs::write(&file, "old").expect("old");
        let mut kept = None;
        // There is no new file, so giving it the name fails after the old one has left it.
        let rename = |from: &Path, to: &Path| fs::rename(from, to);
        swap(
            &dir.join("missing"),
            &file,
            Old::SetAside,
            &mut kept,
            rename,
        )
        .expect_err("no new file");
        assert_eq!(kept, None);
        assert_eq!(fs::read_to_string(&file).expect("back"), "old");
        assert_eq!(fs::read_dir(&dir).expect("dir").count(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn files_set_aside_in_one_millisecond_get_names_of_their_own() {
        let dir = std::env::temp_dir().join(format!("lucid-aside-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("dir");
        let file = dir.join(SECRETS_FILE);
        fs::write(&file, "old").expect("old");
        for _ in 0..100 {
            set_file_aside(&file).expect("a free name");
        }
        let names = sealed_files_in(&dir).expect("listed");
        assert_eq!(names.len(), 101);
        assert!(names.iter().any(|n| n.ends_with("-1")), "{names:?}");
        let _ = fs::remove_dir_all(&dir);
    }

    /// A vault over a file that does not open, so a write sets it aside.
    fn over_unopenable(name: &str) -> (PathBuf, EngineVault) {
        let dir = std::env::temp_dir().join(format!("lucid-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("dir");
        fs::write(dir.join(SECRETS_FILE), "old").expect("old");
        let (crypto, _) = breakable();
        let vault = EngineVault::with_store(&dir, crypto, Some(Box::new(Fixed)));
        (dir, vault)
    }

    fn after_set_aside(vault: &EngineVault) -> (PathBuf, bool) {
        let e = vault.update(change("new")).expect_err("a step fails");
        match &e {
            VaultError::AfterSetAside { kept, stored, .. } => {
                assert!(e.to_string().contains(&kept.display().to_string()), "{e}");
                (kept.clone(), *stored)
            }
            _ => panic!("{e}"),
        }
    }

    #[test]
    fn a_failed_folder_sync_says_the_new_secret_is_stored_and_where_the_old_file_is() {
        let (dir, mut vault) = over_unopenable("sync");
        vault.sync = |_| Err(io::Error::other("refused"));
        let (kept, stored) = after_set_aside(&vault);
        assert!(stored);
        assert_eq!(fs::read_to_string(kept).expect("kept"), "old");
        assert_eq!(vault.read().entries["a"].value.expose(), "new");
        let _ = fs::remove_dir_all(&dir);
    }

    /// The side name is the only copy once the old name is gone: it must not be removed.
    #[test]
    fn a_failed_rename_with_the_old_name_gone_keeps_the_side_name() {
        let (dir, mut vault) = over_unopenable("gone");
        vault.rename = |_, to| {
            fs::remove_file(to)?;
            Err(io::Error::other("refused"))
        };
        let (kept, stored) = after_set_aside(&vault);
        assert!(!stored);
        assert_eq!(fs::read_to_string(kept).expect("kept"), "old");
        let _ = fs::remove_dir_all(&dir);
    }

    /// A cryptography module that breaks while the engine runs must cost nothing that is on disk.
    #[test]
    fn a_broken_module_leaves_the_file_as_it_was() {
        let dir = std::env::temp_dir().join(format!("lucid-broken-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let (crypto, faults) = breakable();
        let vault = EngineVault::with_store(&dir, crypto, Some(Box::new(Fixed)));
        vault.update(change("one")).expect("stored");
        let before = fs::read(dir.join(SECRETS_FILE)).expect("file");

        faults.encrypt.store(true, SeqCst);
        let e = vault.update(change("two")).expect_err("not read back");
        assert!(matches!(e, VaultError::NotReadBack), "{e}");
        faults.encrypt.store(false, SeqCst);

        faults.decrypt.store(true, SeqCst);
        let e = vault.update(change("two")).expect_err("not decrypted");
        assert!(matches!(e, VaultError::Crypto(_)), "{e}");
        let names = fs::read_dir(&dir).expect("dir").count();
        assert_eq!(names, 1, "nothing set aside, no lock, no temporary file");
        assert_eq!(fs::read(dir.join(SECRETS_FILE)).expect("file"), before);
        faults.decrypt.store(false, SeqCst);
        assert_eq!(vault.read().entries["a"].value.expose(), "one");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_stored_value_this_build_does_not_know_is_written_where_the_field_stands() {
        let stored = r#"{"ref":"a","label":"a","kind":"certificate","source":"synced","addedAt":1,"updatedAt":1,"scope":{"team":7},"zeta":true}"#;
        let Value::Object(mut fields) = serde_json::from_str(stored).expect("json") else {
            panic!("an object");
        };
        fields.shift_remove("value");
        let entry = canonical(
            "a",
            &Secret::from("v"),
            VaultMetaPatch::from_json(&fields, VaultSource::MigratedSettings),
            1.0,
            VaultSource::MigratedSettings,
            unknown_fields(&fields),
        );
        assert_eq!(entry.meta.kind, VaultKind::Other);
        assert_eq!(entry.meta.source, VaultSource::MigratedSettings);
        assert_eq!(entry.meta.workspace, None);
        let written = serde_json::to_string(&EntryOut::from(&entry)).expect("json");
        assert_eq!(
            written,
            r#"{"ref":"a","label":"a","kind":"certificate","source":"synced","addedAt":1,"updatedAt":1,"value":"v","scope":{"team":7},"zeta":true}"#
        );
        // What it holds is not printed.
        let shown = format!("{entry:?}");
        assert!(
            shown.contains("zeta") && !shown.contains("certificate"),
            "{shown}"
        );
        // A value this build knows is no part of `other`.
        let known = r#"{"kind":"token","source":"typed","scope":{"workspace":"w"}}"#;
        let Value::Object(fields) = serde_json::from_str(known).expect("json") else {
            panic!("an object");
        };
        assert!(unknown_fields(&fields).is_empty());
    }
}
