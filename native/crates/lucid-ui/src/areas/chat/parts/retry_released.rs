// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! "Approve & retry" (app.ts `[data-approve]`): after the engine released a block, the last
//! message goes out again so the agent can try once more.
//!
//! A draft in the composer is never overwritten or sent along, a message of another thread is
//! never sent into this one, and nothing is sent when another turn ran since Approve was pressed.

use lucid_ui_kit::widgets::ToastOpts;

use super::{ChatArea, ChatPart};
use crate::areas::chat::cards::Files;
use crate::areas::chat::events::ChatEvent;
use crate::areas::chat::goal::LoopStarted;
use crate::areas::{AreaCtx, ShellEvent};

/// The engine confirmed the release of one block of `tool`. The Security panel raises it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct BlockReleased {
    pub(crate) tool: String,
}

/// Approve was pressed. The Security panel raises it, so that the release names the turn it was
/// pressed in.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ReleaseAsked;

#[derive(Debug, Default)]
pub(super) struct Part {
    /// This thread ran a turn, so the last prompt belongs to it.
    ran_here: bool,
    /// The turn that was the last one when Approve was pressed.
    asked_in: Option<u64>,
}

impl ChatPart for Part {
    fn on_turn_event(&mut self, _: &mut ChatArea, _: &ChatEvent, _: &AreaCtx<'_>, _: f64) {
        self.ran_here = true;
    }

    fn on_reset(&mut self, _: &mut ChatArea) {
        self.ran_here = false;
        self.asked_in = None;
    }

    fn on_shell_event(&mut self, chat: &mut ChatArea, event: &ShellEvent, ctx: &AreaCtx<'_>) {
        // A goal loop ran here too: its goal is the last prompt.
        if event.get::<LoopStarted>().is_some() {
            self.ran_here = true;
            return;
        }
        if event.get::<ReleaseAsked>().is_some() {
            self.asked_in = Some(chat.seq);
            return;
        }
        let Some(BlockReleased { tool }) = event.get() else {
            return;
        };
        let same_turn = self.asked_in.take() == Some(chat.seq);
        let idle = self.ran_here
            && same_turn
            && ctx.engine().is_running()
            && !chat.busy()
            && !chat.composer.is_paused()
            && !chat.last_prompt.trim().is_empty()
            // Its pictures and files would be left behind.
            && chat.last_files == Files::None;
        let drafting = chat.composer.has_draft();
        let desc = match (idle, drafting) {
            (true, false) => "Re-sending your last message so the agent can try again.",
            (true, true) => {
                "Block released and recorded in the audit log. Your draft is unchanged; send your message again when you are ready."
            }
            (false, _) => "Block released and recorded in the audit log.",
        };
        let mut toast = ToastOpts::new("Released \u{b7} audited", desc).timeout(4500.0);
        toast.meta = Some(format!("tool={tool} \u{b7} approved"));
        ctx.toast(toast);
        if idle && !drafting {
            let text = chat.last_prompt.trim().to_owned();
            chat.send(text, ctx, ctx.time());
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::{BlockReleased, ReleaseAsked};
    use crate::areas::chat::ChatArea;
    use crate::areas::{
        Area, AreaCtx, Engine, EngineCall, EngineError, EngineReply, EngineStream, Requests,
        ShellEvent, StreamCall,
    };

    /// Counts the turns it was asked to run; each ends right away. A turn of its own runs in the session "b".
    #[derive(Debug, Default)]
    struct Turns(RefCell<Vec<String>>);

    impl Engine for Turns {
        fn call(&self, call: EngineCall, reply: EngineReply) {
            reply(match call.path.as_str() {
                p if p.starts_with("/api/session?id=b&") => {
                    Ok(r#"{"data":{"messages":[],"total":0}}"#.to_owned())
                }
                "/api/chat/status" => {
                    Ok(r#"{"data":{"running":true,"sessionId":"b","turnId":"t"}}"#.to_owned())
                }
                _ => Err(EngineError::NotStarted),
            });
        }

        fn is_running(&self) -> bool {
            true
        }

        fn stream(&self, call: StreamCall) -> EngineStream {
            self.0.borrow_mut().push(format!("{call:?}"));
            let (stream, sink) = EngineStream::new();
            sink.push(lucid_api::ChatEvent::Token("hi".into()));
            sink.push(lucid_api::ChatEvent::Done {
                text: None,
                model: None,
                usage_limit: None,
                provider_status: None,
            });
            stream
        }
    }

    fn released() -> ShellEvent {
        ShellEvent::of(BlockReleased {
            tool: "bash".into(),
        })
    }

    /// Approve pressed and answered with no turn in between.
    fn approve(chat: &mut ChatArea, ctx: &AreaCtx<'_>) {
        Area::on_event(chat, &ShellEvent::of(ReleaseAsked), ctx);
        Area::on_event(chat, &released(), ctx);
    }

    #[test]
    fn a_release_resends_the_last_message_only_when_it_is_safe_to() {
        let engine = Turns::default();
        let q = Requests::default();
        let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &q, &engine);
        let mut chat = ChatArea::default();

        approve(&mut chat, &ctx);
        assert!(engine.0.borrow().is_empty(), "nothing was sent here yet");

        chat.send("list the files".to_owned(), &ctx, 0.0);
        chat.background(&ctx);
        chat.background(&ctx);
        approve(&mut chat, &ctx);
        assert_eq!(engine.0.borrow().len(), 2, "re-sent");
        chat.background(&ctx);
        chat.background(&ctx);

        chat.composer.set_text("half a thought");
        approve(&mut chat, &ctx);
        assert_eq!(engine.0.borrow().len(), 2, "a draft is left alone");
        assert_eq!(chat.composer.text(), "half a thought");
        chat.composer.set_text("");

        Area::on_event(&mut chat, &ShellEvent::of(ReleaseAsked), &ctx);
        Area::on_event(&mut chat, &ShellEvent::SessionReset, &ctx);
        Area::on_event(&mut chat, &released(), &ctx);
        assert_eq!(engine.0.borrow().len(), 2, "another thread");
    }

    #[test]
    fn a_release_in_another_sessions_turn_does_not_send_the_prompt_of_the_session_before() {
        let engine = Turns::default();
        let q = Requests::default();
        let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &q, &engine);
        let mut chat = ChatArea::default();
        chat.send("delete the old logs".to_owned(), &ctx, 0.0);
        chat.background(&ctx);
        chat.background(&ctx);

        // A turn runs in the session that is opened next: it is taken over, and it ends.
        let opened = ShellEvent::SessionOpened { id: "b".into() };
        Area::on_event(&mut chat, &opened, &ctx);
        for _ in 0..4 {
            chat.background(&ctx);
        }
        let before = engine.0.borrow().len();
        assert_eq!(before, 2, "one sent, one taken over");

        approve(&mut chat, &ctx);
        assert_eq!(engine.0.borrow().len(), before, "{:?}", engine.0.borrow());
    }

    #[test]
    fn a_release_after_the_way_back_from_the_old_window_does_not_send_the_prompt_from_before() {
        let engine = Turns::default();
        let q = Requests::default();
        let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &q, &engine);
        let mut chat = ChatArea::default();
        chat.send("delete the old logs".to_owned(), &ctx, 0.0);
        chat.background(&ctx);
        chat.background(&ctx);

        // The old window closed; a turn it started on Main's session is taken over, and it ends.
        chat.on_back(Some(r#"{"data":{"sessionId":"b"}}"#.to_owned()), &ctx);
        for event in q.take_events() {
            Area::on_event(&mut chat, &event, &ctx);
        }
        for _ in 0..4 {
            chat.background(&ctx);
        }
        let before = engine.0.borrow().len();
        assert_eq!(before, 2, "one sent, one taken over");

        approve(&mut chat, &ctx);
        assert_eq!(engine.0.borrow().len(), before, "{:?}", engine.0.borrow());
    }
}
