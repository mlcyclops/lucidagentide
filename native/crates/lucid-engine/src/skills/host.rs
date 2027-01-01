// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the routes of the group `skills` need from the engine around them (`lucid_skills::host::SkillsHost`): the
//! security gate, asked of the Python scanner as the TypeScript engine asks it, and the rest asked of that engine,
//! over [`InternalCalls`] and `GET /api/chat/status`.
//!
//! Each call blocks and may wait for the engine: make it on a thread of the runtime that may block
//! (`spawn_blocking`), as the routes run.

use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use hyper::StatusCode;
use hyper::body::Bytes;
use lucid_base::scanner_sidecar::{self, GatePolicy, Limits, Scanner, TrustLabel, scan_and_decide};
use lucid_session::turn_recovery::snowflake_next;
use lucid_session::util::slice_utf16;
use lucid_skills::gov;
use lucid_skills::host::{Block, DiscoveredSkill, GateDecision};
use serde_json::{Map, Value};
use tokio::runtime::Handle;
use tokio::time::{Instant, timeout};

use crate::internal::{self, CallError, CommandEvent, CommandMode, InternalCalls};
use crate::log::log;
use crate::usage::js;

/// The longest `reason` the event calls take, in UTF-16 units.
const REASON_MAX: usize = 300;
/// How long one request waits for its block records, all of them together.
const RECORD_WAIT: Duration = Duration::from_secs(30);
/// The longest `reason` and `findings` of a block, in UTF-16 units. The engine refuses a call over 64 KiB, and one
/// unit takes at most six bytes there.
const BLOCK_TEXT_MAX: usize = 4000;

/// `Telemetry.emit` of the window's events: one line of `lucid-events.ndjson`.
fn append_event(path: &Path, event: &str, fields: &[(&str, &str)]) -> io::Result<()> {
    let mut line = Map::new();
    let mut put = |name: &str, value: String| line.insert(name.to_owned(), value.into());
    put("event_id", snowflake_next());
    put("ts", js::iso(js::now_ms()));
    put("event", event.to_owned());
    put("run_id", snowflake_next());
    put("session_id", "gui".to_owned());
    for (name, value) in fields {
        put(name, (*value).to_owned());
    }
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    // One write, so that lines of two writers do not mix.
    file.write_all(format!("{}\n", Value::Object(line)).as_bytes())
}

/// Asks `GET /api/chat/status` with the UI token: the status and body of the answer, `None` without one.
pub(crate) type ChatStatus = Box<
    dyn Fn() -> Pin<Box<dyn Future<Output = Option<(StatusCode, Bytes)>> + Send>> + Send + Sync,
>;

/// Whether a turn runs in the chat of this program, `None` while the chat is not its own.
pub(crate) type AtWork = Box<dyn Fn() -> Option<bool> + Send + Sync>;

/// The engine around the routes.
pub(crate) struct SkillsHost {
    scanner: Scanner,
    calls: InternalCalls,
    /// The event log, where an activation is written down.
    events: PathBuf,
    /// Set by the front door that serves the group.
    chat_status: OnceLock<ChatStatus>,
    /// Asked first.
    at_work: OnceLock<AtWork>,
}

/// Without the question, which holds the UI token.
impl std::fmt::Debug for SkillsHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SkillsHost").finish_non_exhaustive()
    }
}

impl SkillsHost {
    /// `env` and `folder`, the TypeScript engine's, decide which scanner is started; none is before the first scan.
    pub(crate) fn new(
        env: HashMap<String, String>,
        folder: &Path,
        events: PathBuf,
        calls: InternalCalls,
    ) -> Self {
        Self {
            scanner: Scanner::new(env, folder.to_string_lossy(), Limits::default()),
            calls,
            events,
            chat_status: OnceLock::new(),
            at_work: OnceLock::new(),
        }
    }

    /// Whom to ask whether a turn runs before the engine. The first one given stays.
    pub(crate) fn ask_chat(&self, at_work: AtWork) {
        let _ = self.at_work.set(at_work);
    }

    /// How [`lucid_skills::host::SkillsHost::turn_running`] asks. The first one given stays.
    pub(crate) fn ask_with(&self, chat_status: ChatStatus) {
        let _ = self.chat_status.set(chat_status);
    }

    /// The decision of the gate on `text`, with what it found. A scan that cannot be had is a decision too, one
    /// that blocks.
    pub(crate) fn decide(&self, text: &str) -> scanner_sidecar::GateDecision {
        scan_and_decide(&self.scanner, text, &GatePolicy::default())
    }

    /// Waits for `call` on this thread.
    fn wait<T>(call: impl Future<Output = T>) -> T {
        Handle::current().block_on(call)
    }
}

/// The engine around the routes of one request.
#[derive(Debug)]
pub(crate) struct RequestHost {
    engine: Arc<SkillsHost>,
    /// How long this request has waited for block records.
    recording: Mutex<Duration>,
    /// Why the engine could not be asked something the answer depends on.
    unasked: OnceLock<String>,
}

impl RequestHost {
    pub(crate) fn new(engine: Arc<SkillsHost>) -> Self {
        Self {
            engine,
            recording: Mutex::default(),
            unasked: OnceLock::new(),
        }
    }

    /// The engine this request is of.
    pub(crate) fn engine(&self) -> &SkillsHost {
        &self.engine
    }

    /// Why this request could not ask the engine for the installed skills, the names in use or whether a turn runs.
    /// What the routes made of that is no answer to give: they changed nothing.
    pub(crate) fn unasked(&self) -> Option<&str> {
        self.unasked.get().map(String::as_str)
    }

    /// Keeps why `what` could not be asked. An engine that refused was asked.
    fn note(&self, what: &str, failed: &CallError) {
        log(format_args!("skills: {what} not known: {failed}"));
        if let CallError::NotSent(why) | CallError::NoAnswer(why) = failed {
            let _ = self.unasked.set(why.clone()); // the first reason stays
        }
    }
}

/// `call` within what is left of `total` after `spent`, to which the time it takes is added. `None` when the time ran
/// out. With nothing left the call is still started: a record goes on its way without being waited for.
async fn within<T>(
    spent: Duration,
    total: Duration,
    call: impl Future<Output = T>,
) -> (Option<T>, Duration) {
    let began = Instant::now();
    let done = timeout(total.saturating_sub(spent), call).await.ok();
    (done, spent + began.elapsed())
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
        // `skill_activated` goes to the event log, not to that engine.
        _ => None,
    }
}

impl lucid_skills::host::SkillsHost for RequestHost {
    fn scan(&self, text: &str) -> Result<GateDecision, String> {
        let decision = self.engine.decide(text);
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
            findings: slice_utf16(&block.findings, BLOCK_TEXT_MAX),
            reason: slice_utf16(&block.reason, BLOCK_TEXT_MAX),
            session_id: None,
        };
        let mut recording = self
            .recording
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let record = self.engine.calls.record_block(&told);
        let (sent, waited) = SkillsHost::wait(within(*recording, RECORD_WAIT, record));
        *recording = waited;
        let why = match sent {
            Some(Ok(())) => return,
            Some(Err(e)) => e.to_string(),
            None => "the engine does not answer in time".to_owned(),
        };
        log(format_args!(
            "skills: a block of {} may not be recorded: {why}",
            block.tool
        ));
    }

    fn emit(&self, event: &'static str, fields: &[(&'static str, &str)]) {
        if event == "skill_activated" {
            // Best effort: telemetry never stops an activation.
            if let Err(e) = append_event(&self.engine.events, event, fields) {
                log(format_args!("skills: {event} was not written down: {e}"));
            }
            return;
        }
        let Some(told) = command_event(event, fields) else {
            return;
        };
        if let Err(e) = SkillsHost::wait(self.engine.calls.command_event(told)) {
            log(format_args!("skills: {event} was not written down: {e}"));
        }
    }

    fn discover(&self, workspace: &Path) -> Vec<DiscoveredSkill> {
        match SkillsHost::wait(self.engine.calls.discover_skills(workspace)) {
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
                self.note("the installed ones are", &e);
                Vec::new()
            }
        }
    }

    fn skill_names(&self, workspace: &Path) -> Result<Vec<String>, String> {
        let names = SkillsHost::wait(self.engine.calls.skill_names(workspace));
        names.map_err(|e| {
            self.note("the names in use are", &e);
            e.to_string()
        })
    }

    fn turn_running(&self) -> bool {
        if let Some(runs) = self.engine.at_work.get().and_then(|ask| ask()) {
            return runs;
        }
        let answer = self
            .engine
            .chat_status
            .get()
            .and_then(|ask| SkillsHost::wait(ask()));
        if answer.is_none() {
            let _ = self
                .unasked
                .set("it does not say whether a turn runs".to_owned());
        }
        // No answer counts as a turn that runs.
        answer
            .filter(|(status, _)| *status == StatusCode::OK)
            .and_then(|(_, body)| running(&body))
            .unwrap_or(true)
    }

    fn restart_backend(&self) {
        if let Err(e) = SkillsHost::wait(self.engine.calls.restart_agent()) {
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

    #[tokio::test]
    async fn the_waits_of_a_request_share_one_deadline() {
        let total = Duration::from_millis(30);
        let (done, spent) = within(Duration::ZERO, total, async { 1 }).await;
        assert_eq!(done, Some(1));
        let (done, spent) = within(spent, total, std::future::pending::<()>()).await;
        assert_eq!(done, None);
        assert!(spent >= total, "{spent:?}");
        // Nothing is left: the call is started and not waited for.
        let mut started = false;
        let (done, _) = within(spent, total, async {
            started = true;
            std::future::pending::<()>().await;
        })
        .await;
        assert_eq!((done, started), (None, true));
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
