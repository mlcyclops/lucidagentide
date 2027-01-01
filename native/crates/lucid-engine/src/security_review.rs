// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `security-review` of the owner table: what the user does with a block in the Security panel,
//! `/api/security/approve`, `dismiss`, `dismiss-all` and `ack`, as `desktop/security_log.ts` and `security_ack.ts`.
//!
//! Both are ledgers of lines that are only ever added to. The TypeScript engine adds each block to the first one
//! itself, and reads both again when they grew. The audit is that engine's, so each act is also told to it. `ack` with
//! `findings` needs that engine's database and goes to it whole.

use std::collections::HashMap;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use hyper::StatusCode;
use serde::Serialize;
use serde_json::{Map, Value, json};
use tokio::runtime::Handle;

use crate::internal::InternalCalls;
use crate::local::{self, Local, Outcome};
use crate::log::log;

/// An act of the user, as the audit is told it. The TypeScript engine knows the rest from `kind`.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Reviewed {
    #[serde(rename = "type")]
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    pub severity: &'static str,
    #[serde(rename = "sessionId", skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
}

const REVIEWER: &str = "user";

/// `sev`: one of the five words, else `high`.
fn severity(record: &Map<String, Value>) -> &'static str {
    let said = record.get("severity").and_then(Value::as_str);
    let said = said.unwrap_or_default().to_lowercase();
    ["critical", "high", "medium", "low", "info"]
        .into_iter()
        .find(|word| *word == said)
        .unwrap_or("high")
}

fn event(kind: &'static str, record: &Map<String, Value>) -> Reviewed {
    let text = |name| record.get(name).and_then(Value::as_str).map(str::to_owned);
    Reviewed {
        kind,
        tool: text("tool"),
        severity: severity(record),
        session_id: text("sessionId"),
    }
}

fn now() -> String {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    crate::usage::js::iso(i64::try_from(since.as_millis()).unwrap_or(i64::MAX))
}

/// The whole of a ledger, nothing when there is none.
fn read(path: &Path) -> String {
    let mut bytes = Vec::new();
    match fs::File::open(path).and_then(|mut file| file.read_to_end(&mut bytes)) {
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => log(format_args!(
            "security review: a ledger cannot be read: {e}"
        )),
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Adds `line` to a ledger that holds `before`. A line that was cut off is closed first, so this one stands alone.
fn append(path: &Path, before: &str, line: &Value) {
    let start = if before.is_empty() || before.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    let line = format!("{start}{line}\n");
    let written = path
        .parent()
        .map_or(Ok(()), fs::create_dir_all)
        .and_then(|()| OpenOptions::new().append(true).create(true).open(path))
        .and_then(|mut file| file.write_all(line.as_bytes()));
    // As in the TypeScript engine, the answer does not depend on it.
    if let Err(e) = written {
        log(format_args!("security review: not written down: {e}"));
    }
}

/// `load()` of `security_log.ts`: each block once, in the order it first came, with the marks applied in order.
fn blocks(text: &str) -> Vec<Map<String, Value>> {
    let mut records: Vec<Map<String, Value>> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    for line in text.split('\n') {
        let Ok(Value::Object(mut object)) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let Some(id) = object.get("id").and_then(Value::as_str).map(str::to_owned) else {
            continue;
        };
        let mark = |name| local::truthy(object.get(name));
        let (approval, dismissal) = (mark("_approval"), mark("_dismiss"));
        if approval || dismissal {
            let Some(record) = at.get(&id).map(|&n| &mut records[n]) else {
                continue;
            };
            let (status, when) = if approval {
                ("approved", "approvedAt")
            } else {
                ("dismissed", "dismissedAt")
            };
            record.insert("status".to_owned(), status.into());
            for name in ["reviewer", when] {
                match object.remove(name) {
                    Some(value) => record.insert(name.to_owned(), value),
                    None => record.remove(name),
                };
            }
        } else {
            if matches!(object.get("status"), None | Some(Value::Null)) {
                object.insert("status".to_owned(), "quarantined".into());
            }
            if let Some(&n) = at.get(&id) {
                records[n] = object;
            } else {
                at.insert(id, records.len());
                records.push(object);
            }
        }
    }
    records
}

fn status(record: &Map<String, Value>) -> &str {
    record
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or_default()
}

/// What the user did with a block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Act {
    Approve,
    Dismiss,
}

/// The two ledgers.
#[derive(Debug)]
pub(crate) struct Ledgers {
    blocks: PathBuf,
    acks: PathBuf,
    /// One act at a time, so that each is written and told once.
    one: Mutex<()>,
}

impl Ledgers {
    pub(crate) fn new(blocks: PathBuf, acks: PathBuf) -> Self {
        Self {
            blocks,
            acks,
            one: Mutex::new(()),
        }
    }

    /// Where `security_log.ts` and `security_ack.ts` keep them.
    fn of(home: &Path) -> Self {
        let named = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
        let blocks = named("LUCID_BLOCKS_PATH").map(|v| v.trim().to_owned());
        let blocks = blocks.filter(|v| !v.is_empty());
        Self::new(
            blocks.map_or_else(|| home.join(".omp/lucid-blocks.jsonl"), PathBuf::from),
            named("LUCID_SEC_ACK_PATH")
                .map_or_else(|| home.join(".omp/lucid-sec-acks.jsonl"), PathBuf::from),
        )
    }

    /// Marks the records that `wanted` takes, at most `most`, each with its own line and event, and gives them back.
    fn mark(
        &self,
        act: Act,
        wanted: impl Fn(&Map<String, Value>) -> bool,
        most: usize,
    ) -> (Vec<Map<String, Value>>, Vec<Reviewed>) {
        let _one = self.one.lock().unwrap_or_else(PoisonError::into_inner);
        let (status, mark, when, kind) = match act {
            Act::Approve => ("approved", "_approval", "approvedAt", "block_approved"),
            Act::Dismiss => ("dismissed", "_dismiss", "dismissedAt", "block_dismissed"),
        };
        let mut before = read(&self.blocks);
        let mut found = blocks(&before);
        found.retain(|record| wanted(record));
        found.truncate(most);
        let mut events = Vec::with_capacity(found.len());
        for record in &mut found {
            let at = now();
            record.insert("status".to_owned(), status.into());
            record.insert("reviewer".to_owned(), REVIEWER.into());
            record.insert(when.to_owned(), at.as_str().into());
            let line = json!({ mark: true, "id": record["id"], "reviewer": REVIEWER, when: at });
            append(&self.blocks, &before, &line);
            // The line just written ends with a line feed.
            before.clear();
            events.push(event(kind, record));
        }
        (found, events)
    }

    fn one_block(&self, act: Act, id: &str) -> (Value, Vec<Reviewed>) {
        let is_it = |record: &Map<String, Value>| {
            record.get("id").and_then(Value::as_str) == Some(id)
                && match act {
                    Act::Approve => status(record) != "approved",
                    Act::Dismiss => status(record) == "quarantined",
                }
        };
        let (mut found, events) = self.mark(act, is_it, 1);
        (found.pop().map_or(Value::Null, Value::Object), events)
    }

    /// The audited override of a block. `null` for a block that is unknown or approved already.
    pub(crate) fn approve(&self, id: &str) -> (Value, Vec<Reviewed>) {
        self.one_block(Act::Approve, id)
    }

    /// Takes a block out of the queue without releasing it. `null` unless it waits there.
    pub(crate) fn dismiss(&self, id: &str) -> (Value, Vec<Reviewed>) {
        self.one_block(Act::Dismiss, id)
    }

    /// The same for every block that waits.
    pub(crate) fn dismiss_all(&self) -> (Value, Vec<Reviewed>) {
        let waiting = |record: &Map<String, Value>| status(record) == "quarantined";
        let (found, events) = self.mark(Act::Dismiss, waiting, usize::MAX);
        (json!({ "dismissed": found.len(), "blocks": found }), events)
    }

    /// `ackArtifact` for each of `ids`: one line and one event for each that was not seen before.
    pub(crate) fn ack(&self, ids: &[String]) -> Vec<Reviewed> {
        let _one = self.one.lock().unwrap_or_else(PoisonError::into_inner);
        let mut before = read(&self.acks);
        let mut seen: std::collections::HashSet<String> = before
            .split('\n')
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|o| o["kind"] == "artifact")
            .filter_map(|o| o["id"].as_str().map(str::to_owned))
            .collect();
        let mut events = Vec::new();
        for id in ids {
            if !seen.insert(id.clone()) {
                continue;
            }
            let line = json!({ "kind": "artifact", "id": id, "at": now(), "reviewer": REVIEWER });
            append(&self.acks, &before, &line);
            before.clear();
            events.push(Reviewed {
                kind: "artifact_reviewed",
                tool: None,
                severity: "info",
                session_id: None,
            });
        }
        events
    }
}

/// The group `security-review`.
pub struct SecurityReview {
    ledgers: Ledgers,
    calls: InternalCalls,
    handle: Handle,
}

impl fmt::Debug for SecurityReview {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SecurityReview").finish_non_exhaustive()
    }
}

impl SecurityReview {
    /// The group over the ledgers in `home`.
    ///
    /// # Panics
    /// Outside a Tokio runtime.
    #[must_use]
    pub fn new(home: &Path, calls: InternalCalls) -> Self {
        Self {
            ledgers: Ledgers::of(home),
            calls,
            handle: Handle::current(),
        }
    }

    fn tell(&self, events: Vec<Reviewed>) {
        for event in events {
            let told = self.handle.block_on(self.calls.record_review(&event));
            if let Err(e) = told {
                log(format_args!("security review: the audit was not told: {e}"));
            }
        }
    }
}

impl Local for SecurityReview {
    fn group(&self) -> &'static str {
        "security-review"
    }

    fn takes(&self, _: &local::Asked<'_>) -> bool {
        true
    }

    fn answer(&self, asked: &local::Asked<'_>, body: &[u8]) -> Outcome {
        let data = |data: Value| Outcome::json(&json!({ "ok": true, "data": data }));
        let not_found = || Outcome::error(StatusCode::NOT_FOUND, "not found");
        if asked.method != "POST" {
            return not_found();
        }
        if asked.path == "/api/security/dismiss-all" {
            let (dismissed, events) = self.ledgers.dismiss_all();
            self.tell(events);
            return data(dismissed);
        }
        // The TypeScript engine throws for a body it cannot read and for `null`.
        let body = serde_json::from_slice::<Value>(body).ok();
        let Some(body) = body.filter(|b| !b.is_null()) else {
            return Outcome::json(&json!({ "ok": false, "error": "internal error" }));
        };
        // `String(b.id ?? "")`.
        let id = local::js_string(body.get("id"));
        let (answer, events) = match asked.path {
            "/api/security/approve" => self.ledgers.approve(&id),
            "/api/security/dismiss" => self.ledgers.dismiss(&id),
            "/api/security/ack" => {
                if body.get("findings") == Some(&Value::Bool(true)) {
                    return Outcome::Pass;
                }
                let ids: Vec<String> = body
                    .get("ids")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .map(|id| match id {
                        Value::Null => "null".to_owned(),
                        id => local::js_string(Some(id)),
                    })
                    .filter(|id| !lucid_session::util::js_trim(id).is_empty())
                    .collect();
                let events = self.ledgers.ack(&ids);
                (json!({ "acked": ids.len(), "findingsSeen": null }), events)
            }
            _ => return not_found(),
        };
        self.tell(events);
        data(answer)
    }
}

#[cfg(test)]
mod tests;
