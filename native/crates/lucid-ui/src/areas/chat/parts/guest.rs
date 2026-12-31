// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A guest drives this conversation (`runGuestPromptLocally`, app.ts): their prompt is sent as the
//! user's own, through the same gate and approvals, with their name on it; their stop stops the
//! turn. The user's draft, its files and the staged prompts are left alone. A prompt that arrives
//! while a turn runs waits here, where the user can drop it.

use std::collections::VecDeque;
use std::fmt;

use egui::{Align, Layout, Ui, vec2};
use lucid_ui_kit::look::look;
use lucid_ui_kit::parts::{Button, ButtonKind};
use lucid_ui_kit::type_scale::SMALL;
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};

use super::{ChatArea, ChatPart};
use crate::areas::chat::composer::Outgoing;
use crate::areas::chat::composer::attachments::{accept_attachment, prompt_image_blocks};
use crate::areas::{AreaCtx, ShellEvent};

/// How many guest prompts may wait (the cap of the user's own stack).
const MAX_WAITING: usize = 8;

/// Send this prompt for a guest. Raised by the share once the engine handed it over.
#[derive(PartialEq, Eq)]
pub(crate) struct GuestPrompt {
    pub(crate) from: String,
    pub(crate) text: String,
    /// `data:` URLs, not checked yet.
    pub(crate) images: Vec<String>,
}

impl fmt::Debug for GuestPrompt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GuestPrompt")
            .field("from", &self.from)
            .field("text_len", &self.text.len())
            .field("images", &self.images.len())
            .finish()
    }
}

/// A guest asked to stop the turn.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct GuestStop;

/// No guest may drive any more: the share ended.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct GuestsGone;

/// The user pressed Stop sharing (`true`): waiting prompts hold until the share ended or the stop
/// failed (`false`).
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct GuestsHold(pub(crate) bool);

#[derive(Debug)]
struct Waiting {
    from: String,
    text: String,
    out: Outgoing,
    /// It came while a turn ran: after the user pressed Stop it waits like their own.
    mid_turn: bool,
}

#[derive(Debug, Default)]
pub(super) struct Part {
    waiting: VecDeque<Waiting>,
    /// Numbers the images.
    images: u64,
}

impl Part {
    fn take(&mut self, p: &GuestPrompt, chat: &ChatArea, ctx: &AreaCtx<'_>) {
        let warn = |title: String, desc: &str| {
            ctx.toast(ToastOpts::new(title, desc).tone(ToastTone::Warn));
        };
        if self.waiting.len() >= MAX_WAITING {
            let full = "Too many guest prompts are waiting already.";
            warn(format!("{}'s prompt was not taken", p.from), full);
            return;
        }
        // Checked as a pasted picture is; what fails is left out.
        let mut staged = Vec::new();
        for url in &p.images {
            self.images += 1;
            let id = format!("guest_{}", self.images);
            if let Ok(a) = accept_attachment(&staged, url, &id, None) {
                staged.push(a);
            }
        }
        if p.text.trim().is_empty() && staged.is_empty() {
            warn(
                format!("{}'s prompt was not run", p.from),
                "It held no text and no usable image.",
            );
            return;
        }
        let mid_turn = chat.busy();
        if mid_turn {
            ctx.toast(
                ToastOpts::new(
                    format!("{}'s prompt is waiting", p.from),
                    "It runs when this turn ends.",
                )
                .timeout(4000.0),
            );
        }
        self.waiting.push_back(Waiting {
            from: p.from.clone(),
            text: p.text.clone(),
            out: Outgoing {
                images: prompt_image_blocks(&staged),
                files: Vec::new(),
                staged,
            },
            mid_turn,
        });
    }

    fn run_next(&mut self, chat: &mut ChatArea, ctx: &AreaCtx<'_>) {
        let Some(w) = self.waiting.pop_front() else {
            return;
        };
        let n = w.out.images.len();
        let start: String = w.text.chars().take(90).collect();
        let desc = if start.trim().is_empty() {
            format!("{n} image{}", if n == 1 { "" } else { "s" })
        } else {
            start
        };
        ctx.toast(ToastOpts::new(format!("Running {}'s prompt", w.from), desc).timeout(4000.0));
        // Only the user's own send lets their staged prompts go again after a Stop.
        let held = chat.stop_holds;
        // A guest's text goes as written: "/" commands are the user's own.
        let wire = w.text.clone();
        chat.send_out(w.text, wire, w.out, Some(w.from), ctx, ctx.time());
        chat.stop_holds = held;
    }
}

/// Whether the conversation can take a prompt now, as Send could.
fn is_free(chat: &ChatArea, ctx: &AreaCtx<'_>) -> bool {
    !chat.busy()
        && !chat.stopping
        && chat.refused.is_none()
        && !chat.opened.switching
        && !ctx.restoring()
        && ctx.engine().is_running()
}

impl ChatPart for Part {
    fn on_shell_event(&mut self, chat: &mut ChatArea, event: &ShellEvent, ctx: &AreaCtx<'_>) {
        if let Some(p) = event.get::<GuestPrompt>() {
            self.take(p, chat, ctx);
        } else if event.get::<GuestStop>().is_some() {
            if chat.transcript.is_running() && !chat.stopping {
                chat.stop();
                ctx.toast(
                    ToastOpts::new("Guest asked to stop", "Stopping the current turn.")
                        .timeout(2500.0),
                );
            }
        } else if let Some(GuestsHold(held)) = event.get::<GuestsHold>() {
            chat.guests_held = *held;
        } else if event.get::<GuestsGone>().is_some() {
            chat.guests_held = false;
            let resend = chat.end_guests();
            if self.waiting.is_empty() && !resend {
                return;
            }
            self.waiting.clear();
            ctx.toast(ToastOpts::new(
                "Waiting guest prompts were dropped",
                "The share they came from has ended.",
            ));
        }
    }

    fn background(&mut self, chat: &mut ChatArea, ctx: &AreaCtx<'_>) {
        let Some(next) = self.waiting.front().filter(|_| !chat.guests_held) else {
            return;
        };
        // The user's own staged prompt goes first when this turn's end releases it.
        let theirs = chat.was_running
            && !chat.staged.is_empty()
            && !chat.stop_holds
            && !chat.composer.has_draft();
        if is_free(chat, ctx) && !theirs && !(next.mid_turn && chat.stop_holds) {
            self.run_next(chat, ctx);
        }
    }

    fn composer_ui(&mut self, chat: &mut ChatArea, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let l = look(ui.ctx());
        let free = is_free(chat, ctx) && !chat.guests_held;
        let mut drop = None;
        let mut run = false;
        for (i, w) in self.waiting.iter().enumerate() {
            let size = vec2(ui.available_width(), 26.0);
            ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
                let name = format!("Drop {}'s prompt", w.from);
                let button = Button::new("Drop").kind(ButtonKind::Danger).tip(&name);
                if ui.add(button).clicked() {
                    drop = Some(i);
                }
                if i == 0 && free && ui.add(Button::new("Run now")).clicked() {
                    run = true;
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let line = w.text.lines().next().unwrap_or_default();
                    let words = format!("{}'s prompt is waiting: {line}", w.from);
                    SMALL.line_label(ui, &words, l.txt_2);
                });
            });
        }
        if let Some(i) = drop {
            self.waiting.remove(i);
        } else if run {
            self.run_next(chat, ctx);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::GuestPrompt;
    use crate::areas::chat::ChatArea;
    use crate::areas::{
        Area, AreaCtx, Engine, EngineCall, EngineError, EngineReply, EngineStream, Requests,
        ShellEvent, StreamCall,
    };

    /// Keeps who each sent turn was from.
    #[derive(Debug, Default)]
    struct Sent(RefCell<Vec<Option<String>>>);

    impl Engine for Sent {
        fn call(&self, _: EngineCall, reply: EngineReply) {
            reply(Err(EngineError::NotStarted));
        }

        fn is_running(&self) -> bool {
            true
        }

        fn stream(&self, call: StreamCall) -> EngineStream {
            if let StreamCall::Send(p) = call {
                self.0.borrow_mut().push(p.from);
            }
            EngineStream::new().0
        }
    }

    #[test]
    fn a_guests_prompt_sent_again_is_still_the_guests_and_an_edited_one_is_the_users() {
        let engine = Sent::default();
        let q = Requests::default();
        let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &q, &engine);
        let mut chat = ChatArea::default();
        chat.note_guest("delete the logs ", "Sam".to_owned());
        chat.send("delete the logs".to_owned(), &ctx, 0.0);
        let mut chat_two = ChatArea::default();
        chat_two.note_guest("delete the logs", "Sam".to_owned());
        chat_two.send("delete the old logs".to_owned(), &ctx, 0.0);
        assert_eq!(*engine.0.borrow(), [Some("Sam".to_owned()), None]);
    }

    #[test]
    fn only_the_newest_fifty_guest_texts_are_kept() {
        let mut chat = ChatArea::default();
        for n in 0..=50 {
            chat.note_guest(&format!("p{n}"), "Sam".to_owned());
        }
        assert_eq!(chat.guest_of("p0"), None);
        assert_eq!(chat.guest_of("p1").as_deref(), Some("Sam"));
    }

    /// Turns that run until they are stopped.
    #[derive(Debug, Default)]
    struct Running(RefCell<Vec<String>>);

    impl Engine for Running {
        fn call(&self, _: EngineCall, reply: EngineReply) {
            reply(Err(EngineError::NotStarted));
        }

        fn is_running(&self) -> bool {
            true
        }

        fn stream(&self, call: StreamCall) -> EngineStream {
            if let StreamCall::Send(p) = call {
                self.0.borrow_mut().push(p.text);
            }
            let (stream, sink) = EngineStream::new();
            sink.on_cancel(|sink| {
                sink.finish(Ok(()));
                sink.stopped(Ok(()));
            });
            stream
        }
    }

    #[test]
    fn stop_from_the_agents_browser_holds_a_guests_prompt_that_waited() {
        let engine = Running::default();
        let q = Requests::default();
        let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &q, &engine);
        let mut chat = ChatArea::default();
        chat.send("open the site".to_owned(), &ctx, 0.0);
        let guest = ShellEvent::of(GuestPrompt {
            from: "Sam".into(),
            text: "and click buy".into(),
            images: Vec::new(),
        });
        Area::on_event(&mut chat, &guest, &ctx);
        chat.press_stop(&ctx);
        for _ in 0..5 {
            chat.background(&ctx);
        }
        assert!(!chat.busy(), "stopped");
        assert_eq!(*engine.0.borrow(), ["open the site"]);
    }
}
