// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Fleet grid's write side (`desktop/renderer/fleet_grid.ts` `onClick`, `answer`, `toggleAuto`,
//! `autoRiskModal`, `sendPrompt`, `maybeDrain`, `dismissLane`, `runRetry`, `runRespawn`,
//! `fillModelSelect`, `toggleLaneCheckin`; the staged strip of `lane_view.ts`). The card and header
//! draw intents ([`Act`]); [`Actions::run`] sends each as the POST the renderer's bridge sends and
//! lands the replies. Every change shown before the engine answers is the TS's own optimistic paint,
//! and the next status poll is the truth.

mod draw;
mod rules;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use serde_json::{Value as Json, json};

use super::Fleet;
use super::model::lane_view_model::{LaneActivity, LaneImage, lane_stages, staged_chip};
use super::wire::{Approval, Lane, data};
use crate::areas::{AreaCtx, AreaId, EngineCall};

pub(crate) use draw::{
    HeadTag, Tool, ask_button, ask_width, card_body, checkin_card, head_tags, model_width,
    more_items, risk_modal, tool,
};

/// `ASK_CHANGED`: an answer named a request that is no longer the open one, so nothing was answered.
const ASK_CHANGED: &str = "The request has changed. The new one is shown.";

/// `LANE_STATUS_ASK`: the Check in card's canned status interject.
const LANE_STATUS_ASK: &str = "Please give a brief status update: what is finished, what you are doing now, what remains. Then continue.";

/// One staged prompt's preview, as the poll reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Queued {
    /// Clipped text.
    pub(crate) text: String,
    /// Images riding with it.
    pub(crate) images: u64,
    /// Staged files riding with it.
    pub(crate) files: u64,
}

/// The `LaneView` fields the actions read.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct LaneActs {
    /// The lane's model.
    pub(crate) model: String,
    /// Full auto-mode on.
    pub(crate) auto: bool,
    /// A last prompt exists to retry.
    pub(crate) can_retry: bool,
    /// Staged prompts in run order.
    pub(crate) queued: Vec<Queued>,
    /// Tool calls awaiting a result.
    pub(crate) open_calls: u64,
    /// Last output, epoch ms.
    pub(crate) last_activity_at: f64,
    /// The harness's last self-action: `(action, reason)`.
    pub(crate) health: Option<(String, String)>,
    /// Measured context: `(used, size, cost)`.
    pub(crate) usage: Option<(f64, f64, f64)>,
    /// `progress.liveness.state`, "" when idle.
    pub(crate) liveness: String,
    /// The stuck call can be stopped.
    pub(crate) can_stop_call: bool,
}

/// Reads [`LaneActs`] from one `LaneView`.
pub(crate) fn read_lane(v: &Json) -> LaneActs {
    let s = |o: &Json, k: &str| o.get(k).and_then(Json::as_str).unwrap_or("").to_owned();
    let n = |o: &Json, k: &str| o.get(k).and_then(Json::as_f64).unwrap_or(0.0);
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a count; `as` saturates"
    )]
    let count = |o: &Json, k: &str| n(o, k).max(0.0) as u64;
    let liveness = v.get("progress").and_then(|p| p.get("liveness"));
    LaneActs {
        model: s(v, "model"),
        auto: v.get("autoApprove").and_then(Json::as_bool) == Some(true),
        can_retry: v.get("canRetry").and_then(Json::as_bool) == Some(true),
        queued: v
            .get("queued")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
            .map(|q| Queued {
                text: s(q, "text"),
                images: count(q, "images"),
                files: count(q, "files"),
            })
            .collect(),
        open_calls: count(v, "openCalls"),
        last_activity_at: n(v, "lastActivityAt"),
        health: v
            .get("lastHealth")
            .map(|h| (s(h, "action"), s(h, "reason"))),
        usage: v
            .get("usage")
            .map(|u| (n(u, "used"), n(u, "size"), n(u, "cost"))),
        liveness: liveness.map(|l| s(l, "state")).unwrap_or_default(),
        can_stop_call: liveness
            .and_then(|l| l.get("canStopCall"))
            .and_then(Json::as_bool)
            == Some(true),
    }
}

/// The Check in card's ask button.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
enum Ask {
    #[default]
    Ready,
    Sending,
    Sent(&'static str),
}

/// A card's local state (`LaneRun` minus the transcript, which is the lane view's).
#[derive(Debug, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent flags of one card"
)]
pub(crate) struct Run {
    view: CardView,
    ask: Ask,
    /// A note for the card's line (`setLaneNote`), handed to the lane card's 6 s note store each frame.
    note: Option<String>,
    /// A stage request is in flight.
    staging: bool,
    /// A prompt, retry or drain stream is open.
    streaming: bool,
    stage_key: Option<rules::StageKey>,
    /// The Stop command button's state.
    stop_call: StopCall,
    /// The bars the card body showed last frame (status, approval request, liveness).
    bars: String,
    /// ui time of the last drain (`drainAt`).
    drain_at: f64,
    /// The request the card showed last frame.
    request: Option<Approval>,
    /// The whole text of the request is open under its buttons.
    ask_whole: bool,
    /// An answer is on its way to the engine.
    answering: bool,
    /// ui time the engine took the last answer.
    answered_at: Option<f64>,
    /// The id the last answer named; empty when the engine sends none.
    answered: String,
}

/// The Stop command button (`data-lane-stopcall`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StopCall {
    /// Shown while the poll says the call can be stopped.
    #[default]
    Ready,
    /// "Stopping...", disabled.
    Stopping,
    /// The engine stopped it: hidden until the next status poll.
    Stopped,
}

/// What the card shows open.
#[derive(Debug, Default, Clone, Copy)]
struct CardView {
    /// Only the header shows.
    collapsed: bool,
    /// The Check in card is open.
    checkin: bool,
}

/// What a control asked for this frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Act {
    /// The lane, the id of the request shown, allow, for the session.
    Answer(String, String, bool, bool),
    AutoOff(String),
    AutoAsk(String),
    AutoAccept(String, bool),
    Stop(String),
    Cancel(String),
    Retry(String),
    Respawn(String),
    Send(String),
    Model(String, String),
    StatusAsk(String),
    StopCall(String),
    Open(AreaId),
}

/// A reply that landed.
#[derive(Debug)]
enum Landed {
    /// The engine answered an [`Act::Answer`]: the open request when the answer named another one; an error is
    /// why it did not answer.
    Answered(String, Result<Option<Approval>, String>),
    /// Full auto-mode on was asked for: the lane, "all agents", and why it was refused.
    AutoOn(String, bool, Result<(), String>),
    /// Full auto-mode off was refused, and why.
    AutoStays(String, String),
    Removed(String),
    NotRemoved(String, Option<Json>),
    Respawned(String, Option<Json>),
    /// A stream ended: the lane, the prompt it carried when it was a send, the body.
    Stream(String, Option<Sent>, Result<String, String>),
    Staged(String, String, usize, Option<Json>),
    Model(String, String, Option<Json>),
    Asked(String, Option<Json>),
    CallStopped(String, Option<Json>),
}

/// A prompt that left the box, kept until the engine took it.
#[derive(Debug)]
struct Sent {
    text: String,
    images: Vec<LaneImage>,
}

/// The risk modal: which lane, the "all agents" box, and how the engine answered.
#[derive(Debug, Default)]
pub(crate) struct RiskModal {
    lane: String,
    all: bool,
    focused: bool,
    /// Accepted, and the engine has not answered yet.
    asking: bool,
    /// Why the engine did not turn it on.
    refused: Option<String>,
    /// The height of the box, the buttons and what is said there, from the last frame.
    foot: f32,
}

/// Whether a prompt stream ended before a turn began: no answer, no event, or an error first.
fn refused_prompt(r: &Result<String, String>) -> bool {
    r.as_ref().is_ok_and(|body| {
        body.lines()
            .filter_map(|x| serde_json::from_str::<Json>(x).ok())
            .find(|e| e["type"] != "ping")
            .is_none_or(|e| e["type"] == "error")
    }) || r.is_err()
}

/// The request that is open instead, when a `/api/fleet/answer` reply says that the one named is not.
fn changed_ask(body: &str) -> Option<Approval> {
    let d = data(body)?;
    let changed = d.get("changed").and_then(Json::as_bool) == Some(true);
    d.get("pendingApproval")
        .filter(|_| changed)
        .map(super::wire::approval)
}

/// `Ok` when a `/api/fleet/auto` reply says yes, else why not.
fn auto_reply(reply: Result<String, String>) -> Result<(), String> {
    let d = data(&reply?).ok_or("the engine's answer could not be read")?;
    if d.get("ok").and_then(Json::as_bool) == Some(true) {
        return Ok(());
    }
    Err(d
        .get("reason")
        .and_then(Json::as_str)
        .unwrap_or("the engine refused")
        .to_owned())
}

/// The write side's state between frames.
#[derive(Debug, Default)]
pub(crate) struct Actions {
    runs: HashMap<String, Run>,
    modal: Option<RiskModal>,
    /// The bolt to give focus back to when the modal closes.
    return_focus: Option<String>,
    todo: Vec<Act>,
    inbox: Arc<Mutex<Vec<Landed>>>,
    /// The card "Next that needs you" brought up, and when (ui time).
    pub(crate) focus: Option<(String, f64)>,
    /// The agent whose X was pressed last, where, and when (ui time) a press was last seen there.
    closing: Option<(String, egui::Pos2, f64)>,
    /// Wakes the frame loop when a reply lands.
    repaint: Option<egui::Context>,
}

/// Shows a prompt the engine just staged until the next poll: on the drain's list and on the
/// staged strip (`lane::queue`) alike.
fn stage_local(lane: &mut Lane, text: &str, images: usize) {
    let chip = staged_chip(text, images, 0);
    lane.acts.queued.push(Queued {
        text: chip.text.clone(),
        images: u64::try_from(images).unwrap_or(u64::MAX),
        files: 0,
    });
    lane.card.queued.push(super::lane::Staged {
        text: chip.text,
        images,
        files: 0,
    });
}

fn lane_mut<'a>(f: &'a mut Fleet, id: &str) -> Option<&'a mut Lane> {
    f.last.as_mut()?.lanes.iter_mut().find(|l| l.id == id)
}

/// The status a card shows from its engine status (`displayStatus` reads the same field).
fn set_status(lane: &mut Lane, status: &str) {
    status.clone_into(&mut lane.status);
    status.clone_into(&mut lane.shown);
}

impl Actions {
    fn push(&mut self, a: Act) {
        self.todo.push(a);
    }

    fn run_of(&mut self, id: &str) -> &mut Run {
        self.runs.entry(id.to_owned()).or_default()
    }

    fn note(&mut self, id: &str, text: impl Into<String>) {
        self.run_of(id).note = Some(text.into());
    }

    /// Sends `path` with `body`; the reply lands through `wrap`.
    fn post(
        &self,
        ctx: &AreaCtx<'_>,
        path: &str,
        body: &Json,
        wrap: impl FnOnce(Result<String, String>) -> Option<Landed> + Send + 'static,
    ) {
        let inbox = Arc::clone(&self.inbox);
        let repaint = self.repaint.clone();
        ctx.engine().call(
            EngineCall::post(path, body.to_string()),
            Box::new(move |reply| {
                if let Some(l) = wrap(reply.map_err(|e| e.to_string())) {
                    inbox.lock().unwrap_or_else(PoisonError::into_inner).push(l);
                }
                if let Some(c) = repaint {
                    c.request_repaint();
                }
            }),
        );
    }

    /// Sends what the controls asked for, lands the replies, and drains idle lanes.
    pub(crate) fn run(&mut self, f: &mut Fleet, ctx: &AreaCtx<'_>, egui: &egui::Context, now: f64) {
        self.repaint = Some(egui.clone());
        self.end_closing(egui);
        for a in std::mem::take(&mut self.todo) {
            self.act(a, f, ctx);
        }
        let landed =
            std::mem::take(&mut *self.inbox.lock().unwrap_or_else(PoisonError::into_inner));
        for l in landed {
            self.land(l, f, now);
        }
        let ids: Vec<String> = f
            .last
            .iter()
            .flat_map(|s| s.lanes.iter().map(|l| l.id.clone()))
            .collect();
        // A card gone from the poll takes its local state with it, unless its lane is still coming back.
        if f.last.as_ref().is_none_or(|s| !s.restoring) {
            self.runs.retain(|k, _| ids.contains(k));
        }
        for (id, run) in &mut self.runs {
            if let Some(text) = run.note.take() {
                f.lanes.note(id, now, &text);
            }
        }
        for id in ids {
            self.maybe_drain(&id, f, ctx, now);
        }
    }

    fn act(&mut self, act: Act, f: &mut Fleet, ctx: &AreaCtx<'_>) {
        match act {
            Act::Answer(..)
            | Act::AutoOff(_)
            | Act::AutoAsk(_)
            | Act::AutoAccept(..)
            | Act::Stop(_)
            | Act::Cancel(_)
            | Act::Retry(_)
            | Act::Respawn(_) => self.lane_act(act, f, ctx),
            Act::Send(_) | Act::StatusAsk(_) | Act::StopCall(_) => self.queue_act(act, f, ctx),
            _ => self.view_act(act, ctx),
        }
    }

    /// Answers the request `ask` names, which is the one the card painted.
    fn answer(
        &mut self,
        id: String,
        ask: String,
        mut body: Json,
        f: &mut Fleet,
        ctx: &AreaCtx<'_>,
    ) {
        if let Some(lane) = lane_mut(f, &id) {
            lane.approval = None;
            set_status(lane, "working");
        }
        if !ask.is_empty() {
            body["askId"] = json!(ask);
        }
        let run = self.run_of(&id);
        run.answering = true;
        run.answered = ask;
        self.post(ctx, "/api/fleet/answer", &body, move |reply| {
            Some(Landed::Answered(id, reply.map(|b| changed_ask(&b))))
        });
    }

    /// Approvals, auto-mode, stop and the recovery writes.
    fn lane_act(&mut self, act: Act, f: &mut Fleet, ctx: &AreaCtx<'_>) {
        let none = |_reply| None;
        match act {
            Act::Answer(id, ask, allow, session) => {
                let mut body = json!({ "laneId": id, "allow": allow });
                if session {
                    body["scope"] = json!("session");
                }
                self.answer(id, ask, body, f, ctx);
            }
            Act::AutoOff(id) => {
                if let Some(lane) = lane_mut(f, &id) {
                    lane.acts.auto = false;
                }
                let body = json!({ "laneId": id, "on": false });
                self.post(ctx, "/api/fleet/auto", &body, move |reply| {
                    let why = auto_reply(reply).err()?;
                    Some(Landed::AutoStays(id, why))
                });
            }
            Act::AutoAsk(id) => {
                self.modal = Some(RiskModal {
                    lane: id.clone(),
                    ..RiskModal::default()
                });
                self.return_focus = Some(id);
            }
            Act::AutoAccept(id, all) => {
                let body = if all {
                    json!({ "on": true, "acceptRisk": true })
                } else {
                    json!({ "laneId": id, "on": true, "acceptRisk": true })
                };
                self.post(ctx, "/api/fleet/auto", &body, move |reply| {
                    Some(Landed::AutoOn(id, all, auto_reply(reply)))
                });
            }
            Act::Stop(id) => {
                let stopped = lane_mut(f, &id).is_some_and(|lane| lane.status == "stopped");
                if stopped {
                    // `dismissLane`: the card leaves once the engine says so, else it says why it stays.
                    let gone = id.clone();
                    self.post(
                        ctx,
                        "/api/fleet/remove",
                        &json!({ "laneId": id }),
                        move |reply| {
                            let d = reply.ok().as_deref().and_then(data);
                            match d.as_ref().and_then(|d| d.get("ok")?.as_bool()) {
                                Some(true) => Some(Landed::Removed(gone)),
                                _ => Some(Landed::NotRemoved(gone, d)),
                            }
                        },
                    );
                } else {
                    if let Some(lane) = lane_mut(f, &id) {
                        set_status(lane, "stopped");
                    }
                    self.post(ctx, "/api/fleet/stop", &json!({ "laneId": id }), none);
                }
            }
            Act::Cancel(id) => self.post(ctx, "/api/fleet/cancel", &json!({ "laneId": id }), none),
            Act::Retry(id) => {
                if self.run_of(&id).streaming {
                    return;
                }
                self.run_of(&id).streaming = true;
                if let Some(lane) = lane_mut(f, &id) {
                    set_status(lane, "working");
                }
                let key = id.clone();
                self.post(
                    ctx,
                    "/api/fleet/retry",
                    &json!({ "laneId": id }),
                    move |reply| Some(Landed::Stream(key, None, reply)),
                );
            }
            Act::Respawn(id) => {
                if let Some(lane) = lane_mut(f, &id) {
                    set_status(lane, "starting");
                }
                let key = id.clone();
                self.post(
                    ctx,
                    "/api/fleet/respawn",
                    &json!({ "laneId": id }),
                    move |reply| Some(Landed::Respawned(key, reply.ok().as_deref().and_then(data))),
                );
            }
            _ => {}
        }
    }

    /// The composer, model, Check in and staged-strip writes.
    fn queue_act(&mut self, act: Act, f: &mut Fleet, ctx: &AreaCtx<'_>) {
        match act {
            Act::Send(id) => self.send(&id, f, ctx),
            Act::StatusAsk(id) => {
                self.run_of(&id).ask = Ask::Sending;
                let key = id.clone();
                let body = json!({ "target": id, "text": LANE_STATUS_ASK, "live": true });
                self.post(ctx, "/api/interject", &body, move |reply| {
                    Some(Landed::Asked(
                        key,
                        reply.ok().and_then(|b| serde_json::from_str(&b).ok()),
                    ))
                });
            }
            Act::StopCall(id) => {
                self.run_of(&id).stop_call = StopCall::Stopping;
                let key = id.clone();
                self.post(
                    ctx,
                    "/api/liveness/stop-call",
                    &json!({ "target": id }),
                    move |reply| {
                        Some(Landed::CallStopped(
                            key,
                            reply.ok().as_deref().and_then(data),
                        ))
                    },
                );
            }
            _ => {}
        }
    }

    /// The model pick and navigation (boards, layouts and Next are the dock's).
    fn view_act(&mut self, act: Act, ctx: &AreaCtx<'_>) {
        match act {
            Act::Model(id, model) => {
                let key = id.clone();
                let m = model.clone();
                self.post(
                    ctx,
                    "/api/fleet/model",
                    &json!({ "laneId": id, "model": model }),
                    move |reply| Some(Landed::Model(key, m, reply.ok().as_deref().and_then(data))),
                );
            }
            Act::Open(area) => ctx.open(area),
            _ => {}
        }
    }

    /// `sendPrompt` for the text this port's composer holds.
    fn send(&mut self, id: &str, f: &mut Fleet, ctx: &AreaCtx<'_>) {
        // The composer's draft and images live with the lane card (`lane::Lanes`), where an
        // Update loads a staged prompt.
        let (draft, images, _) = f.lanes.composer(id);
        let text = draft.trim().to_owned();
        let pics = super::lane::images_json(images);
        let n_pics = images.len();
        // `stageSignature`: images by type and length, so a different picture is a new draft.
        let sig = json!([
            text,
            images
                .iter()
                .map(|im| format!("{}:{}", im.mime_type, im.data.len()))
                .collect::<Vec<_>>()
        ])
        .to_string();
        let Some(lane) = lane_mut(f, id) else { return };
        let status = lane.status.clone();
        let run = self.runs.entry(id.to_owned()).or_default();
        if text.is_empty() && n_pics == 0 {
            return;
        }
        if run.staging {
            run.note = Some(
                "Still staging your last prompt. It stays in the box until the engine confirms it."
                    .into(),
            );
            return;
        }
        let key = rules::stage_key_for(run.stage_key.take(), sig, rules::new_stage_id);
        run.stage_key = Some(key.clone());
        let mut body = json!({ "laneId": id, "text": text, "stageId": key.id });
        if n_pics > 0 {
            body["images"] = pics;
        }
        let key = id.to_owned();
        if lane_stages(LaneActivity {
            streaming: run.streaming,
            status: &status,
        }) {
            run.staging = true;
            self.post(ctx, "/api/fleet/queue", &body, move |reply| {
                Some(Landed::Staged(
                    key,
                    text,
                    n_pics,
                    reply.ok().as_deref().and_then(data),
                ))
            });
            return;
        }
        run.streaming = true;
        run.note = None;
        set_status(lane, "working");
        let (draft, images, _) = f.lanes.composer(id);
        draft.clear();
        let images = std::mem::take(images);
        f.lanes.sent(id, Some(&text));
        let sent = Sent { text, images };
        self.post(ctx, "/api/fleet/prompt", &body, move |r| {
            Some(Landed::Stream(key, Some(sent), r))
        });
    }

    /// `pollLaneView` (P-FLEET.DRAIN1): a poll asked (ui time `asked`) before a lane's last drain
    /// still lists the popped head, so that lane keeps its local `queued` and `status`.
    pub(crate) fn keep_drained(
        &mut self,
        polled: &mut super::wire::FleetStatus,
        asked: f64,
        local: Option<&super::wire::FleetStatus>,
    ) {
        // A stopped call's button is the poll's to show again (`paintProgress`).
        for run in self.runs.values_mut() {
            if run.stop_call == StopCall::Stopped {
                run.stop_call = StopCall::Ready;
            }
        }
        for lane in &mut polled.lanes {
            let run = self.runs.get(&lane.id);
            // A status asked before the engine took the answer still lists the answered request.
            let listed = lane.approval.as_ref().map_or("", |x| x.id.as_str());
            let answered = run.is_some_and(|r| {
                r.answered == listed && (r.answering || r.answered_at.is_some_and(|t| asked <= t))
            });
            let shown = local.and_then(|s| s.lanes.iter().find(|l| l.id == lane.id));
            if answered && lane.status == "needs-approval" {
                // The refusal may have brought the open request already.
                lane.approval = shown.and_then(|l| l.approval.clone());
                let status = if lane.approval.is_some() {
                    "needs-approval"
                } else {
                    "working"
                };
                set_status(lane, status);
            }
            let drained = run.is_some_and(|r| asked <= r.drain_at);
            if let Some(l) = shown.filter(|_| drained) {
                lane.acts.queued.clone_from(&l.acts.queued);
                lane.card.queued.clone_from(&l.card.queued);
                lane.status.clone_from(&l.status);
                lane.shown.clone_from(&l.shown);
            }
        }
    }

    /// `maybeDrain`.
    fn maybe_drain(&mut self, id: &str, f: &mut Fleet, ctx: &AreaCtx<'_>, now: f64) {
        // `pushingLanes` holds the queue while a Push now from this lane runs (P-PUSH.PAR1), and a
        // staged-strip click not yet sent must land before the head is popped.
        let pushing = f.lanes.holds_queue(id);
        let Some(lane) = lane_mut(f, id) else { return };
        let run = self.runs.entry(id.to_owned()).or_default();
        if !rules::lane_drain_ready(rules::Drain {
            streaming: run.streaming,
            queued: lane.acts.queued.len(),
            status: &lane.status,
            pushing,
        }) {
            return;
        }
        let next = lane.acts.queued.remove(0);
        if !lane.card.queued.is_empty() {
            lane.card.queued.remove(0);
        }
        run.drain_at = now;
        run.streaming = true;
        run.note = Some(format!(
            "Running the next staged prompt: {}",
            rules::drained_text(&next.text, next.images, next.files)
        ));
        set_status(lane, "working");
        f.lanes.sent(id, Some(&next.text));
        let k = id.to_owned();
        self.post(
            ctx,
            "/api/fleet/drain",
            &json!({ "laneId": id }),
            move |r| Some(Landed::Stream(k, None, r)),
        );
    }

    #[expect(clippy::too_many_lines, reason = "one arm per reply kind, each short")]
    fn land(&mut self, l: Landed, f: &mut Fleet, now: f64) {
        let reason = |d: &Option<Json>, dflt: &str| {
            d.as_ref()
                .and_then(|d| d.get("reason")?.as_str().map(str::to_owned))
                .unwrap_or_else(|| dflt.to_owned())
        };
        let ok = |d: &Option<Json>| d.as_ref().and_then(|d| d.get("ok")?.as_bool()) == Some(true);
        match l {
            Landed::Answered(id, r) => {
                let run = self.run_of(&id);
                run.answering = false;
                run.answered_at = Some(now);
                match r {
                    Ok(None) => {}
                    Ok(Some(open)) => {
                        run.note = Some(ASK_CHANGED.to_owned());
                        if let Some(lane) = lane_mut(f, &id) {
                            lane.approval = Some(open);
                            set_status(lane, "needs-approval");
                        }
                    }
                    Err(e) => {
                        run.note = Some(format!(
                            "Your answer may not have reached the agent: {e}. If it still waits, it asks again here."
                        ));
                    }
                }
            }
            Landed::AutoOn(id, all, Ok(())) => {
                for lane in f.last.iter_mut().flat_map(|s| s.lanes.iter_mut()) {
                    if all || lane.id == id {
                        lane.acts.auto = true;
                    }
                }
                if self
                    .modal
                    .as_ref()
                    .is_some_and(|m| m.asking && m.lane == id)
                {
                    self.modal = None;
                }
            }
            Landed::AutoOn(id, _, Err(why)) => {
                let said = format!("Full auto-mode was not turned on: {why}.");
                match self.modal.as_mut().filter(|m| m.asking && m.lane == id) {
                    Some(m) => {
                        m.asking = false;
                        m.refused = Some(said);
                    }
                    None => self.note(&id, said),
                }
                f.status_at = None;
            }
            Landed::AutoStays(id, why) => {
                if let Some(lane) = lane_mut(f, &id) {
                    lane.acts.auto = true;
                }
                self.note(&id, format!("Full auto-mode is still on: {why}."));
                f.status_at = None;
            }
            Landed::Removed(id) => {
                if let Some(s) = f.last.as_mut() {
                    s.lanes.retain(|l| l.id != id);
                }
                self.runs.remove(&id);
                f.status_at = None;
            }
            Landed::NotRemoved(id, d) => {
                self.note(
                    &id,
                    reason(&d, "This agent was not removed: the engine did not answer."),
                );
                f.status_at = None;
            }
            Landed::Respawned(id, d) => {
                if ok(&d) {
                    if let Some(v) = d.as_ref().and_then(|d| d.get("lane"))
                        && let Some(lane) = lane_mut(f, &id)
                    {
                        *lane = super::wire::lane(v);
                    }
                } else {
                    self.note(&id, reason(&d, "the agent could not be restarted"));
                    f.status_at = None;
                }
            }
            Landed::Stream(id, mut sent, r) => {
                let run = self.run_of(&id);
                run.streaming = false;
                // Not taken: the prompt goes back into the box, ahead of anything typed since.
                if refused_prompt(&r)
                    && let Some(back) = sent.take()
                {
                    f.lanes.sent(&id, None);
                    let (draft, images, _) = f.lanes.composer(&id);
                    let newer = std::mem::replace(draft, back.text);
                    if !newer.trim().is_empty() {
                        draft.push('\n');
                        draft.push_str(&newer);
                    }
                    images.splice(0..0, back.images);
                    run.note =
                        Some("The agent did not take the prompt. It is back in the box.".into());
                }
                match r {
                    Err(e) => run.note = Some(e),
                    Ok(body) => {
                        for ev in body
                            .lines()
                            .filter_map(|x| serde_json::from_str::<Json>(x).ok())
                        {
                            match ev.get("type").and_then(Json::as_str) {
                                Some("staged") => {
                                    f.lanes.sent(&id, None);
                                    run.stage_key = None;
                                    run.note = Some("This agent was still busy, so your prompt was staged. It runs when the current turn ends.".into());
                                    if let (Some(lane), Some(sent)) =
                                        (lane_mut(f, &id), sent.as_ref())
                                    {
                                        stage_local(lane, &sent.text, sent.images.len());
                                    }
                                    break;
                                }
                                Some("error") => {
                                    run.note =
                                        ev.get("message").and_then(Json::as_str).map(str::to_owned);
                                }
                                Some(_) => run.stage_key = None,
                                None => {}
                            }
                        }
                    }
                }
                f.status_at = None;
            }
            Landed::Staged(id, text, n_pics, d) => {
                let run = self.run_of(&id);
                run.staging = false;
                if !ok(&d) {
                    run.note = Some(match d.as_ref().and_then(|d| d.get("reason")?.as_str()) {
                        Some(r) => format!("Not staged: {r}. Your prompt is still in the box."),
                        None => "Not staged: the engine did not answer in time. Your prompt is still in the box; press Stage again and it is staged once.".into(),
                    });
                    return;
                }
                run.stage_key = None;
                let (draft, images, _) = f.lanes.composer(&id);
                if draft.trim() == text {
                    draft.clear();
                    images.clear();
                }
                let dup = d.as_ref().and_then(|d| d.get("duplicate")?.as_bool()) == Some(true);
                if !dup && let Some(lane) = lane_mut(f, &id) {
                    stage_local(lane, &text, n_pics);
                }
            }
            Landed::Model(id, next, d) => {
                // A refusal leaves the lane's model as it was, so the select shows it again.
                if !ok(&d) {
                    let why = reason(&d, "the engine did not answer");
                    self.note(&id, format!("The model was not changed: {why}."));
                } else if let Some(lane) = lane_mut(f, &id) {
                    lane.acts.model = d
                        .as_ref()
                        .and_then(|d| d.get("model")?.as_str().map(str::to_owned))
                        .unwrap_or(next);
                    // Push now reads the lane card's model: it starts the new agent on this one.
                    lane.card.model.clone_from(&lane.acts.model);
                }
            }
            Landed::Asked(id, body) => {
                let accepted = body.as_ref().and_then(|b| b.get("ok")?.as_bool()) == Some(true);
                let open = lane_mut(f, &id).is_some_and(|l| l.acts.open_calls > 0);
                let run = self.run_of(&id);
                if accepted {
                    run.ask = Ask::Sent(if open {
                        "Queued - lands when the running call returns"
                    } else {
                        "Sent - answers at the next tool boundary"
                    });
                } else {
                    run.ask = Ask::Ready;
                    let why = match &body {
                        None => "LUCID could not reach its engine".to_owned(),
                        Some(b) => b
                            .get("error")
                            .and_then(Json::as_str)
                            .filter(|e| !e.is_empty())
                            .unwrap_or("the engine refused the note")
                            .to_owned(),
                    };
                    run.note = Some(format!("Status ask not sent: {why}."));
                }
            }
            Landed::CallStopped(id, d) => {
                let run = self.run_of(&id);
                let stopped = d.as_ref().and_then(|d| d.get("ok")?.as_bool()) == Some(true);
                run.stop_call = if stopped {
                    StopCall::Stopped
                } else {
                    StopCall::Ready
                };
                run.note = Some(reason(&d, "Stop command: the engine did not answer."));
            }
        }
    }
}
