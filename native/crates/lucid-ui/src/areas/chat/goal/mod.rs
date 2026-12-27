// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `/goal` loop (P-GOAL.1): the button and `/goal` that open the form, and the run that
//! streams into the thread. The engine runs the loop; this part sends the spec and draws what
//! comes back. Nothing is read or polled while the form is closed.

mod brief;
mod form;
mod history;
mod preflight;
pub(super) mod run;
mod wire;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use egui::{Key, Ui};
use lucid_ui_kit::parts::{IconButton, IconButtonKind};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};
use serde_json::Value as Json;

use super::ChatArea;
use super::events::ChatEvent;
use super::parts::ChatPart;
use crate::areas::{
    AreaCtx, EngineCall, EngineError, EngineStream, ShellEvent, StreamCall, StreamItem,
};

/// A loop to start.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Launch {
    path: &'static str,
    body: Json,
    /// The line the thread shows as the user's message.
    line: String,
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
}

#[derive(Debug, Default)]
pub(super) struct Part {
    form: Option<Box<form::Form>>,
    live: Option<Live>,
    /// Why a Stop was not confirmed.
    stop_refused: Arc<Mutex<Option<String>>>,
    /// The engine confirmed a Stop.
    stopped: Arc<AtomicBool>,
}

impl Part {
    fn open(&mut self, ctx: &AreaCtx<'_>) {
        if self.form.is_none() {
            self.form = Some(Box::new(form::Form::open(ctx)));
        }
    }

    fn start(&mut self, chat: &mut ChatArea, launch: &Launch, ctx: &AreaCtx<'_>) {
        if chat.transcript.is_running() {
            warn(
                ctx,
                "A turn is running",
                "Wait for it to finish before starting a loop.",
            );
            return;
        }
        chat.turn_done = false;
        let entry = chat.transcript.push_goal(launch.line.clone());
        let stream = ctx.engine().stream(StreamCall::Lines {
            path: launch.path.to_owned(),
            body: launch.body.to_string(),
        });
        self.stopped.store(false, Ordering::Relaxed);
        self.live = Some(Live {
            stream,
            entry: Some(entry),
            lost: false,
        });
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
            // A thread that started over no longer shows the loop: nothing is left to stop here.
            let Some(entry) = live.entry else {
                self.live = None;
                return;
            };
            if self.stopped.swap(false, Ordering::Relaxed) {
                chat.transcript.settle_at(entry);
                chat.turn_done = true;
                self.live = None;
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
                    Ok(e) => view.apply(e),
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
        if let Some(entry) = live.entry {
            if let Some(view) = chat.transcript.goal_mut(entry)
                && !view.closed()
            {
                let lost = matches!(end, Err(EngineError::Failed(_)));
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
        }
        self.live = None;
        ctx.raise(ShellEvent::TurnEnded);
    }
}

impl ChatPart for Part {
    fn background(&mut self, chat: &mut ChatArea, ctx: &AreaCtx<'_>) {
        self.drain(chat, ctx);
    }

    fn on_stop(&mut self, _chat: &mut ChatArea, ctx: &AreaCtx<'_>) -> bool {
        if self.live.as_ref().is_none_or(|l| l.entry.is_none()) {
            return false;
        }
        // The loop, not one turn: the engine halts its iterations and then says so on the stream.
        let refused = Arc::clone(&self.stop_refused);
        let stopped = Arc::clone(&self.stopped);
        ctx.engine().call(
            EngineCall::post("/api/goal/cancel", "{}"),
            Box::new(move |r| match wire::data(r) {
                Ok(_) => stopped.store(true, Ordering::Relaxed),
                Err(why) => *refused.lock().unwrap_or_else(PoisonError::into_inner) = Some(why),
            }),
        );
        true
    }

    fn on_reset(&mut self, _chat: &mut ChatArea) {
        if let Some(l) = &mut self.live {
            l.entry = None;
        }
    }

    fn composer_ui(&mut self, chat: &mut ChatArea, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let field = chat.composer.field_id();
        if chat.composer.text().trim() == "/goal"
            && ui.memory(|m| m.has_focus(field))
            && ui.input_mut(|i| {
                let mods = i.modifiers;
                !mods.shift && i.consume_key(mods, Key::Enter)
            })
        {
            chat.composer.set_text("");
            self.open(ctx);
        }
    }

    fn tools_ui(&mut self, _chat: &mut ChatArea, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let b = IconButton::new(
            "loop",
            "Run a goal loop|The agent iterates until a verifiable condition holds. Also /goal.",
        )
        .kind(IconButtonKind::Tool);
        if ui.add(b).clicked() {
            self.open(ctx);
        }
    }

    fn thread_ui(&mut self, chat: &mut ChatArea, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let Some(form) = &mut self.form else { return };
        match form.show(ui, ctx) {
            form::Outcome::Open => {}
            form::Outcome::Closed => self.form = None,
            form::Outcome::Run(launch) => {
                self.form = None;
                self.start(chat, &launch, ctx);
                ui.ctx().request_repaint();
            }
        }
    }
}
