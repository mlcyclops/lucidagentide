// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Which session an engine talked to last, for the next one to offer after a crash (port of the
//! first part of `desktop/engine_recovery.ts`, ADR-0385).

use std::path::Path;

use lucid_base::atomic_file::write_atomic;
use serde_json::json;

const MAX_ID: usize = 128;
const MAX_CWD: usize = 4096;

/// The session, as the file holds it.
#[derive(Debug, Clone, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "the fields of the file")]
pub struct LastSession {
    /// omp's id.
    pub session: String,
    /// The folder it works in.
    pub cwd: String,
    /// When it was opened, epoch ms.
    pub at: f64,
    /// The engine that had it ended its agent, so that the other engine goes on with it in this mode of the composer.
    pub handed_over: Option<String>,
}

/// Whether `id` may name a session: it addresses files, so no separators, spaces or `..`.
pub fn is_session_id(id: &str) -> bool {
    id.len() <= MAX_ID
        && id.starts_with(|c: char| c.is_ascii_alphanumeric())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        && !id.contains("..")
}

/// The record in `path`; None when it is missing or not one.
pub fn read_last_session(path: &Path) -> Option<LastSession> {
    let value = lucid_base::json::parse(&std::fs::read_to_string(path).ok()?).ok()?;
    let found = LastSession {
        session: value["sessionId"].as_str()?.to_owned(),
        cwd: value["cwd"].as_str()?.to_owned(),
        at: value["at"].as_f64()?,
        handed_over: value["handedOver"].as_str().map(str::to_owned),
    };
    (is_session_id(&found.session) && crate::util::len_utf16(&found.cwd) <= MAX_CWD)
        .then_some(found)
}

/// Replace the record. False when it could not be kept; a chat goes on without.
pub fn write_last_session(path: &Path, last: &LastSession) -> bool {
    if !is_session_id(&last.session) {
        return false;
    }
    if let Some(dir) = path.parent()
        && std::fs::create_dir_all(dir).is_err()
    {
        return false;
    }
    let mut record = json!({ "sessionId": last.session, "cwd": last.cwd, "at": last.at });
    if let Some(mode) = &last.handed_over {
        record["handedOver"] = json!(mode);
    }
    write_atomic(path, record.to_string().as_bytes()).is_ok()
}
