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
use super::model::boards::{AgentState, LiveAgent, NextJump, next_board_name, next_needing_you};
use super::model::lane_view_model::{LaneActivity, lane_stages, staged_chip};
use super::wire::{Lane, data};
use crate::areas::{AreaCtx, AreaId, EngineCall};

pub(crate) use draw::{card_body, card_tools, header_tools, risk_modal};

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
pub(crate) struct Run {
    view: CardView,
    ask: Ask,
    /// The composer's text.
    draft: String,
    /// The card note line (`setLaneNote`).
    note: Option<String>,
    /// A stage request is in flight.
    staging: bool,
    /// A prompt, retry or drain stream is open.
    streaming: bool,
    stage_key: Option<rules::StageKey>,
    /// "Stopping..." on the Stop command button.
    stopping_call: bool,
    /// ui time of the last drain (`drainAt`).
    drain_at: f64,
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
    Answer(String, bool, bool),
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
    QueueRemove(String, usize),
    QueueMove(String, usize, i8),
    QueueTake(String, usize),
    QueueCopy(String, usize, bool),
    BoardAdd(String, String),
    BoardDrop(String, String),
    BoardNew(String),
    Layout(&'static str),
    Open(AreaId),
    Next,
}

/// A reply that landed.
#[derive(Debug)]
enum Landed {
    AutoOn(String, bool),
    Removed(String),
    NotRemoved(String, Option<Json>),
    Respawned(String, Option<Json>),
    Stream(String, Result<String, String>),
    Staged(String, String, Option<Json>),
    Model(String, String, Option<Json>),
    Asked(String, Option<Json>),
    CallStopped(String, Option<Json>),
    Taken(String, Option<Json>),
    Peeked(String, usize, bool, Option<Json>),
    BoardMade(String, Option<Json>),
    Boards,
}

/// The risk modal: which lane, and the "all agents" box.
#[derive(Debug, Default)]
pub(crate) struct RiskModal {
    lane: String,
    all: bool,
    focused: bool,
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
    last_jump: Option<NextJump>,
    /// The card "Next that needs you" brought up, and when (ui time).
    pub(crate) focus: Option<(String, f64)>,
    /// Wakes the frame loop when a reply lands.
    repaint: Option<egui::Context>,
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
        for a in std::mem::take(&mut self.todo) {
            self.act(a, f, ctx, now);
        }
        let landed =
            std::mem::take(&mut *self.inbox.lock().unwrap_or_else(PoisonError::into_inner));
        for l in landed {
            self.land(l, f, ctx, egui);
        }
        let ids: Vec<String> = f
            .last
            .iter()
            .flat_map(|s| s.lanes.iter().map(|l| l.id.clone()))
            .collect();
        // A card gone from the poll takes its local state with it.
        self.runs.retain(|k, _| ids.contains(k));
        for id in ids {
            self.maybe_drain(&id, f, ctx, now);
        }
    }

    fn act(&mut self, act: Act, f: &mut Fleet, ctx: &AreaCtx<'_>, now: f64) {
        match act {
            Act::Answer(..)
            | Act::AutoOff(_)
            | Act::AutoAsk(_)
            | Act::AutoAccept(..)
            | Act::Stop(_)
            | Act::Cancel(_)
            | Act::Retry(_)
            | Act::Respawn(_) => self.lane_act(act, f, ctx),
            Act::Send(_)
            | Act::StatusAsk(_)
            | Act::StopCall(_)
            | Act::QueueRemove(..)
            | Act::QueueMove(..)
            | Act::QueueTake(..)
            | Act::QueueCopy(..) => self.queue_act(act, f, ctx),
            _ => self.view_act(act, f, ctx, now),
        }
    }

    /// Approvals, auto-mode, stop and the recovery writes.
    fn lane_act(&mut self, act: Act, f: &mut Fleet, ctx: &AreaCtx<'_>) {
        let none = |_reply| None;
        match act {
            Act::Answer(id, allow, session) => {
                if let Some(lane) = lane_mut(f, &id) {
                    lane.approval = None;
                    set_status(lane, "working");
                }
                let mut body = json!({ "laneId": id, "allow": allow });
                if session {
                    body["scope"] = json!("session");
                }
                self.post(ctx, "/api/fleet/answer", &body, none);
            }
            Act::AutoOff(id) => {
                if let Some(lane) = lane_mut(f, &id) {
                    lane.acts.auto = false;
                }
                self.post(
                    ctx,
                    "/api/fleet/auto",
                    &json!({ "laneId": id, "on": false }),
                    none,
                );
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
                    let ok = reply
                        .ok()
                        .as_deref()
                        .and_then(data)
                        .and_then(|d| d.get("ok")?.as_bool());
                    (ok == Some(true)).then_some(Landed::AutoOn(id, all))
                });
            }
            Act::Stop(id) => {
                let stopped = lane_mut(f, &id).is_some_and(|lane| lane.status == "stopped");
                if stopped {
                    // `dismissLane`: the card leaves at once; a refusal puts it back with a note.
                    let gone = id.clone();
                    self.post(
                        ctx,
                        "/api/fleet/remove",
                        &json!({ "laneId": id }),
                        move |reply| {
                            let d = reply.ok().as_deref().and_then(data);
                            match d.as_ref().and_then(|d| d.get("ok")?.as_bool()) {
                                Some(false) => Some(Landed::NotRemoved(gone, d)),
                                _ => Some(Landed::Removed(gone)),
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
                    move |reply| Some(Landed::Stream(key, reply.map(|b| format!("\n{b}")))),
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
        let none = |_reply| None;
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
                self.run_of(&id).stopping_call = true;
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
            Act::QueueRemove(id, i) => {
                if let Some(lane) = lane_mut(f, &id)
                    && i < lane.acts.queued.len()
                {
                    lane.acts.queued.remove(i);
                }
                self.post(
                    ctx,
                    "/api/fleet/queue/remove",
                    &json!({ "laneId": id, "index": i }),
                    none,
                );
            }
            Act::QueueMove(id, i, dir) => {
                let Some(lane) = lane_mut(f, &id) else { return };
                let j = if dir < 0 {
                    i.checked_sub(1)
                } else {
                    Some(i + 1)
                };
                let Some(j) =
                    j.filter(|j| *j < lane.acts.queued.len() && i < lane.acts.queued.len())
                else {
                    return;
                };
                lane.acts.queued.swap(i, j);
                self.post(
                    ctx,
                    "/api/fleet/queue/move",
                    &json!({ "laneId": id, "index": i, "dir": dir }),
                    none,
                );
            }
            Act::QueueTake(id, i) => {
                // `editStaged`: Update never overwrites a draft.
                if !self.run_of(&id).draft.trim().is_empty() {
                    self.note(&id, "Update never overwrites a draft. Send, stage or clear this agent's composer, then press Update.");
                    return;
                }
                let Some(lane) = lane_mut(f, &id).filter(|lane| i < lane.acts.queued.len()) else {
                    return;
                };
                lane.acts.queued.remove(i);
                let key = id.clone();
                self.post(
                    ctx,
                    "/api/fleet/queue/take",
                    &json!({ "laneId": id, "index": i }),
                    move |reply| Some(Landed::Taken(key, reply.ok().as_deref().and_then(data))),
                );
            }
            Act::QueueCopy(id, i, remove) => {
                let key = id.clone();
                self.post(
                    ctx,
                    "/api/fleet/queue/peek",
                    &json!({ "laneId": id, "index": i }),
                    move |reply| {
                        Some(Landed::Peeked(
                            key,
                            i,
                            remove,
                            reply.ok().as_deref().and_then(data),
                        ))
                    },
                );
            }
            _ => {}
        }
    }

    /// Boards, layout, navigation and "Next that needs you".
    fn view_act(&mut self, act: Act, f: &mut Fleet, ctx: &AreaCtx<'_>, now: f64) {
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
            Act::BoardAdd(_, _) | Act::BoardDrop(_, _) if f.boards.is_none() => {}
            Act::BoardAdd(board, lane) => {
                self.board_agents(f, ctx, &board, &lane, "add");
            }
            Act::BoardDrop(board, lane) => {
                self.board_agents(f, ctx, &board, &lane, "drop");
            }
            Act::BoardNew(lane) => {
                let name = next_board_name(f.boards.as_ref());
                self.post(
                    ctx,
                    "/api/fleet/boards/create",
                    &json!({ "name": name }),
                    move |reply| {
                        Some(Landed::BoardMade(
                            lane,
                            reply.ok().as_deref().and_then(data),
                        ))
                    },
                );
            }
            Act::Layout(mode) => {
                let id = f.current.clone();
                let focus = super::model::boards::board_layout_of(f.boards.as_ref(), &id).focus;
                let mut body = json!({ "id": id, "layout": mode });
                if let Some(fc) = focus {
                    body["focus"] = json!(fc);
                }
                if let Some(v) = f.boards.as_mut() {
                    let layout = super::model::boards::BoardLayout::from_id(mode)
                        .unwrap_or(v.everything.layout);
                    match v.boards.iter_mut().find(|x| x.id == id) {
                        Some(x) => x.layout = layout,
                        None => v.everything.layout = layout,
                    }
                }
                self.post(ctx, "/api/fleet/boards/layout", &body, |_| {
                    Some(Landed::Boards)
                });
            }
            Act::Open(area) => ctx.open(area),
            Act::Next => {
                let live: Vec<LiveAgent> = f
                    .last
                    .iter()
                    .flat_map(|s| &s.lanes)
                    .map(|l| LiveAgent {
                        key: l.id.clone(),
                        needs: super::model::boards::needs_you(AgentState::Local {
                            displayed: &l.shown,
                        }),
                    })
                    .collect();
                if let Some(j) = next_needing_you(
                    f.boards.as_ref(),
                    &f.current,
                    &live,
                    self.last_jump.as_ref(),
                ) {
                    f.current.clone_from(&j.board);
                    self.focus = Some((j.key.clone(), now));
                    self.last_jump = Some(j);
                }
            }
            _ => {}
        }
    }

    fn board_agents(
        &mut self,
        f: &mut Fleet,
        ctx: &AreaCtx<'_>,
        board: &str,
        lane: &str,
        key: &'static str,
    ) {
        if let Some(b) = f
            .boards
            .as_mut()
            .and_then(|v| v.boards.iter_mut().find(|b| b.id == board))
        {
            if key == "add" {
                if !b.agents.iter().any(|a| a == lane) {
                    b.agents.push(lane.to_owned());
                }
            } else {
                b.agents.retain(|a| a != lane);
            }
        }
        let mut body = json!({ "id": board });
        body[key] = json!([lane]);
        self.post(ctx, "/api/fleet/boards/agents", &body, |_| {
            Some(Landed::Boards)
        });
    }

    /// `sendPrompt` for the text this port's composer holds.
    fn send(&mut self, id: &str, f: &mut Fleet, ctx: &AreaCtx<'_>) {
        let Some(lane) = lane_mut(f, id) else { return };
        let status = lane.status.clone();
        let run = self.runs.entry(id.to_owned()).or_default();
        let text = run.draft.trim().to_owned();
        if text.is_empty() {
            return;
        }
        if run.staging {
            run.note = Some(
                "Still staging your last prompt. It stays in the box until the engine confirms it."
                    .into(),
            );
            return;
        }
        let key = rules::stage_key_for(run.stage_key.take(), text.clone(), rules::new_stage_id);
        run.stage_key = Some(key.clone());
        let body = json!({ "laneId": id, "text": text, "stageId": key.id });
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
                    reply.ok().as_deref().and_then(data),
                ))
            });
            return;
        }
        run.draft.clear();
        run.streaming = true;
        run.note = None;
        set_status(lane, "working");
        let chip_text = text;
        self.post(ctx, "/api/fleet/prompt", &body, move |r| {
            Some(Landed::Stream(key, r.map(|b| format!("{chip_text}\n{b}"))))
        });
    }

    /// `pollLaneView` (P-FLEET.DRAIN1): a poll asked (ui time `asked`) before a lane's last drain
    /// still lists the popped head, so that lane keeps its local `queued` and `status`.
    pub(crate) fn keep_drained(
        &self,
        polled: &mut super::wire::FleetStatus,
        asked: f64,
        local: Option<&super::wire::FleetStatus>,
    ) {
        for lane in &mut polled.lanes {
            let drained = self.runs.get(&lane.id).is_some_and(|r| asked <= r.drain_at);
            if let Some(l) = local
                .and_then(|s| s.lanes.iter().find(|l| l.id == lane.id))
                .filter(|_| drained)
            {
                lane.acts.queued.clone_from(&l.acts.queued);
                lane.status.clone_from(&l.status);
                lane.shown.clone_from(&l.shown);
            }
        }
    }

    /// `maybeDrain`.
    fn maybe_drain(&mut self, id: &str, f: &mut Fleet, ctx: &AreaCtx<'_>, now: f64) {
        let Some(lane) = lane_mut(f, id) else { return };
        let run = self.runs.entry(id.to_owned()).or_default();
        if !rules::lane_drain_ready(rules::Drain {
            streaming: run.streaming,
            queued: lane.acts.queued.len(),
            status: &lane.status,
            pushing: false,
        }) {
            return;
        }
        let next = lane.acts.queued.remove(0);
        run.drain_at = now;
        run.streaming = true;
        run.note = Some(format!(
            "Running the next staged prompt: {}",
            rules::drained_text(&next.text, next.images, next.files)
        ));
        set_status(lane, "working");
        let k = id.to_owned();
        self.post(
            ctx,
            "/api/fleet/drain",
            &json!({ "laneId": id }),
            move |r| Some(Landed::Stream(k, r.map(|b| format!("\n{b}")))),
        );
    }

    #[expect(clippy::too_many_lines, reason = "one arm per reply kind, each short")]
    fn land(&mut self, l: Landed, f: &mut Fleet, ctx: &AreaCtx<'_>, egui: &egui::Context) {
        let reason = |d: &Option<Json>, dflt: &str| {
            d.as_ref()
                .and_then(|d| d.get("reason")?.as_str().map(str::to_owned))
                .unwrap_or_else(|| dflt.to_owned())
        };
        let ok = |d: &Option<Json>| d.as_ref().and_then(|d| d.get("ok")?.as_bool()) == Some(true);
        match l {
            Landed::AutoOn(id, all) => {
                for lane in f.last.iter_mut().flat_map(|s| s.lanes.iter_mut()) {
                    if all || lane.id == id {
                        lane.acts.auto = true;
                    }
                }
            }
            Landed::Removed(id) => {
                if let Some(s) = f.last.as_mut() {
                    s.lanes.retain(|l| l.id != id);
                }
                self.runs.remove(&id);
                f.status_at = None;
            }
            Landed::NotRemoved(id, d) => {
                self.note(&id, reason(&d, "that agent could not be dismissed"));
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
            Landed::Stream(id, r) => {
                let run = self.run_of(&id);
                run.streaming = false;
                match r {
                    Err(e) => run.note = Some(e),
                    Ok(body) => {
                        let (sent, events) = body.split_once('\n').unwrap_or(("", &body));
                        for ev in events
                            .lines()
                            .filter_map(|x| serde_json::from_str::<Json>(x).ok())
                        {
                            match ev.get("type").and_then(Json::as_str) {
                                Some("staged") => {
                                    run.stage_key = None;
                                    run.note = Some("This agent was still busy, so your prompt was staged. It runs when the current turn ends.".into());
                                    let chip = staged_chip(sent, 0, 0);
                                    if let Some(lane) = lane_mut(f, &id) {
                                        lane.acts.queued.push(Queued {
                                            text: chip.text,
                                            images: 0,
                                            files: 0,
                                        });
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
            Landed::Staged(id, text, d) => {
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
                if run.draft.trim() == text {
                    run.draft.clear();
                }
                let dup = d.as_ref().and_then(|d| d.get("duplicate")?.as_bool()) == Some(true);
                if !dup && let Some(lane) = lane_mut(f, &id) {
                    let c = staged_chip(&text, 0, 0);
                    lane.acts.queued.push(Queued {
                        text: c.text,
                        images: 0,
                        files: 0,
                    });
                }
            }
            Landed::Model(id, next, d) => {
                if ok(&d)
                    && let Some(lane) = lane_mut(f, &id)
                {
                    lane.acts.model = d
                        .as_ref()
                        .and_then(|d| d.get("model")?.as_str().map(str::to_owned))
                        .unwrap_or(next);
                }
                // A refusal leaves the lane's model as it was, so the picker shows it again.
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
                run.stopping_call = false;
                run.note = Some(reason(&d, "Stop command: the engine did not answer."));
            }
            Landed::Taken(id, d) => {
                let item = d.as_ref().filter(|_| ok(&d)).and_then(|d| d.get("item"));
                if let Some(it) = item {
                    let text = it
                        .get("text")
                        .and_then(Json::as_str)
                        .unwrap_or("")
                        .to_owned();
                    if self.run_of(&id).draft.trim().is_empty() {
                        self.run_of(&id).draft = text;
                    } else {
                        // `editStaged`: typed into while the take was in flight, so the item goes
                        // back on the end of the queue rather than over the draft.
                        self.post(
                            ctx,
                            "/api/fleet/queue",
                            &json!({ "laneId": id, "text": text, "stageId": rules::new_stage_id() }),
                            |_reply| Some(Landed::Boards),
                        );
                        self.note(&id, "Your composer got a draft first, so the staged prompt went back on the end of the queue.");
                        f.status_at = None;
                    }
                } else {
                    self.note(
                        &id,
                        format!("Not updated: {}.", reason(&d, "the engine did not answer")),
                    );
                    f.status_at = None;
                }
            }
            Landed::Peeked(id, i, remove, d) => {
                let Some(text) = d
                    .as_ref()
                    .filter(|_| ok(&d))
                    .and_then(|d| d.get("item")?.get("text")?.as_str().map(str::to_owned))
                else {
                    self.note(
                        &id,
                        format!("Not copied: {}.", reason(&d, "the engine did not answer")),
                    );
                    return;
                };
                egui.copy_text(text.clone());
                if remove {
                    if let Some(lane) = lane_mut(f, &id)
                        && i < lane.acts.queued.len()
                    {
                        lane.acts.queued.remove(i);
                    }
                    self.post(
                        ctx,
                        "/api/fleet/queue/remove",
                        &json!({ "laneId": id, "index": i, "expect": text }),
                        |_| None,
                    );
                }
            }
            Landed::BoardMade(lane, d) => {
                let made = d.as_ref().and_then(|d| {
                    d.get("boards")?
                        .as_array()?
                        .last()?
                        .get("id")?
                        .as_str()
                        .map(str::to_owned)
                });
                if let Some(b) = made {
                    self.post(
                        ctx,
                        "/api/fleet/boards/agents",
                        &json!({ "id": b, "add": [lane] }),
                        |_| Some(Landed::Boards),
                    );
                }
                f.boards_at = None;
            }
            Landed::Boards => f.boards_at = None,
        }
    }
}
