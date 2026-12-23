// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Parts of the conversation: one file per slice, each with its own state, hooked into
//! [`ChatArea`] through [`ChatPart`].
//!
//! # How to add a slice
//!
//! 1. Write `parts/<name>.rs` with a `pub(super) struct Part` that is `Debug` and
//!    implements [`ChatPart`]. Its state lives in that struct, never in a new [`ChatArea`]
//!    field. Implement only the hooks it needs; the rest do nothing.
//! 2. Add `<name>` to [`all`] and its `mod` line above it, both in name order (two slices
//!    then land on different lines and merge cleanly). That is the whole shared edit:
//!    `chat/mod.rs` and `areas/mod.rs` stay untouched.
//!
//! To tell another area something, declare the event type in the slice's file and raise it
//! with [`ShellEvent::of`]; the receiver reads it with [`ShellEvent::get`]. No area needs an
//! arm for it.
//!
//! `send_to_chat.rs` (state, a shell event, a composer hook) and `view_code.rs` (stateless)
//! are the worked examples.

use std::fmt;

use egui::Ui;

use super::ChatArea;
use super::events::ChatEvent;
use crate::areas::{AreaCtx, ShellEvent};

mod send_to_chat;
mod view_code;

/// A fresh instance of every part. Hooks run in this order.
pub(super) fn all() -> Vec<Box<dyn ChatPart>> {
    vec![
        Box::new(send_to_chat::Part::default()),
        Box::new(view_code::Part),
    ]
}

/// One slice of the conversation. Every hook gets the area itself, so a part reads and drives
/// the transcript and the composer as code in `chat/mod.rs` does. While one part's hook runs,
/// the other parts' hooks do not: what it sets off in the area reaches them on the next call.
pub(super) trait ChatPart: fmt::Debug {
    /// A [`ShellEvent`] arrived, after the area handled it.
    fn on_shell_event(&mut self, _chat: &mut ChatArea, _event: &ShellEvent, _ctx: &AreaCtx<'_>) {}

    /// The turn's stream delivered `event`, after the area applied it. `now` is egui time.
    fn on_turn_event(
        &mut self,
        _chat: &mut ChatArea,
        _event: &ChatEvent,
        _ctx: &AreaCtx<'_>,
        _now: f64,
    ) {
    }

    /// The thread started over (another workspace or session): drop per-thread state.
    fn on_reset(&mut self, _chat: &mut ChatArea) {}

    /// Once a frame, whether or not the conversation is drawn.
    fn background(&mut self, _chat: &mut ChatArea, _ctx: &AreaCtx<'_>) {}

    /// Under the thread, after it drew.
    fn thread_ui(&mut self, _chat: &mut ChatArea, _ui: &mut Ui, _ctx: &AreaCtx<'_>) {}

    /// In the tools row over the composer, right of the Timeline button.
    fn tools_ui(&mut self, _chat: &mut ChatArea, _ui: &mut Ui, _ctx: &AreaCtx<'_>) {}

    /// Just before the composer field draws.
    fn composer_ui(&mut self, _chat: &mut ChatArea, _ui: &mut Ui, _ctx: &AreaCtx<'_>) {}
}

impl ChatArea {
    /// Runs `f` for every part, in [`all`] order.
    pub(super) fn each_part(&mut self, mut f: impl FnMut(&mut dyn ChatPart, &mut Self)) {
        // The parts leave the area while they run, so each can borrow all of it.
        let mut parts = std::mem::take(&mut self.parts);
        for p in &mut parts {
            f(p.as_mut(), self);
        }
        self.parts = parts;
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;
    use crate::areas::{Area, NoEngine, Requests};

    type Log = Rc<RefCell<Vec<&'static str>>>;

    #[derive(Debug, PartialEq, Eq)]
    struct Ping(u8);

    #[derive(Debug)]
    struct Probe(Log);

    impl ChatPart for Probe {
        fn on_shell_event(&mut self, chat: &mut ChatArea, event: &ShellEvent, _: &AreaCtx<'_>) {
            if event.get::<Ping>() == Some(&Ping(7)) {
                self.0.borrow_mut().push("ping");
                // A hook may drive the area; the nested hook round finds no parts and is skipped.
                chat.reset();
            }
        }

        fn on_reset(&mut self, _: &mut ChatArea) {
            self.0.borrow_mut().push("reset");
        }

        fn background(&mut self, _: &mut ChatArea, _: &AreaCtx<'_>) {
            self.0.borrow_mut().push("background");
        }

        fn thread_ui(&mut self, _: &mut ChatArea, _: &mut Ui, _: &AreaCtx<'_>) {
            self.0.borrow_mut().push("thread");
        }

        fn tools_ui(&mut self, _: &mut ChatArea, _: &mut Ui, _: &AreaCtx<'_>) {
            self.0.borrow_mut().push("tools");
        }

        fn composer_ui(&mut self, _: &mut ChatArea, _: &mut Ui, _: &AreaCtx<'_>) {
            self.0.borrow_mut().push("composer");
        }
    }

    #[test]
    fn a_registered_part_gets_every_hook_and_only_its_own_event() {
        let log = Log::default();
        let mut chat = ChatArea::default();
        let registered = chat.parts.len();
        chat.parts.push(Box::new(Probe(Rc::clone(&log))));
        let q = Requests::default();
        let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &q, &NoEngine);

        Area::on_event(&mut chat, &ShellEvent::of(Ping(1)), &ctx);
        Area::on_event(&mut chat, &ShellEvent::TurnEnded, &ctx);
        assert!(log.borrow().is_empty(), "another payload or variant");
        Area::on_event(&mut chat, &ShellEvent::of(Ping(7)), &ctx);
        chat.reset();
        chat.background(&ctx);
        egui::__run_test_ui(|ui| {
            chat.ui(ui, &ctx);
            chat.composer_ui(ui, &ctx);
        });
        assert_eq!(
            *log.borrow(),
            ["ping", "reset", "background", "thread", "tools", "composer"]
        );
        assert_eq!(chat.parts.len(), registered + 1, "the parts came back");
    }
}
