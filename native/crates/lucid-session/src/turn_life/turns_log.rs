// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What was said, turn by turn, for the Logs view (port of `desktop/turns_log.ts`, ADR-0009).
//!
//! The file holds escaped text and the hash of the raw one, never the raw text. The event log gets
//! counts and hashes only. Nothing here can fail a turn.

use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use crate::session_steps::now_iso;
use crate::turn_recovery::snowflake_next;
use crate::util::len_utf16;

/// One finished turn.
#[derive(Debug, Clone, Copy)]
pub(super) struct Said<'a> {
    pub turn: &'a str,
    pub session: &'a str,
    pub user: &'a str,
    pub assistant: &'a str,
}

/// The two files, and the number of the next record.
#[derive(Debug)]
pub(super) struct TurnsLog {
    path: PathBuf,
    events: PathBuf,
    next: Option<u64>,
}

fn sha256(text: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(64);
    for byte in Sha256::digest(text.as_bytes()) {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// `isDangerousCodepoint` of `harness/export/safe_export.ts`.
fn hidden(c: char) -> bool {
    matches!(c,
        '\0'..='\u{8}' | '\u{b}'..='\u{1f}' | '\u{7f}'
        | '\u{200b}'..='\u{200f}' | '\u{2060}' | '\u{feff}' | '\u{180e}' | '\u{ad}'
        | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{61c}'
        | '\u{e0000}'..='\u{e007f}')
}

/// `escapeMarkdown` of `harness/export/safe_export.ts`.
pub(super) fn escape_markdown(text: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if hidden(c) {
            let _ = write!(out, "\\u{{{:x}}}", u32::from(c));
        } else {
            if "\\`*_{}[]()#+-!|<>".contains(c) {
                out.push('\\');
            }
            out.push(c);
        }
    }
    out
}

/// Every whole record of the file, oldest first.
fn records(path: &Path) -> impl Iterator<Item = Value> {
    let lines = File::open(path)
        .ok()
        .map(|f| BufReader::new(f).split(b'\n'));
    lines
        .into_iter()
        .flatten()
        .map_while(Result::ok)
        .filter_map(|line| lucid_base::json::from_slice(&line).ok())
}

/// Append whole lines. A line that a crash cut in the middle is ended first, so it spoils only itself.
fn append(path: &Path, lines: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut file = OpenOptions::new()
        .create(true)
        .read(true)
        .append(true)
        .open(path)?;
    let mut last = *b"\n";
    if file.seek(SeekFrom::End(0))? > 0 {
        file.seek(SeekFrom::End(-1))?;
        file.read_exact(&mut last)?;
    }
    let start = if last == *b"\n" { "" } else { "\n" };
    file.write_all(format!("{start}{lines}").as_bytes())
}

impl TurnsLog {
    pub(super) fn new(path: PathBuf, events: PathBuf) -> Self {
        Self {
            path,
            events,
            next: None,
        }
    }

    /// The last `limit` records, oldest first.
    pub(super) fn recent(&self, limit: usize) -> Vec<Value> {
        let limit = limit.max(1);
        let mut last = VecDeque::new();
        for record in records(&self.path) {
            if last.len() == limit {
                last.pop_front();
            }
            last.push_back(record);
        }
        last.into()
    }

    /// Whether `turn` is in the file.
    pub(super) fn has(&self, turn: &str) -> bool {
        records(&self.path).any(|r| r["turnId"] == turn)
    }

    /// Both sides of a turn. Without a session or a prompt there is nothing to keep.
    pub(super) fn record(&mut self, said: Said<'_>) {
        use std::fmt::Write as _;
        if said.session.is_empty() || said.user.is_empty() {
            return;
        }
        let first = self.next.unwrap_or_else(|| {
            let seqs = records(&self.path).filter_map(|r| r["seq"].as_u64());
            seqs.max().map_or(0, |max| max + 1)
        });
        let sides = [
            ("user", "untrusted", said.user),
            ("assistant", "trusted", said.assistant),
        ];
        let (mut lines, mut events, mut next) = (String::new(), String::new(), first);
        for (role, trust, text) in sides {
            if text.is_empty() {
                continue;
            }
            let (id, hash, at) = (snowflake_next(), sha256(text), now_iso());
            let record = json!({
                "id": id, "sessionId": said.session, "seq": next, "role": role,
                "sanitized": escape_markdown(text), "rawSha256": hash, "trust": trust, "at": at,
                "turnId": said.turn,
            });
            let event = json!({
                "event_id": snowflake_next(), "ts": at, "event": "turn_captured",
                "run_id": snowflake_next(), "session_id": said.session, "turn_id": id, "role": role,
                "seq": next, "raw_sha256": hash, "trust_label": trust, "blocked": 0,
                "text_len": len_utf16(text),
            });
            let _ = writeln!(lines, "{record}");
            let _ = writeln!(events, "{event}");
            next += 1;
        }
        self.next = Some(next);
        // The log is best effort: a full disk must not end a chat.
        let _ = append(&self.path, &lines);
        let _ = append(&self.events, &events);
    }
}
