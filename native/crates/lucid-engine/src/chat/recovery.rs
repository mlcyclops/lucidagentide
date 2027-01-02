// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Which session the chat is in, how it stands, and how it comes back after omp or the engine ended: the routes
//! `/api/newSession`, `/api/session/*`, `/api/needed`, `/api/recovery/*`, `/api/session-health` and
//! `/api/liveness/stop-call` of `desktop/dev.ts`, for the main chat. Lanes are the TypeScript engine's.

use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::{SystemTime, UNIX_EPOCH};

use hyper::StatusCode;
use lucid_base::build_flavor::{flavor_info, resolve_build_flavor};
use lucid_base::leftover_reaper::SystemProcesses;
use lucid_base::version::APP_VERSION;
use lucid_cli::sandbox::host_platform;
use lucid_features::call_pulse::{pulse_verdict, stopped_call_note};
use lucid_features::call_pulse_proc::stop_call_processes;
use lucid_models::acp::acp_log_path;
use lucid_policy::incident_report::{
    IncidentEvent, IncidentInput, IncidentKind, IncidentLog, IncidentOutcome, LOG_TAIL_CHARS,
};
use lucid_policy::incident_store::{incident_dir, record_incident};
use lucid_session::turn_life::{
    MASTER, RECOVERING, Recovery, Trouble, is_session_id, read_last_session,
};
use serde_json::{Map, Value, json};

use super::beside::{locked, tail};
use super::host::Host;
use super::routes::{Answer, ChatGroup, Until};
use crate::local::number;
use crate::log::log;

fn now_ms() -> i64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    i64::try_from(now.unwrap_or_default().as_millis()).unwrap_or(i64::MAX)
}

/// The end of a log, from the start of a line on.
fn log_tail(file: &Path) -> String {
    let max = u64::try_from(LOG_TAIL_CHARS).unwrap_or(u64::MAX);
    let whole = std::fs::metadata(file).is_ok_and(|m| m.len() <= max);
    let text = tail(file, max).unwrap_or_default();
    if whole {
        return text;
    }
    let line = text.split_once('\n').map(|(_, rest)| rest.to_owned());
    line.unwrap_or_default()
}

fn event(at: i64, what: impl Into<String>) -> IncidentEvent {
    IncidentEvent {
        at,
        what: what.into(),
    }
}

fn outcome(result: Result<(), &str>) -> IncidentOutcome {
    if result.is_ok() {
        IncidentOutcome::Recovered
    } else {
        IncidentOutcome::NotRecovered
    }
}

impl Host {
    /// Writes a report the user can send. Its texts are LUCID's own: no prompt, no text of a model.
    fn incident(
        &self,
        kind: IncidentKind,
        outcome: IncidentOutcome,
        summary: &str,
        events: Vec<IncidentEvent>,
    ) -> Option<String> {
        let (env, home) = (self.launcher.env(), self.launcher.home());
        let text = log_tail(&acp_log_path(None, home));
        let input = IncidentInput {
            kind,
            outcome,
            product: flavor_info(resolve_build_flavor(Some(env), None))
                .product_name
                .to_owned(),
            version: APP_VERSION.to_owned(),
            platform: host_platform().to_owned(),
            arch: match std::env::consts::ARCH {
                "x86_64" => "x64",
                "aarch64" => "arm64",
                other => other,
            }
            .to_owned(),
            summary: summary.to_owned(),
            events,
            processes: None,
            logs: (!text.is_empty()).then(|| {
                vec![IncidentLog {
                    name: "lucid-acp.log".to_owned(),
                    text,
                }]
            }),
            home: Some(home.to_string_lossy().into_owned()),
        };
        let root = env.get("LUCID_DATA_ROOT").map(String::as_str);
        let dir = incident_dir(root, input.home.as_deref());
        let id = record_incident(&input, dir.as_deref(), now_ms())?.id;
        log(format_args!("chat: incident {id} recorded"));
        Some(id)
    }

    /// omp was started again, or the chat gave up.
    pub(super) fn came_back(&self, recovery: &Recovery) {
        let result = recovery.error.as_deref().map_or(Ok(()), Err);
        if let Err(why) = result {
            log(format_args!("chat: recovery: {why}"));
        }
        // Whoever asked for it reports it.
        if recovery.trouble == Trouble::Ended && self.link.by_person.load(Ordering::SeqCst) {
            return;
        }
        let now = now_ms();
        let why = recovery.error.as_deref().unwrap_or_default();
        let (kind, summary, events) = match recovery.trouble {
            Trouble::Ended => (
                IncidentKind::AgentChildFailed,
                "The agent process behind the chat had ended. LUCID started a replacement and tried to resume the same session.",
                vec![
                    event(
                        now,
                        "The chat agent process had ended; a replacement was started.",
                    ),
                    event(
                        now,
                        if result.is_ok() {
                            "The chat goes on with the new agent process.".to_owned()
                        } else {
                            format!("That did not work ({why}).")
                        },
                    ),
                ],
            ),
            Trouble::SessionLost => (
                IncidentKind::SessionUnrecoverable,
                "LUCID tried to reopen the chat session after an idle time and the agent no longer has it. The next message starts a new chat session.",
                vec![
                    event(
                        now,
                        "The agent process was started again after an idle time.",
                    ),
                    event(
                        now,
                        format!("The agent could not open the session ({why})."),
                    ),
                ],
            ),
            Trouble::GaveUp => (
                IncidentKind::RecoveryExhausted,
                "LUCID's automatic recovery restarted the chat agent process without the chat making progress, and stopped retrying so it would not loop. The chat needs a manual recovery.",
                vec![event(now, why)],
            ),
        };
        self.incident(kind, outcome(result), summary, events);
    }
}

/// The 409 for a session that a live lane has. Nothing overrides it: two processes in one session spoil its history.
fn held(lane: &Value) -> Answer {
    let name = lane["name"].as_str().unwrap_or_default();
    let error =
        format!("This session is running in agent \"{name}\". Attach to that agent instead.");
    Answer::Status(
        StatusCode::CONFLICT,
        json!({ "ok": false, "heldBy": lane, "error": error }).to_string(),
    )
}

fn data(data: &Value) -> Answer {
    Answer::json(&json!({ "ok": true, "data": data }))
}

/// `String(value)` of a field, for an id.
fn string(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.clone(),
        Some(other) => other.to_string(),
        None => "undefined".to_owned(),
    }
}

/// What a chat with a turn is busy with.
const A_TURN: &str = "a turn is running";

impl ChatGroup {
    /// What another session, or a new one, would stop.
    fn busy(&self) -> Option<String> {
        // The TypeScript engine has the goals and automations. They outrank the turn they run.
        let there = self.data_there("/api/session/busy")["busy"].take();
        if let Some(why) = there.as_str().filter(|why| *why != A_TURN) {
            return Some(why.to_owned());
        }
        let turn = self.chat().status(None, None);
        turn.is_some_and(|turn| turn.running)
            .then(|| A_TURN.to_owned())
    }

    /// Before the session changes: nothing of a goal may go on in the next one.
    fn end_goal(&self) {
        let there = self.data_there("/api/session/busy")["busy"].take();
        if there.as_str().is_some_and(|why| why != A_TURN) {
            self.stop_goal(Until::Over);
        }
    }

    /// The 409 while the chat works, unless the user chose to stop it.
    fn refused(&self, body: &Map<String, Value>) -> Option<Answer> {
        if body.get("force") == Some(&Value::Bool(true)) {
            return None;
        }
        let busy = self.busy()?;
        let error = format!("Main is busy ({busy}). Send force: true to stop it and switch.");
        let session = self.chat().session();
        let body = json!({ "ok": false, "busy": busy, "sessionId": session, "error": error });
        Some(Answer::Status(StatusCode::CONFLICT, body.to_string()))
    }

    fn broken(why: impl std::fmt::Display) -> Answer {
        log(format_args!("chat: {why}"));
        Answer::internal_error()
    }

    pub(super) fn session_busy(&self) -> Answer {
        data(&json!({ "busy": self.busy(), "sessionId": self.chat().session() }))
    }

    pub(super) fn new_session(&self, body: &Map<String, Value>) -> Answer {
        if let Some(refused) = self.refused(body) {
            return refused;
        }
        self.end_goal();
        self.chat().new_session();
        match self.chat().in_session(|_, _| ()) {
            Ok(()) => Answer::json(&json!({ "ok": true })),
            Err(why) => Self::broken(why),
        }
    }

    /// The lane that has `session`, or none. Without an answer nobody can say.
    fn holder(&self, session: &str) -> Result<Option<Value>, String> {
        let launcher = &self.host.launcher;
        let asked = launcher.calls().chat_held(session);
        launcher
            .runtime()
            .block_on(asked)
            .map_err(|e| e.to_string())
    }

    pub(super) fn load(&self, body: &Map<String, Value>) -> Answer {
        let id = string(body.get("id"));
        match self.holder(&id) {
            Ok(None) => {}
            Ok(Some(lane)) => return held(&lane),
            Err(why) => return Self::broken(why),
        }
        if let Some(refused) = self.refused(body) {
            return refused;
        }
        // omp loads only from the folder of sessions: an archived one comes back first.
        let asked = json!({ "id": id }).to_string();
        let back = self.asker.post("/api/session/restore", asked.into());
        let back = back.and_then(|(_, body)| serde_json::from_slice::<Value>(&body).ok());
        let Some(back) = back.map(|mut body| body["data"].take()) else {
            return Self::broken("nobody could say whether the session is archived");
        };
        let refuse = |why: &str| Answer::refused(StatusCode::UNPROCESSABLE_ENTITY, why);
        if back["ok"] != true && back["error"] != "session not found" {
            let why = back["error"].as_str().unwrap_or("unknown error");
            return refuse(&format!("Could not restore the archived session: {why}"));
        }
        self.end_goal();
        match self.chat().load(&id) {
            Ok(()) => Answer::json(&json!({ "ok": true })),
            Err(why) => {
                log(format_args!("chat: a session was not opened: {why}"));
                refuse(&why)
            }
        }
    }

    pub(super) fn needed(&self, body: &Map<String, Value>) -> Answer {
        if body.get("keep") == Some(&Value::Bool(true)) {
            self.chat().used();
            return data(&json!({ "ready": false }));
        }
        match self.chat().in_session(|_, _| ()) {
            Ok(()) => data(&json!({ "ready": true })),
            Err(why) => {
                log(format_args!("chat: the agent did not start: {why}"));
                Answer::json(&json!({ "ok": false, "error": "omp could not be started" }))
            }
        }
    }

    /// What the TypeScript engine answers there.
    fn data_there(&self, path: &'static str) -> Value {
        let there = self.asker.get(path);
        let there = there.filter(|(status, _)| *status == StatusCode::OK);
        there
            .and_then(|(_, body)| serde_json::from_slice::<Value>(&body).ok())
            .map(|mut body| body["data"].take())
            .unwrap_or_default()
    }

    pub(super) fn health(&self) -> Answer {
        let health = self.chat().health();
        let pending = health
            .pending
            .iter()
            .map(|p| json!({ "label": p.label, "elapsedMs": number(p.elapsed_ms.floor()) }));
        let last = health.acted.map(|(action, ago)| {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::as_conversions,
                reason = "a time since a moment of this run"
            )]
            let at = now_ms().saturating_sub(ago as i64);
            json!({ "action": action.as_str(), "reason": health.acted_why, "at": at })
        });
        let master = json!({
            "action": health.action.as_str(), "silentMs": number(health.silent_ms.floor()),
            "reason": health.reason, "pending": pending.collect::<Vec<_>>(), "last": last,
            "exhausted": health.exhausted, "dead": health.dead,
        });
        let mut there = self.data_there("/api/session-health");
        let lanes = match there["lanes"].take() {
            Value::Null => json!([]),
            lanes => lanes,
        };
        // Its own chat is idle, and so is the progress it tells.
        let progress = self.chat().progress().unwrap_or(there["progress"].take());
        data(&json!({ "master": master, "lanes": lanes, "progress": progress }))
    }

    /// What the window offers after a start. The reports are read by the TypeScript engine.
    pub(super) fn recovery_state(&self) -> Answer {
        let incidents = match self.data_there("/api/recovery/state")["incidents"].take() {
            Value::Null => json!([]),
            incidents => incidents,
        };
        let previous = locked(&self.previous).clone();
        data(&json!({
            "previous": previous, "currentSessionId": self.chat().session(), "incidents": incidents,
        }))
    }

    pub(super) fn resume(&self, body: &[u8]) -> Answer {
        let body: Value = serde_json::from_slice(body).unwrap_or_default();
        let Some(id) = body["sessionId"].as_str().filter(|id| is_session_id(id)) else {
            return Answer::refused(
                StatusCode::BAD_REQUEST,
                "sessionId must be a session id string",
            );
        };
        match self.holder(id) {
            Ok(None) => {}
            Ok(Some(lane)) => {
                let name = lane["name"].as_str().unwrap_or_default();
                let error = format!(
                    "That session is running in agent \"{name}\", so it was not reopened in Main."
                );
                return data(&json!({ "ok": false, "error": error }));
            }
            Err(why) => return Self::broken(why),
        }
        let asked = now_ms();
        let Err(why) = self.chat().load(id) else {
            return data(&json!({ "ok": true, "sessionId": id }));
        };
        let incident = self.host.incident(
            IncidentKind::SessionUnrecoverable,
            IncidentOutcome::NotRecovered,
            "LUCID tried to reopen the previous chat session and the agent could not load it. A new chat session starts with the next message.",
            vec![
                event(asked, "Resuming the previous chat session was requested."),
                event(now_ms(), format!("The agent could not load it ({why}).")),
            ],
        );
        let mut out = json!({
            "ok": false,
            "error": "The previous chat session could not be loaded. A new session will start with your next message.",
        });
        if let Some(incident) = incident {
            out["incidentId"] = json!(incident);
        }
        data(&out)
    }

    pub(super) fn recover(&self) -> Answer {
        let had = self.chat().session().is_some();
        let dead = self.chat().health().dead;
        let asked = now_ms();
        let by_person = &self.host.link.by_person;
        if by_person.swap(true, Ordering::SeqCst) {
            return data(
                &json!({ "ok": false, "sessionId": self.chat().session(), "reason": RECOVERING }),
            );
        }
        let recovered = self.chat().recover();
        by_person.store(false, Ordering::SeqCst);
        let session = self.chat().session();
        let recovered = recovered.as_ref().copied().map_err(String::as_str);
        if recovered == Err(RECOVERING) {
            return data(&json!({ "ok": false, "sessionId": session, "reason": RECOVERING }));
        }
        let reason = match recovered {
            Ok(()) if had => {
                "The agent process was restarted and the chat session was resumed.".to_owned()
            }
            Ok(()) => "The agent process was restarted. No chat session was open.".to_owned(),
            Err(why) => {
                let next = if had && session.is_none() {
                    " The next message starts a new chat session."
                } else {
                    ""
                };
                format!("The agent process could not be recovered ({why}).{next}")
            }
        };
        let was = if dead {
            "had exited"
        } else {
            "was still running"
        };
        let incident = self.host.incident(
            IncidentKind::AgentChildFailed,
            outcome(recovered),
            "The chat stopped making progress and recovery was requested from the window. LUCID canceled the turn, restarted the agent process, and tried to resume the same session.",
            vec![
                event(
                    asked,
                    format!("Recovery was requested from the window (agent process {was})."),
                ),
                event(now_ms(), reason.clone()),
            ],
        );
        let mut out = json!({ "ok": recovered.is_ok(), "sessionId": session, "reason": reason });
        if let Some(incident) = incident {
            out["incidentId"] = json!(incident);
        }
        data(&out)
    }

    /// Ends only what the oldest open call started, and tells the agent why. The turn goes on.
    pub(super) fn stop_call(&self, body: &Map<String, Value>) -> Answer {
        let target = match body.get("target") {
            None | Some(Value::Null) => String::new(),
            other => string(other),
        };
        match target.trim() {
            "" => return Answer::json(&json!({ "ok": false, "error": "target required" })),
            MASTER => {}
            _ => return self.there("/api/liveness/stop-call", body),
        }
        let not = |reason: &str| data(&json!({ "ok": false, "stopped": [], "reason": reason }));
        let Some(call) = self.chat().open_call() else {
            return not("No tool call is running in the chat.");
        };
        let ms = |d: std::time::Duration| d.as_secs_f64() * 1000.0;
        let now = UNIX_EPOCH.elapsed().map(ms).unwrap_or_default();
        let elapsed = ms(call.elapsed);
        let flat = locked(&self.host.beside.pulse)
            .evidence()
            .map_or(0.0, |seen| {
                pulse_verdict(seen, now - ms(call.silent), elapsed).flat_ms
            });
        let mut ops = SystemProcesses::new();
        let ended = stop_call_processes(&mut ops, call.pid, now - elapsed, host_platform());
        let failed = (!ended.failed.is_empty())
            .then(|| format!("Could not stop {}.", ended.failed.join(", ")));
        if ended.stopped.is_empty() {
            return not(failed.as_deref().unwrap_or(
                "The running call has no process of its own to stop. Use Stop to end the turn.",
            ));
        }
        // Full: the end of the call says enough.
        let _ = (self.chat().notes()).add(MASTER, stopped_call_note(&call.label, flat).as_str());
        locked(&self.host.beside.pulse).reset();
        let failed = failed.map(|f| format!(" {f}")).unwrap_or_default();
        let names = ended.stopped.join(", ");
        let reason = format!("Stopped {names}. The agent is told why and continues.{failed}");
        data(&json!({ "ok": true, "stopped": ended.stopped, "reason": reason }))
    }
}

/// The session of the run before this one, for [`ChatGroup::recovery_state`].
pub(super) fn previous(file: &Path) -> Value {
    read_last_session(file).map_or(
        Value::Null,
        |last| json!({ "sessionId": last.session, "cwd": last.cwd, "at": number(last.at) }),
    )
}
