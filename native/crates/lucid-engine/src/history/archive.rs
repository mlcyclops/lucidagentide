// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Putting sessions away and removing them, as `archiveSession`, `deleteSession`, `autoArchive` and `archivePolicy` of
//! `desktop/sessions.ts` do. Which sessions are held is the TypeScript engine's to say: the caller passes them in.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use super::index::{Index, archive_root, within};
use super::restore::{folder_inside, move_no_replace, refusal};

const NOT_FOUND: &str = "session not found";
const OTHER_WORKSPACE: &str = "session belongs to another workspace";
const LEADS_OUT: &str = "its folder leads out of the sessions folder";

/// `ArchivePolicy`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Policy {
    pub(super) auto: bool,
    days: f64,
    spoke_days: f64,
}

impl Policy {
    /// A stored or posted policy, clamped: whole days, 1 to 3650; anything malformed takes the default.
    pub(super) fn of(value: Option<&Value>) -> Self {
        let field = |name: &str| value.and_then(Value::as_object).and_then(|o| o.get(name));
        let day = |name, other: f64| {
            field(name)
                .and_then(Value::as_f64)
                .map_or(other, |x| (x + 0.5).floor().clamp(1.0, 3650.0))
        };
        Self {
            auto: field("auto") == Some(&Value::Bool(true)),
            days: day("days", 30.0),
            spoke_days: day("spokeDays", 7.0),
        }
    }

    pub(super) fn value(self) -> Value {
        json!({
            "auto": self.auto,
            "days": crate::local::number(self.days),
            "spokeDays": crate::local::number(self.spoke_days),
        })
    }
}

/// What one pass did.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct Run {
    pub(super) candidates: u64,
    pub(super) archived: u64,
    pub(super) skipped: u64,
}

/// Folders as `deleteSession` and `archiveSession` compare them.
fn plain(path: &str) -> String {
    path.replace('\\', "/").trim_end_matches('/').to_lowercase()
}

/// `{ ok: false, error }`.
fn refused(error: &str) -> Value {
    json!({ "ok": false, "error": error })
}

/// The transcript of `id` under `root`, and whether its folder is `cwd` (a session that names none is anyone's).
fn found(index: &Index, root: &Path, id: &str) -> Option<PathBuf> {
    if id.is_empty() {
        return None;
    }
    index.find(id, root)
}

fn elsewhere(index: &Index, root: &Path, path: &Path, cwd: &str) -> bool {
    let scwd = index
        .scan(root)
        .iter()
        .find(|t| t.path == path)
        .map(|t| t.parsed.scwd.clone())
        .unwrap_or_default();
    !scwd.is_empty() && plain(&scwd) != plain(cwd)
}

/// Moves the transcript at `from`, under `root`, to the same place under `to_root`.
fn moved(root: &Path, to_root: &Path, from: &Path) -> Result<(), String> {
    let below = from.strip_prefix(root).map_err(|_| LEADS_OUT.to_owned())?;
    let to = to_root.join(below);
    // Reading follows links; moving does not take a file from outside.
    let inside = to
        .parent()
        .map_or(Ok(false), |dir| {
            fs::create_dir_all(to_root).and_then(|()| folder_inside(to_root, dir))
        })
        .map_err(|e| refusal(&e))?;
    if !inside || !within(root, from) {
        return Err(LEADS_OUT.to_owned());
    }
    move_no_replace(from, &to).map_err(|e| refusal(&e))
}

/// `archiveSession(id, { cwd })`.
pub(super) fn archive(index: &Index, root: &Path, id: &str, cwd: &str) -> Value {
    let archive = archive_root(root);
    let Some(from) = found(index, root, id) else {
        return if found(index, &archive, id).is_some() {
            json!({ "ok": true })
        } else {
            refused(NOT_FOUND)
        };
    };
    if elsewhere(index, root, &from, cwd) {
        return refused(OTHER_WORKSPACE);
    }
    match moved(root, &archive, &from) {
        Ok(()) => json!({ "ok": true }),
        Err(why) => refused(&why),
    }
}

/// `deleteSession(id, cwd)`: from the sessions folder or from the archive.
pub(super) fn delete(index: &Index, root: &Path, id: &str, cwd: &str) -> Value {
    let archive = archive_root(root);
    let at = found(index, root, id)
        .map(|p| (root, p))
        .or_else(|| found(index, &archive, id).map(|p| (archive.as_path(), p)));
    let Some((under, path)) = at else {
        return refused(NOT_FOUND);
    };
    if elsewhere(index, under, &path, cwd) {
        return refused(OTHER_WORKSPACE);
    }
    if !within(under, &path) {
        return refused(LEADS_OUT);
    }
    match fs::remove_file(&path) {
        Ok(()) => json!({ "ok": true }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({ "ok": true }),
        Err(e) => refused(&e.to_string()),
    }
}

/// `deleteSteps(id)`: the activity recorded beside a session goes with it. `dir` is where those files are.
pub(super) fn delete_steps(dir: &Path, id: &str) {
    if id.trim().is_empty() {
        return;
    }
    // The id names a file: nothing of it may name a folder. One UTF-16 unit is one character there.
    let safe: String = id
        .encode_utf16()
        .map(|u| {
            char::from_u32(u32::from(u))
                .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
                .unwrap_or('_')
        })
        .take(120)
        .collect();
    if safe.bytes().all(|b| matches!(b, b'.' | b'_' | b'-')) {
        return;
    }
    let _ = fs::remove_file(dir.join(format!("{safe}.jsonl")));
}

/// Whether a pass moves what is old or only counts it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Pass {
    DryRun,
    Move,
}

/// `autoArchive`: every session of every folder that is older than its rule. `keep` are the held sessions, which are
/// never moved, `spokes` those an agent ran.
pub(super) fn pass(
    index: &Index,
    root: &Path,
    policy: Policy,
    keep: &HashSet<String>,
    spokes: &HashSet<String>,
    now_ms: f64,
    how: Pass,
) -> Run {
    let mut run = Run::default();
    let archive = archive_root(root);
    for file in index.scan(root) {
        if file.unreadable {
            continue;
        }
        let meta = file.parsed.meta.as_ref();
        let id = meta.map_or(file.parsed.record_id.as_str(), |m| m.id.as_str());
        if keep.contains(id) {
            continue;
        }
        let days = if meta.is_none() || spokes.contains(id) {
            policy.spoke_days
        } else {
            policy.days
        };
        if now_ms - file.mtime_ms < days * 86_400_000.0 {
            continue;
        }
        run.candidates += 1;
        if how == Pass::DryRun {
            continue;
        }
        if moved(root, &archive, &file.path).is_ok() {
            run.archived += 1;
        } else {
            run.skipped += 1;
        }
    }
    run
}

impl Run {
    /// The run as the panel reads it, with when it was.
    pub(super) fn value(self, at: Option<u64>) -> Value {
        let mut out = Map::new();
        if let Some(at) = at {
            out.insert("at".to_owned(), at.into());
        }
        out.insert("candidates".to_owned(), self.candidates.into());
        out.insert("archived".to_owned(), self.archived.into());
        out.insert("skipped".to_owned(), self.skipped.into());
        Value::Object(out)
    }
}
