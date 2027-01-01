// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Notices installed plugins and worlds that went missing or got damaged, and puts them back from their backup
//! through the full install gate: the port of `desktop/plugins/restore.ts`.
//!
//! A damaged folder is moved to the quarantine, never deleted. A backup that does not match the recorded SHA-256
//! or fails an integrity gate goes there too and is never installed; a refusal that says nothing about the bytes
//! (a scanner that cannot run, a disk fault) keeps it for the next try.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use lucid_base::common_lock::FileLock;
use serde::Serialize;
use serde_json::{Value, json};

use super::install::Installer;
use super::installed::{
    Source, installed_files_problem, list_installed, read_installed, world_package_path,
};
use super::ledger::{
    self, Change, LedgerEntry, Patch, RecordOptions, Recorded, backups_dir, now_iso,
    quarantine_dir, read_ledger,
};
use super::manifest::Kind;
use super::package::{Gate, sha256_hex};

/// How long a health report waits for the write of a package that looks broken to end.
const HEALTH_WAIT: Duration = Duration::from_secs(10);
const NO_RECORD: &str = "LUCID has no record of installing it";

/// Where a recorded item stands on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS type")]
pub enum Status {
    /// As installed.
    Ok,
    /// No package folder, or no version pointer.
    Missing,
    /// It does not read back, or a file fails its signed hash.
    Broken,
}

impl Status {
    fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Missing => "missing",
            Self::Broken => "broken",
        }
    }
}

/// One recorded item as `GET /api/plugins/health` reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[expect(clippy::exhaustive_structs, reason = "the wire record")]
pub struct HealthItem {
    /// The plugin.
    pub id: String,
    /// For the user.
    pub name: String,
    /// What it is.
    pub kind: Kind,
    /// The recorded version.
    pub version: String,
    /// How it stands.
    pub status: Status,
    /// A backup is there to restore from.
    pub backup: bool,
    /// What is wrong on disk.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// Why the last restore did not happen.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restore_problem: Option<String>,
}

/// Every recorded item, and those to restore.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[expect(clippy::exhaustive_structs, reason = "the wire record")]
pub struct HealthReport {
    /// By id.
    pub items: Vec<HealthItem>,
    /// Missing or broken.
    pub needs_restore: Vec<String>,
}

/// What a restore of one item came to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "kebab-case")]
#[expect(clippy::exhaustive_enums, reason = "the TS union")]
pub enum Outcome {
    /// Nothing to do.
    Ok {
        /// The plugin.
        id: String,
    },
    /// Reinstalled from the backup.
    Restored {
        /// The plugin.
        id: String,
        /// For the user.
        name: String,
        /// What it is.
        kind: Kind,
        /// The version.
        version: String,
        /// How it stood.
        was: Status,
    },
    /// The store has to give it again.
    NeedsStore {
        /// The plugin.
        id: String,
        /// For the user.
        name: String,
        /// What it is.
        kind: Kind,
        /// Why.
        reason: String,
    },
    /// No record, or the restore itself failed.
    Unknown {
        /// The plugin.
        id: String,
        /// Why.
        reason: String,
    },
}

/// A record on disk: `Ok`, or how it is wrong.
///
/// # Errors
/// Missing or broken, and why.
pub fn classify(root: &Path, id: &str) -> Result<(), (Status, String)> {
    let dir = root.join(id);
    if !dir.join("current.json").exists() {
        let problem = if dir.exists() {
            "the package folder has no version pointer (current.json)"
        } else {
            "the package folder is gone"
        };
        return Err((Status::Missing, problem.to_owned()));
    }
    let Some(installed) = read_installed(root, id) else {
        return Err((
            Status::Broken,
            "the installed package does not read back: its current.json or manifest is damaged, or its version folder is gone".to_owned(),
        ));
    };
    installed_files_problem(&installed).map_or(Ok(()), |problem| Err((Status::Broken, problem)))
}

/// `checkInstalledHealth`: every record against the disk. Reads only.
pub fn check_installed_health(root: &Path) -> HealthReport {
    let mut entries = read_ledger(root).entries;
    // The ids are ASCII, so the TypeScript's `localeCompare` is this order.
    entries.sort_by(|a, b| a.id.cmp(&b.id));
    let items: Vec<HealthItem> = entries
        .into_iter()
        .map(|e| {
            let (status, problem) = match classify(root, &e.id) {
                Ok(()) => (Status::Ok, None),
                Err((status, problem)) => (status, Some(problem)),
            };
            HealthItem {
                backup: e
                    .backup
                    .as_ref()
                    .is_some_and(|b| backups_dir(root).join(b).exists()),
                restore_problem: e.restore_problem.filter(|_| status != Status::Ok),
                id: e.id,
                name: e.name,
                kind: e.kind,
                version: e.version,
                status,
                problem,
            }
        })
        .collect();
    let needs_restore = items
        .iter()
        .filter(|i| i.status != Status::Ok)
        .map(|i| i.id.clone())
        .collect();
    HealthReport {
        items,
        needs_restore,
    }
}

/// `isIntegrityRefusal`: a refusal that says the bytes are bad, not that this try could not run.
pub fn is_integrity_refusal(gate: Gate, reason: &str) -> bool {
    match gate {
        Gate::Scan => !reason.starts_with("scanner unavailable"),
        Gate::Manifest => {
            !reason.starts_with("could not unpack") && !reason.starts_with("install failed")
        }
        Gate::Hash | Gate::Signature | Gate::Authenticode => true,
        Gate::Download | Gate::Private => false,
    }
}

/// Moves `src` into the quarantine as `<label>-<stamp><ext>`, with a counter when that name is taken.
fn quarantine(src: &Path, label: &str, root: &Path, ext: &str) -> io::Result<PathBuf> {
    let dir = quarantine_dir(root);
    fs::create_dir_all(&dir)?;
    let stamp = now_iso().replace([':', '.'], "-");
    let mut dest = dir.join(format!("{label}-{stamp}{ext}"));
    let mut n = 2;
    while dest.exists() {
        dest = dir.join(format!("{label}-{stamp}-{n}{ext}"));
        n += 1;
    }
    fs::rename(src, &dest)?;
    Ok(dest)
}

/// A change of one record under the ledger lock.
fn update(installer: &Installer, id: &str, patch: &Patch) {
    // What is not written now is found again on the next pass.
    let _ = installer
        .lock_ledger()
        .and_then(|_held| ledger::update_entry(id, patch, &installer.places.plugins_root));
}

/// `restoreFromBackup`: puts one recorded item back if it is missing or broken.
pub fn restore_from_backup(installer: &Installer, id: &str) -> Outcome {
    let root = installer.places.plugins_root.clone();
    let unknown = |reason: String| Outcome::Unknown {
        id: id.to_owned(),
        reason,
    };
    // Before the lock, which leaves a file behind: the id may be anything a caller sent.
    if read_ledger(&root).get(id).is_none() {
        return unknown(NO_RECORD.to_owned());
    }
    // Held over the look and the repair: another process may be installing it now.
    let held = match installer.lock_plugin(id) {
        Ok(held) => held,
        Err(err) => return unknown(format!("the restore failed: {err}")),
    };
    // Read under the lock: it may have been removed or updated while this waited.
    let Some(e) = read_ledger(&root).get(id).cloned() else {
        return unknown(NO_RECORD.to_owned());
    };
    let Err((was, _)) = classify(&root, id) else {
        if e.restore_problem.is_some() {
            update(
                installer,
                id,
                &Patch {
                    restore_problem: Change::Clear,
                    ..Patch::default()
                },
            );
        }
        return Outcome::Ok { id: id.to_owned() };
    };
    Repairing {
        installer,
        held: &held,
        record: &e,
        was,
    }
    .run()
}

/// One repair of a damaged or missing item, under its lock.
struct Repairing<'a> {
    installer: &'a Installer,
    held: &'a FileLock,
    record: &'a LedgerEntry,
    was: Status,
}

impl Repairing<'_> {
    fn needs_store(&self, reason: String, mut patch: Patch) -> Outcome {
        let e = self.record;
        patch.restore_problem = Change::Set(reason.clone());
        update(self.installer, &e.id, &patch);
        self.installer.log_attempt(&json!({
            "action": "restore", "id": e.id, "version": e.version, "ok": false,
            "was": self.was.as_str(), "reason": reason,
        }));
        Outcome::NeedsStore {
            id: e.id.clone(),
            name: e.name.clone(),
            kind: e.kind,
            reason,
        }
    }

    /// Moves a backup that is not to be trusted to the quarantine. One that cannot move stays, and is never
    /// installed.
    fn refuse_backup(&self, backup: &Path, reason: String) -> Outcome {
        let root = &self.installer.places.plugins_root;
        let label = format!("{}-backup", self.record.id);
        let skipped = quarantine(backup, &label, root, ".lplugin.zip").map_or_else(
            |_| "refused".to_owned(),
            |to| format!("refused and moved to {}", to.to_string_lossy()),
        );
        self.needs_store(
            reason,
            Patch {
                backup: Change::Clear,
                backup_skipped: Change::Set(skipped),
                ..Patch::default()
            },
        )
    }

    /// The full gate over the backup's bytes, as for a fresh install.
    fn reinstall(&self, bytes: &[u8], backup_name: &str) -> Result<(), (Gate, String)> {
        let (installer, id) = (self.installer, self.record.id.as_str());
        if self.record.kind == Kind::World {
            return installer
                .install_world(Some(self.held), bytes, backup_name, Some(id))
                .map(drop)
                .map_err(|f| (f.gate, f.reason));
        }
        installer
            .verify_bytes(bytes, Some(id))
            .and_then(|(entries, verified)| {
                installer.install_verified(self.held, bytes, &entries, &verified, Source::Catalog)
            })
            .map(drop)
            .map_err(|r| (r.gate, r.reason))
    }

    fn run(&self) -> Outcome {
        let e = self.record;
        let id = e.id.as_str();
        let root = &self.installer.places.plugins_root;
        let Some(backup_name) = &e.backup else {
            let reason = e.backup_skipped.as_ref().map_or_else(
                || "no backup was kept".to_owned(),
                |why| format!("no backup was kept: {why}"),
            );
            return self.needs_store(reason, Patch::default());
        };
        let backup = backups_dir(root).join(backup_name);
        let Ok(bytes) = fs::read(&backup) else {
            return self.needs_store(
                "the backup is gone".to_owned(),
                Patch {
                    backup: Change::Clear,
                    backup_skipped: Change::Set("the backup is gone".to_owned()),
                    ..Patch::default()
                },
            );
        };
        if e.sha256.as_deref() != Some(sha256_hex(&bytes).as_str()) {
            let reason = "the backup does not match the package recorded at install".to_owned();
            return self.refuse_backup(&backup, reason);
        }

        // The damaged copy goes aside, stopped first: files of a running program cannot move on Windows.
        let dir = root.join(id);
        if dir.exists() {
            let aside = self
                .installer
                .host()
                .before_switch(id)
                .and_then(|()| quarantine(&dir, id, root, "").map_err(|err| err.to_string()));
            if let Err(err) = aside {
                return self.needs_store(
                    format!("the damaged copy could not be moved aside: {err}"),
                    Patch::default(),
                );
            }
        }
        if let Err((gate, reason)) = self.reinstall(&bytes, backup_name) {
            let integrity = is_integrity_refusal(gate, &reason);
            let reason = format!(
                "the backup was refused at the {} gate: {reason}",
                gate.as_str()
            );
            return if integrity {
                self.refuse_backup(&backup, reason)
            } else {
                self.needs_store(reason, Patch::default())
            };
        }
        update(
            self.installer,
            id,
            &Patch {
                restored_at: Change::Set(now_iso()),
                restore_problem: Change::Clear,
                ..Patch::default()
            },
        );
        self.installer.log_attempt(&json!({
            "action": "restore", "id": id, "version": e.version, "ok": true,
            "was": self.was.as_str(), "from": "backup",
        }));
        Outcome::Restored {
            id: e.id.clone(),
            name: e.name.clone(),
            kind: e.kind,
            version: e.version.clone(),
            was: self.was,
        }
    }
}

/// `adoptInstalled`: records store installs from before the ledger. A world's kept package becomes its backup when
/// it passes the disk-free gates; any other is recorded without one. Only healthy installs. Gives their ids.
///
/// # Errors
/// The ledger cannot be written.
pub fn adopt_installed(installer: &Installer) -> io::Result<Vec<String>> {
    let root = &installer.places.plugins_root;
    let known = read_ledger(root);
    let mut adopted = Vec::new();
    for p in list_installed(root) {
        let m = &p.manifest;
        if p.source != Source::Catalog
            || known.get(&m.id).is_some()
            || installed_files_problem(&p).is_some()
        {
            continue;
        }
        // Removed or updated since the listing: what is there now is looked at under its write lock, which no
        // uninstall gets past. One that is busy is adopted at a later start.
        let Ok(_plugin) = installer.lock_plugin(&m.id) else {
            continue;
        };
        if read_installed(root, &m.id).is_none_or(|now| now.manifest.version != m.version) {
            continue;
        }
        let mut bytes = None;
        let mut why = "installed before LUCID kept backups; the LUCID store restores it".to_owned();
        if m.kind == Kind::World {
            match fs::read(world_package_path(root, &m.id, &m.version)) {
                Ok(kept) => match installer.verify_bytes(&kept, Some(&m.id)) {
                    Ok((_, v)) if v.manifest.version == m.version => bytes = Some(kept),
                    Ok(_) => {
                        "its kept package did not verify (another version)".clone_into(&mut why);
                    }
                    Err(r) => why = format!("its kept package did not verify: {}", r.reason),
                },
                Err(_) => "its kept package is gone".clone_into(&mut why),
            }
        }
        let _held = installer.lock_ledger()?;
        // An install may have recorded it since the look.
        if read_ledger(root).get(&m.id).is_some() {
            continue;
        }
        ledger::record_install(
            Recorded::from(m),
            bytes.as_deref(),
            root,
            &RecordOptions {
                installed_at: Some(p.installed_at.as_str()).filter(|at| !at.is_empty()),
                no_backup_reason: Some(&why),
            },
        )?;
        adopted.push(m.id.clone());
    }
    Ok(adopted)
}

/// One pass: what it adopted and what each restore came to.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[expect(clippy::exhaustive_structs, reason = "the TS record")]
pub struct HealReport {
    /// Ids newly recorded.
    pub adopted: Vec<String>,
    /// One per record.
    pub outcomes: Vec<Outcome>,
}

/// `selfHeal`: adopts, then restores every recorded item that is missing or broken. One log line per item.
pub fn self_heal(installer: &Installer, log: &dyn Fn(&str)) -> HealReport {
    let adopted = adopt_installed(installer).unwrap_or_else(|e| {
        log(&format!("[plugins] adopting existing installs failed: {e}"));
        Vec::new()
    });
    for id in &adopted {
        log(&format!("[plugins] {id}: recorded in the install ledger"));
    }
    let mut ids: Vec<String> = read_ledger(&installer.places.plugins_root)
        .entries
        .into_iter()
        .map(|e| e.id)
        .collect();
    ids.sort_unstable();
    let outcomes = ids
        .iter()
        .map(|id| {
            let outcome = restore_from_backup(installer, id);
            match &outcome {
                Outcome::Restored { was, version, .. } => log(&format!(
                    "[plugins] {id}: was {}, restored {version} from its backup",
                    was.as_str()
                )),
                Outcome::NeedsStore { reason, .. } => {
                    log(&format!("[plugins] {id}: needs the store: {reason}"));
                }
                Outcome::Unknown { reason, .. } => log(&format!("[plugins] {id}: {reason}")),
                Outcome::Ok { .. } => {}
            }
            outcome
        })
        .collect();
    HealReport { adopted, outcomes }
}

/// One reinstall from a backup, for the "Repaired" notice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[expect(clippy::exhaustive_structs, reason = "the wire record")]
pub struct Repair {
    /// The plugin.
    pub id: String,
    /// For the user.
    pub name: String,
    /// What it is.
    pub kind: Kind,
    /// The version.
    pub version: String,
    /// When.
    pub at: String,
}

/// What `GET /api/plugins/health` and `POST /api/plugins/restore` answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[expect(clippy::exhaustive_structs, reason = "the wire record")]
pub struct HealthView {
    /// The report.
    #[serde(flatten)]
    pub report: HealthReport,
    /// Every reinstall since the engine started, oldest first.
    pub repairs: Vec<Repair>,
    /// Of this call's pass; only after a restore.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outcomes: Option<Vec<Outcome>>,
}

impl HealthView {
    /// The JSON of the routes.
    pub fn reply(&self) -> Value {
        serde_json::to_value(self).unwrap_or_default()
    }
}

/// `createPluginHealer`: the engine's one instance. Every pass is serialized, so a restore never races the
/// startup pass, and the health report waits for a pass in flight. Every call blocks.
#[derive(Clone)]
#[expect(missing_debug_implementations, reason = "the log is the engine's")]
pub struct Healer {
    installer: Installer,
    log: Arc<dyn Fn(&str) + Send + Sync>,
    repairs: Arc<Mutex<Vec<Repair>>>,
}

impl Healer {
    /// Over `installer`, with one line per item to `log`.
    pub fn new(installer: Installer, log: Arc<dyn Fn(&str) + Send + Sync>) -> Self {
        Self {
            installer,
            log,
            repairs: Arc::default(),
        }
    }

    fn note(repairs: &mut Vec<Repair>, outcomes: &[Outcome]) {
        let at = now_iso();
        for o in outcomes {
            if let Outcome::Restored {
                id,
                name,
                kind,
                version,
                ..
            } = o
            {
                repairs.push(Repair {
                    id: id.clone(),
                    name: name.clone(),
                    kind: *kind,
                    version: version.clone(),
                    at: at.clone(),
                });
            }
        }
    }

    /// A package that is being written looks broken: each one that does is looked at again under its write lock.
    fn settled_health(&self) -> HealthReport {
        let root = &self.installer.places.plugins_root;
        let mut report = check_installed_health(root);
        for item in report.items.iter_mut().filter(|i| i.status != Status::Ok) {
            // Still busy after the wait: what was seen stands.
            let Ok(_held) = self.installer.lock_plugin_within(&item.id, HEALTH_WAIT) else {
                continue;
            };
            match classify(root, &item.id) {
                Ok(()) => {
                    (item.status, item.problem, item.restore_problem) = (Status::Ok, None, None);
                }
                Err((status, problem)) => (item.status, item.problem) = (status, Some(problem)),
            }
        }
        report.needs_restore.retain(|id| {
            report
                .items
                .iter()
                .any(|i| &i.id == id && i.status != Status::Ok)
        });
        report
    }

    fn view(&self, repairs: &[Repair], outcomes: Option<Vec<Outcome>>) -> HealthView {
        HealthView {
            report: self.settled_health(),
            repairs: repairs.to_vec(),
            outcomes,
        }
    }

    /// The startup pass: adopt, then heal everything.
    pub fn startup(&self) -> HealReport {
        let mut repairs = self.repairs.lock().unwrap_or_else(PoisonError::into_inner);
        let report = self_heal(&self.installer, &*self.log);
        Self::note(&mut repairs, &report.outcomes);
        report
    }

    /// The health report.
    pub fn health(&self) -> HealthView {
        let repairs = self.repairs.lock().unwrap_or_else(PoisonError::into_inner);
        self.view(&repairs, None)
    }

    /// Heals one recorded id, or without one runs a full pass; then the report with this pass's outcomes.
    pub fn restore(&self, id: Option<&str>) -> HealthView {
        let mut repairs = self.repairs.lock().unwrap_or_else(PoisonError::into_inner);
        let outcomes = match id.filter(|id| !id.is_empty()) {
            Some(id) => vec![restore_from_backup(&self.installer, id)],
            None => self_heal(&self.installer, &*self.log).outcomes,
        };
        Self::note(&mut repairs, &outcomes);
        self.view(&repairs, Some(outcomes))
    }
}
