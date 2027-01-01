// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the window sees of a turn beside what omp's own stream says: the files and drafts a call is about, what the
//! agent's tools and extensions tell LUCID, the lines of LUCID's gate, how far the turn is, and a provider's refusal.

use std::fs::{self, File};
use std::io::{self, Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, UNIX_EPOCH};

use lucid_attach::preview_activity::preview_activity_label;
use lucid_attach::preview_paths::{preview_open_path, previewable_path};
use lucid_base::health_watch::HealthAction;
use lucid_cli::refusal::{extension_left_out, part_label};
use lucid_features::call_pulse::{PulseEvidence, PulseTracker};
use lucid_features::turn_progress::{
    DurationHistory, LastHealth, ProgressInput, ProgressView, progress_view,
};
use lucid_session::agent_turn::workspace_path;
use lucid_session::ailoc_log::is_internal_uri;
use lucid_session::tool_code::{TOOL_CODE_CAP, tool_code};
use lucid_session::turn_life::{Say, Standing, is_session_id};
use lucid_session::turn_pending::PendingView;
use lucid_workspace::design_doc::is_design_doc_path;
use serde_json::{Value, json};
use tokio::task::JoinHandle;
use tokio::time::sleep;

use super::host::Host;
use crate::internal::{Block, CallError, TurnEvents};
use crate::log::log;

/// The end of omp's session file that is read for its last message, as TypeScript reads it.
pub(super) const SESSION_TAIL: u64 = 256 * 1024;
/// The end of the latency log that is read for the length of earlier turns.
const TURNS_TAIL: u64 = 64 * 1024;
const TURNS: usize = 200;
/// How long after the TypeScript engine gave no answer it is asked again.
const AGAIN: Duration = Duration::from_secs(1);

/// What a chat knows beside its turns.
#[derive(Default)]
pub(super) struct Beside {
    /// How long turns and tools took.
    lengths: OnceLock<Mutex<DurationHistory>>,
    /// Asks the TypeScript engine what the agent's tools told it.
    listens: Mutex<Option<JoinHandle<()>>>,
    /// The number of the last answer to that.
    heard: AtomicU64,
    /// LUCID's extensions that did not load, until a window was told.
    left_out: Mutex<Vec<String>>,
    /// What the processes of a silent call do.
    pub(super) pulse: Mutex<PulseTracker>,
    /// What could not be set again in the next omp.
    unset: Mutex<Option<String>>,
}

pub(super) fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

/// The last `max` bytes of `file`. The first line may be cut.
pub(super) fn tail(file: &Path, max: u64) -> io::Result<String> {
    let mut file = File::open(file)?;
    let size = file.metadata()?.len();
    file.seek(SeekFrom::Start(size.saturating_sub(max)))?;
    let mut bytes = Vec::new();
    file.take(max).read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// The error that omp wrote down for the last answer in `lines` of a session file, when that is not older than `since`
/// (`turnError` of `desktop/provider_error.ts`).
fn last_refusal(lines: &str, since: u64) -> Option<(i64, String)> {
    let message = lines.lines().rev().find_map(|line| {
        let mut record: Value = serde_json::from_str(line).ok()?;
        let message = record.get_mut("message")?.take();
        (message["role"] == "assistant").then_some(message)
    })?;
    let status = message["errorStatus"].as_i64()?;
    let old = message["timestamp"].as_u64().is_some_and(|at| at < since);
    (message["stopReason"] == "error" && !old)
        .then(|| (status, text(&message, "errorMessage").to_owned()))
}

/// The file omp keeps `session` in. omp ends its name with the id.
pub(crate) fn session_file(home: &Path, session: &str) -> Option<PathBuf> {
    if !is_session_id(session) {
        return None;
    }
    let folders = fs::read_dir(home.join(".omp").join("agent").join("sessions")).ok()?;
    let ending = format!("{session}.jsonl");
    let files = folders
        .flatten()
        .filter_map(|folder| fs::read_dir(folder.path()).ok())
        .flat_map(Iterator::flatten);
    files
        .filter(|file| {
            let name = file.file_name();
            let front = name.to_str().and_then(|name| name.strip_suffix(&*ending));
            front.is_some_and(|front| front.is_empty() || front.ends_with('_'))
        })
        .map(|file| file.path())
        .next()
}

/// A block as LUCID's gate writes it to stderr: tool, severity, findings.
fn blocked(line: &str) -> Option<(&str, &str, &str)> {
    fn word(text: &str) -> Option<&str> {
        let end = text.find(|c: char| !c.is_ascii_alphanumeric() && c != '_');
        Some(&text[..end.unwrap_or(text.len())]).filter(|w| !w.is_empty())
    }
    let (_, rest) = line.split_once("[BLOCKED tool_call:")?;
    let tool = word(rest)?;
    let rest = rest[tool.len()..].strip_prefix(']')?;
    let (_, rest) = rest.split_once("severity=")?;
    let severity = word(rest)?;
    let (_, rest) = rest.split_once("findings=")?;
    Some((tool, severity, rest.split_whitespace().next()?))
}

fn progress_json(view: &ProgressView) -> Option<Value> {
    serde_json::to_value(view).ok()
}

impl Host {
    /// A turn is about to run in `session`.
    pub(super) fn turn_began(&self, session: &str, say: Say) {
        self.approvals.turn_began();
        for name in std::mem::take(&mut *locked(&self.beside.left_out)) {
            say.event(json!({ "type": "extension-left-out", "name": part_label(&name) }));
        }
        if let Some(note) = locked(&self.beside.unset).take() {
            say.event(json!({ "type": "note", "text": note }));
        }
        let (calls, session) = (self.launcher.calls().clone(), session.to_owned());
        let host = self.clone();
        let listens = self.launcher.runtime().spawn(async move {
            loop {
                match calls
                    .chat_events(&session, host.beside.heard.load(Ordering::SeqCst))
                    .await
                {
                    Ok(TurnEvents { n, events }) => {
                        host.beside.heard.store(n, Ordering::SeqCst);
                        for event in events {
                            let taken = match text(&event, "type") {
                                "beat" => say.beat(),
                                "decide" => {
                                    host.decide(&session, say.clone(), event);
                                    true
                                }
                                "decide-gone" => {
                                    host.given_up(say.in_omp(), text(&event, "id"));
                                    true
                                }
                                _ => say.event(event),
                            };
                            if !taken {
                                return;
                            }
                        }
                    }
                    // It starts again, or this turn runs without it.
                    Err(_) => sleep(AGAIN).await,
                }
            }
        });
        self.listen(Some(listens));
    }

    /// In place of what listened before.
    fn listen(&self, listens: Option<JoinHandle<()>>) {
        let before = std::mem::replace(&mut *locked(&self.beside.listens), listens);
        if let Some(before) = before {
            before.abort();
        }
    }

    /// The turn is over; when it was a good one, `took` says what the next may take.
    pub(super) fn turn_ended(&self, model: &str, session: &str, took: Option<Duration>) {
        self.listen(None);
        if let Some(took) = took {
            self.lengths()
                .add_turn(model, took.as_secs_f64() * 1000.0, session);
        }
    }

    fn lengths(&self) -> MutexGuard<'_, DurationHistory> {
        let lengths = self.beside.lengths.get_or_init(|| {
            let mut lengths = DurationHistory::default();
            let file = self
                .launcher
                .home()
                .join(".omp")
                .join("lucid-latency.jsonl");
            if let Ok(turns) = tail(&file, TURNS_TAIL) {
                let lines: Vec<_> = turns.lines().collect();
                lengths.seed_from_latency_lines(&lines[lines.len().saturating_sub(TURNS)..]);
            }
            Mutex::new(lengths)
        });
        locked(lengths)
    }

    pub(super) fn tool_took(&self, name: &str, took: Duration) {
        self.lengths().add_tool(name, took.as_secs_f64() * 1000.0);
    }

    /// `progressView` of `desktop/acp_backend.ts`.
    pub(super) fn how_far(&self, at: &Standing<'_>) -> Option<Value> {
        let lengths = self.lengths();
        // The clock of this view begins with the turn.
        let now = at.elapsed_ms.floor();
        let open = at.open.iter().map(|(call, _)| PendingView {
            elapsed_ms: call.elapsed_ms.floor(),
            ..call.clone()
        });
        let open: Vec<PendingView> = open.collect();
        let own = |label: &str| {
            let (_, name) = at.open.iter().find(|(call, _)| call.label == label)?;
            name.clone()
        };
        let acted = at
            .acted
            .map(|(action, ago): (HealthAction, f64)| LastHealth {
                action,
                at: now - ago,
            });
        // That was seen by the clock of the day.
        let day = UNIX_EPOCH.elapsed().unwrap_or_default().as_secs_f64() * 1000.0 - now;
        let pulse = locked(&self.beside.pulse).evidence().cloned();
        let pulse = pulse
            .filter(|_| !open.is_empty())
            .map(|mut seen: PulseEvidence| {
                seen.since -= day;
                seen.sampled_at -= day;
                seen.last_active_at -= day;
                seen
            });
        progress_json(&progress_view(&ProgressInput {
            busy: true,
            compacting: at.compacting,
            started_at: Some(0.0),
            last_activity_at: now - at.silent_ms.floor(),
            steps_done: f64::from(at.steps_done),
            steps_open: &open,
            last_health: acted,
            model: at.model,
            scope: Some(at.session),
            tool_name_of: Some(&own),
            pulse: pulse.as_ref(),
            now,
            ..ProgressInput::new(&lengths)
        }))
    }

    /// The events beside a tool call: a file to preview, the design document, a draft for the user.
    pub(super) fn beside_call(&self, call: &Value) -> Vec<Value> {
        let folder = self.launcher.last().0;
        let absolute = |path: &str| workspace_path(&folder.to_string_lossy(), path);
        let input = &call["rawInput"];
        let title = text(call, "title");
        let kind = call["kind"].as_str().unwrap_or(title);
        let path = input["path"].as_str().or(input["file_path"].as_str());
        let path = path.unwrap_or_default();
        let mut events = Vec::new();
        let ours = !is_internal_uri(path);
        let shown = preview_open_path(title, input).or_else(|| previewable_path(kind, input));
        if let Some(shown) = shown.filter(|_| ours) {
            events.push(json!({ "type": "preview-available", "path": absolute(shown) }));
        }
        if let Some(label) = preview_activity_label(call["title"].as_str().unwrap_or(kind)) {
            events.push(json!({ "type": "preview-activity", "label": label }));
        }
        if ours
            && is_design_doc_path(path)
            && let Some(code) = tool_code(call, &absolute, TOOL_CODE_CAP)
        {
            let path = if code.path.is_empty() {
                absolute(path)
            } else {
                code.path
            };
            events.push(json!({ "type": "design-available", "path": path }));
        }
        let args = if input.is_null() {
            &call["input"]
        } else {
            input
        };
        if args["specJson"].is_string() || args["commandJson"].is_string() {
            let asked = self.launcher.calls().chat_handoff(title, args);
            match self.launcher.runtime().block_on(asked) {
                Ok(drafts) => events.extend(drafts),
                Err(e) => log(format_args!("chat: a draft is not shown: {e}")),
            }
        }
        events
    }

    /// A line of omp's stderr: what LUCID's own extensions say there.
    pub(super) fn stderr_line(&self, session: Option<&str>, line: &str, say: &Say) {
        if let Some((name, reason)) = extension_left_out(line) {
            log(format_args!(
                "chat: {name} did not load and is left out: {reason}"
            ));
            let mut left_out = locked(&self.beside.left_out);
            if !left_out.contains(&name) {
                left_out.push(name);
            }
            return;
        }
        let Some((tool, severity, findings)) = blocked(line) else {
            return;
        };
        let reason = if findings == "scan-unavailable" {
            "security scanner unavailable, blocked fail-closed"
        } else {
            "hidden-Unicode content quarantined"
        };
        let mut event = json!({
            "type": "block", "tool": tool, "reason": reason, "severity": severity, "findings": findings,
            "quarantined": true,
        });
        let calls = self.launcher.calls().clone();
        let (say, session) = (say.clone(), session.map(str::to_owned));
        // The thread that reads omp does not wait for the other engine.
        self.launcher.runtime().spawn(async move {
            let text = |key: &str| event[key].as_str().unwrap_or_default();
            let block = Block {
                tool: text("tool"),
                severity: text("severity"),
                findings: text("findings"),
                reason,
                session_id: session.as_deref(),
            };
            let recorded = match calls.block_id(&block).await {
                // It waits for the engine then, and its card has no id.
                Err(CallError::NotSent(_)) => calls.record_block(&block).await.map(|()| None),
                recorded => recorded.map(Some),
            };
            match recorded {
                Ok(Some(id)) => event["id"] = json!(id),
                Ok(None) => {}
                Err(e) => log(format_args!("chat: a block is not recorded: {e}")),
            }
            say.event(event);
        });
    }

    /// Something of the old omp is not in the new one. The next turn says so.
    pub(super) fn not_set_again(&self, note: String) {
        locked(&self.beside.unset).get_or_insert(note);
    }

    pub(super) fn refused_by_provider(&self, session: &str, since: u64) -> Option<(i64, String)> {
        let file = session_file(self.launcher.home(), session)?;
        last_refusal(&tail(&file, SESSION_TAIL).ok()?, since)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_of_the_gate_is_read() {
        let line =
            "x [BLOCKED tool_call:bash] because severity=high (a) findings=zero-width,bidi more";
        assert_eq!(blocked(line), Some(("bash", "high", "zero-width,bidi")));
        for other in [
            "[BLOCKED tool_call:] severity=high findings=x",
            "[BLOCKED tool_call:bash] severity=high",
            "bash severity=high findings=x",
        ] {
            assert_eq!(blocked(other), None, "{other}");
        }
    }

    #[test]
    fn only_the_last_answer_of_this_turn_counts_as_a_refusal() {
        let said = |at: u64, more: &str| {
            format!(r#"{{"message":{{"role":"assistant","timestamp":{at}{more}}}}}"#)
        };
        let error = r#","stopReason":"error","errorStatus":429,"errorMessage":"no more""#;
        let user = r#"{"message":{"role":"user"}}"#;
        let lines = format!("cut\"}}\n{}\n{user}\n", said(10, error));
        assert_eq!(last_refusal(&lines, 10), Some((429, "no more".into())));
        assert_eq!(last_refusal(&lines, 11), None);
        let fine = format!("{lines}{}\n", said(12, r#","stopReason":"stop""#));
        assert_eq!(last_refusal(&fine, 10), None);
    }
}
