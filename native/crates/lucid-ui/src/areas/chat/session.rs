// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The conversation of an opened session (`app.ts` `resumeSession`, `renderThread`): the
//! `/api/session?id=` page, its loading, empty and error states, the live turn of a session
//! Main is working on, and the hold on Send while Main switches.

use std::collections::BTreeMap;
use std::sync::Arc;

use lucid_api::sessions::SessionPage;
use serde_json::Value as Json;

use super::approvals::Approvals;
use super::steps::{RestoredTurn, restored_turns};
use super::transcript::{Notice, NoticeKind, Transcript};

use super::{ChatArea, Hud, Incoming, TurnView, push};
use crate::areas::{AreaCtx, EngineCall, ShellEvent};

/// Messages a resume loads (`RESUME_TAIL`).
const TAIL: u32 = 400;
/// Recently opened pages kept to paint at once (P-PERF.1).
const CACHED: usize = 5;
/// Seconds a transcript page may take before the thread says it failed and Send comes back.
const PAGE_SECS: f64 = 30.0;

/// What the area knows about the opened session.
#[derive(Debug, Default)]
pub(super) struct Opened {
    /// The session on screen, when known.
    pub(super) id: Option<String>,
    /// Numbers each page request; only the newest lands.
    ask: u64,
    pub(super) loading: bool,
    pub(super) failed: bool,
    /// When the page being loaded is given up, seconds on the egui clock.
    deadline: f64,
    /// Main is switching: Send waits.
    pub(super) switching: bool,
    /// Page bodies, newest last.
    cache: Vec<(String, String)>,
}

/// The page in `body` and the agent's activity by turn. The activity is read on its own, so that a
/// damaged record leaves the conversation as it is.
fn parse_page(body: &str) -> Option<(SessionPage, BTreeMap<u32, RestoredTurn>)> {
    let mut v: Json = serde_json::from_str(body).ok()?;
    let mut data = v.get_mut("data")?.take();
    let steps = data.as_object_mut().and_then(|page| page.remove("steps"));
    let steps = restored_turns(&steps.unwrap_or_default());
    Some((serde_json::from_value(data).ok()?, steps))
}

impl ChatArea {
    /// Send waits while Main switches or the opened transcript is still on its way.
    pub(super) fn hold_send(&mut self) {
        if self.opened.switching || self.opened.loading {
            self.composer.pause();
        } else {
            self.composer.resume();
        }
    }

    pub(super) fn on_session_event(&mut self, event: &ShellEvent, ctx: &AreaCtx<'_>) {
        let before = self.opened.id.clone();
        match event {
            ShellEvent::SessionSwitching => self.opened.switching = true,
            ShellEvent::SessionKept => self.opened.switching = false,
            // The switch ended in a new session: "New session" raises nothing else.
            ShellEvent::SessionReset => {
                self.opened.switching = false;
                self.leave_view(ctx);
                self.opened.id = None;
                self.hold_staged();
                // The choice was about the turn of the session before.
                self.cancel_chooser();
            }
            ShellEvent::SessionOpened { id } => {
                self.opened.switching = false;
                self.unstage_waiting(ctx);
                let live = self.transcript.is_running() && self.opened.id.as_ref() == Some(id);
                let same = self.opened.id.as_ref() == Some(id);
                if !live {
                    self.open_session(id, ctx);
                }
                if !same {
                    self.hold_staged();
                    self.cancel_chooser();
                }
            }
            // Another folder: its conversation starts empty, and no page of the old one lands.
            ShellEvent::WorkspaceOpened(_) => {
                self.reset();
                self.leave_view(ctx);
                self.opened.id = None;
                self.hold_staged();
            }
            _ => return,
        }
        // The prompts that came along from the old window were staged for the session opened on the
        // way back, so they start by themselves when its turn ends.
        let came = std::mem::take(&mut self.came_along);
        if matches!(event, ShellEvent::SessionOpened { .. }) {
            self.from_before
                .retain(|b| !came.iter().any(|c| std::sync::Arc::ptr_eq(b, c)));
        }
        // A prompt that waits for its skill or the saved commands was sent in the session before.
        let same = matches!(event, ShellEvent::SessionOpened { id } if before.as_ref() == Some(id));
        let moved = !matches!(
            event,
            ShellEvent::SessionSwitching | ShellEvent::SessionKept
        );
        if moved && !same {
            self.composer.stop_waiting();
        }
        self.hold_send();
    }

    /// Drops the view of the turn on screen (`leaveTurnView`): the engine's turn is untouched.
    pub(super) fn leave_view(&mut self, ctx: &AreaCtx<'_>) {
        // A recovery run serving the view being left is over (`turnViewEpoch`).
        ctx.recovery_moved_on();
        self.recovering = false;
        self.settle_files(false);
        self.seq += 1;
        self.stream = None;
        self.turn_id = None;
        self.drop_cards();
        self.turns.clear();
        self.approvals = Approvals::default();
        self.banner = None;
        self.saw_snapshot = false;
        self.rejoined = false;
        self.lost = false;
        self.stopping = false;
        self.return_refused();
        // "Approve & retry" sends it again: a turn that is taken over in the next view is not its turn.
        self.last_prompt.clear();
        self.last_author = super::cards::Author::User;
        self.recheck_at = None;
        self.turn_done = false;
        self.turn_ended_at = None;
        self.was_running = false;
        self.transcript = Transcript::new();
        self.opened.ask += 1;
        self.opened.loading = false;
        self.opened.failed = false;
        self.thread_reset();
    }

    /// Paints what is cached and asks for the transcript tail.
    pub(super) fn open_session(&mut self, id: &str, ctx: &AreaCtx<'_>) {
        self.leave_view(ctx);
        self.opened.id = Some(id.to_owned());
        self.opened.loading = true;
        self.opened.deadline = ctx.time() + PAGE_SECS;
        if let Some((page, steps)) = self
            .opened
            .cache
            .iter()
            .find(|(c, _)| c == id)
            .and_then(|(_, body)| parse_page(body))
        {
            self.show_page(&page, steps);
        }
        let path = format!(
            "/api/session?id={}&limit={TAIL}",
            crate::areas::providers::hub_ui::encode_component(id)
        );
        let (inbox, seq, ask) = (Arc::clone(&self.inbox), self.seq, self.opened.ask);
        ctx.engine().call(
            EngineCall::get(path),
            Box::new(move |r| push(&inbox, seq, [Incoming::Page(ask, r.ok())])),
        );
    }

    /// Gives up on a page the engine never answers; keeps a frame coming until then.
    pub(super) fn expire_page(&mut self, ui: &egui::Ui, now: f64) {
        if !self.opened.loading {
            return;
        }
        let left = self.opened.deadline - now;
        if left > 0.0 {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(left));
            return;
        }
        // A late answer no longer lands.
        self.opened.ask += 1;
        self.opened.loading = false;
        self.opened.failed = self.transcript.entries().is_empty();
        self.hold_send();
    }

    /// `renderThread`: the messages of `page`, and under each prompt what the agent did in its turn.
    fn show_page(&mut self, page: &SessionPage, mut steps: BTreeMap<u32, RestoredTurn>) {
        self.transcript = Transcript::new();
        let mut newest = 0;
        for m in &page.messages {
            if let Some(note) = m.note.as_deref().filter(|n| !n.is_empty()) {
                self.transcript
                    .push_notice(Notice::new(NoticeKind::Note, note));
            }
            self.transcript.push_restored(&m.role, &m.text);
            if let Some(turn) = m.turn.filter(|_| m.role == "user") {
                newest = newest.max(turn);
                if let Some(group) = steps.remove(&turn) {
                    self.transcript.push_restored_steps(group);
                }
            }
        }
        // A turn the transcript does not have yet trails; one whose prompt is off this page is left out.
        for (turn, group) in steps {
            if newest > 0 && turn > newest {
                self.transcript.push_restored_steps(group);
            }
        }
        let shown = page.messages.len();
        if usize::try_from(page.total).is_ok_and(|total| total > shown) {
            self.transcript.set_head_note(format!(
                "Showing the last {shown} of {} messages",
                page.total
            ));
        }
    }

    pub(super) fn on_page(&mut self, ask: u64, body: Option<String>, ctx: &AreaCtx<'_>) {
        let Some(id) = self.opened.id.clone().filter(|_| ask == self.opened.ask) else {
            return;
        };
        self.opened.loading = false;
        let parsed = body.and_then(|b| parse_page(&b).map(|p| (b, p)));
        let Some((body, (page, steps))) = parsed else {
            // A cached paint stays; with none the thread says it failed.
            self.opened.failed = self.transcript.entries().is_empty();
            self.hold_send();
            return;
        };
        let at = self.opened.cache.iter().position(|(c, _)| *c == id);
        let painted = at.map(|i| self.opened.cache.remove(i));
        if painted.is_none_or(|(_, old)| old != body) {
            self.show_page(&page, steps);
        }
        self.opened.cache.push((id, body));
        if self.opened.cache.len() > CACHED {
            self.opened.cache.remove(0);
        }
        self.hold_send();
        // Main may be working on this session: then its live turn is adopted.
        let (inbox, seq) = (Arc::clone(&self.inbox), self.seq);
        ctx.engine().call(
            EngineCall::get("/api/chat/status"),
            Box::new(move |r| push(&inbox, seq, [Incoming::OpenStatus(ask, r.ok())])),
        );
    }

    /// The old window has closed. What ran there is in the session, and a turn it started may still
    /// run: the session Main is on is asked for.
    pub(super) fn on_return(&self, ctx: &AreaCtx<'_>) {
        self.call(ctx, EngineCall::get("/api/session/busy"), |r| {
            vec![Incoming::Back(r.ok())]
        });
    }

    /// Opens Main's session again, as a press on it in the list does: its messages are read and
    /// its running turn is adopted. A turn this window follows already stays as it is. The opening
    /// is raised for every area, this one included, so the mode of the session is read again too.
    pub(super) fn on_back(&mut self, body: Option<String>, ctx: &AreaCtx<'_>) {
        let id = body
            .and_then(|b| serde_json::from_str::<Json>(&b).ok())
            .and_then(|v| v["data"]["sessionId"].as_str().map(str::to_owned));
        match id {
            Some(id) => ctx.raise(ShellEvent::SessionOpened { id }),
            None => self.came_along.clear(),
        }
    }

    /// `adoptMasterTurn`: attach to the turn Main runs on the opened session.
    pub(super) fn on_open_status(
        &mut self,
        ask: u64,
        body: Option<String>,
        ctx: &AreaCtx<'_>,
        now: f64,
    ) {
        let Some(v) = body.and_then(|b| serde_json::from_str::<Json>(&b).ok()) else {
            return;
        };
        let status = &v["data"];
        if ask != self.opened.ask
            || status["running"].as_bool() != Some(true)
            || status["sessionId"].as_str() != self.opened.id.as_deref()
        {
            return;
        }
        let Some(turn) = status["turnId"].as_str() else {
            return;
        };
        self.turn_id = Some(turn.to_owned());
        let at = self.transcript.resume_live();
        let hud = Hud::new("", usize::try_from(self.seq).unwrap_or_default(), now);
        self.turns.insert(at, TurnView::new(hud));
        self.attach(ctx);
    }
}
