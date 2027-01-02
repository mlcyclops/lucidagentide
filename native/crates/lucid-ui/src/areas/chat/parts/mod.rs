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
//! 2. Add `<name>` to [`all`] and its `mod` line above it, both in name order. That is the
//!    whole shared edit for a slice these hooks fit. Two slices whose names fall between
//!    different neighbours merge cleanly; two in the same gap conflict on both lines: keep
//!    both, in name order.
//!
//! Events. To tell another area something, declare the event in the slice's file as a
//! `pub(crate)` type in a `pub(crate) mod` (`pub` for both when a test under `tests/` names
//! it) and raise it with [`ShellEvent::of`]; the receiver reads it with [`ShellEvent::get`]
//! and needs no arm anywhere. The type is `Debug + Eq + Send + Sync + 'static`, so it holds
//! no `f64`. A raised event reaches every area at the start of the next frame.
//!
//! Engine replies. A part keeps its own inbox (an `Arc<Mutex<_>>` its reply closure fills),
//! drains it in [`ChatPart::background`], and drops stale answers itself, for example by a
//! counter it bumps in [`ChatPart::on_reset`]. The area's own `call` only lands `Incoming`
//! items, which live in `chat/mod.rs`.
//!
//! What the hooks do not see. [`ChatPart::on_turn_event`] gets the stream's events, not its
//! end or the answer to Stop: a turn that ends without a terminal event shows only as
//! `ShellEvent::TurnEnded`, one frame later. There is no hook for the per-turn slots around
//! an answer, the empty or failed thread, or Send itself. When no hook fits, add one to
//! [`ChatPart`] with a no-op default, in its own small PR, before the slice that needs it.
//!
//! Resets. Starting the thread over from a hook is allowed anywhere but in
//! [`ChatPart::on_turn_event`] (the rest of that stream batch would land on the new thread)
//! and [`ChatPart::on_reset`]. The parts hear of it once, when that hook round ends.
//!
//! `send_to_chat.rs` (state, its own event raised by the Editor, a composer hook) and
//! `view_code.rs` (stateless) are the worked examples.

use std::fmt;
use std::rc::Rc;

use egui::{Rect, Ui};
use lucid_audio::Audio;

use super::ChatArea;
use super::events::ChatEvent;
use super::transcript::AssistantTurn;
use crate::areas::{AreaCtx, ShellEvent};

pub(crate) mod guest;
mod old_window;
mod open_in_editor;
mod palette;
pub(crate) mod preview;
pub(crate) mod retry_released;
pub(crate) mod send_to_chat;
mod slash_commands;
mod view_code;

/// A fresh instance of every part. Hooks run in this order.
pub(super) fn all() -> Vec<Box<dyn ChatPart>> {
    vec![
        Box::new(super::goal::Part::default()),
        Box::new(guest::Part::default()),
        Box::new(super::links::Part::default()),
        Box::new(old_window::Part),
        Box::new(preview::Part::default()),
        Box::new(palette::Part::default()),
        Box::new(retry_released::Part::default()),
        Box::new(open_in_editor::Part::default()),
        Box::new(send_to_chat::Part::default()),
        Box::new(slash_commands::Part::default()),
        Box::new(view_code::Part),
        Box::new(super::voice::Part::default()),
    ]
}

/// One slice of the conversation. Every hook gets the area itself, so a part reads and drives
/// the transcript and the composer as code in `chat/mod.rs` does. While one part's hook runs,
/// what it sets off in the area calls no other hook, with one exception: a thread that started
/// over is told to every part ([`ChatPart::on_reset`]) once that round of hooks ends.
pub(super) trait ChatPart: fmt::Debug {
    /// Stop was pressed. True when the running turn is this part's and it asked for the stop.
    fn on_stop(&mut self, _chat: &mut ChatArea, _ctx: &AreaCtx<'_>) -> bool {
        false
    }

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

    /// The thread started over: another workspace, another or a new session, or a reload of
    /// this one (Retry). Once per switch, after the area dropped the old thread. Drop
    /// per-thread state.
    fn on_reset(&mut self, _chat: &mut ChatArea) {}

    /// Once a frame, whether or not the conversation is drawn.
    fn background(&mut self, _chat: &mut ChatArea, _ctx: &AreaCtx<'_>) {}

    /// A link of the thread was pressed. Nothing has been opened.
    fn on_link(&mut self, _url: &str, _ui: &Ui, _ctx: &AreaCtx<'_>) {}

    /// Under the thread, after it drew.
    fn thread_ui(&mut self, _chat: &mut ChatArea, _ui: &mut Ui, _ctx: &AreaCtx<'_>) {}

    /// At the end of the tools row under the composer.
    fn tools_ui(&mut self, _chat: &mut ChatArea, _ui: &mut Ui, _ctx: &AreaCtx<'_>) {}

    /// The sound card to use (tests pass their own).
    fn set_audio(&mut self, _audio: &Rc<dyn Audio>) {}

    /// In the tools row under the composer, after "+": the prompt's own input controls.
    fn input_tools_ui(&mut self, _chat: &mut ChatArea, _ui: &mut Ui, _ctx: &AreaCtx<'_>) {}

    /// A button at the top right of the finished reply at entry `i`, which was drawn in `row`;
    /// Copy and Save go left of it. Returns the width it takes, its gap included.
    fn reply_action_ui(
        &mut self,
        _ui: &mut Ui,
        _i: usize,
        _turn: &AssistantTurn,
        _row: Rect,
    ) -> f32 {
        0.0
    }

    /// Just before the composer field draws.
    fn composer_ui(&mut self, _chat: &mut ChatArea, _ui: &mut Ui, _ctx: &AreaCtx<'_>) {}
}

impl ChatArea {
    /// Runs `f` for every part, in [`all`] order.
    pub(super) fn each_part(&mut self, mut f: impl FnMut(&mut dyn ChatPart, &mut Self)) {
        if self.parts_out {
            return;
        }
        // The parts leave the area while they run, so each can borrow all of it.
        let mut parts = std::mem::take(&mut self.parts);
        self.parts_out = true;
        for p in &mut parts {
            f(p.as_mut(), self);
        }
        self.parts = parts;
        self.parts_out = false;
        if std::mem::take(&mut self.reset_pending) {
            self.thread_reset();
        }
    }

    /// Offers a pressed Stop to the parts; true when one of them took it.
    pub(super) fn stop_part(&mut self, ctx: &AreaCtx<'_>) -> bool {
        let mut taken = false;
        self.each_part(|p, chat| taken = taken || p.on_stop(chat, ctx));
        taken
    }

    /// Tells every part the thread started over ([`ChatPart::on_reset`]). From inside a hook
    /// it waits until that hook round ends, and however often it is asked there, runs once.
    pub(super) fn thread_reset(&mut self) {
        if self.parts_out {
            self.reset_pending = true;
        } else {
            self.each_part(|p, chat| p.on_reset(chat));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;
    use crate::areas::chat::transcript::Entry;
    use crate::areas::{
        Area, Engine, EngineCall, EngineError, EngineReply, EngineStream, NoEngine, Requests,
        StreamCall,
    };

    type Log = Rc<RefCell<Vec<&'static str>>>;

    #[derive(Debug, PartialEq, Eq)]
    struct Ping(u8);

    #[derive(Debug)]
    struct Probe(Log);

    impl ChatPart for Probe {
        fn on_shell_event(&mut self, chat: &mut ChatArea, event: &ShellEvent, ctx: &AreaCtx<'_>) {
            if event.get::<Ping>() == Some(&Ping(7)) {
                self.0.borrow_mut().push("ping");
                // A hook that starts the thread over: every part still hears of it, once.
                chat.leave_view(ctx);
                chat.leave_view(ctx);
            }
        }

        fn on_turn_event(&mut self, chat: &mut ChatArea, _: &ChatEvent, _: &AreaCtx<'_>, _: f64) {
            let t = &chat.transcript;
            let live = t.live_index().and_then(|i| t.entries().get(i));
            let applied = matches!(live, Some(Entry::Assistant(a)) if a.text() == "hi");
            self.0
                .borrow_mut()
                .push(if applied { "turn" } else { "turn too early" });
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

    /// An engine whose turn stream answers with one token.
    #[derive(Debug)]
    struct OneToken;

    impl Engine for OneToken {
        fn call(&self, _: EngineCall, reply: EngineReply) {
            reply(Err(EngineError::NotStarted));
        }

        fn is_running(&self) -> bool {
            true
        }

        fn stream(&self, _: StreamCall) -> EngineStream {
            let (stream, sink) = EngineStream::new();
            sink.push(lucid_api::ChatEvent::Token("hi".into()));
            stream
        }
    }

    fn probed() -> (ChatArea, Log) {
        let log = Log::default();
        let mut chat = ChatArea::default();
        chat.parts.push(Box::new(Probe(Rc::clone(&log))));
        (chat, log)
    }

    #[test]
    fn every_switch_of_session_or_workspace_resets_the_parts_once() {
        let (mut chat, log) = probed();
        let q = Requests::default();
        let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &q, &NoEngine);
        for event in [
            ShellEvent::SessionReset,
            ShellEvent::SessionOpened { id: "s1".into() },
            ShellEvent::WorkspaceOpened("/tmp/other".into()),
        ] {
            Area::on_event(&mut chat, &event, &ctx);
            assert_eq!(*log.borrow(), ["reset"], "{event:?}");
            log.borrow_mut().clear();
        }
        // A reset a part's own hook caused reaches every part once, after that hook round.
        Area::on_event(&mut chat, &ShellEvent::of(Ping(7)), &ctx);
        assert_eq!(*log.borrow(), ["ping", "reset"]);
    }

    #[test]
    fn a_turn_event_reaches_the_parts_once_after_the_area_applied_it() {
        let (mut chat, log) = probed();
        let q = Requests::default();
        let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &q, &OneToken);
        chat.send("question".to_owned(), &ctx, 0.0);
        chat.background(&ctx);
        chat.background(&ctx);
        assert_eq!(*log.borrow(), ["turn", "background", "background"]);
    }

    #[test]
    fn a_registered_part_gets_every_hook_and_only_its_own_event() {
        let (mut chat, log) = probed();
        let registered = chat.parts.len() - 1;
        let q = Requests::default();
        let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &q, &NoEngine);

        Area::on_event(&mut chat, &ShellEvent::of(Ping(1)), &ctx);
        Area::on_event(&mut chat, &ShellEvent::TurnEnded, &ctx);
        assert!(log.borrow().is_empty(), "another payload or variant");
        Area::on_event(&mut chat, &ShellEvent::SessionReset, &ctx);
        chat.background(&ctx);
        egui::__run_test_ui(|ui| {
            chat.ui(ui, &ctx);
            chat.composer_ui(ui, &ctx);
        });
        assert_eq!(
            *log.borrow(),
            ["reset", "background", "thread", "composer", "tools"]
        );
        assert_eq!(chat.parts.len(), registered + 1, "the parts came back");
    }
}
