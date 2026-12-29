// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the routes of the group `skills` need from the engine around them (`lucid_skills::host::SkillsHost`): the
//! security gate, asked of the Python scanner as the TypeScript engine asks it, and the rest asked of that engine,
//! over [`InternalCalls`] and `GET /api/chat/status`.
//!
//! Each call blocks and may wait for the engine: make it on a thread of the runtime that may block
//! (`spawn_blocking`), as the routes run.

use std::collections::HashMap;
use std::path::Path;
use std::pin::Pin;
use std::sync::OnceLock;
use std::time::Duration;

use hyper::StatusCode;
use hyper::body::Bytes;
use lucid_base::scanner_sidecar::{GatePolicy, Limits, Scanner, TrustLabel, scan_and_decide};
use lucid_session::util::slice_utf16;
use lucid_skills::gov;
use lucid_skills::host::{Block, DiscoveredSkill, GateDecision};
use serde_json::Value;
use tokio::runtime::Handle;
use tokio::time::sleep;

use crate::internal::{self, CallError, CommandEvent, CommandMode, InternalCalls};
use crate::log::log;

/// The longest `reason` the event calls take, in UTF-16 units.
const REASON_MAX: usize = 300;
/// Before a block that did not reach the engine is sent once more.
const RETRY: Duration = Duration::from_millis(500);

/// Asks `GET /api/chat/status` with the UI token: the status and body of the answer, `None` without one.
pub(crate) type ChatStatus = Box<
    dyn Fn() -> Pin<Box<dyn Future<Output = Option<(StatusCode, Bytes)>> + Send>> + Send + Sync,
>;

/// The engine around the routes.
pub(crate) struct SkillsHost {
    scanner: Scanner,
    calls: InternalCalls,
    /// Set by the front door that serves the group.
    chat_status: OnceLock<ChatStatus>,
}

/// Without the question, which holds the UI token.
impl std::fmt::Debug for SkillsHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SkillsHost").finish_non_exhaustive()
    }
}

impl SkillsHost {
    /// `env` and `folder`, the TypeScript engine's, decide which scanner is started; none is before the first scan.
    pub(crate) fn new(env: HashMap<String, String>, folder: &Path, calls: InternalCalls) -> Self {
        Self {
            scanner: Scanner::new(env, folder.to_string_lossy(), Limits::default()),
            calls,
            chat_status: OnceLock::new(),
        }
    }

    /// How [`lucid_skills::host::SkillsHost::turn_running`] asks. The first one given stays.
    pub(crate) fn ask_with(&self, chat_status: ChatStatus) {
        let _ = self.chat_status.set(chat_status);
    }

    /// Waits for `call` on this thread.
    fn wait<T>(call: impl Future<Output = T>) -> T {
        Handle::current().block_on(call)
    }
}

/// Whether the answer says that a turn runs (`backend.turnStatus()?.running`). `None` when it says neither.
fn running(body: &[u8]) -> Option<bool> {
    match serde_json::from_slice::<Value>(body).ok()?.get("data")? {
        Value::Null => Some(false),
        Value::Object(turn) => Some(turn.get("running").and_then(Value::as_bool) == Some(true)),
        _ => None,
    }
}

/// The call that tells the engine of a command event. `None` for an event it takes no call for.
fn command_event<'a>(event: &str, fields: &[(&str, &'a str)]) -> Option<CommandEvent<'a>> {
    let field = |key| {
        let found = fields.iter().find(|(name, _)| *name == key);
        found.map_or("", |(_, value)| *value)
    };
    match event {
        "command_created" => Some(CommandEvent::Created {
            name: field("name"),
            mode: match field("mode") {
                "skill" => CommandMode::Skill,
                _ => CommandMode::Send,
            },
        }),
        "command_rejected" => Some(CommandEvent::Rejected {
            name: field("name"),
            reason: slice_utf16(field("reason"), REASON_MAX),
        }),
        // `skill_activated` is of a route that the TypeScript engine answers.
        _ => None,
    }
}

impl lucid_skills::host::SkillsHost for SkillsHost {
    fn scan(&self, text: &str) -> Result<GateDecision, String> {
        // A scan that cannot be had is a decision too, one that blocks.
        let decision = scan_and_decide(&self.scanner, text, &GatePolicy::default());
        Ok(GateDecision {
            block: decision.block(),
            reason: decision.reason().to_owned(),
            trust: match decision.trust_label() {
                TrustLabel::Trusted => gov::TrustLabel::Trusted,
                TrustLabel::Suspicious => gov::TrustLabel::Suspicious,
                TrustLabel::Quarantined => gov::TrustLabel::Quarantined,
            },
            findings: u64::try_from(decision.findings().len()).unwrap_or(u64::MAX),
        })
    }

    fn record_block(&self, block: &Block) {
        let told = internal::Block {
            tool: block.tool,
            severity: block.severity,
            findings: &block.findings,
            reason: &block.reason,
            session_id: None,
        };
        let sent = Self::wait(async {
            match self.calls.record_block(&told).await {
                // The engine did not get it.
                Err(CallError::NotSent(_)) => {
                    sleep(RETRY).await;
                    self.calls.record_block(&told).await
                }
                done => done,
            }
        });
        if let Err(e) = sent {
            log(format_args!(
                "skills: a block of {} was not recorded: {e}",
                block.tool
            ));
        }
    }

    fn emit(&self, event: &'static str, fields: &[(&'static str, &str)]) {
        let Some(told) = command_event(event, fields) else {
            return;
        };
        if let Err(e) = Self::wait(self.calls.command_event(told)) {
            log(format_args!("skills: {event} was not written down: {e}"));
        }
    }

    fn discover(&self, workspace: &Path) -> Vec<DiscoveredSkill> {
        match Self::wait(self.calls.discover_skills(workspace)) {
            Ok(found) => found
                .into_iter()
                .map(|s| DiscoveredSkill {
                    name: s.name,
                    description: s.description,
                    source: s.source,
                    file_path: s.file_path,
                    base_dir: s.base_dir,
                    native_invocation: s.native_invocation,
                })
                .collect(),
            Err(e) => {
                log(format_args!(
                    "skills: the installed ones are not known: {e}"
                ));
                Vec::new()
            }
        }
    }

    fn turn_running(&self) -> bool {
        let answer = self.chat_status.get().and_then(|ask| Self::wait(ask()));
        // No answer counts as a turn that runs.
        answer
            .filter(|(status, _)| *status == StatusCode::OK)
            .and_then(|(_, body)| running(&body))
            .unwrap_or(true)
    }

    fn restart_backend(&self) {
        if let Err(e) = Self::wait(self.calls.restart_agent()) {
            log(format_args!("skills: the agent was not restarted: {e}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_answer_that_says_so_counts_as_no_turn() {
        for (body, says) in [
            (r#"{"data":null}"#, Some(false)),
            (r#"{"data":{"running":false}}"#, Some(false)),
            (r#"{"data":{"turnId":"t"}}"#, Some(false)),
            (r#"{"data":{"running":true}}"#, Some(true)),
            (r#"{"ok":false,"error":"internal error"}"#, None),
            (r#"{"data":1}"#, None),
            ("not JSON", None),
        ] {
            assert_eq!(running(body.as_bytes()), says, "{body}");
        }
    }

    #[test]
    fn a_reason_is_cut_to_what_the_call_takes() {
        // The 300th unit is the first half of a pair, which is left out whole.
        let long = format!("{}\u{1F600}rest", "r".repeat(REASON_MAX - 1));
        let told = command_event("command_rejected", &[("name", "n"), ("reason", &long)]);
        let Some(CommandEvent::Rejected { name, reason }) = told else {
            panic!("{told:?}");
        };
        assert_eq!((name, reason), ("n", &*"r".repeat(REASON_MAX - 1)));
        assert!(command_event("skill_activated", &[]).is_none());
    }
}
