// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `editor`: the code editor's read and gated save, as `desktop/editor.ts` does. A save is scanned first and
//! a scan that cannot be had refuses it. Both paths stay inside the home folder, by name as there. The group has no
//! state files.

use std::collections::HashMap;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::UNIX_EPOCH;

use hyper::StatusCode;
use lucid_base::atomic_file::replace_file;
use lucid_base::path_guard::path_within;
use lucid_base::scanner_sidecar::{GatePolicy, Limits, Scanner, scan_and_decide};
use lucid_session::util::js_trim;
use lucid_workspace::fsread::read_bytes;
use serde_json::{Map, Value, json};
use sha2::{Digest as _, Sha256};

use crate::local::{Asked, Local, Outcome, body_json, js_string, number, truthy};

/// The editor is for source files.
const MAX_BYTES: u64 = 5_000_000;
/// The largest file on disk that a save compares with what the editor opened; a larger one is a conflict as it is.
const COMPARED: u64 = 32 * 1024 * 1024;

const UNSCANNED: &str = "The scanner is unavailable, so the save was blocked (fail-closed).";

/// The editor of one user.
pub struct Editor {
    home: String,
    scanner: Scanner,
    /// Held from the last look at a file to its change: two saves of what was opened once are not both free of a
    /// conflict.
    saving: Mutex<()>,
}

impl fmt::Debug for Editor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Editor").finish_non_exhaustive()
    }
}

impl Editor {
    /// `env` starts the scanner of the engine installed in `folder`. Nothing is started before the first save.
    #[must_use]
    pub fn new(home: &Path, folder: &Path, env: HashMap<String, String>) -> Self {
        Self {
            home: home.to_string_lossy().into_owned(),
            scanner: Scanner::new(env, folder.to_string_lossy(), Limits::default()),
            saving: Mutex::default(),
        }
    }

    /// The path a request names, when it is inside the home folder.
    fn safe(&self, body: &Map<String, Value>) -> Option<PathBuf> {
        let path = js_string(body.get("path"));
        path_within(&self.home, js_trim(&path)).map(PathBuf::from)
    }

    fn read(&self, body: &Map<String, Value>) -> Value {
        let Some(path) = self.safe(body) else {
            return refused("That file is outside your home folder.");
        };
        let bytes = match read_bytes(&path, MAX_BYTES) {
            Ok(bytes) => bytes,
            Err(e) => {
                return refused(match e.kind() {
                    io::ErrorKind::NotFound => "That file doesn't exist.",
                    io::ErrorKind::InvalidInput => "That path is not a file.",
                    io::ErrorKind::FileTooLarge => {
                        "That file is too large for the editor (> 5 MB)."
                    }
                    _ if path.is_dir() => "That path is not a file.",
                    _ => "Couldn't read that file.",
                });
            }
        };
        // Text read with stand-ins for its bytes would be saved with them.
        let Ok(content) = String::from_utf8(bytes) else {
            return refused(
                "This file is not UTF-8 text, so the editor does not open it: saving it would damage it.",
            );
        };
        json!({
            "ok": true,
            "path": path.to_string_lossy(),
            "content": content,
            "mtime": mtime(&path),
            "sha256": sha256(&content),
        })
    }

    fn save(&self, body: &Map<String, Value>) -> Value {
        let Some(path) = self.safe(body) else {
            return refused("Save location must be inside your home folder.");
        };
        let content = js_string(body.get("content"));
        if u64::try_from(content.len()).unwrap_or(u64::MAX) > MAX_BYTES {
            return refused("That file is too large to save from the editor.");
        }
        // Writing to a pipe or a device would wait for its other end.
        if std::fs::metadata(&path).is_ok_and(|m| !m.is_file() && !m.is_dir()) {
            return refused("That path is not a file.");
        }
        let overwrite = truthy(body.get("overwrite"));
        let base = js_string(body.get("baseSha").filter(|v| !v.is_null()));
        let clash = || (!overwrite).then(|| conflict_of(&path, &base)).flatten();
        if let Some(conflict) = clash() {
            return conflict;
        }
        let decision = scan_and_decide(&self.scanner, &content, &GatePolicy::default());
        if decision.block() {
            let reason = if decision.fail_closed() {
                UNSCANNED
            } else {
                decision.reason()
            };
            return json!({ "ok": false, "blocked": true, "reason": reason });
        }
        // Asked again directly before the file changes: the scan takes a moment, and others write too.
        let mut since = None;
        let saving = self.saving.lock().unwrap_or_else(PoisonError::into_inner);
        let written = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| {
                replace_file(&path, content.as_bytes(), || {
                    since = clash();
                    since.is_none()
                })
            });
        drop(saving);
        match written {
            Ok(written) => since.unwrap_or_else(|| {
                json!({
                    "ok": written,
                    "path": path.to_string_lossy(),
                    "mtime": mtime(&path),
                    "sha256": sha256(&content),
                })
            }),
            Err(e) => refused(&e.to_string()),
        }
    }
}

/// Why a save would replace something the user has not seen: the file on disk changed since the editor opened it, or a
/// save would land on a file the editor never opened. A file that is not there, or cannot be read, is no conflict.
fn conflict_of(path: &Path, base: &str) -> Option<Value> {
    let why = if base.is_empty() {
        "A file already exists there."
    } else {
        "This file changed on disk since you opened it."
    };
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    // A file too large to compare is a conflict as it is.
    if meta.len() > COMPARED {
        return Some(json!({ "ok": false, "conflict": true, "error": why }));
    }
    let current = sha256(&String::from_utf8_lossy(&read_bytes(path, COMPARED).ok()?));
    (base != current)
        .then(|| json!({ "ok": false, "conflict": true, "error": why, "currentSha": current }))
}

fn refused(why: &str) -> Value {
    json!({ "ok": false, "error": why })
}

/// `stat.mtimeMs`.
fn mtime(path: &Path) -> Value {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(Value::from(0), |d| number(d.as_secs_f64() * 1000.0))
}

fn sha256(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

impl Local for Editor {
    fn group(&self) -> &'static str {
        "editor"
    }

    fn answer(&self, asked: &Asked<'_>, body: &[u8]) -> Outcome {
        let body = match body_json(body) {
            Ok(Value::Object(map)) => map,
            Ok(Value::Null) => return Outcome::failed(&"the body is null"),
            Ok(_) => Map::new(),
            Err(refused) => return refused,
        };
        match (asked.method, asked.path) {
            ("POST", "/api/editor/file") => Outcome::data(&self.read(&body)),
            ("POST", "/api/editor/save") => Outcome::data(&self.save(&body)),
            _ => Outcome::error(StatusCode::NOT_FOUND, "not found"),
        }
    }
}
