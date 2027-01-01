// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The durable record of what the user installed from the store, with a backup of each signed package: the port
//! of `desktop/plugins/ledger.ts`. It lies beside `plugins/`, never inside it:
//! `plugin-ledger.json` (and the previous good copy), `plugin-backups/`, `plugins-quarantine/`.
//!
//! The writers here take no lock; [`super::install`] and [`super::restore`] hold the ledger lock around them.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use lucid_base::atomic_file::write_atomic;
use regex::Regex;
use serde::Serialize;
use serde_json::{Map, Value};

use super::installed::world_package_name;
use super::manifest::{Kind, Manifest, valid_id, valid_sha};
use super::package::sha256_hex;
use crate::js::iso_from_ms;

/// The ledger's file name.
pub const LEDGER_FILE: &str = "plugin-ledger.json";
const LEDGER_PREV_FILE: &str = "plugin-ledger.prev.json";
/// A package bigger than this keeps no backup; the store restores it instead.
pub const MAX_BACKUP_BYTES: usize = 64 * 1024 * 1024;

/// The folder of the ledger, the backups and the quarantine: the parent of the plugins folder.
pub fn ledger_home(root: &Path) -> PathBuf {
    match root.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_owned(),
        _ => PathBuf::from("."),
    }
}

/// The ledger file.
pub fn ledger_path(root: &Path) -> PathBuf {
    ledger_home(root).join(LEDGER_FILE)
}

/// Where the signed packages are kept.
pub fn backups_dir(root: &Path) -> PathBuf {
    ledger_home(root).join("plugin-backups")
}

/// Where damaged installs and refused backups go.
pub fn quarantine_dir(root: &Path) -> PathBuf {
    ledger_home(root).join("plugins-quarantine")
}

/// One record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[expect(clippy::exhaustive_structs, reason = "the file's record")]
pub struct LedgerEntry {
    /// The plugin.
    pub id: String,
    /// What it is.
    pub kind: Kind,
    /// For the user.
    pub name: String,
    /// The installed version.
    pub version: String,
    /// When this version was installed (kept across a restore of the same bytes).
    pub installed_at: String,
    /// Of the signed package as installed; `None` for an install adopted without it.
    pub sha256: Option<String>,
    /// The backup's file name under `plugin-backups`.
    pub backup: Option<String>,
    /// Why there is no backup.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backup_skipped: Option<String>,
    /// The last reinstall from the backup.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restored_at: Option<String>,
    /// Why the last restore did not happen.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restore_problem: Option<String>,
}

/// The records, in the order the file has them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the file")]
pub struct Ledger {
    /// One per id.
    pub entries: Vec<LedgerEntry>,
}

impl Ledger {
    /// The record of `id`.
    pub fn get(&self, id: &str) -> Option<&LedgerEntry> {
        self.entries.iter().find(|e| e.id == id)
    }

    fn put(&mut self, entry: LedgerEntry) {
        match self.entries.iter_mut().find(|e| e.id == entry.id) {
            Some(old) => *old = entry,
            None => self.entries.push(entry),
        }
    }

    fn to_text(&self) -> io::Result<String> {
        let mut entries = Map::new();
        for e in &self.entries {
            entries.insert(e.id.clone(), serde_json::to_value(e)?);
        }
        let mut file = Map::new();
        file.insert("schema".to_owned(), 1.into());
        file.insert("entries".to_owned(), Value::Object(entries));
        let mut text = serde_json::to_string_pretty(&file)?;
        text.push('\n');
        Ok(text)
    }
}

/// The backup names a record may hold: a plain file name, never a path.
fn backup_name(name: &str) -> bool {
    static NAME: std::sync::LazyLock<Option<Regex>> = std::sync::LazyLock::new(|| {
        Regex::new(r"\A[a-z0-9][a-z0-9-]{0,63}-[^/\\]{1,60}\.lplugin\.zip\z").ok()
    });
    NAME.as_ref().is_some_and(|re| re.is_match(name)) && !name.contains("..")
}

fn parse_entry(id: &str, v: &Value) -> Option<LedgerEntry> {
    if !valid_id(id) || v.get("id").and_then(Value::as_str) != Some(id) {
        return None;
    }
    let text = |name: &str| {
        v.get(name)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    let kind = match v.get("kind").and_then(Value::as_str)? {
        "web" => Kind::Web,
        "server" => Kind::Server,
        "daemon" => Kind::Daemon,
        "world" => Kind::World,
        _ => return None,
    };
    Some(LedgerEntry {
        id: id.to_owned(),
        kind,
        name: text("name").unwrap_or_else(|| id.to_owned()),
        version: text("version")?,
        installed_at: text("installedAt").unwrap_or_default(),
        sha256: text("sha256").filter(|s| valid_sha(s)),
        backup: text("backup").filter(|b| backup_name(b)),
        backup_skipped: text("backupSkipped"),
        restored_at: text("restoredAt"),
        restore_problem: text("restoreProblem"),
    })
}

fn parse_ledger(text: &str) -> Option<Ledger> {
    let raw = lucid_base::json::parse(text).ok()?;
    if raw.get("schema").and_then(Value::as_f64) != Some(1.0) {
        return None;
    }
    let entries = raw.get("entries")?.as_object()?;
    Some(Ledger {
        entries: entries
            .iter()
            .filter_map(|(id, v)| parse_entry(id, v))
            .collect(),
    })
}

/// The ledger. A missing one is empty; one that cannot be read falls back to the previous good copy.
pub fn read_ledger(root: &Path) -> Ledger {
    [LEDGER_FILE, LEDGER_PREV_FILE]
        .iter()
        .find_map(|name| {
            let bytes = fs::read(ledger_home(root).join(name)).ok()?;
            parse_ledger(&String::from_utf8_lossy(&bytes))
        })
        .unwrap_or_default()
}

/// `writeFileAtomic`: a reader sees the old file or the whole new one.
fn write_file_atomic(file: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(dir) = file.parent().filter(|d| !d.as_os_str().is_empty()) {
        fs::create_dir_all(dir)?;
    }
    write_atomic(file, bytes).map(drop)
}

fn write_ledger(ledger: &Ledger, root: &Path) -> io::Result<()> {
    let path = ledger_path(root);
    // The last good copy stays for `read_ledger`; the atomic write holds without it.
    if path.exists() {
        let _ = fs::copy(&path, ledger_home(root).join(LEDGER_PREV_FILE));
    }
    write_file_atomic(&path, ledger.to_text()?.as_bytes())
}

/// The manifest fields a record keeps.
#[derive(Debug, Clone, Copy)]
#[expect(clippy::exhaustive_structs, reason = "built by callers")]
pub struct Recorded<'a> {
    /// The plugin.
    pub id: &'a str,
    /// What it is.
    pub kind: Kind,
    /// For the user.
    pub name: &'a str,
    /// Its version.
    pub version: &'a str,
}

impl<'a> From<&'a Manifest> for Recorded<'a> {
    fn from(m: &'a Manifest) -> Self {
        Self {
            id: &m.id,
            kind: m.kind,
            name: &m.name,
            version: &m.version,
        }
    }
}

/// What [`record_install`] may be told.
#[derive(Debug, Clone, Default)]
#[expect(clippy::exhaustive_structs, reason = "the TS options")]
pub struct RecordOptions<'a> {
    /// Keep this install time; else now, unless the same bytes are recorded again.
    pub installed_at: Option<&'a str>,
    /// Why there are no package bytes to keep.
    pub no_backup_reason: Option<&'a str>,
}

/// Records a store install or a world import: writes the backup of the signed package (unless it is over
/// [`MAX_BACKUP_BYTES`] or there are no bytes), removes the previous version's backup, writes the ledger.
///
/// # Errors
/// The ledger cannot be written.
pub fn record_install(
    m: Recorded<'_>,
    bytes: Option<&[u8]>,
    root: &Path,
    opts: &RecordOptions<'_>,
) -> io::Result<LedgerEntry> {
    let mut ledger = read_ledger(root);
    let previous = ledger.get(m.id).cloned();
    let sha = bytes.map(sha256_hex);
    let name = world_package_name(m.id, m.version);
    let mut backup = None;
    let mut skipped = None;
    match bytes {
        None => {
            skipped = Some(
                opts.no_backup_reason
                    .unwrap_or("no package to back up")
                    .to_owned(),
            );
        }
        Some(b) if b.len() > MAX_BACKUP_BYTES => {
            skipped = Some(format!(
                "the package is {} bytes, over the {MAX_BACKUP_BYTES}-byte backup limit; the LUCID store restores it",
                b.len()
            ));
        }
        Some(b) => match write_file_atomic(&backups_dir(root).join(&name), b) {
            Ok(()) => backup = Some(name),
            Err(e) => skipped = Some(format!("the backup could not be written: {e}")),
        },
    }
    if let Some(old) = previous.as_ref().and_then(|p| p.backup.as_ref())
        && Some(old) != backup.as_ref()
    {
        // A file in use goes on the next update.
        let _ = fs::remove_file(backups_dir(root).join(old));
    }
    // The same bytes again (a restore) keep their install time.
    let kept = previous
        .filter(|p| {
            p.version == m.version && sha.is_some() && p.sha256 == sha && !p.installed_at.is_empty()
        })
        .map(|p| p.installed_at);
    let entry = LedgerEntry {
        id: m.id.to_owned(),
        kind: m.kind,
        name: m.name.to_owned(),
        version: m.version.to_owned(),
        installed_at: opts
            .installed_at
            .map(str::to_owned)
            .or(kept)
            .unwrap_or_else(now_iso),
        sha256: sha,
        backup,
        backup_skipped: skipped,
        restored_at: None,
        restore_problem: None,
    };
    ledger.put(entry.clone());
    write_ledger(&ledger, root)?;
    Ok(entry)
}

/// `new Date().toISOString()`.
pub(crate) fn now_iso() -> String {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
    iso_from_ms(ms)
}

/// A change of one restore field.
#[derive(Debug, Clone, Default)]
#[expect(clippy::exhaustive_enums, reason = "keep, clear or set")]
pub enum Change {
    /// As it is.
    #[default]
    Keep,
    /// Removed.
    Clear,
    /// This.
    Set(String),
}

impl Change {
    fn apply(&self, field: &mut Option<String>) {
        match self {
            Self::Keep => {}
            Self::Clear => *field = None,
            Self::Set(v) => *field = Some(v.clone()),
        }
    }
}

/// The restore bookkeeping of a record.
#[derive(Debug, Clone, Default)]
#[expect(clippy::exhaustive_structs, reason = "the TS patch")]
pub struct Patch {
    /// The backup's name.
    pub backup: Change,
    /// Why there is none.
    pub backup_skipped: Change,
    /// When it was restored.
    pub restored_at: Change,
    /// Why it was not.
    pub restore_problem: Change,
}

/// Changes one record. `false` when there is none.
///
/// # Errors
/// The ledger cannot be written.
pub fn update_entry(id: &str, patch: &Patch, root: &Path) -> io::Result<bool> {
    let mut ledger = read_ledger(root);
    let Some(entry) = ledger.entries.iter_mut().find(|e| e.id == id) else {
        return Ok(false);
    };
    patch.backup.apply(&mut entry.backup);
    patch.backup_skipped.apply(&mut entry.backup_skipped);
    patch.restored_at.apply(&mut entry.restored_at);
    patch.restore_problem.apply(&mut entry.restore_problem);
    write_ledger(&ledger, root)?;
    Ok(true)
}

/// The user uninstalled `id`: drops its record and its backup. `false` when there was none.
///
/// # Errors
/// The ledger cannot be written; the caller then keeps the package, so no start restores an uninstall.
pub fn forget_install(id: &str, root: &Path) -> io::Result<bool> {
    let mut ledger = read_ledger(root);
    let Some(at) = ledger.entries.iter().position(|e| e.id == id) else {
        return Ok(false);
    };
    let gone = ledger.entries.remove(at);
    write_ledger(&ledger, root)?;
    if let Some(backup) = gone.backup {
        let _ = fs::remove_file(backups_dir(root).join(backup));
    }
    Ok(true)
}
