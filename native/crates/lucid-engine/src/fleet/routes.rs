// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The routes of the group, each as `desktop/dev.ts` answers it. A body that is no object has every field missing.

use std::path::Path;
use std::sync::{Arc, mpsc};
use std::thread;

use hyper::StatusCode;
use lucid_features::lanes::holder::LaneTurnRecord;
use lucid_features::lanes::manager::{Force, LaneManager, Resume, SpawnOptions, Towards};
use lucid_features::lanes::review::{
    ReviewScan, ReviewSendDeps, read_lane_review, review_json, send_review_notes,
};
use lucid_features::lanes::update::{stop_ids, stop_lanes_for_update, update_check};
use lucid_features::lanes::view::{
    Answered, ApprovalScope, LaneEvent, LaneImage, LaneView, Staged, StagedPrompt,
};
use lucid_features::lanes::worktree::{
    create_lane_worktree, lane_worktree_record, remove_lane_worktree,
};
use lucid_policy::managed_config::managed_attachment_policy;
use serde_json::{Map, Value, json};
use tokio::runtime::Handle;

use super::FleetGroup;
use crate::chat::launch::Launcher;
use crate::chat::stream::Lines;
use crate::internal::ChatAsk;
use crate::local::{Asked, Outcome, body_json, js_string, truthy};
use crate::log::log;

/// The turns a lane keeps (`TRANSCRIPT_MAX_TURNS`).
const TRANSCRIPT_MAX_TURNS: usize = 40;
/// Image blocks of one prompt.
const IMAGES_MAX: usize = 6;
const ATTACH_DISABLED: &str = "File attachments are turned off by your organization's policy.";

/// `{ ok: true, data: { ok: false, reason } }`.
fn refused(reason: impl Into<String>) -> Outcome {
    Outcome::data(&json!({ "ok": false, "reason": reason.into() }))
}

#[expect(clippy::fn_params_excessive_bools, reason = "the answer's `ok`")]
fn done(ok: bool) -> Outcome {
    Outcome::data(&json!({ "ok": ok }))
}

/// A field that counts only as a string with something in it.
fn given<'a>(body: &'a Value, name: &str) -> Option<&'a str> {
    (body.get(name).and_then(Value::as_str)).filter(|s| !s.is_empty())
}

/// `String(body.laneId ?? "")`.
fn lane_id(body: &Value) -> String {
    js_string(body.get("laneId"))
}

/// `body.index` as a place in a queue; one past every queue for what is none.
fn place(body: &Value) -> usize {
    let number = match body.get("index") {
        Some(Value::Number(n)) => n.as_u64(),
        Some(Value::String(s)) => s.trim().parse().ok(),
        _ => None,
    };
    number
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or(usize::MAX)
}

/// The image blocks of a body that are whole, six at most (`laneImages`).
fn images(body: &Value) -> Vec<LaneImage> {
    let all = body.get("images").and_then(Value::as_array);
    let whole = all.into_iter().flatten().filter_map(|image| {
        Some(LaneImage {
            data: image.get("data")?.as_str()?.to_owned(),
            mime_type: image.get("mimeType")?.as_str()?.to_owned(),
        })
    });
    whole.take(IMAGES_MAX).collect()
}

/// The staged files a body names, once each (`parseAttachmentIds`).
fn attachment_ids(body: &Value) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    let all = body.get("attachments").and_then(Value::as_array);
    for id in all.into_iter().flatten().filter_map(Value::as_str) {
        let plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-';
        if (1..=64).contains(&id.len()) && id.bytes().all(plain) && !ids.iter().any(|i| i == id) {
            ids.push(id.to_owned());
        }
    }
    ids
}

/// `parseStageId`.
fn stage_id(body: &Value) -> Option<&str> {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'-';
    (body.get("stageId").and_then(Value::as_str))
        .filter(|id| (8..=64).contains(&id.len()) && id.bytes().all(plain))
}

fn staged(outcome: &Staged) -> Value {
    match outcome {
        Staged::Queued(queued) => json!({ "ok": true, "queued": queued }),
        Staged::Duplicate(queued) => json!({ "ok": true, "queued": queued, "duplicate": true }),
        Staged::Refused(reason) => json!({ "ok": false, "reason": reason }),
        _ => json!({ "ok": false }),
    }
}

/// The one event of a prompt that was staged and not sent.
fn staged_event(outcome: &Staged) -> Value {
    match outcome {
        Staged::Queued(queued) | Staged::Duplicate(queued) => {
            json!({ "type": "staged", "queued": queued })
        }
        Staged::Refused(reason) => json!({ "type": "error", "message": reason }),
        _ => json!({ "type": "error", "message": "could not stage the prompt" }),
    }
}

/// `text` with the block of the staged files after it, built and scanned now (`promptWithAttachments`). The
/// TypeScript engine builds it, as for the chat.
fn with_files(
    launcher: &Launcher,
    runtime: &Handle,
    text: &str,
    ids: &[String],
) -> Result<String, String> {
    if ids.is_empty() {
        return Ok(text.to_owned());
    }
    let mut asked = Map::new();
    asked.insert("text".into(), text.into());
    asked.insert("attachments".into(), ids.into());
    let model = launcher.last_model();
    match runtime.block_on(launcher.calls().chat_ask(&model, &asked)) {
        Ok(ChatAsk::Ready { text, .. }) => Ok(text),
        Ok(ChatAsk::Refused { refused }) => Err(refused),
        Err(e) => {
            log(format_args!("fleet: the staged files cannot be added: {e}"));
            Err("The staged files could not be added to the prompt.".to_owned())
        }
    }
}

/// The stream of a turn that `run` owns: its events, and the end when `run` is back. A window that goes leaves the
/// turn alone.
fn turn(
    run: impl FnOnce(&Arc<dyn Fn(&LaneEvent) + Send + Sync>) + Send + 'static,
) -> Option<Lines> {
    let (to, from) = mpsc::channel();
    let events = to.clone();
    let sink: Arc<dyn Fn(&LaneEvent) + Send + Sync> = Arc::new(move |event| {
        // Nobody listens once the window went.
        let _ = events.send(Some(event.to_json()));
    });
    let started = thread::Builder::new()
        .name("lane turn".into())
        .spawn(move || {
            run(&sink);
            let _ = to.send(None);
        });
    let lines = started.and_then(|_| Lines::follow(&[], from, || {}));
    lines
        .map_err(|e| log(format_args!("fleet: a turn cannot be followed: {e}")))
        .ok()
}

/// The stream of these events alone.
fn only(events: &[Value]) -> Option<Lines> {
    let (to, from) = mpsc::channel();
    let _ = to.send(None);
    Lines::follow(events, from, || {})
        .map_err(|e| log(format_args!("fleet: {e}")))
        .ok()
}

/// The stream of everything lane `id` does from now on, until the window goes.
fn watch(lanes: &LaneManager, id: &str) -> Option<Lines> {
    let (to, from) = mpsc::channel();
    let wanted = id.to_owned();
    // Observed first, so nothing falls between the seed and what comes.
    let observer = lanes.observe(Arc::new(move |lane, event| {
        if lane == wanted {
            let _ = to.send(Some(event.to_json()));
        }
    }));
    let mut head = Vec::new();
    let seed = lanes.lane_transcript(id);
    if !seed.is_empty() {
        head.push(json!({ "type": "watch-seed", "turns": seed }));
    }
    // The status as of now: a turn that ended since the promote sends no further event.
    if let Some(lane) = lanes.promoted_lane().filter(|lane| lane.id == id) {
        head.push(json!({ "type": "status", "status": lane.status }));
    }
    let left = lanes.clone();
    let followed = Lines::follow(&head, from, move || left.unobserve(observer));
    followed
        .map_err(|e| {
            lanes.unobserve(observer);
            log(format_args!("fleet: a lane cannot be watched: {e}"));
        })
        .ok()
}

/// What sending review notes needs.
struct Notes<'a> {
    group: &'a FleetGroup,
    lanes: &'a LaneManager,
}

impl ReviewSendDeps for Notes<'_> {
    fn scan(&self, text: &str) -> Result<ReviewScan, String> {
        let reason = self.group.history.blocks_notes(text);
        Ok(ReviewScan {
            block: reason.is_some(),
            reason,
        })
    }

    fn enqueue(&self, lane_id: &str, text: String, stage_id: Option<&str>) -> Staged {
        let prompt = StagedPrompt {
            text,
            images: Vec::new(),
            attachments: Vec::new(),
        };
        self.lanes.enqueue(lane_id, prompt, stage_id)
    }

    /// The scan recorded its block.
    fn audit(&self, _reason: &str) {}
}

impl FleetGroup {
    fn attachments_off(&self) -> bool {
        let policy = self.launcher.policy();
        !managed_attachment_policy(policy.policy.config()).enabled
    }

    /// The four routes that are streams.
    pub(super) fn stream(&self, asked: &Asked<'_>, body: &[u8]) -> Option<Lines> {
        if asked.method != "POST" {
            return None;
        }
        let route = asked.path.strip_prefix("/api/fleet/")?;
        if !matches!(route, "prompt" | "retry" | "drain" | "watch") {
            return None;
        }
        // A body that is no JSON is answered by `route`.
        let body = body_json(body).ok()?;
        let id = lane_id(&body);
        if route == "watch" && id.is_empty() {
            return None;
        }
        let lanes = self.lanes();
        match route {
            "watch" => watch(&lanes, &id),
            "retry" => turn(move |sink| lanes.retry(&id, sink)),
            "drain" => {
                let runtime = Handle::current();
                let launcher = Arc::clone(&self.launcher);
                turn(move |sink| {
                    let expand =
                        |text: &str, ids: &[String]| with_files(&launcher, &runtime, text, ids);
                    lanes.drain(&id, sink, Some(&expand));
                })
            }
            _ => self.prompt(lanes, id, &body),
        }
    }

    fn prompt(&self, lanes: LaneManager, id: String, body: &Value) -> Option<Lines> {
        let text = js_string(body.get("text"));
        let ids = attachment_ids(body);
        // With a stage id, a lane that is busy right now stages the prompt instead of refusing it.
        let stage_now = || {
            let stage = stage_id(body)?;
            if !ids.is_empty() && self.attachments_off() {
                return None;
            }
            let prompt = StagedPrompt {
                text: text.clone(),
                images: images(body),
                attachments: ids.clone(),
            };
            lanes.stage_if_busy(&id, prompt, stage)
        };
        if let Some(outcome) = stage_now() {
            return only(&[staged_event(&outcome)]);
        }
        let full = match with_files(&self.launcher, &Handle::current(), &text, &ids) {
            Ok(full) => full,
            Err(message) => return only(&[json!({ "type": "error", "message": message })]),
        };
        if let Some(outcome) = stage_now() {
            return only(&[staged_event(&outcome)]);
        }
        let images = images(body);
        turn(move |sink| lanes.prompt(&id, &full, sink, images))
    }

    /// Every other route.
    pub(super) fn route(&self, asked: &Asked<'_>, body: &[u8]) -> Result<Outcome, Outcome> {
        let path = asked.path;
        if path == "/api/fleet/promoted" {
            let lane = self.lanes().promoted_lane();
            return Ok(Outcome::data(&json!({ "lane": lane })));
        }
        match (asked.method, path) {
            (_, "/api/fleet/status") => Ok(Outcome::data(&self.lanes().status())),
            (_, "/api/fleet/transcript") => {
                let id = asked.param("laneId").unwrap_or_default();
                let turns = self.lanes().lane_transcript(&id);
                Ok(Outcome::data(&json!({ "turns": turns })))
            }
            ("GET", "/api/fleet/review") => {
                let id = asked.param("laneId").unwrap_or_default();
                let lane = (self.lanes().lane_views().into_iter()).find(|lane| lane.id == id);
                Ok(lane.map_or_else(
                    || refused(format!("unknown agent \"{id}\"")),
                    |lane| Outcome::data(&review_json(&read_lane_review(&self.git(), &lane.cwd))),
                ))
            }
            ("GET", "/api/fleet/update-check") => {
                Ok(Outcome::data(&update_check(&self.lanes().status().lanes)))
            }
            ("POST", "/api/fleet/review/send") => {
                let body = serde_json::from_slice(body);
                body.map_or_else(
                    |_| Ok(refused("That request was not JSON.")),
                    |body| self.post(path, &body),
                )
            }
            ("POST", _) => self.post(path, &body_json(body)?),
            _ => Ok(Outcome::error(StatusCode::NOT_FOUND, "not found")),
        }
    }

    fn remove(&self, lanes: &LaneManager, id: &str, body: &Value) -> Outcome {
        let force = if body.get("force") == Some(&Value::Bool(true)) {
            Force::Yes
        } else {
            Force::No
        };
        let existed = lanes.lane_running(id).is_some();
        match lanes.remove(id, force) {
            // A controller's lane that was dismissed is over for its controller too.
            Ok(()) => match existed.then(|| self.dismissed(id)) {
                Some(Err(why)) => Outcome::failed(&why),
                _ => done(true),
            },
            Err(why) => refused(why),
        }
    }

    fn post(&self, path: &str, body: &Value) -> Result<Outcome, Outcome> {
        let lanes = self.lanes();
        let id = lane_id(body);
        Ok(match path.trim_start_matches("/api/fleet/") {
            "spawn" => self.spawn(&lanes, body),
            // A stream that could not be made, or a watch of no lane.
            "watch" if id.is_empty() => {
                Outcome::json(&json!({ "ok": false, "error": "laneId is required" }))
            }
            route if route.starts_with("queue") => return Ok(self.queue(&lanes, route, &id, body)),
            "review/send" => {
                let notes = body.get("notes").cloned().unwrap_or_default();
                let deps = Notes {
                    group: self,
                    lanes: &lanes,
                };
                Outcome::data(&send_review_notes(&id, &notes, stage_id(body), &deps))
            }
            "respawn" => lane_result(lanes.respawn(&id)),
            "answer" => {
                let scope = match body.get("scope") {
                    None => ApprovalScope::Once,
                    Some(scope) => match scope.as_str() {
                        Some("once") => ApprovalScope::Once,
                        Some("session") => ApprovalScope::Session,
                        _ => {
                            let error = format!("invalid scope \"{}\"", js_string(Some(scope)));
                            return Ok(Outcome::json(&json!({ "ok": false, "error": error })));
                        }
                    },
                };
                let question = body.get("askId").and_then(Value::as_str).unwrap_or("");
                let allow = body.get("allow") == Some(&Value::Bool(true));
                match lanes.answer(&id, question, allow, scope) {
                    Answered::Sent => done(true),
                    Answered::Changed(pending) => Outcome::data(
                        &json!({ "ok": false, "changed": true, "pendingApproval": pending }),
                    ),
                    _ => done(false),
                }
            }
            "auto" => self.auto(&lanes, body),
            "cancel" => done(lanes.cancel(&id)),
            "stop" => done(lanes.stop(&id)),
            "remove" => self.remove(&lanes, &id, body),
            "model" => match lanes.set_model(&id, &js_string(body.get("model"))) {
                Ok(model) => Outcome::data(&json!({ "ok": true, "model": model })),
                Err(why) => refused(why),
            },
            "promote" => match lanes.promote(&id) {
                Ok(promoted) => {
                    let mut data = json!({
                        "ok": true, "lane": promoted.lane, "transcript": promoted.transcript,
                    });
                    if let Some(live) = promoted.live {
                        let mut turn = json!({ "text": live.text, "tools": live.tools });
                        if let Some(thinking) = live.thinking {
                            turn["thinking"] = thinking.into();
                        }
                        data["live"] = turn;
                    }
                    Outcome::data(&data)
                }
                Err(why) => refused(why),
            },
            "demote" => {
                let lane = lanes.demote(given(body, "laneId"));
                Outcome::data(&lane.map_or_else(
                    || json!({ "ok": true }),
                    |lane| json!({ "ok": true, "lane": lane }),
                ))
            }
            "stop-for-update" => {
                let outcome = stop_lanes_for_update(&lanes, &stop_ids(body));
                if !outcome.stopped.is_empty() {
                    let stopped = outcome.stopped.join(", ");
                    log(format_args!("fleet: stopped for an update: {stopped}"));
                }
                Outcome::data(&outcome)
            }
            "commit-install" => {
                let on = body.get("on") == Some(&Value::Bool(true));
                let pending = lanes.holders().map_or(0, |pool| pool.commit_install(on));
                let word = if on { "committed" } else { "released" };
                log(format_args!(
                    "fleet: update install {word} ({pending} starts from the install folder in progress)"
                ));
                Outcome::data(&json!({ "committed": on, "pending": pending }))
            }
            _ => Outcome::error(StatusCode::NOT_FOUND, "not found"),
        })
    }

    /// The staged prompts of one lane.
    fn queue(&self, lanes: &LaneManager, route: &str, id: &str, body: &Value) -> Outcome {
        match route {
            "queue" => {
                let ids = attachment_ids(body);
                if !ids.is_empty() && self.attachments_off() {
                    return refused(ATTACH_DISABLED);
                }
                let prompt = StagedPrompt {
                    text: js_string(body.get("text")),
                    images: images(body),
                    attachments: ids,
                };
                Outcome::data(&staged(&lanes.enqueue(id, prompt, stage_id(body))))
            }
            "queue/remove" => {
                let expect = body.get("expect").and_then(Value::as_str);
                done(lanes.queue_remove(id, place(body), expect))
            }
            "queue/peek" => item(lanes.queue_peek(id, place(body))),
            "queue/take" => item(lanes.queue_take(id, place(body))),
            "queue/move" => {
                let back = match body.get("dir") {
                    Some(Value::Number(n)) => n.as_f64().is_some_and(|n| n < 0.0),
                    Some(Value::String(s)) => s.trim().parse::<f64>().is_ok_and(|n| n < 0.0),
                    _ => false,
                };
                let towards = if back { Towards::Front } else { Towards::End };
                done(lanes.queue_move(id, place(body), towards))
            }
            _ => Outcome::error(StatusCode::NOT_FOUND, "not found"),
        }
    }

    /// Full auto, for one lane or for all of them and every later one. Refused until its risk was accepted once.
    fn auto(&self, lanes: &LaneManager, body: &Value) -> Outcome {
        let on = body.get("on") == Some(&Value::Bool(true));
        let error = |words: &str| Outcome::json(&json!({ "ok": false, "error": words }));
        if on {
            let Ok(values) = self.launcher.values() else {
                return error("the settings cannot be read");
            };
            if !truthy(values.get("fleetAutoRiskAcceptedAt")) {
                if body.get("acceptRisk") != Some(&Value::Bool(true)) {
                    return error("full auto-mode needs an explicit risk acceptance first");
                }
                let now = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_millis());
                let now = u64::try_from(now).unwrap_or(u64::MAX);
                let saved = self.launcher.change(|values| {
                    values.insert("fleetAutoRiskAcceptedAt".into(), now.into());
                });
                if let Err(e) = saved {
                    return Outcome::failed(&e);
                }
            }
        }
        if let Some(id) = given(body, "laneId") {
            return lane_result(lanes.set_auto(id, on));
        }
        // Off takes hold before it is written down, on only after.
        if !on {
            lanes.set_auto_all(false);
        }
        let saved = self.launcher.change(|values| {
            values.insert("fleetAutoApprove".into(), on.into());
        });
        if let Err(e) = saved {
            return Outcome::failed(&e);
        }
        if on {
            lanes.set_auto_all(true);
        }
        done(true)
    }

    /// The recorded session a lane takes up again; `None` for a new one.
    fn resume_of(&self, session: &str) -> Result<Option<Resume>, String> {
        if session.is_empty() {
            return Ok(None);
        }
        let (messages, turns) = (self.history.resume(session, TRANSCRIPT_MAX_TURNS))
            .map_err(|why| format!("Could not restore the archived session: {why}"))?;
        let transcript = (messages.into_iter())
            .filter(|(_, text)| !text.trim().is_empty())
            .map(|(user, text)| LaneTurnRecord {
                role: if user { "user" } else { "assistant" }.to_owned(),
                text,
                thinking: None,
                tools: None,
                error: None,
            });
        Ok(Some(Resume {
            session_id: session.to_owned(),
            transcript: transcript.collect(),
            turns,
        }))
    }

    /// A gone agent brought back for a scheduled job, on its recorded session.
    pub(crate) fn bring_back(
        &self,
        folder: &str,
        name: &str,
        model: Option<&str>,
        session: Option<&str>,
    ) -> Result<LaneView, String> {
        let mut options = SpawnOptions::in_folder(folder);
        options.name = Some(name.to_owned());
        options.model = model.map(str::to_owned);
        options.resume = self.resume_of(session.unwrap_or_default())?;
        self.lanes().spawn(options)
    }

    /// `/api/fleet/spawn`: a lane in a folder, a clone or a worktree of its own, new or on a recorded session.
    fn spawn(&self, lanes: &LaneManager, body: &Value) -> Outcome {
        let session = body
            .get("sessionId")
            .and_then(Value::as_str)
            .map_or("", str::trim);
        if !session.is_empty() {
            // One session, one owner: before anything is made.
            let holder = lanes.owners().into_iter().find(|lane| {
                lane.session_id.as_deref() == Some(session)
                    && lucid_session::session_owner::lane_holds_session(&lane.status)
            });
            if let Some(holder) = holder {
                let name = holder.name;
                return refused(format!(
                    "its session is already running in agent \"{name}\"."
                ));
            }
        }
        let mut cwd = js_string(body.get("cwd"));
        let url = body
            .get("repoUrl")
            .and_then(Value::as_str)
            .map_or("", str::trim);
        if !url.is_empty() {
            let parent = (!cwd.trim().is_empty()).then(|| Path::new(cwd.trim()));
            let pat = given(body, "pat");
            let host = body.get("patHost").and_then(Value::as_str);
            match self.workspaces.clone_below(url, pat, host, parent) {
                Ok(folder) => cwd = folder,
                Err(why) => return refused(why),
            }
        }
        let name = given(body, "name");
        let mut tree = None;
        if body.get("worktree") == Some(&Value::Bool(true)) {
            let called = name.filter(|n| !n.trim().is_empty());
            let folder = Path::new(&cwd).file_name().and_then(|n| n.to_str());
            let called = called.or(folder).unwrap_or_default();
            match create_lane_worktree(&self.git(), &cwd, called) {
                Ok(made) => {
                    cwd.clone_from(&made.lane_cwd);
                    tree = Some(made);
                }
                Err(refusal) => {
                    let mut data = json!({ "ok": false, "reason": refusal.reason });
                    if let Some(code) = refusal.code {
                        data["code"] = code.into();
                    }
                    return Outcome::data(&data);
                }
            }
        }
        let resume = match self.resume_of(session) {
            Ok(resume) => resume,
            Err(why) => return refused(why),
        };
        let mut options = SpawnOptions::in_folder(cwd);
        options.model = given(body, "model").map(str::to_owned);
        options.name = name.map(str::to_owned);
        options.resume = resume;
        // The engine's record of the worktree it just made, for the git broker.
        options.worktree = tree.as_ref().and_then(|made| {
            let record = lane_worktree_record(&made.worktree.root, &made.worktree.path)?;
            serde_json::to_value(record).ok()
        });
        let spawned = lanes.spawn(options);
        match (spawned, tree) {
            (Ok(lane), Some(made)) => {
                let tree = made.worktree;
                Outcome::data(&json!({
                    "ok": true, "lane": lane,
                    "worktree": { "path": tree.path, "branch": tree.branch },
                }))
            }
            (spawned, tree) => {
                if let Some(made) = tree {
                    remove_lane_worktree(&self.git(), &made.worktree);
                }
                lane_result(spawned)
            }
        }
    }
}

/// `{ ok, lane }` or `{ ok: false, reason }`.
fn lane_result(result: lucid_features::lanes::manager::LaneResult) -> Outcome {
    match result {
        Ok(lane) => Outcome::data(&json!({ "ok": true, "lane": lane })),
        Err(reason) => refused(reason),
    }
}

/// A staged item read whole.
fn item(found: Result<StagedPrompt, String>) -> Outcome {
    match found {
        Ok(found) => {
            let images: Vec<Value> = (found.images.iter())
                .map(|image| json!({ "data": image.data, "mimeType": image.mime_type }))
                .collect();
            let mut item = json!({ "text": found.text, "images": images });
            if !found.attachments.is_empty() {
                item["attachments"] = found.attachments.into();
            }
            Outcome::data(&json!({ "ok": true, "item": item }))
        }
        Err(reason) => refused(reason),
    }
}
