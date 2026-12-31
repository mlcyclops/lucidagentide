// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `/goal` loop (P-GOAL.1): the form `/goal` opens, and the run that streams into the
//! thread. The engine runs the loop; this part sends the spec and draws what comes back. Nothing is
//! read or polled while the form is closed.

mod brief;
mod form;
mod history;
mod preflight;
pub(super) mod run;
mod wire;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use egui::Ui;
use lucid_ui_kit::look::look;
use lucid_ui_kit::markdown::prose::Ends;
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};
use serde_json::Value as Json;

use super::composer::Composer;
use super::events::ChatEvent;
use super::parts::ChatPart;
use super::parts::guest::GuestStop;
use super::transcript::prose;
use super::{ChatArea, snapshot_fields, tell_quarantined};
use crate::areas::providers::ChatMode;
use crate::areas::reports::{Piece, chart};
use crate::areas::{
    AreaCtx, EngineCall, EngineError, EngineStream, ShellEvent, StreamCall, StreamItem,
};

/// `/goal` was typed or picked: the goal form opens.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct OpenGoal;

/// A loop started in the thread: its goal is the last prompt, and it belongs here.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct LoopStarted;

/// A loop to start.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Launch {
    path: &'static str,
    body: Json,
    /// The line the thread shows as the user's message.
    line: String,
    goal: String,
}

/// The user's message of a loop (`addMessage("user", ...)` in `runGoalLoop`).
#[expect(clippy::fn_params_excessive_bools, reason = "the TS `resume` flag")]
fn user_line(verb: &str, resume: bool, goal: &str, command: &str, max: u64) -> String {
    let resume = if resume { " (resume)" } else { "" };
    let verify = if command.is_empty() {
        String::new()
    } else {
        format!("\nverify: `{command}`")
    };
    format!("{verb}{resume}: {goal}{verify}  \u{b7}  up to {max} iterations")
}

fn warn(ctx: &AreaCtx<'_>, title: &str, desc: impl Into<String>) {
    ctx.toast(
        ToastOpts::new(title, desc.into())
            .tone(ToastTone::Warn)
            .timeout(2600.0),
    );
}

/// The loop being read.
#[derive(Debug)]
struct Live {
    stream: EngineStream,
    /// Its turn in the thread; `None` once the thread started over, while the engine's loop
    /// still streams.
    entry: Option<usize>,
    /// The stream broke off before the loop said how it ended: the loop may still run, so the
    /// turn stays open until a Stop is confirmed.
    lost: bool,
    /// The engine confirmed a Stop of this loop.
    stopped: Arc<AtomicBool>,
    /// The loss of a loop with no turn in the thread was told.
    told: bool,
}

/// The toast's key for a lost loop with no turn to say so.
const LOST_TOAST: &str = "goal-lost";

#[derive(Debug, Default)]
pub(super) struct Part {
    form: Option<Box<form::Form>>,
    /// The goal typed into a form that closed without using it.
    draft: String,
    /// Whether the chat's last confirmed mode was full auto ([`ChatMode`]).
    confirmed: Option<bool>,
    live: Option<Live>,
    /// Why a Stop was not confirmed.
    stop_refused: Arc<Mutex<Option<String>>>,
}

impl Part {
    fn open(&mut self, composer: &Composer, ctx: &AreaCtx<'_>) {
        if self.form.is_none() {
            let (skill, chip) = (composer.active_skill(), composer.skill_chip());
            let mut form = form::Form::open(skill, chip, ctx);
            form.goal.clone_from(&self.draft);
            self.form = Some(Box::new(form));
        }
    }

    /// Whether the loop started.
    fn start(&mut self, chat: &mut ChatArea, launch: &Launch, ctx: &AreaCtx<'_>) -> bool {
        if chat.busy() {
            warn(
                ctx,
                "A turn is running",
                "Wait for it to finish before starting a loop.",
            );
            return false;
        }
        if chat.composer.is_paused() {
            warn(
                ctx,
                "Loop not started",
                "Sending is paused until session status is confirmed.",
            );
            return false;
        }
        // As for a sent prompt: the thread is in use, no earlier read may end this turn, and
        // Approve & retry sends this goal (app.ts `runGoalLoop`).
        ctx.recovery_moved_on();
        chat.recovering = false;
        chat.stream = None;
        chat.turn_done = false;
        chat.seq += 1;
        chat.last_prompt.clone_from(&launch.goal);
        chat.last_files = super::cards::Files::None;
        chat.last_author = super::cards::Author::User;
        ctx.raise(ShellEvent::of(LoopStarted));
        let entry = chat.transcript.push_goal(launch.line.clone());
        let stream = ctx.engine().stream(StreamCall::Lines {
            path: launch.path.to_owned(),
            body: launch.body.to_string(),
        });
        self.live = Some(Live {
            stream,
            entry: Some(entry),
            lost: false,
            stopped: Arc::default(),
            told: false,
        });
        true
    }

    /// Asks the engine to end the loop whose stream is still read, on screen or not: it halts its
    /// iterations, not one turn, and then says so on the stream. `None` with no loop, else whether
    /// its turn is in the thread.
    fn cancel(&self, ctx: &AreaCtx<'_>) -> Option<bool> {
        let live = self.live.as_ref()?;
        let refused = Arc::clone(&self.stop_refused);
        let stopped = Arc::clone(&live.stopped);
        ctx.engine().call(
            EngineCall::post("/api/goal/cancel", "{}"),
            Box::new(move |r| match wire::data(r) {
                Ok(_) => stopped.store(true, Ordering::Relaxed),
                Err(why) => *refused.lock().unwrap_or_else(PoisonError::into_inner) = Some(why),
            }),
        );
        Some(live.entry.is_some())
    }

    /// Lands what the loop's stream delivered.
    fn drain(&mut self, chat: &mut ChatArea, ctx: &AreaCtx<'_>) {
        let why = self
            .stop_refused
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(why) = why {
            warn(ctx, "Stop was not confirmed", why);
        }
        let Some(live) = &mut self.live else { return };
        if live.lost {
            // In the thread or not, the loop may still run until a Stop is confirmed.
            if live.stopped.load(Ordering::Relaxed) {
                if let Some(entry) = live.entry {
                    chat.transcript.settle_at(entry);
                    chat.turn_done = true;
                }
                self.live = None;
                ctx.dismiss_toast(LOST_TOAST);
                ctx.raise(ShellEvent::TurnEnded);
            }
            return;
        }
        let mut ended = None;
        for item in live.stream.poll() {
            let Some(view) = live.entry.and_then(|i| chat.transcript.goal_mut(i)) else {
                if let StreamItem::End(r) = item {
                    ended = Some(r);
                }
                continue;
            };
            match item {
                StreamItem::Line(text) => match ChatEvent::parse(&text) {
                    // The loop's rounds run in a session: with its id, opening that session again
                    // keeps this turn.
                    Ok(ChatEvent::TurnSnapshot(raw)) => {
                        if let Some((_, _, Some(session), _)) = snapshot_fields(&raw) {
                            chat.opened.id = Some(session);
                        }
                    }
                    Ok(e) => {
                        tell_quarantined(&e, ctx);
                        view.apply(e);
                    }
                    // A refusal answers with `{ ok: false, error }` instead of events.
                    Err(_) => {
                        if let Some(why) = serde_json::from_str::<Json>(&text)
                            .ok()
                            .and_then(|v| v["error"].as_str().map(str::to_owned))
                        {
                            view.stop(why);
                        }
                    }
                },
                StreamItem::End(r) => ended = Some(r),
                StreamItem::Event(_) | StreamItem::Stopped(_) => {}
            }
        }
        let Some(end) = ended else { return };
        let lost = matches!(end, Err(EngineError::Failed(_)));
        if let Some(entry) = live.entry {
            if let Some(view) = chat.transcript.goal_mut(entry)
                && !view.closed()
            {
                view.stop(match end {
                    Err(e @ EngineError::NotStarted) => format!("Could not reach the engine: {e}."),
                    Err(e) => format!(
                        "The loop's stream was lost ({e}). It may still be running; Stop ends it."
                    ),
                    Ok(()) => "The loop's stream ended without a result.".to_owned(),
                });
                // The loop may go on: the turn stays open, with its Stop, until one is confirmed.
                if lost {
                    live.lost = true;
                    return;
                }
            }
            chat.transcript.settle_at(entry);
            chat.turn_done = true;
        } else if lost {
            // Out of the thread, how it ended is not read.
            live.lost = true;
            return;
        }
        self.live = None;
        ctx.raise(ShellEvent::TurnEnded);
    }
}

impl ChatPart for Part {
    fn background(&mut self, chat: &mut ChatArea, ctx: &AreaCtx<'_>) {
        self.drain(chat, ctx);
        // Its turn would say it: without one, only Stop and a held message box show.
        if let Some(l) = &mut self.live
            && l.lost
            && l.entry.is_none()
            && !l.told
        {
            l.told = true;
            ctx.toast(
                ToastOpts::new(
                    "The goal loop's stream was lost",
                    "It may still be running; Stop ends it.",
                )
                .tone(ToastTone::Warn)
                .key(LOST_TOAST),
            );
        }
        chat.loop_unshown = self.live.as_ref().is_some_and(|l| l.entry.is_none());
    }

    fn on_stop(&mut self, _chat: &mut ChatArea, ctx: &AreaCtx<'_>) -> bool {
        // With its turn gone from the thread, the turn on screen is stopped as well.
        self.cancel(ctx) == Some(true)
    }

    fn on_shell_event(&mut self, chat: &mut ChatArea, event: &ShellEvent, ctx: &AreaCtx<'_>) {
        if let Some(&ChatMode(full)) = event.get() {
            self.confirmed = full;
        }
        if event.get::<OpenGoal>().is_some() {
            self.open(&chat.composer, ctx);
        } else if event.get::<GuestStop>().is_some() && self.cancel(ctx).is_some() {
            // As after a guest stops a turn, the user's staged prompts wait.
            chat.stop_holds = true;
        }
    }

    fn on_reset(&mut self, chat: &mut ChatArea) {
        if let Some(l) = &mut self.live {
            l.entry = None;
        }
        chat.loop_unshown = self.live.is_some();
    }

    fn thread_ui(&mut self, chat: &mut ChatArea, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let Some(form) = &mut self.form else { return };
        form.confirmed = self.confirmed;
        match form.show(ui, ctx) {
            form::Outcome::Open => {}
            form::Outcome::Closed => {
                self.draft = form.draft();
                self.form = None;
            }
            form::Outcome::Run(launch) => {
                // Resume and Run now start another goal: the typed one stays.
                let mut draft = form.draft();
                self.form = None;
                if self.start(chat, &launch, ctx) && launch.goal == draft.trim() {
                    draft.clear();
                }
                self.draft = draft;
                ui.ctx().request_repaint();
            }
        }
    }
}

/// A report's text as the thread draws text, its charts as bars.
fn report_ui(ui: &mut Ui, pieces: &[Piece]) {
    let l = look(ui.ctx());
    for (i, piece) in pieces.iter().enumerate() {
        ui.push_id(i, |ui| match piece {
            Piece::Text(doc) => prose(ui, doc, Ends::Trim),
            Piece::Chart(rows) => chart(ui, l, rows),
        });
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::areas::chat::parts::retry_released::{BlockReleased, ReleaseAsked};
    use crate::areas::{Area, Engine, EngineReply, EngineStream, Requests, StreamSink};

    /// Keeps the paths asked for and the prompts sent. A loop's stream stays open in `.2`; a
    /// sent turn ends at once.
    #[derive(Debug, Default)]
    struct Paths(
        RefCell<Vec<String>>,
        RefCell<Vec<String>>,
        RefCell<Vec<StreamSink>>,
    );

    impl Engine for Paths {
        fn call(&self, call: EngineCall, _: EngineReply) {
            self.0.borrow_mut().push(call.path);
        }

        fn is_running(&self) -> bool {
            true
        }

        fn stream(&self, call: StreamCall) -> EngineStream {
            let (stream, sink) = EngineStream::new();
            if matches!(call, StreamCall::Lines { .. }) {
                self.2.borrow_mut().push(sink);
            } else {
                self.1.borrow_mut().push(format!("{call:?}"));
                sink.push(lucid_api::ChatEvent::Token("hi".into()));
                sink.push(lucid_api::ChatEvent::Done {
                    text: None,
                    model: None,
                    usage_limit: None,
                    provider_status: None,
                });
                sink.finish(Ok(()));
            }
            stream
        }
    }

    #[test]
    fn approve_and_retry_after_a_loop_sends_the_loops_goal() {
        let (engine, requests) = (Paths::default(), Requests::default());
        let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &requests, &engine);
        let released = || {
            ShellEvent::of(BlockReleased {
                tool: "bash".into(),
            })
        };
        // A thread with a chat prompt before the loop, then one with the loop alone.
        for before in [Some("delete the old branch"), None] {
            let mut chat = ChatArea::default();
            if let Some(text) = before {
                chat.send(text.to_owned(), &ctx, 0.0);
                chat.background(&ctx);
                chat.background(&ctx);
            }
            let mut part = Part::default();
            let launch = Launch {
                path: "/api/goal",
                body: Json::Null,
                line: "/goal: tidy the tests".to_owned(),
                goal: "tidy the tests".to_owned(),
            };
            part.start(&mut chat, &launch, &ctx);
            for event in requests.take_events() {
                Area::on_event(&mut chat, &event, &ctx);
            }
            engine.2.borrow().last().expect("the loop").finish(Ok(()));
            part.drain(&mut chat, &ctx);
            let sent = engine.1.borrow().len();
            Area::on_event(&mut chat, &ShellEvent::of(ReleaseAsked), &ctx);
            Area::on_event(&mut chat, &released(), &ctx);
            let prompts = engine.1.borrow();
            assert_eq!(prompts.len(), sent + 1, "{before:?}: sent again");
            assert!(prompts[sent].contains("tidy the tests"), "{prompts:?}");
        }
    }

    #[test]
    fn no_loop_starts_over_a_running_one_or_while_send_is_paused() {
        let (engine, requests) = (Paths::default(), Requests::default());
        let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &requests, &engine);
        let mut chat = ChatArea::default();
        let launch = Launch {
            path: "/api/goal",
            body: Json::Null,
            line: "/goal: g".to_owned(),
            goal: "g".to_owned(),
        };
        let mut part = Part::default();
        let titles = || -> Vec<String> {
            let toasts = requests.take_toasts().into_iter();
            toasts.map(|t| t.title).collect()
        };
        chat.composer.pause();
        part.start(&mut chat, &launch, &ctx);
        assert_eq!(titles(), ["Loop not started"]);
        assert!(part.live.is_none());
        chat.composer.resume();
        part.start(&mut chat, &launch, &ctx);
        part.start(&mut chat, &launch, &ctx);
        assert_eq!(titles(), ["A turn is running"]);
        assert_eq!(chat.transcript.entries().len(), 2, "one loop in the thread");
    }

    #[test]
    fn a_confirmed_stop_takes_the_lost_loops_toast_down() {
        let (engine, requests) = (Paths::default(), Requests::default());
        let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &requests, &engine);
        let mut chat = ChatArea::default();
        let launch = Launch {
            path: "/api/goal",
            body: Json::Null,
            line: "/goal: g".to_owned(),
            goal: "g".to_owned(),
        };
        let mut part = Part::default();
        part.start(&mut chat, &launch, &ctx);
        part.on_reset(&mut chat);
        let lost = Err(EngineError::Failed("reset".to_owned()));
        engine.2.borrow()[0].finish(lost);
        part.background(&mut chat, &ctx);
        part.background(&mut chat, &ctx);
        let told = requests.take_toasts();
        assert_eq!(told.len(), 1, "once");
        assert_eq!(told[0].key, Some(LOST_TOAST));
        let live = part.live.as_ref().expect("held until a Stop");
        live.stopped.store(true, Ordering::Relaxed);
        part.background(&mut chat, &ctx);
        assert!(part.live.is_none());
        assert_eq!(*requests.dismissed.borrow(), [LOST_TOAST]);
    }

    #[test]
    fn a_guests_stop_cancels_the_loop_and_holds_staged_prompts() {
        let (engine, requests) = (Paths::default(), Requests::default());
        let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &requests, &engine);
        let mut chat = ChatArea::default();
        let launch = Launch {
            path: "/api/goal",
            body: Json::Null,
            line: "/goal: g".to_owned(),
            goal: "g".to_owned(),
        };
        chat.each_part(|p, chat| {
            p.on_shell_event(chat, &ShellEvent::of(GuestStop), &ctx);
        });
        assert!(engine.0.borrow().is_empty(), "no loop, nothing to cancel");
        let mut part = Part::default();
        part.start(&mut chat, &launch, &ctx);
        part.on_shell_event(&mut chat, &ShellEvent::of(GuestStop), &ctx);
        assert_eq!(*engine.0.borrow(), ["/api/goal/cancel"]);
        assert!(chat.stop_holds);
    }
}
