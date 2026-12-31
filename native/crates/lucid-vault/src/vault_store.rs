// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The one API the engine stores secrets through (port of `vault_store.ts`, ADR-0474), over
//! [`crate::engine_vault`], which owns the file, the keys and the locks.
//!
//! Secrets leave through [`VaultStore::get`] and [`VaultStore::export_entries`] only. Neither may reach an
//! HTTP reply, a log or a transcript. Every write either is stored, verified and synced or is an error:
//! nothing falls back to plaintext.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fmt;
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde_json::{Map, Value};

pub use crate::cred_vault::is_valid_ref;
use crate::cred_vault::{CredError, mint_ref};
use crate::engine_vault::{
    EngineVault, Unopenable, VaultCustody, VaultDelta, VaultEntries, VaultEntry, VaultEntryMeta,
    VaultError, VaultMetaPatch, VaultState, VaultWritten, is_saved_host,
};
use crate::fips_crypto::{CryptoError, CryptoInfo, FipsCrypto};
use crate::js;
use crate::market_auth_store::{MarketVault, VaultWrite};
use crate::vault_types::{Secret, VaultKind, VaultSource, is_env_name};

/// `^[A-Za-z0-9][A-Za-z0-9_.:@+-]{0,199}$`: no blanks and no path separators.
pub fn is_vault_ref(reference: &str) -> bool {
    let bytes = reference.as_bytes();
    bytes.len() <= 200
        && bytes.first().is_some_and(u8::is_ascii_alphanumeric)
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || b"_.:@+-".contains(b))
}

/// `a.localeCompare(b)` for refs: ICU's root order over ASCII (punctuation, digits, letters; case only
/// breaks a tie, lower case first). Anything else sorts after it by code point.
pub fn compare_refs(a: &str, b: &str) -> Ordering {
    const PUNCTUATION: &str = "_-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$";
    let primary = |c: char| {
        let class = match c {
            'a'..='z' | 'A'..='Z' => 2,
            '0'..='9' => 1,
            _ => match PUNCTUATION.find(c).and_then(|i| u32::try_from(i).ok()) {
                Some(rank) => return (0, rank),
                None => 3,
            },
        };
        (class, u32::from(c.to_ascii_lowercase()))
    };
    let case = |s: &str| {
        s.chars()
            .map(|c| c.is_ascii_uppercase())
            .collect::<Vec<_>>()
    };
    a.chars()
        .map(primary)
        .cmp(b.chars().map(primary))
        .then_with(|| case(a).cmp(&case(b)))
        // Two texts that only this order cannot tell apart are still two refs.
        .then_with(|| a.cmp(b))
}

fn refused(why: &str) -> VaultError {
    VaultError::Refused(why.to_owned())
}

fn check_value(value: &str) -> Result<(), VaultError> {
    if value.is_empty() {
        return Err(refused("refusing to store an empty value"));
    }
    Ok(())
}

fn finite(n: Option<f64>) -> Option<f64> {
    n.filter(|n| n.is_finite())
}

/// What [`VaultStore::put`] stores.
#[derive(Clone, Copy)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS interface")]
pub struct VaultPut<'a> {
    /// The entry's name.
    pub reference: &'a str,
    /// The secret.
    pub value: &'a str,
    /// What it holds.
    pub kind: VaultKind,
    /// How it came in; kept from the first time for a ref that exists.
    pub source: VaultSource,
    /// Shown to the user.
    pub label: Option<&'a str>,
    /// The workspace it is limited to.
    pub workspace: Option<&'a str>,
    /// The environment variable it is for.
    pub env_name: Option<&'a str>,
    /// Of a git token: the host, and port, it is for. One that is no host counts as not given.
    pub host: Option<&'a str>,
    /// Hard expiry, epoch ms.
    pub expires_at: Option<f64>,
    /// Rotate every N days.
    pub rotation_interval_days: Option<f64>,
}

impl<'a> VaultPut<'a> {
    /// An entry with every optional field unset.
    pub fn new(reference: &'a str, value: &'a str, kind: VaultKind, source: VaultSource) -> Self {
        VaultPut {
            reference,
            value,
            kind,
            source,
            label: None,
            workspace: None,
            env_name: None,
            host: None,
            expires_at: None,
            rotation_interval_days: None,
        }
    }
}

impl fmt::Debug for VaultPut<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VaultPut")
            .field("reference", &self.reference)
            .field("kind", &self.kind)
            .field("source", &self.source)
            .finish_non_exhaustive()
    }
}

/// The result of a write that may have started a new vault.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Stored<T> {
    /// What was stored.
    pub value: T,
    /// An older vault that did not open was kept under this name: tell the user.
    pub set_aside: Option<PathBuf>,
}

/// An entry coming back from a backup or a vault destination.
#[derive(Debug, Clone, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS type")]
pub struct ImportEntry {
    /// The entry's name.
    pub reference: String,
    /// The secret.
    pub value: Secret,
    /// Its metadata as it was; an entry without a kind is malformed.
    pub meta: VaultMetaPatch,
}

impl From<&VaultEntry> for ImportEntry {
    fn from(e: &VaultEntry) -> Self {
        ImportEntry {
            reference: e.meta.reference.clone(),
            value: e.value.clone(),
            meta: VaultMetaPatch::from(&e.meta),
        }
    }
}

/// What an import did, by count.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS object")]
pub struct ImportCounts {
    /// Refs the vault did not have.
    pub added: usize,
    /// Refs whose entry was older.
    pub updated: usize,
    /// Refs whose entry was as new or newer.
    pub skipped: usize,
}

/// How one `safeStorage` credential met the vault. Whichever value won, the vault holds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
pub enum LegacyImportOutcome {
    /// The vault did not have it.
    Stored,
    /// The vault already held this very value.
    Present,
    /// The legacy value was newer.
    Replaced,
    /// The vault's value is as new or newer, or the legacy one carries no date.
    Superseded,
}

impl LegacyImportOutcome {
    /// The TS string literal.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stored => "stored",
            Self::Present => "present",
            Self::Replaced => "replaced",
            Self::Superseded => "superseded",
        }
    }
}

/// Custody, cryptography and entry count, for Settings, the compliance report and the logs.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct StoreStatus {
    /// Where secrets are kept.
    pub custody: VaultCustody,
    /// Whether that works.
    pub state: VaultState,
    /// Why not.
    pub detail: Option<String>,
    /// What performs the cryptography.
    pub crypto: CryptoInfo,
    /// How many entries can be read.
    pub entries: usize,
    /// As [`crate::engine_vault::VaultStatus::set_aside_files`]: tell the user.
    pub set_aside_files: Vec<String>,
    /// The folder they are in.
    pub vault_dir: PathBuf,
}

/// A credential as the UI lists it (`CredView`).
#[derive(Clone, PartialEq)]
#[non_exhaustive]
pub struct CredView {
    /// The entry's name.
    pub reference: String,
    /// What it holds.
    pub kind: VaultKind,
    /// Shown to the user.
    pub label: String,
    /// When it was first stored.
    pub created_at: f64,
    /// When its value was last set.
    pub rotated_at: f64,
    /// The last four characters.
    pub last4: Option<String>,
    /// Hard expiry.
    pub expires_at: Option<f64>,
    /// Rotate every N days.
    pub rotation_interval_days: Option<f64>,
}

impl fmt::Debug for CredView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CredView")
            .field("reference", &self.reference)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

impl From<&VaultEntryMeta> for CredView {
    fn from(m: &VaultEntryMeta) -> Self {
        CredView {
            reference: m.reference.clone(),
            kind: m.kind,
            label: m.label.clone(),
            created_at: m.added_at,
            rotated_at: m.rotated_at.unwrap_or(m.added_at),
            last4: m.last4.clone(),
            expires_at: m.expires_at,
            rotation_interval_days: m.rotation_interval_days,
        }
    }
}

/// The ref of a secret that belongs to one workspace: `ws:<16 hex of its real path's hash>:<ENV>`.
///
/// # Errors
/// [`VaultError`] when `env_name` is no variable name or the hash is refused.
pub fn workspace_ref(
    crypto: &FipsCrypto,
    real_path: &str,
    env_name: &str,
) -> Result<String, VaultError> {
    if !is_env_name(env_name) {
        return Err(refused("invalid environment variable name"));
    }
    let hash = if cfg!(windows) {
        crypto.sha256(real_path.to_lowercase().as_bytes())?
    } else {
        crypto.sha256(real_path.as_bytes())?
    };
    Ok(format!("ws:{}:{env_name}", js::hex(&hash[..8])))
}

/// Makes a credential ref: `cred_<kind>_<time>_<random>`.
///
/// # Errors
/// The random source failed.
pub fn mint_cred_ref(kind: &str, at: f64) -> Result<String, CredError> {
    let kind: String = kind
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(16)
        .collect();
    mint_ref(if kind.is_empty() { "other" } else { &kind }, Some(at))
}

type Listener = Arc<dyn Fn(&VaultEntryMeta) + Send + Sync>;

/// Names a listener, to remove it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListenerId(u64);

#[derive(Default)]
struct Listeners {
    next: u64,
    all: Vec<(u64, Listener)>,
}

/// The vault behind the engine's other parts. Methods block, as those of [`EngineVault`] do.
pub struct VaultStore {
    vault: EngineVault,
    listeners: Mutex<Listeners>,
}

impl fmt::Debug for VaultStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VaultStore")
            .field("vault", &self.vault)
            .finish_non_exhaustive()
    }
}

impl VaultStore {
    /// The API over `vault`.
    pub fn new(vault: EngineVault) -> VaultStore {
        VaultStore {
            vault,
            listeners: Mutex::default(),
        }
    }

    /// The vault underneath.
    pub fn vault(&self) -> &EngineVault {
        &self.vault
    }

    fn listeners(&self) -> MutexGuard<'_, Listeners> {
        self.listeners
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Calls `f` with the metadata of every value stored by [`VaultStore::put`], [`VaultStore::put_many`]
    /// and [`VaultStore::rotate`], after it was stored. Restores and the migration do not count as new
    /// secrets. A panic in `f` does not fail the write.
    pub fn on_write(&self, f: impl Fn(&VaultEntryMeta) + Send + Sync + 'static) -> ListenerId {
        let mut listeners = self.listeners();
        listeners.next += 1;
        let id = listeners.next;
        listeners.all.push((id, Arc::new(f)));
        ListenerId(id)
    }

    /// Stops calling a listener.
    pub fn remove_listener(&self, id: ListenerId) {
        self.listeners().all.retain(|(i, _)| *i != id.0);
    }

    fn notify(&self, meta: &VaultEntryMeta) {
        // Called without the lock: a listener may add or remove one.
        let all: Vec<Listener> = self
            .listeners()
            .all
            .iter()
            .map(|(_, f)| Arc::clone(f))
            .collect();
        for f in all {
            let _ = catch_unwind(AssertUnwindSafe(|| f(meta)));
        }
    }

    /// The entries, or why they cannot be read. What depends on them must not act on an unreadable vault.
    fn readable(&self) -> Result<Arc<VaultEntries>, VaultError> {
        let read = self.vault.read();
        match read.problem {
            Some(why) => Err(VaultError::Refused(format!(
                "the vault is unreadable: {why}"
            ))),
            None => Ok(read.entries),
        }
    }

    /// Metadata of every entry, by ref. Empty also when the vault is unreadable: [`VaultStore::status`]
    /// tells the two apart.
    pub fn list(&self) -> Vec<VaultEntryMeta> {
        let read = self.vault.read();
        sorted(&read.entries).map(|e| e.meta.clone()).collect()
    }

    /// Stores one secret. A ref that exists keeps its source and first date; a changed value is stamped as
    /// rotated.
    ///
    /// # Errors
    /// [`VaultError`]: nothing was stored, except as said at [`EngineVault::mutate`].
    pub fn put(&self, input: &VaultPut<'_>) -> Result<Stored<VaultEntryMeta>, VaultError> {
        self.put_as(input, Unopenable::SetAside)
    }

    fn put_as(
        &self,
        input: &VaultPut<'_>,
        unopenable: Unopenable,
    ) -> Result<Stored<VaultEntryMeta>, VaultError> {
        let reference = input.reference;
        if !is_vault_ref(reference) {
            return Err(refused("invalid vault ref"));
        }
        check_value(input.value)?;
        if input.env_name.is_some_and(|n| !is_env_name(n)) {
            return Err(refused("invalid environment variable name"));
        }
        // A `key:` ref is the variable's slot. One that came in otherwise, say with a restore, stays usable.
        if reference
            .strip_prefix("key:")
            .is_some_and(|n| !is_env_name(n))
            && !self.vault.read().entries.contains_key(reference)
        {
            return Err(refused("invalid environment variable name"));
        }
        let text = |t: Option<&str>| t.filter(|t| !t.is_empty()).map(str::to_owned);
        let patch = VaultMetaPatch {
            kind: Some(input.kind),
            label: text(input.label.map(crate::js_trim)),
            workspace: text(input.workspace),
            env_name: text(input.env_name),
            host: text(input.host.filter(|h| is_saved_host(h))),
            expires_at: finite(input.expires_at),
            rotation_interval_days: finite(input.rotation_interval_days),
            ..VaultMetaPatch::default()
        };
        let value = Secret::from(input.value);
        let written = self.vault.locked(unopenable, |current| {
            let changed = current.get(reference).is_some_and(|p| p.value != value);
            let meta = VaultMetaPatch {
                rotated_at: changed.then(js::now_ms),
                ..patch
            };
            one(reference, value, meta, Some(input.source))
        })?;
        let meta = stored_meta(&written, reference)?;
        self.notify(&meta);
        Ok(Stored {
            value: meta,
            set_aside: written.set_aside,
        })
    }

    /// Stores many secrets in one write, all or none. Listeners hear of each, after all are stored.
    ///
    /// # Errors
    /// [`VaultError`]: nothing was stored, except as said at [`EngineVault::mutate`].
    pub fn put_many(
        &self,
        set: BTreeMap<String, Secret>,
        meta: BTreeMap<String, VaultMetaPatch>,
        source: VaultSource,
    ) -> Result<Stored<Vec<VaultEntryMeta>>, VaultError> {
        self.put_many_as(set, meta, source, Unopenable::SetAside)
    }

    /// [`VaultStore::put_many`] into the vault as it is: one that does not open refuses.
    ///
    /// # Errors
    /// As [`VaultStore::put_many`].
    pub fn put_many_readable(
        &self,
        set: BTreeMap<String, Secret>,
        meta: BTreeMap<String, VaultMetaPatch>,
        source: VaultSource,
    ) -> Result<Vec<VaultEntryMeta>, VaultError> {
        Ok(self
            .put_many_as(set, meta, source, Unopenable::Refuse)?
            .value)
    }

    fn put_many_as(
        &self,
        set: BTreeMap<String, Secret>,
        meta: BTreeMap<String, VaultMetaPatch>,
        source: VaultSource,
        unopenable: Unopenable,
    ) -> Result<Stored<Vec<VaultEntryMeta>>, VaultError> {
        for (reference, value) in &set {
            if !is_vault_ref(reference) {
                return Err(refused("invalid vault ref"));
            }
            check_value(value.expose())?;
        }
        let refs: Vec<String> = set.keys().cloned().collect();
        let written = self.vault.locked(unopenable, |_| VaultDelta {
            set,
            del: Vec::new(),
            meta,
            source: Some(source),
        })?;
        let stored = refs
            .iter()
            .map(|r| stored_meta(&written, r))
            .collect::<Result<Vec<_>, _>>()?;
        for m in &stored {
            self.notify(m);
        }
        Ok(Stored {
            value: stored,
            set_aside: written.set_aside,
        })
    }

    /// Replaces the value of a ref that exists; `None` when it does not.
    ///
    /// # Errors
    /// [`VaultError`]: the old value stands, except as said at [`EngineVault::mutate`].
    pub fn rotate(
        &self,
        reference: &str,
        value: &str,
        expires_at: Option<f64>,
    ) -> Result<Option<VaultEntryMeta>, VaultError> {
        if !is_vault_ref(reference) {
            return Ok(None);
        }
        check_value(value)?;
        if !self.readable()?.contains_key(reference) {
            return Ok(None);
        }
        let mut found = false;
        let written = self.vault.mutate_readable(|current| {
            found = current.contains_key(reference);
            if !found {
                return VaultDelta::default();
            }
            let meta = VaultMetaPatch {
                // The new token is for the same host.
                host: current.get(reference).and_then(|p| p.meta.host.clone()),
                rotated_at: Some(js::now_ms()),
                expires_at: finite(expires_at),
                ..VaultMetaPatch::default()
            };
            one(reference, Secret::from(value), meta, None)
        })?;
        if !found {
            return Ok(None);
        }
        let meta = stored_meta(&written, reference)?;
        self.notify(&meta);
        Ok(Some(meta))
    }

    /// Deletes a ref; false when it was not there.
    ///
    /// # Errors
    /// [`VaultError`]: nothing changed, except as said at [`EngineVault::mutate`].
    pub fn delete(&self, reference: &str) -> Result<bool, VaultError> {
        if !is_vault_ref(reference) || !self.readable()?.contains_key(reference) {
            return Ok(false);
        }
        let mut found = false;
        self.vault.mutate_readable(|current| {
            found = current.contains_key(reference);
            VaultDelta {
                del: vec![reference.to_owned()],
                ..VaultDelta::default()
            }
        })?;
        Ok(found)
    }

    /// The secret of a ref, `None` when it is not there or the vault is unreadable. For the engine only.
    pub fn get(&self, reference: &str) -> Option<Secret> {
        let read = self.vault.read();
        read.entries.get(reference).map(|e| e.value.clone())
    }

    /// Every entry with its secret, by ref. For backups only.
    ///
    /// # Errors
    /// [`VaultError`] when the vault is unreadable, so a backup never comes out empty by accident.
    pub fn export_entries(&self) -> Result<Vec<VaultEntry>, VaultError> {
        Ok(sorted(&*self.readable()?).cloned().collect())
    }

    /// Merges entries in one write: one the vault lacks is added, one with a later `updated_at` replaces,
    /// any other is skipped. Their metadata is kept.
    ///
    /// # Errors
    /// [`VaultError`]; a malformed entry refuses the whole import before anything is written.
    pub fn import_entries(
        &self,
        entries: &[ImportEntry],
    ) -> Result<Stored<ImportCounts>, VaultError> {
        self.import_as(entries, Unopenable::SetAside)
    }

    /// [`VaultStore::import_entries`] into the vault as it is: one that does not open refuses.
    ///
    /// # Errors
    /// As [`VaultStore::import_entries`].
    pub fn import_entries_readable(
        &self,
        entries: &[ImportEntry],
    ) -> Result<ImportCounts, VaultError> {
        Ok(self.import_as(entries, Unopenable::Refuse)?.value)
    }

    fn import_as(
        &self,
        entries: &[ImportEntry],
        unopenable: Unopenable,
    ) -> Result<Stored<ImportCounts>, VaultError> {
        if entries.iter().any(|e| {
            !is_vault_ref(&e.reference) || e.value.expose().is_empty() || e.meta.kind.is_none()
        }) {
            return Err(refused("malformed vault entry in the import"));
        }
        let mut counts = ImportCounts::default();
        let written = self.vault.locked(unopenable, |current| {
            let mut delta = VaultDelta {
                source: Some(VaultSource::Restore),
                ..VaultDelta::default()
            };
            for e in entries {
                let at = finite(e.meta.updated_at).unwrap_or(0.0);
                match current.get(&e.reference) {
                    Some(p) if at <= p.meta.updated_at => {
                        counts.skipped += 1;
                        continue;
                    }
                    Some(_) => counts.updated += 1,
                    None => counts.added += 1,
                }
                delta.set.insert(e.reference.clone(), e.value.clone());
                delta.meta.insert(e.reference.clone(), e.meta.clone());
            }
            delta
        })?;
        Ok(Stored {
            value: counts,
            set_aside: written.set_aside,
        })
    }

    /// Custody, cryptography and entry count.
    pub fn status(&self) -> StoreStatus {
        let status = self.vault.status();
        StoreStatus {
            custody: status.custody,
            state: status.state,
            detail: status.detail,
            crypto: self.vault.crypto().info(),
            entries: self.vault.read().entries.len(),
            set_aside_files: status.set_aside_files,
            vault_dir: status.vault_dir,
        }
    }

    /// The entries the credentials UI lists: refs in the older credential alphabet. `key:`, `account:`,
    /// `mcp:`, `ws:`, `oauth:` and `kg:` refs are not among them.
    pub fn cred_list(&self) -> Vec<CredView> {
        self.list()
            .iter()
            .filter(|m| is_valid_ref(&m.reference))
            .map(CredView::from)
            .collect()
    }

    /// Takes over one credential of Electron's `safeStorage` vault, `legacy` being its metadata file. On a
    /// different value the newer one wins. The vault is read again before this returns: the caller deletes
    /// its copy only after `Ok`.
    ///
    /// # Errors
    /// [`VaultError`]. A vault that is not `ok` refuses: a migration in the background never sets one aside.
    pub fn import_legacy_credential(
        &self,
        reference: &str,
        value: &str,
        legacy: &Map<String, Value>,
    ) -> Result<(LegacyImportOutcome, VaultEntryMeta), VaultError> {
        if !is_valid_ref(reference) {
            return Err(refused("invalid credential ref"));
        }
        check_value(value)?;
        let status = self.vault.status();
        if status.state != VaultState::Ok {
            let detail = status
                .detail
                .map_or_else(String::new, |d| format!(" ({d})"));
            let state = status.state.as_str();
            return Err(VaultError::Refused(format!(
                "the engine vault is {state}{detail}"
            )));
        }
        let number = |k: &str| finite(legacy.get(k).and_then(Value::as_f64));
        let text = |k: &str| legacy.get(k).and_then(Value::as_str);
        let (created_at, rotated_at) = (number("createdAt"), number("rotatedAt"));
        let legacy_at = rotated_at.or(created_at);
        let added_at = created_at.unwrap_or_else(js::now_ms);
        let source = VaultSource::MigratedSafestorage;
        let patch = VaultMetaPatch {
            kind: Some(
                text("kind")
                    .and_then(VaultKind::from_name)
                    .unwrap_or(VaultKind::Other),
            ),
            label: Some(
                text("label")
                    .filter(|l| !crate::js_trim(l).is_empty())
                    .unwrap_or(reference)
                    .to_owned(),
            ),
            source: Some(source),
            added_at: Some(added_at),
            updated_at: Some(rotated_at.unwrap_or(added_at)),
            rotated_at,
            expires_at: number("expiresAt"),
            rotation_interval_days: number("rotationIntervalDays"),
            ..VaultMetaPatch::default()
        };
        let mut outcome = LegacyImportOutcome::Stored;
        let mut winner = Secret::from(value);
        self.vault.mutate_readable(|current| {
            let meta = match current.get(reference) {
                None => patch,
                Some(p) if p.value.expose() == value => {
                    outcome = LegacyImportOutcome::Present;
                    return VaultDelta::default();
                }
                Some(p) if legacy_at.is_some_and(|at| at > p.meta.updated_at) => {
                    outcome = LegacyImportOutcome::Replaced;
                    // The entry keeps where and when it came from; the dates say when this value was set.
                    VaultMetaPatch {
                        added_at: Some(p.meta.added_at),
                        source: Some(p.meta.source),
                        updated_at: legacy_at,
                        ..patch
                    }
                }
                Some(p) => {
                    outcome = LegacyImportOutcome::Superseded;
                    winner = p.value.clone();
                    return VaultDelta::default();
                }
            };
            one(reference, Secret::from(value), meta, Some(source))
        })?;
        let back = self.readable()?;
        match back.get(reference).filter(|e| e.value == winner) {
            Some(e) => Ok((outcome, e.meta.clone())),
            None => Err(refused(
                "the vault did not read back the migrated credential",
            )),
        }
    }
}

fn sorted(entries: &VaultEntries) -> impl Iterator<Item = &VaultEntry> {
    let mut all: Vec<&VaultEntry> = entries.values().collect();
    all.sort_by(|a, b| compare_refs(&a.meta.reference, &b.meta.reference));
    all.into_iter()
}

/// A change of one ref.
fn one(
    reference: &str,
    value: Secret,
    meta: VaultMetaPatch,
    source: Option<VaultSource>,
) -> VaultDelta {
    VaultDelta {
        set: BTreeMap::from([(reference.to_owned(), value)]),
        del: Vec::new(),
        meta: BTreeMap::from([(reference.to_owned(), meta)]),
        source,
    }
}

fn stored_meta(written: &VaultWritten, reference: &str) -> Result<VaultEntryMeta, VaultError> {
    let entry = written.entries.get(reference);
    entry.map(|e| e.meta.clone()).ok_or(VaultError::NotReadBack)
}

impl From<VaultError> for io::Error {
    fn from(e: VaultError) -> Self {
        let kind = match &e {
            VaultError::Crypto(CryptoError::FipsRequired(_)) | VaultError::Refused(_) => {
                io::ErrorKind::PermissionDenied
            }
            _ => io::ErrorKind::Other,
        };
        io::Error::new(kind, e)
    }
}

fn typed_put<'a>(write: &VaultWrite<'a>) -> VaultPut<'a> {
    VaultPut {
        label: Some(write.label),
        ..VaultPut::new(write.reference, write.value, write.kind, VaultSource::Typed)
    }
}

/// The vault of the LUCID store sign-in ([`crate::market_auth_store`]).
impl MarketVault for Arc<VaultStore> {
    fn get(&self, reference: &str) -> io::Result<Option<String>> {
        let entries = self.readable()?;
        let entry = entries.get(reference);
        Ok(entry.map(|e| e.value.expose().to_owned()))
    }

    fn put(&self, write: &VaultWrite<'_>) -> io::Result<()> {
        self.put_as(&typed_put(write), Unopenable::Refuse)?;
        Ok(())
    }

    fn update(
        &self,
        reference: &str,
        kind: VaultKind,
        label: &str,
        change: &mut dyn FnMut(Option<&str>) -> Option<String>,
    ) -> io::Result<()> {
        let mut stored = false;
        let written = self.vault.mutate_readable(|current| {
            let held = current.get(reference).map(|e| &e.value);
            let Some(value) = change(held.map(Secret::expose)) else {
                return VaultDelta {
                    del: held.map(|_| reference.to_owned()).into_iter().collect(),
                    ..VaultDelta::default()
                };
            };
            stored = true;
            let value = Secret::from(value.as_str());
            let meta = VaultMetaPatch {
                kind: Some(kind),
                label: Some(label.to_owned()),
                rotated_at: held.filter(|held| **held != value).map(|_| js::now_ms()),
                ..VaultMetaPatch::default()
            };
            one(reference, value, meta, Some(VaultSource::Typed))
        })?;
        if stored {
            self.notify(&stored_meta(&written, reference)?);
        }
        Ok(())
    }

    fn delete(&self, reference: &str) -> io::Result<()> {
        VaultStore::delete(self, reference)?;
        Ok(())
    }
}
