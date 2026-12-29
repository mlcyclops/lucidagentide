// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Whether the agent's own run of a goal's verification command counts as its proof.
//!
//! The checker has no tools, so the agent runs the command itself, under the same approvals as any
//! other call. This reads what omp reports about the agent's tool calls, never what the agent or the
//! checker write about them. The command counts when all of this holds:
//!
//! - The call is a shell call (`kind: "execute"`) whose whole `rawInput.command` is the goal's
//!   command, and it was not started as a named service.
//! - It is the last such call, and it ended: `completed`, not moved to the background
//!   (`details.async.state` absent or `completed`), exit code 0. omp leaves the exit code out when
//!   it is 0.
//! - A later update of the same call replaces what an earlier one said.
//! - No call that can change a file was announced after it. Reading, searching, fetching and
//!   thinking cannot; every other kind can, also a kind this code does not know.
//!
//! Feed it every update of the agent's session, between turns too: the end of a background run
//! comes when it comes.

use std::collections::HashMap;

use serde_json::Value;

/// Calls kept since the last run of the command. With more, nothing counts until it runs again.
const KEPT: usize = 4096;

/// What the calls seen so far say about the command.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Proof {
    /// The last run ended with exit code 0 and nothing that can change a file came after it.
    Passed,
    /// The command was not run.
    NotRun,
    /// The last run has not ended.
    Running,
    /// The last run failed; its exit code when omp gave one.
    Failed(Option<i64>),
    /// A call that can change a file came after the last run.
    ChangedAfter,
    /// More calls than are kept: nothing counts.
    TooMany,
}

impl Proof {
    /// Why the command does not count, for the loop's reason; None when it does.
    pub fn why_not(&self) -> Option<String> {
        Some(match self {
            Self::Passed => return None,
            Self::NotRun => "the agent has not run it".to_owned(),
            Self::Running => "its last run has not ended".to_owned(),
            Self::Failed(Some(code)) => format!("its last run ended with exit code {code}"),
            Self::Failed(None) => "its last run failed".to_owned(),
            Self::ChangedAfter => "files may have changed after its last run".to_owned(),
            Self::TooMany => "too many tool calls came after its last run".to_owned(),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Open,
    Passed,
    Failed(Option<i64>),
}

#[derive(Debug)]
struct Call {
    /// Its place among the calls, by announcement.
    seq: u64,
    kind: Option<String>,
    /// `rawInput.command` when it is text.
    command: Option<String>,
    /// `rawInput.name` is there: a service.
    named: bool,
    end: End,
}

/// Watches the tool calls of one session for runs of one command.
#[derive(Debug)]
pub struct CommandWatch {
    command: String,
    calls: HashMap<String, Call>,
    seq: u64,
    /// Calls were dropped.
    too_many: bool,
}

/// How a call stands after an update with this status.
fn end_of(status: &str, update: &Value) -> End {
    let details = &update["rawOutput"]["details"];
    let code = &details["exitCode"];
    match status {
        "completed" => {
            let moved = &details["async"];
            if !moved.is_null() && moved["state"].as_str() != Some("completed") {
                End::Open
            } else if code.is_null() || code.as_i64() == Some(0) {
                End::Passed
            } else {
                End::Failed(code.as_i64())
            }
        }
        "failed" | "rejected" | "cancelled" | "canceled" => End::Failed(code.as_i64()),
        _ => End::Open,
    }
}

impl CommandWatch {
    /// Watch for `command`, compared whole.
    pub fn new(command: &str) -> Self {
        Self {
            command: command.to_owned(),
            calls: HashMap::new(),
            seq: 0,
            too_many: false,
        }
    }

    fn is_run(&self, call: &Call) -> bool {
        call.kind.as_deref() == Some("execute")
            && !call.named
            && call.command.as_deref() == Some(self.command.as_str())
    }

    /// Take one `update` of a `session/update` of the watched session.
    pub fn update(&mut self, update: &Value) {
        let announced = match update["sessionUpdate"].as_str() {
            Some("tool_call") => true,
            Some("tool_call_update") => false,
            _ => return,
        };
        let Some(id) = update["toolCallId"].as_str().filter(|id| !id.is_empty()) else {
            return;
        };
        if !self.calls.contains_key(id) {
            if !announced {
                return;
            }
            if self.calls.len() >= KEPT {
                self.too_many = true;
                // Only a run of the command is worth the room: it starts the count again.
                let input = &update["rawInput"];
                let run = update["kind"].as_str() == Some("execute")
                    && input["command"].as_str() == Some(self.command.as_str())
                    && input.get("name").is_none_or(Value::is_null);
                if !run {
                    return;
                }
            }
            self.seq += 1;
            let call = Call {
                seq: self.seq,
                kind: None,
                command: None,
                named: false,
                end: End::Open,
            };
            self.calls.insert(id.to_owned(), call);
        }
        let Some(call) = self.calls.get_mut(id) else {
            return;
        };
        if let Some(kind) = update["kind"].as_str() {
            call.kind = Some(kind.to_owned());
        }
        if let Some(input) = update["rawInput"].as_object() {
            if let Some(command) = input.get("command") {
                call.command = command.as_str().map(str::to_owned);
            }
            call.named |= input.get("name").is_some_and(|name| !name.is_null());
        }
        if let Some(status) = update["status"].as_str() {
            call.end = end_of(status, update);
        }
        // What came before a run of the command is what that run tested.
        let (seq, run) = self
            .calls
            .get(id)
            .map_or((0, false), |c| (c.seq, self.is_run(c)));
        if announced && run && seq == self.seq {
            self.calls.retain(|_, c| c.seq == seq);
            self.too_many = false;
        }
    }

    /// What holds now.
    pub fn proof(&self) -> Proof {
        let Some(last) = self
            .calls
            .values()
            .filter(|c| self.is_run(c))
            .max_by_key(|c| c.seq)
        else {
            return Proof::NotRun;
        };
        match last.end {
            End::Open => return Proof::Running,
            End::Failed(code) => return Proof::Failed(code),
            End::Passed => {}
        }
        if self.too_many {
            return Proof::TooMany;
        }
        let harmless = |c: &Call| {
            matches!(
                c.kind.as_deref(),
                Some("read" | "search" | "think" | "fetch")
            )
        };
        let changed = self
            .calls
            .values()
            .any(|c| c.seq > last.seq && !harmless(c));
        if changed {
            Proof::ChangedAfter
        } else {
            Proof::Passed
        }
    }
}
