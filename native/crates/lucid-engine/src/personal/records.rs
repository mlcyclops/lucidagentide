// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What leaves a store or moves between the two: the vault export, the CUI archive, the move of CUI facts to their
//! own store, its destruction, and the record of each. Files are written only under the home folder.

use std::fs;
use std::io::Write as _;
use std::path::Path;

use lucid_base::path_guard::path_within;
use lucid_vault::personal::export::{
    self, AuditEvent, Designation, Summary, VaultFile, build_cui_archive, build_vault,
};
use lucid_vault::personal::ops::{self, OFF, Scope};
use lucid_vault::personal::{Error, Object, Text, Value, Which, now_iso};

use super::{Fail, Personal, count, js_trim, no, text, yes};
use crate::local::Outcome;
use crate::log::log;

/// Writes the files of an export under `dest`, refusing any path that leaves it. Gives the bytes written.
fn write_files(dest: &str, files: &[VaultFile]) -> Result<usize, String> {
    let mut bytes = 0;
    for file in files {
        let target = path_within(dest, &file.path)
            .ok_or_else(|| format!("unsafe export path: {}", file.path))?;
        let target = Path::new(&target);
        target
            .parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| fs::write(target, &file.content))
            .map_err(|e| e.to_string())?;
        bytes += file.content.len();
    }
    Ok(bytes)
}

/// A string of the body; anything else counts as not given.
fn string<'a>(body: &'a Object, name: &str) -> Option<&'a Text> {
    match body.get(name) {
        Some(Value::String(s)) => Some(s),
        _ => None,
    }
}

/// What an export answers.
fn summary_of(dest: String, summary: &Summary, bytes: usize) -> Object {
    let scopes = summary
        .scopes
        .iter()
        .map(|s| Value::from(s.as_str()))
        .collect();
    yes()
        .with("dest", dest)
        .with("entities", count(summary.entities))
        .with("facts", count(summary.facts))
        .with("files", count(summary.files))
        .with("bytes", count(bytes))
        .with("scopes", Value::Array(scopes))
        .with("includedCui", summary.included_cui)
        .with("payloadSha256", summary.payload_sha256.as_str())
}

impl Personal {
    /// Appends one line of what happened: counts and hashes, never content or the destination. Best effort: the trail
    /// in the store is the record.
    pub(super) fn audit(&self, event: AuditEvent, fields: &Object) {
        let line = export::audit_line(event, fields);
        let written = self
            .audit
            .parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| {
                fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&self.audit)
            })
            .and_then(|mut file| file.write_all(line.as_bytes()));
        if let Err(e) = written {
            log(format_args!(
                "personal: the audit line was not written: {e}"
            ));
        }
    }

    /// The destination of an export: the one asked for, or `default`, inside the home folder.
    fn destination(&self, body: &Object, default: &Path) -> Option<String> {
        let asked = string(body, "dest").map(|s| s.to_string_lossy());
        let asked = asked.as_deref().map(js_trim).filter(|d| !d.is_empty());
        match asked {
            Some(asked) => path_within(&self.home, asked),
            None => path_within(&self.home, &default.to_string_lossy()),
        }
    }

    pub(super) fn export_vault(&self, body: &Object) -> Object {
        let Some(dest) = self.destination(body, &self.vault_folder) else {
            return no("Export destination must be inside your home folder.");
        };
        let enabled = self.prefs().is_ok_and(|p| p.enabled);
        let keys = self.keys();
        let Some(key) = keys.main.as_ref().filter(|_| enabled) else {
            return no("Personalization is off or locked.");
        };
        // A named compartment that is none of the three counts as not named.
        let mut asked: Vec<Text> = match body.get("scopes") {
            Some(Value::Array(items)) => items.iter().map(|v| text(Some(v))).collect(),
            _ => Vec::new(),
        };
        asked.retain(|s| *s == "work" || *s == "personal" || *s == "cui");
        let scopes: Vec<Scope> = if asked.is_empty() {
            vec![Scope::Personal, Scope::Work]
        } else {
            asked
                .iter()
                .filter_map(|s| s.as_str().and_then(Scope::parse))
                .filter(|s| *s != Scope::Cui)
                .collect()
        };
        if scopes.is_empty() {
            return no("Select Personal and/or Work to export. CUI uses the CUI archive.");
        }
        let exported = (|| -> Result<Object, String> {
            let graph = self
                .store
                .read(Which::Main, key)
                .map_err(|e| e.to_string())?;
            let build = build_vault(&graph, &scopes, &now_iso());
            if build.summary.entities == 0 {
                return Err("Nothing to export in the selected compartment(s) yet.".to_owned());
            }
            let bytes = write_files(&dest, &build.files)?;
            let event = export::export_event(&build.summary, None, &dest, string(body, "reviewer"));
            self.store
                .update(Which::Main, key, |graph| {
                    ops::record_export(graph, event);
                    Ok::<_, Error>(())
                })
                .map_err(|e| e.to_string())?;
            self.audit(
                AuditEvent::VaultExported,
                &export::export_audit_fields(&build.summary, None),
            );
            Ok(summary_of(dest.clone(), &build.summary, bytes))
        })();
        exported.unwrap_or_else(no)
    }

    pub(super) fn export_archive(&self, body: &Object) -> Object {
        let Some(dest) = self.destination(body, &self.archive_folder) else {
            return no("Archive destination must be inside your home folder.");
        };
        if !self.prefs().is_ok_and(|p| p.enabled) {
            return no(OFF);
        }
        let keys = self.keys();
        let Some(key) = keys.cui.as_ref() else {
            return no(
                "Unlock the CUI store first (select the CUI compartment and enter its passphrase).",
            );
        };
        let exported = (|| -> Result<Object, String> {
            let graph = self
                .store
                .read(Which::Cui, key)
                .map_err(|e| e.to_string())?;
            if ops::scope_counts(&graph).cui == 0 {
                return Err("No CUI-compartment facts to archive.".to_owned());
            }
            let mut designation = match body.get("designation") {
                Some(Value::Object(o)) => o.clone(),
                _ => Object::new(),
            };
            let reviewer = string(body, "reviewer");
            if let Some(reviewer) = reviewer {
                designation.set("reviewer", reviewer.clone());
            }
            let designation = Designation::from_json(&designation)
                .ok_or_else(|| "Malformed CUI designation.".to_owned())?;
            let archive = build_cui_archive(&graph, &now_iso(), &designation);
            let summary = &archive.build.summary;
            let manifest = archive.manifest_sha256.as_str();
            let bytes = write_files(&dest, &archive.build.files)?;
            let event = export::export_event(
                summary,
                Some(manifest),
                &dest,
                designation.reviewer.as_ref(),
            );
            self.store
                .update(Which::Cui, key, |graph| {
                    ops::record_export(graph, event);
                    Ok::<_, Error>(())
                })
                .map_err(|e| e.to_string())?;
            self.audit(
                AuditEvent::CuiArchived,
                &export::export_audit_fields(summary, Some(manifest)),
            );
            Ok(summary_of(dest.clone(), summary, bytes).with("manifestSha256", manifest))
        })();
        exported.unwrap_or_else(no)
    }

    /// The export trail of the unlocked stores, or `null` while the main one is locked.
    pub(super) fn exports(&self) -> Result<Value, Outcome> {
        let keys = self.keys();
        let read = |which, key| self.store.read(which, key).map_err(|e| Outcome::failed(&e));
        let Some(key) = keys.main.as_ref() else {
            return Ok(Value::Null);
        };
        let main = read(Which::Main, key)?;
        let cui = keys
            .cui
            .as_ref()
            .map(|key| read(Which::Cui, key))
            .transpose()?;
        let log = ops::export_log(&main, cui.as_ref())
            .into_iter()
            .map(|e| Value::Object(e.0.clone()))
            .collect();
        Ok(Value::Array(log))
    }

    /// Moves the CUI facts that still lie in the main store into their own: written there first, removed after.
    pub(super) fn migrate(&self) -> Object {
        if !self.prefs().is_ok_and(|p| p.enabled) {
            return no(OFF);
        }
        let keys = self.keys();
        let Some(main) = keys.main.as_ref() else {
            return no("Unlock your main store first.");
        };
        let Some(cui) = keys.cui.as_ref() else {
            return no("Unlock the CUI store first (select CUI and enter its passphrase).");
        };
        let moved = (|| -> Result<(usize, usize), Fail> {
            let sub = ops::cui_subgraph(&self.store.read(Which::Main, main)?);
            if sub.facts.is_empty() {
                return Ok((0, 0));
            }
            self.store.update(Which::Cui, cui, |graph| {
                ops::receive_cui(graph, &sub)
                    .map_err(|_| Fail::Said("the CUI store did not take the facts"))
            })?;
            self.store.update(Which::Main, main, |graph| {
                ops::remove_cui(graph);
                Ok::<_, Fail>(())
            })?;
            Ok((sub.facts.len(), sub.entity_count()))
        })();
        match moved {
            Ok((facts, entities)) => {
                if facts > 0 {
                    self.audit(
                        AuditEvent::CuiMigrated,
                        &Object::new()
                            .with("facts", count(facts))
                            .with("entities", count(entities)),
                    );
                }
                yes()
                    .with("moved", count(facts))
                    .with("entities", count(entities))
            }
            Err(e) => no(e.to_string()),
        }
    }

    /// Deletes the CUI store for good.
    pub(super) fn destroy(&self) -> Object {
        if !self.prefs().is_ok_and(|p| p.enabled) {
            return no(OFF);
        }
        let existed = self.store.configured(Which::Cui);
        let mut keys = self.keys();
        let facts = keys
            .cui
            .as_ref()
            .and_then(|key| self.store.read(Which::Cui, key).ok())
            .map(|graph| count(ops::scope_counts(&graph).cui));
        self.drop_cui(&mut keys);
        // Also without a store file: an unfinished write may have left a copy.
        if let Err(e) = self.store.destroy_cui() {
            return no(e.to_string());
        }
        self.audit(
            AuditEvent::CuiDestroyed,
            &Object::new()
                .with("existed", existed)
                .with("facts", facts.clone().unwrap_or(Value::Null)),
        );
        let mut out = yes().with("destroyed", existed);
        if let Some(facts) = facts {
            out.set("facts", facts);
        }
        out
    }
}
