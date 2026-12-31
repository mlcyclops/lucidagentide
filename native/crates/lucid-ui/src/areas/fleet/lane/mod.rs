// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The lane card's transcript, progress strip and ring (port of `desktop/renderer/lane_view.ts`,
//! `lane_transcript.ts`, and `paintProgress`, `paintRing`, `syncFollow`, `backfill` of `fleet_grid.ts`).
//!
//! Settled turns come from `GET /api/fleet/transcript`: once when the card first shows, every status poll
//! (2.5 s) for the lanes [`pick_follows`] picks (busy or promoted, at most [`FOLLOW_MAX`]), when a watched
//! turn ends, and for any other lane when its turn count or status changes. The running turn of the picked
//! lanes streams in through [`live`]; a busy lane past the cap shows a working line instead.

mod live;
mod progress;
mod push;
mod queue;
mod transcript;
mod view;

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex, PoisonError};

use serde_json::Value as Json;

use super::super::chat::parts::document::Links;
use super::super::{AreaCtx, EngineCall};
use super::model::dock::{
    FOLLOW_MAX, FollowCandidate, FollowState, lane_busy, pick_follows, should_follow,
};
use super::wire::{FleetStatus, Lane};
pub(crate) use queue::{Staged, images_json};
pub(super) use view::{
    attach_strip, copy_all_button, lane_pane, progress_strip, queue_strip, ring, ring_of,
};

/// The card's part of `LaneView`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct LaneWire {
    /// `progress`.
    pub(crate) progress: Option<progress::Progress>,
    /// `waiting`.
    pub(crate) waiting: Option<progress::Wait>,
    /// The main composer drives this lane.
    pub(crate) promoted: bool,
    /// `lastActivityAt`, epoch ms.
    pub(crate) last_activity_at: i64,
    /// `model`, for a parallel push on the source's model.
    pub(crate) model: String,
    /// `queued`: the staged prompts.
    pub(crate) queued: Vec<queue::Staged>,
}

impl LaneWire {
    /// Reads the card fields of one `LaneView`.
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "an epoch ms; `as` saturates"
    )]
    pub(crate) fn read(v: &Json) -> Self {
        Self {
            progress: progress::parse_progress(v),
            waiting: progress::parse_wait(v),
            promoted: v.get("promoted").and_then(Json::as_bool) == Some(true),
            last_activity_at: v
                .get("lastActivityAt")
                .and_then(Json::as_f64)
                .unwrap_or(0.0) as i64,
            model: v
                .get("model")
                .and_then(Json::as_str)
                .unwrap_or("")
                .to_owned(),
            queued: queue::parse_queued(v),
        }
    }
}

/// A card's transcript reads.
#[derive(Debug, Default)]
struct Reads {
    /// A read is in flight.
    seeding: bool,
    /// Read again once the one in flight lands (it may predate what is wanted now).
    again: bool,
    /// The first read was asked.
    once: bool,
}

/// One card's transcript state, kept between frames and polls.
#[derive(Debug, Default)]
struct Card {
    log: transcript::LaneLog,
    /// The turn running now, as it streams.
    live: live::Live,
    /// Where the transcript reads stand.
    read: Reads,
    /// Turn count and status at the last read, to tell when a non-followed lane changed.
    turns: u64,
    status: String,
    /// Parsed markdown of each settled reply, by turn id.
    docs: HashMap<String, lucid_ui_kit::markdown::Doc>,
    /// The copy button that confirms, and when it was pressed (s).
    copied: Option<(String, f64)>,
    /// A catch-up jump to apply on the next frame.
    jump: Option<f32>,
    /// The catch-up pair showed last frame (controls keep out of its corner).
    jump_shown: bool,
    /// Measured height of each turn, by id, so turns outside the viewport are skipped.
    heights: HashMap<String, f32>,
    /// The content width those heights were measured at.
    heights_width: f32,
    /// The pane's largest scroll offset, as of last frame.
    bottom: f32,
    /// `setLaneNote`: a transient note and when it was set (s).
    note: Option<(String, f64)>,
    /// The staged prompts shown until the next status poll (an optimistic remove, reorder or take).
    queued: Option<Vec<queue::Staged>>,
    /// A parallel push from this lane is in flight.
    pushing: bool,
    /// A push from this lane waiting for its new lane to take the prompt.
    accept: Option<queue::Accept>,
    /// When a staged-prompt control last changed the queue (s): the engine works by index, so the strip
    /// takes no other control until a status asked after it lands.
    held_at: Option<f64>,
    /// The composer's text.
    draft: String,
    /// Images riding the next prompt (from an Update).
    images: Vec<super::model::lane_view_model::LaneImage>,
    /// Move focus into the composer next frame.
    focus: bool,
    /// Content height last frame, to tell when new content landed and how far the reader was from the end.
    content_h: f32,
}

/// Transcript replies by lane id: `Some` records, or `None` when the read failed.
type Inbox = HashMap<String, Option<Vec<transcript::Record>>>;

/// Every card's state.
#[derive(Debug, Default)]
pub(super) struct Lanes {
    cards: HashMap<String, Card>,
    inbox: Arc<Mutex<Inbox>>,
    /// A status poll landed since the last frame: follows are read once per poll, and optimistic queues drop.
    landed: bool,
    /// An event says the lane's state changed: the area asks the status at once.
    wake: bool,
    /// The lanes that hold a watch.
    follows: Vec<String>,
    /// A click in this draw, paired with the card that painted the link.
    clicked: Option<(String, String)>,
    /// A question belongs to one lane, working folder and incarnation.
    links: Links<(String, String, u64)>,
    /// When the shown status landed (s), to age its progress sample.
    seen: Option<f64>,
    /// Controls pressed since the last frame, by lane id.
    actions: Vec<(String, queue::Action)>,
    /// Replies to those controls.
    events: Arc<Mutex<Vec<(String, queue::Ev)>>>,
    /// Text a settled control wants on the clipboard (the view writes it; it holds the egui context).
    copy_out: Option<String>,
    /// Copy and remove: the remove waits until the view has written the copy.
    after_copy: Option<(String, usize, queue::Item)>,
    /// The view wrote `copy_out` this frame.
    copy_written: bool,
    /// Numbers each push, so a late answer settles only its own.
    push_seq: u64,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Lanes {
    /// Moves landed transcript replies into the cards.
    fn land(&mut self) {
        let landed =
            std::mem::take(&mut *self.inbox.lock().unwrap_or_else(PoisonError::into_inner));
        for (id, recs) in landed {
            let Some(c) = self.cards.get_mut(&id) else {
                continue;
            };
            c.read.seeding = false;
            // A failed read keeps what the card shows.
            if let Some(r) = recs {
                c.log.apply_seed(&r);
                // This read was asked before the turn ended when another is due: it may lack it.
                if !c.read.again {
                    c.live.settling = None;
                }
                for t in &c.log.turns {
                    if t.role == super::model::dock::Role::Assistant && !c.docs.contains_key(&t.id)
                    {
                        c.docs
                            .insert(t.id.clone(), lucid_ui_kit::markdown::parse_chat(&t.text));
                    }
                }
            }
        }
    }

    /// One lane's composer: its draft, the images riding the next prompt, and a pending focus
    /// request (an Update loads a staged prompt here; the card actions' composer sends it).
    pub(crate) fn composer(
        &mut self,
        id: &str,
    ) -> (
        &mut String,
        &mut Vec<super::model::lane_view_model::LaneImage>,
        &mut bool,
    ) {
        let c = self.cards.entry(id.to_owned()).or_default();
        (&mut c.draft, &mut c.images, &mut c.focus)
    }

    /// The lane's staged queue must not drain now: a Push now from it is in flight, or a
    /// staged-strip click on it has not been sent yet.
    pub(crate) fn holds_queue(&self, id: &str) -> bool {
        self.cards.get(id).is_some_and(|c| c.pushing) || self.actions.iter().any(|(k, _)| k == id)
    }

    /// `setLaneNote` from the card actions: the card's one transient note line.
    pub(crate) fn note(&mut self, id: &str, now: f64, text: &str) {
        self.cards.entry(id.to_owned()).or_default().note(now, text);
    }

    /// The card sent `prompt` to the lane, or took it back: it was staged behind a running turn.
    pub(crate) fn sent(&mut self, id: &str, prompt: Option<&str>) {
        let c = self.cards.entry(id.to_owned()).or_default();
        c.live.now.prompt = prompt.map(str::to_owned);
    }

    /// A status poll answered. `asked` is when it was asked: a card whose queue a control changed after that
    /// keeps its own view and its hold, since this answer may still list the item it acted on.
    pub(super) fn status_landed(&mut self, asked: Option<f64>) {
        self.landed = true;
        for c in self.cards.values_mut() {
            if c.held_at.is_some_and(|h| asked.is_none_or(|a| a <= h)) {
                continue;
            }
            c.held_at = None;
            c.queued = None;
        }
    }

    pub(super) fn cancel_link(&mut self) {
        self.links.cancel();
    }

    /// Consume the click before the next status poll can replace the lane. Recheck its
    /// identity every frame, including while the policy checks are in flight.
    pub(super) fn links_ui(
        &mut self,
        ui: &egui::Ui,
        ctx: &AreaCtx<'_>,
        status: Option<&FleetStatus>,
    ) {
        if let Some((id, url)) = self.clicked.take() {
            let Some(lane) = status.and_then(|s| s.lanes.iter().find(|l| l.id == id)) else {
                self.links.cancel();
                if ctx.open_external(&url).is_err() {
                    ctx.toast(lucid_ui_kit::widgets::ToastOpts::new(
                        "Link not opened",
                        "The lane is unavailable.",
                    ));
                }
                return;
            };
            let source = (id, lane.cwd.clone(), lane.respawns);
            self.links
                .click(ui.ctx(), ctx, url, source, Some(&lane.cwd));
        }
        self.links.show(ui.ctx(), ctx, |(id, cwd, respawns)| {
            status.is_some_and(|s| {
                !s.restoring
                    && s.lanes
                        .iter()
                        .any(|l| &l.id == id && &l.cwd == cwd && l.respawns == *respawns)
            })
        });
    }

    /// Runs pressed controls, settles their replies, and asks the transcript reads due this frame.
    pub(super) fn poll(&mut self, ctx: &AreaCtx<'_>, status: &FleetStatus, now: f64) {
        let lanes = &status.lanes[..];
        self.land();
        self.remove_after_copy(ctx);
        self.run_actions(ctx, lanes, now);
        self.settle(ctx, lanes, now);
        // A pushed lane's card exists before the poll that lists it. While the engine brings its lanes
        // back, a missing one keeps its draft.
        self.cards.retain(|id, c| {
            status.restoring
                || lanes.iter().any(|l| &l.id == id)
                || !c.log.turns.is_empty() && !c.read.once
        });
        let fresh = std::mem::take(&mut self.landed);
        if fresh {
            self.seen = Some(now);
            self.accept_started(ctx, lanes);
        }
        // Ranked every frame: a prompt sent from the card makes its lane busy before the next poll, and
        // the watch must be open before the first words.
        let picked = follows(lanes, &self.follows);
        for l in lanes {
            let c = self.cards.entry(l.id.clone()).or_default();
            let watched = picked.contains(&l.id);
            if !watched && self.follows.contains(&l.id) && lane_busy(&l.status) {
                c.live.forget();
            }
            let asks = c.live.sync(ctx, &l.id, watched, now);
            self.wake |= asks.status;
            // A read in flight may predate the end of the turn.
            c.read.again |= asks.settle;
            let followed = fresh && watched;
            // `changed` clears itself on the read below, so it needs no poll gate.
            let changed = c.turns != l.turns || c.status != l.status;
            let want = !c.read.once || followed || changed || (c.read.again && !c.read.seeding);
            // The record of a turn that streams here holds its prompt and its calls already: read now, they
            // would show twice. The end of the turn asks for it.
            let streams = !c.live.now.is_empty() && lane_busy(&l.status);
            if !want || c.read.once && streams {
                continue;
            }
            if c.read.seeding {
                c.read.again = true;
                continue;
            }
            c.read.once = true;
            c.read.again = false;
            c.read.seeding = true;
            c.turns = l.turns;
            l.status.clone_into(&mut c.status);
            let inbox = Arc::clone(&self.inbox);
            let id = l.id.clone();
            ctx.engine().call(
                EngineCall::get(format!("/api/fleet/transcript?laneId={}", encode(&l.id))),
                Box::new(move |r| {
                    let recs = r.ok().as_deref().and_then(transcript::parse_transcript);
                    inbox
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .insert(id, recs);
                }),
            );
        }
        self.follows = picked;
    }

    /// Whether an event since the last call changed a lane's state.
    pub(super) fn take_wake(&mut self) -> bool {
        std::mem::take(&mut self.wake)
    }
}

/// `pickFollows` over the lanes that want a follow (`shouldFollow`).
fn follows(lanes: &[Lane], held: &[String]) -> Vec<String> {
    let cands: Vec<FollowCandidate> = lanes
        .iter()
        .filter(|l| {
            should_follow(FollowState {
                card: true,
                streaming: false,
                promoted: l.card.promoted,
                status: &l.status,
            })
        })
        .map(|l| FollowCandidate {
            id: l.id.clone(),
            promoted: l.card.promoted,
            // Deliberate: every shown card counts as visible; the TS measures the dock's scroll box.
            visible: true,
            following: held.contains(&l.id),
            last_activity_at: l.card.last_activity_at,
        })
        .collect();
    pick_follows(&cands, FOLLOW_MAX)
}

/// `encodeURIComponent`.
fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

/// `idleLabel`: what an empty pane says.
fn idle_label(lane: &Lane, card: &Card) -> &'static str {
    let seeding = card.read.seeding;
    match lane.status.as_str() {
        "starting" => "Starting the agent\u{2026}",
        "stopped" => "Agent stopped.",
        _ if seeding => "Loading this agent's recent output\u{2026}",
        s if lane_busy(s) => "Working on a turn. Its output shows here as it arrives\u{2026}",
        _ => "No output yet - prompt this agent below.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_like_encode_uri_component() {
        assert_eq!(encode("lane-1"), "lane-1");
        assert_eq!(encode("a b/c"), "a%20b%2Fc");
    }
}
