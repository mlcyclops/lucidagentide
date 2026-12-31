// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Session history export and import (`desktop/session_transfer.ts`). Both are gated by the Unicode scanner and
//! fail closed: a finding keeps that session out, and without a scanner nothing is exported or imported. An import
//! writes new transcripts only, in the current project's session folder, and marks each as untrusted.

use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Write as _};
use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

use serde_json::{Value, json};

use super::index::Index;
use super::list::{self, Folder, Place};
use super::portable::{
    self, HISTORY_FORMAT, MAX_HISTORY_BYTES, Picked, Pictures, Sanitizer, Style, content_allowlist,
    millis, session_of, sha256, texts, write,
};
use super::restore::folder_inside;
use super::text::{IMPORTED_SESSION_TYPE, Kind};

/// Text handed to the scanner per call; a longer one is cut with an overlap so no sequence spans a cut unseen.
pub(super) const SCAN_CHUNK: usize = 256 * 1024;
pub(super) const SCAN_OVERLAP: usize = 64;

/// What the scanner said of one chunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Verdict {
    Clean,
    Findings { reason: String, count: usize },
    Unavailable { reason: String },
}

/// A block for the Security panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Blocked {
    pub(super) tool: &'static str,
    pub(super) severity: &'static str,
    pub(super) findings: String,
    pub(super) reason: String,
    pub(super) session_id: Option<String>,
}

/// The scanner and the Security panel.
pub(super) struct Gate<'a> {
    pub(super) scan: &'a dyn Fn(&str) -> Verdict,
    pub(super) record: &'a dyn Fn(&Blocked),
}

/// Scans `texts` in bounded chunks and stops at the first that is not clean. At least one call is made, so that a
/// scanner that is gone refuses an empty session too.
pub(super) fn scan_texts<S: AsRef<str>>(texts: &[S], gate: &Gate<'_>) -> Verdict {
    let mut chunks: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut held = 0;
    for text in texts.iter().map(AsRef::as_ref).filter(|t| !t.is_empty()) {
        let text = portable::unmarked(text);
        let length = text.encode_utf16().count();
        if length > SCAN_CHUNK {
            if !current.is_empty() {
                chunks.push(std::mem::take(&mut current));
                held = 0;
            }
            let mut start = 0;
            while start < text.len() {
                let end =
                    start + lucid_session::util::slice_utf16(&text[start..], SCAN_CHUNK).len();
                let from = text[..start]
                    .char_indices()
                    .rev()
                    .nth(SCAN_OVERLAP - 1)
                    .map_or(0, |(at, _)| at);
                chunks.push(text[from..end].to_owned());
                start = end;
            }
            continue;
        }
        if !current.is_empty() && held + length + 1 > SCAN_CHUNK {
            chunks.push(std::mem::take(&mut current));
            held = 0;
        }
        if !current.is_empty() {
            current.push('\n');
            held += 1;
        }
        current.push_str(&text);
        held += length;
    }
    if !current.is_empty() || chunks.is_empty() {
        chunks.push(current);
    }
    chunks
        .iter()
        .map(|c| (gate.scan)(c))
        .find(|v| *v != Verdict::Clean)
        .unwrap_or(Verdict::Clean)
}

/// Which chat sessions of a folder are wanted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Chats {
    /// Those that can be read.
    Readable,
    /// Also the damaged and unreadable ones, so that an export can name them.
    All,
}

/// Every chat session of the folder, archived ones included, in the order listed, each once.
pub(super) fn chat_ids(index: &Index, root: &Path, folder: &Folder, which: Chats) -> Vec<String> {
    let active = index.scan(root);
    let archive = index.scan(&super::index::archive_root(root));
    let mut seen = HashSet::new();
    list::rows(&active, folder, Place::Sessions)
        .iter()
        .chain(&list::rows(&archive, folder, Place::Archive))
        .filter(|r| r.kind == Kind::Chat)
        .filter(|r| which == Chats::All || !(r.damaged || r.unreadable))
        .filter(|r| seen.insert(r.id))
        .map(|r| r.id.to_owned())
        .collect()
}

/// What an export is asked for.
pub(super) struct Export<'a> {
    pub(super) ids: &'a [String],
    /// `{ kind }` or `{ kind: "lane", lane }`, the lane's name not yet sanitized.
    pub(super) kind: &'a str,
    pub(super) lane: Option<&'a str>,
    pub(super) marking: &'a str,
    pub(super) include_images: bool,
    /// A project export leaves extraction and Ask Lucid throwaways out.
    pub(super) skip_throwaways: bool,
    /// The one clock of the file: the same sessions and time give the same bytes.
    pub(super) created_at: &'a str,
    pub(super) app_version: &'a str,
    /// The project folder's name, never a path.
    pub(super) project: &'a str,
}

/// The order of JavaScript's `<` on strings.
fn utf16_order(a: &str, b: &str) -> std::cmp::Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

fn file_name(project: &str, created_at: &str) -> String {
    let mut slug = String::new();
    let mut replaced = false;
    for c in project.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
            slug.push(c);
            replaced = false;
        } else if !replaced {
            slug.push('-');
            replaced = true;
        }
    }
    let slug = slug.trim_matches(['-', '.']);
    let slug = &slug[..slug.len().min(60)];
    let slug = if slug.is_empty() { "project" } else { slug };
    let day = created_at.get(..10).unwrap_or(created_at);
    format!("{slug}-{day}.lucidhistory.json")
}

fn refused(stage: &str, error: &str, blocked: usize, report: &[Value]) -> Value {
    json!({ "ok": false, "stage": stage, "error": error, "exported": 0, "blocked": blocked, "report": report })
}

/// The report's row of one session.
fn row(id: &str, title: &str, status: &str, reason: Option<&str>) -> Value {
    let mut row = json!({ "id": id, "title": title, "status": status });
    if let Some(reason) = reason {
        row["reason"] = reason.into();
    }
    row
}

/// What became of one transcript of an export: its id, its row, and the session when it goes into the file.
struct Taken {
    id: String,
    row: Value,
    session: Option<Value>,
}

/// Reads and scans one transcript. `Ok(None)` for one already in the file; `Err` with the reason the scanner is gone.
fn take(
    id: &str,
    content: &str,
    ask: &Export<'_>,
    picked: &BTreeMap<String, Value>,
    f: &Sanitizer,
    gate: &Gate<'_>,
) -> Result<Option<Taken>, String> {
    let skipped = |id: &str, title: &str, why: &str| {
        Ok(Some(Taken {
            id: id.to_owned(),
            row: row(id, title, "skipped", Some(why)),
            session: None,
        }))
    };
    let pictures = Pictures::from(ask.include_images);
    let Some(Picked {
        session,
        throwaway,
        cut,
    }) = session_of(content, id, pictures, f)
    else {
        return skipped(id, "", "no messages");
    };
    let own = session["id"].as_str().unwrap_or_default().to_owned();
    let title = session["title"].as_str().unwrap_or_default().to_owned();
    if ask.skip_throwaways && throwaway {
        return skipped(&own, &title, "a throwaway session");
    }
    if !portable::is_session_id(&own) {
        let cut = lucid_session::util::slice_utf16(&own, 64);
        return skipped(cut, &title, "its id is not a portable file name");
    }
    if picked.contains_key(&own) {
        return Ok(None);
    }
    let (row, session) = match scan_texts(&texts(&session), gate) {
        Verdict::Unavailable { reason } => return Err(reason),
        Verdict::Findings { reason, count } => {
            (gate.record)(&Blocked {
                tool: "session_export",
                severity: "high",
                findings: count.to_string(),
                reason: format!("History export blocked session {own}: {reason}"),
                session_id: Some(own.clone()),
            });
            let why = format!("hidden or deceptive characters ({reason})");
            (row(&own, &title, "blocked", Some(&why)), None)
        }
        Verdict::Clean => {
            let why = cut.then_some("in the file, with a value nested too deeply replaced");
            (row(&own, &title, "exported", why), Some(session))
        }
    };
    Ok(Some(Taken {
        id: own,
        row,
        session,
    }))
}

/// The file of `sessions`, which are in the order of their ids: its text, the payload hash and the project's name.
fn history_file(
    ask: &Export<'_>,
    marking: &str,
    created_at: &str,
    sessions: Vec<Value>,
    f: &Sanitizer,
) -> (String, String, String) {
    let listed: Vec<Value> = sessions
        .iter()
        .map(|s| {
            let messages = s["messages"].as_array().map_or(0, Vec::len);
            json!({ "id": s["id"], "sha256": sha256(&write(s, portable::CANONICAL)), "messages": messages })
        })
        .collect();
    let scope = ask.lane.map_or_else(
        || json!({ "kind": ask.kind }),
        |lane| json!({ "kind": ask.kind, "lane": f.apply(lane) }),
    );
    let project = f.apply(ask.project);
    let project = if project.is_empty() {
        "project".to_owned()
    } else {
        project
    };
    let count = sessions.len();
    let sessions = Value::Array(sessions);
    let payload = sha256(&write(&sessions, portable::CANONICAL));
    let manifest = json!({
        "marking": marking,
        "created_at": created_at,
        "app": "LUCID Agent IDE",
        "app_version": f.apply(ask.app_version),
        "project": project,
        "scope": scope,
        "include_images": ask.include_images,
        "content": content_allowlist(Pictures::from(ask.include_images)),
        "session_count": count,
        "sessions": listed,
        "payload_sha256": payload,
    });
    let file = json!({ "format": HISTORY_FORMAT, "manifest": manifest, "sessions": sessions });
    let style = Style {
        indented: true,
        ..portable::CANONICAL
    };
    let mut file = write(&file, style);
    file.push('\n');
    (file, payload, project)
}

/// `exportHistory` over the files of `ids` in `root`.
pub(super) fn export(
    index: &Index,
    root: &Path,
    ask: &Export<'_>,
    f: &Sanitizer,
    gate: &Gate<'_>,
) -> Value {
    let marking = lucid_session::util::js_trim(ask.marking);
    if !portable::valid_marking(marking) {
        let error = "The marking must be one line of plain ASCII, at most 200 characters.";
        return refused("marking", error, 0, &[]);
    }
    let created_at = portable::iso(&Value::from(ask.created_at), "1970-01-01T00:00:00.000Z");
    let mut report: Vec<(String, Value)> = Vec::new();
    let mut picked: BTreeMap<String, Value> = BTreeMap::new();
    let rows =
        |report: Vec<(String, Value)>| report.into_iter().map(|(_, r)| r).collect::<Vec<_>>();
    let mut asked = HashSet::new();
    // One look at the folders for all ids.
    let found = list::files_of(index, root, ask.ids);
    for (id, file) in ask.ids.iter().zip(found) {
        if !asked.insert(id.as_str()) {
            continue;
        }
        let Some(file) = file else { continue };
        let title = file.parsed.meta.as_ref().map_or("", |m| &m.title);
        let mut left_out =
            |why| report.push((id.clone(), row(id, &f.apply(title), "left_out", Some(why))));
        let content = match fs::read(&file.path) {
            Ok(content) => content,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(_) => {
                left_out("the file can't be read right now");
                continue;
            }
        };
        if file.parsed.damaged && !file.unreadable {
            left_out("damaged session file");
            continue;
        }
        let content = String::from_utf8_lossy(&content);
        match take(id, &content, ask, &picked, f, gate) {
            Ok(None) => {}
            Ok(Some(taken)) => {
                if let Some(session) = taken.session {
                    picked.insert(taken.id.clone(), session);
                }
                report.push((taken.id, taken.row));
            }
            Err(reason) => {
                (gate.record)(&Blocked {
                    tool: "session_export",
                    severity: "high",
                    findings: "scanner-unavailable".to_owned(),
                    reason: "History export stopped: scanner unavailable".to_owned(),
                    session_id: None,
                });
                let error = format!("Nothing was exported: scanner unavailable: {reason}");
                return refused("scanner", &error, 0, &rows(report));
            }
        }
    }
    let blocked = report
        .iter()
        .filter(|(_, r)| r["status"] == "blocked")
        .count();
    report.sort_by(|a, b| utf16_order(&a.0, &b.0));
    let report = rows(report);
    if picked.is_empty() {
        let error = if blocked == 0 {
            "Nothing to export: no session with messages in that scope."
        } else {
            "Nothing was exported: every session was blocked by the scanner."
        };
        return refused("empty", error, blocked, &report);
    }
    let count = picked.len();
    // Every id is ASCII, so the order of the map is the order of the file.
    let sessions = picked.into_values().collect();
    let (file, payload, project) = history_file(ask, marking, &created_at, sessions, f);
    if file.len() > MAX_HISTORY_BYTES {
        let error = "The history is larger than 64 MB. Export fewer sessions (one agent at a time), or leave images out.";
        return refused("size", error, blocked, &report);
    }
    json!({
        "ok": true,
        "stage": "ok",
        "file": file,
        "filename": file_name(&project, &created_at),
        "payloadSha256": payload,
        "exported": count,
        "blocked": blocked,
        "report": report,
    })
}

/// Where an import writes.
pub(super) struct Import<'a> {
    /// The current project folder: imported sessions belong to it.
    pub(super) cwd: &'a str,
    /// The name omp gives its sessions folder ([`list::omp_session_dir_name`]).
    pub(super) dir_name: &'a str,
    pub(super) imported_at: &'a str,
}

/// The history hash of a transcript already on disk: the one its import marker recorded, else the hash an export
/// of it on this machine would carry.
fn existing_sha(content: &str, id: &str, pictures: Pictures, f: &Sanitizer) -> Option<String> {
    let marked = content
        .split('\n')
        .filter(|l| l.contains(IMPORTED_SESSION_TYPE))
        .filter_map(portable::parse)
        .find_map(|row| {
            (row["type"] == "custom" && row["customType"] == IMPORTED_SESSION_TYPE)
                .then(|| row["data"]["session_sha256"].as_str().map(str::to_owned))
                .flatten()
        });
    marked.or_else(|| {
        let picked = session_of(content, id, pictures, f)?;
        Some(sha256(&write(&picked.session, portable::CANONICAL)))
    })
}

/// Runs `write` on a new file at `path`, never one that is there. A file that could not be finished is removed.
pub(super) fn write_or_remove(
    path: &Path,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<File> {
    let mut file = File::options().write(true).create_new(true).open(path)?;
    match write(&mut file) {
        Ok(()) => Ok(file),
        Err(e) => {
            // Closed first: Windows removes no open file.
            drop(file);
            let _ = fs::remove_file(path);
            Err(e)
        }
    }
}

/// Writes a new file under `root`, never over one, dated `mtime_ms`.
fn write_new(root: &Path, dir: &Path, name: &str, content: &str, mtime_ms: f64) -> io::Result<()> {
    if !folder_inside(root, dir)? {
        return Err(io::Error::other(
            "its folder leads out of the sessions folder",
        ));
    }
    let file = write_or_remove(&dir.join(name), |file| file.write_all(content.as_bytes()))?;
    // Whole milliseconds, as the file says them; before 1970 is a date too.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::as_conversions,
        reason = "a checked date, far inside the range"
    )]
    let ms = mtime_ms as i64;
    let since = Duration::from_millis(ms.unsigned_abs());
    let at = if ms < 0 {
        UNIX_EPOCH.checked_sub(since)
    } else {
        UNIX_EPOCH.checked_add(since)
    };
    if let Some(at) = at {
        // The import time stands if this fails.
        let _ = file.set_modified(at);
    }
    Ok(())
}

/// Records a block of an import.
fn record_import(
    gate: &Gate<'_>,
    severity: &'static str,
    findings: &str,
    reason: String,
    session: Option<&str>,
) {
    (gate.record)(&Blocked {
        tool: "session_import",
        severity,
        findings: findings.to_owned(),
        reason,
        session_id: session.map(str::to_owned),
    });
}

/// A file that was taken in: checked in order of size, bytes, form and hashes. `Err` holds the stage and why.
fn checked(text: &str, gate: &Gate<'_>) -> Result<Value, (&'static str, String)> {
    if text.len() > MAX_HISTORY_BYTES {
        let error = "The file is larger than 64 MB, the most a history file holds.";
        return Err(("size", error.to_owned()));
    }
    if !text
        .bytes()
        .all(|b| b == b'\n' || (b' '..=b'~').contains(&b))
    {
        let carriage = text.contains('\r');
        let findings = if carriage {
            "carriage-return"
        } else {
            "non-ascii"
        };
        let reason =
            "History import refused: the file holds bytes other than printable ASCII and LF";
        record_import(gate, "medium", findings, reason.to_owned(), None);
        let error = if carriage {
            "The file's line endings were changed (CR found). A history file holds only printable ASCII and LF; use the file exactly as exported."
        } else {
            "The file holds characters other than printable ASCII and LF, so it was not written by a LUCID export or was changed after."
        };
        return Err(("ascii", error.to_owned()));
    }
    let Some(raw) = portable::parse(text) else {
        return Err(("parse", "The file is not valid JSON.".to_owned()));
    };
    portable::check_file(&raw).map_err(|why| ("format", format!("Not imported: {why}.")))?;
    Ok(raw)
}

/// Whether every session and the whole payload are what the manifest hashed.
fn unchanged(
    sessions: &Value,
    listed: &[Value],
    payload: &Value,
    gate: &Gate<'_>,
) -> Result<(), String> {
    for (s, e) in sessions.as_array().into_iter().flatten().zip(listed) {
        let id = s["id"].as_str().unwrap_or_default();
        let count = s["messages"].as_array().map_or(0, Vec::len);
        let same_count = e["messages"].as_f64() == u32::try_from(count).ok().map(f64::from);
        if e["id"] != s["id"]
            || !same_count
            || e["sha256"] != sha256(&write(s, portable::CANONICAL))
        {
            let reason =
                format!("History import refused: session {id} does not match its manifest hash");
            record_import(gate, "high", "integrity", reason, Some(id));
            return Err(format!(
                "Session {id} does not match the hash in the manifest: the file was changed after it was exported."
            ));
        }
    }
    if *payload != sha256(&write(sessions, portable::CANONICAL)) {
        let reason = "History import refused: the payload hash does not match".to_owned();
        record_import(gate, "high", "integrity", reason, None);
        let error = "The sessions do not match the payload hash in the manifest: the file was changed after it was exported.";
        return Err(error.to_owned());
    }
    Ok(())
}

/// Scans what the manifest says in free text; it goes into the answer and every imported transcript.
fn scanned_manifest(manifest: &Value, gate: &Gate<'_>) -> Result<(), String> {
    let said = ["project", "app", "app_version"];
    let said = said.map(|field| manifest[field].as_str().unwrap_or_default());
    match scan_texts(&said, gate) {
        Verdict::Clean => Ok(()),
        Verdict::Unavailable { reason } => {
            let told = "History import stopped: scanner unavailable".to_owned();
            record_import(gate, "high", "scanner-unavailable", told, None);
            Err(format!(
                "Nothing was imported: scanner unavailable: {reason}"
            ))
        }
        Verdict::Findings { reason, count } => {
            let told = format!("History import refused the manifest: {reason}");
            record_import(gate, "high", &count.to_string(), told, None);
            Err(format!(
                "Nothing was imported: hidden or deceptive characters in the manifest ({reason})."
            ))
        }
    }
}

/// The sessions of a checked file, sorted by the scanner.
struct Scanned<'a> {
    clean: Vec<(&'a Value, &'a Value)>,
    blocked: Vec<Value>,
}

/// Scans every session before any is written. `Err` with what was blocked so far and why the scanner is gone.
fn scanned<'a>(
    sessions: &'a [Value],
    listed: &'a [Value],
    gate: &Gate<'_>,
) -> Result<Scanned<'a>, (Vec<Value>, String)> {
    let mut out = Scanned {
        clean: Vec::new(),
        blocked: Vec::new(),
    };
    for (s, e) in sessions.iter().zip(listed) {
        let id = s["id"].as_str().unwrap_or_default();
        match scan_texts(&texts(s), gate) {
            Verdict::Unavailable { reason } => {
                let told = "History import stopped: scanner unavailable".to_owned();
                record_import(gate, "high", "scanner-unavailable", told, None);
                return Err((out.blocked, reason));
            }
            Verdict::Findings { reason, count } => {
                let told = format!("History import quarantined session {id}: {reason}");
                record_import(gate, "high", &count.to_string(), told, Some(id));
                let why = format!("hidden or deceptive characters ({reason})");
                out.blocked.push(json!({ "id": id, "reason": why }));
            }
            Verdict::Clean => out.clean.push((s, &e["sha256"])),
        }
    }
    Ok(out)
}

/// `importHistory`: checks the whole file, scans every session, then writes the clean ones.
pub(super) fn import(
    index: &Index,
    root: &Path,
    text: &str,
    to: &Import<'_>,
    f: &Sanitizer,
    gate: &Gate<'_>,
) -> Value {
    let mut out = json!({
        "ok": false, "stage": "size",
        "imported": [], "skipped": [], "conflicts": [], "blocked": [], "failed": [],
    });
    let refuse = |mut out: Value, stage: &str, error: String| {
        out["stage"] = stage.into();
        out["error"] = error.into();
        out
    };
    let raw = match checked(text, gate) {
        Ok(raw) => raw,
        Err((stage, error)) => return refuse(out, stage, error),
    };
    let manifest = &raw["manifest"];
    out["project"] = manifest["project"].clone();
    out["marking"] = manifest["marking"].clone();
    out["createdAt"] = manifest["created_at"].clone();
    let listed = manifest["sessions"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    if let Err(error) = unchanged(&raw["sessions"], listed, &manifest["payload_sha256"], gate) {
        return refuse(out, "integrity", error);
    }
    if let Err(error) = scanned_manifest(manifest, gate) {
        // What was refused is not handed on.
        if let Some(out) = out.as_object_mut() {
            out.remove("project");
        }
        return refuse(out, "scanner", error);
    }
    let sessions = raw["sessions"].as_array().map_or(&[][..], Vec::as_slice);
    let Scanned { clean, blocked } = match scanned(sessions, listed, gate) {
        Ok(scanned) => scanned,
        Err((blocked, reason)) => {
            out["blocked"] = blocked.into();
            let error = format!("Nothing was imported: scanner unavailable: {reason}");
            return refuse(out, "scanner", error);
        }
    };
    let pictures = Pictures::from(manifest["include_images"] == true);
    let dir = root.join(to.dir_name);
    let id_of = |s: &Value| s["id"].as_str().unwrap_or_default().to_owned();
    let ids: Vec<String> = clean.iter().map(|(s, _)| id_of(s)).collect();
    let present = list::files_of(index, root, &ids);
    let present = present.into_iter().map(|f| f.map(|f| f.path.clone()));
    let (mut imported, mut skipped, mut conflicts, mut failed) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for (((s, sha), id), existing) in clean.into_iter().zip(&ids).zip(present) {
        if let Some(existing) = existing {
            let have = fs::read(existing)
                .ok()
                .and_then(|b| existing_sha(&String::from_utf8_lossy(&b), id, pictures, f));
            let same = have.is_some_and(|h| *sha == h);
            if same { &mut skipped } else { &mut conflicts }.push(id.clone());
            continue;
        }
        let provenance = json!({
            "trust": "untrusted",
            "format": HISTORY_FORMAT,
            "project": manifest["project"],
            "marking": manifest["marking"],
            "exported_at": manifest["created_at"],
            "exported_by": manifest["app_version"],
            "payload_sha256": manifest["payload_sha256"],
            "session_sha256": sha,
            "imported_at": to.imported_at,
        });
        let last = s["messages"]
            .as_array()
            .and_then(|m| m.last())
            .map_or_else(|| millis(&s["created_at"]), |m| millis(&m["at"]));
        // Both parts were checked: a fixed time shape and a portable id.
        let stamp = s["created_at"]
            .as_str()
            .unwrap_or_default()
            .replace([':', '.'], "-");
        let name = format!("{stamp}_{id}.jsonl");
        match write_new(
            root,
            &dir,
            &name,
            &portable::to_jsonl(s, to.cwd, &provenance),
            last,
        ) {
            Ok(()) => imported.push(id.clone()),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => conflicts.push(id.clone()),
            Err(e) => {
                let why = e.to_string();
                failed.push(
                    json!({ "id": id, "reason": lucid_session::util::slice_utf16(&why, 240) }),
                );
            }
        }
    }
    out["ok"] = true.into();
    out["stage"] = "ok".into();
    out["imported"] = imported.into();
    out["skipped"] = skipped.into();
    out["conflicts"] = conflicts.into();
    out["blocked"] = blocked.into();
    out["failed"] = failed.into();
    out
}
