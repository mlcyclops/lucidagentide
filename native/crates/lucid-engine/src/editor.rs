// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `editor`: the code editor's read and gated save, as `desktop/editor.ts` does. A save is scanned first and
//! a scan that cannot be had refuses it. Both paths stay inside the home folder, by name as there. The group has no
//! state files.

use std::collections::HashMap;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use hyper::StatusCode;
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
        let content = String::from_utf8_lossy(&bytes);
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
        // A file that changed since the editor opened it, or one it never opened, is not replaced without a yes. One
        // that cannot be read is not checked.
        if !truthy(body.get("overwrite")) {
            let base = js_string(body.get("baseSha").filter(|v| !v.is_null()));
            let why = if base.is_empty() {
                "A file already exists there."
            } else {
                "This file changed on disk since you opened it."
            };
            match read_bytes(&path, COMPARED) {
                Ok(on_disk) => {
                    let current = sha256(&String::from_utf8_lossy(&on_disk));
                    if base != current {
                        return json!({ "ok": false, "conflict": true, "error": why, "currentSha": current });
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::FileTooLarge => {
                    return json!({ "ok": false, "conflict": true, "error": why });
                }
                Err(_) => {}
            }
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
        let written = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&path, &content));
        match written {
            Ok(()) => json!({
                "ok": true,
                "path": path.to_string_lossy(),
                "mtime": mtime(&path),
                "sha256": sha256(&content),
            }),
            Err(e) => refused(&e.to_string()),
        }
    }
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
