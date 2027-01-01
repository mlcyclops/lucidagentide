// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the TypeScript engine still asks of the lanes while this program has them (`/internal/fleet/ask`): the
//! questions of its attention list and its share's guests, the agents' own web reads and calls, the checkout's rules
//! and the health page. Each answer is what the same method of `FleetLaneManager` returns.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::thread;

use lucid_base::leftover_reaper::SystemProcesses;
use lucid_cli::sandbox::host_platform;
use lucid_features::lanes::manager::{LaneManager, WebAnswer};
use lucid_features::lanes::view::{ApprovalScope, LaneEvent, StagedPrompt};
use lucid_workspace::write_claims::WaitView;
use serde_json::{Value, json};

use super::{FleetGroup, push, routes};
use crate::log::log;

fn text<'a>(body: &'a Value, key: &str) -> &'a str {
    body[key].as_str().unwrap_or_default()
}

fn web(answer: &WebAnswer) -> Value {
    let mut out = json!({ "allow": answer.allow, "reason": answer.reason });
    if answer.any_site {
        out["anySite"] = true.into();
    }
    out
}

/// Words of a guest: sent now, or staged behind the turn that runs.
fn guest_prompt(lanes: LaneManager, id: String, words: String) {
    let spawned = thread::Builder::new()
        .name("lane turn".into())
        .spawn(move || {
            let (again, lane, said) = (lanes.clone(), id.clone(), words.clone());
            let sink: Arc<dyn Fn(&LaneEvent) + Send + Sync> = Arc::new(move |event| {
                if let LaneEvent::Error(message) = event
                    && message.contains("busy")
                {
                    let staged = StagedPrompt {
                        text: said.clone(),
                        images: Vec::new(),
                        attachments: Vec::new(),
                    };
                    again.enqueue(&lane, staged, None);
                }
            });
            let run = AssertUnwindSafe(|| lanes.prompt(&id, &words, &sink, Vec::new()));
            if catch_unwind(run).is_err() {
                log(format_args!("fleet: a guest's words to {id} were lost"));
            }
        });
    if let Err(e) = spawned {
        log(format_args!("fleet: a guest's words were not sent: {e}"));
    }
}

impl FleetGroup {
    /// One question or act of the TypeScript engine. Blocks; `webRead` and `approve` until a person answers.
    ///
    /// # Errors
    /// For an `op` that is not one of these.
    pub(crate) fn asked(&self, body: &Value) -> Result<Value, String> {
        let lanes = self.lanes();
        let id = text(body, "laneId");
        let input = &body["input"];
        Ok(match text(body, "op") {
            "state" => push::state(&lanes),
            "status" => json!(lanes.status()),
            "transcript" => {
                let live = lanes.lane_live_turn(id).map(|live| {
                    json!({ "text": live.text, "thinking": live.thinking, "tools": live.tools })
                });
                json!({ "turns": lanes.lane_transcript(id), "live": live })
            }
            "gitScope" => json!(
                lanes
                    .lane_git_scope(id)
                    .map(|(folder, worktree)| json!({ "folder": folder, "worktree": worktree }))
            ),
            "healthReport" => json!(lanes.health_report()),
            "healthTick" => json!(lanes.health_tick()),
            "answer" => {
                let scope = match body["scope"].as_str() {
                    Some("session") => ApprovalScope::Session,
                    _ => ApprovalScope::Once,
                };
                let allow = body["allow"] == true;
                routes::answered(lanes.answer(id, text(body, "askId"), allow, scope))
            }
            "guestPrompt" => {
                guest_prompt(lanes, id.to_owned(), text(body, "text").to_owned());
                json!(true)
            }
            "stop" => json!(lanes.stop(id)),
            "autoDefault" => {
                lanes.set_auto_default(body["on"] == true);
                json!(true)
            }
            "autoAll" => {
                lanes.set_auto_all(body["on"] == true);
                json!(true)
            }
            "streaming" => json!(lanes.note_streaming(text(body, "sessionId"))),
            "writeWait" => {
                let wait = serde_json::from_value::<Option<WaitView>>(body["wait"].clone());
                lanes.note_write_wait(id, wait.map_err(|e| e.to_string())?);
                json!(true)
            }
            "stopCall" => {
                let mut ops = SystemProcesses::new();
                json!(lanes.stop_open_call(id, &mut ops, host_platform()))
            }
            "webRead" => {
                let targets: Vec<(String, bool)> = (body["targets"].as_array().into_iter())
                    .flatten()
                    .map(|t| (text(t, "url").to_owned(), t["direct"] == true))
                    .collect();
                if targets.is_empty() {
                    return Err("the call names no address".into());
                }
                web(&lanes.web_read(id, text(body, "tool"), &targets))
            }
            "precheck" => web(&lanes.precheck_call(id, text(body, "tool"), input)),
            "approve" => web(&lanes.approve_call(id, text(body, "tool"), input)),
            other => return Err(format!("the lanes know no \"{other}\"")),
        })
    }
}
