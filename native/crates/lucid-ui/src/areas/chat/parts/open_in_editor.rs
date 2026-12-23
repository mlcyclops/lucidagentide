// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The two ways a turn leads into the Editor: "Open in editor" on a tool step's code
//! (app.ts:1605-1609), and the "DESIGN.md is ready" toast (app.ts:3311).

use egui::Ui;
use lucid_ui_kit::widgets::{ToastAction, ToastOpts};

use super::{ChatArea, ChatPart};
use crate::areas::chat::events::ChatEvent;
use crate::areas::chat::views::common::open_in_editor_id;
use crate::areas::ide::{OpenDesign, OpenStep};
use crate::areas::{AreaCtx, ShellEvent};

#[derive(Debug, Default)]
pub(super) struct Part {
    /// The toast's button, until it is pressed or another turn replaces it.
    review: Option<ToastAction>,
}

impl ChatPart for Part {
    fn on_turn_event(
        &mut self,
        _chat: &mut ChatArea,
        event: &ChatEvent,
        ctx: &AreaCtx<'_>,
        _now: f64,
    ) {
        if !matches!(event, ChatEvent::Unknown(t) if t == "design-available") {
            return;
        }
        let review = ToastAction::new("Review in the IDE");
        self.review = Some(review.clone());
        ctx.toast(
            ToastOpts::new(
                "DESIGN.md is ready",
                "The agent wrote your design invariants. Review + edit them in the IDE.",
            )
            .action(review)
            .timeout(10_000.0),
        );
    }

    fn background(&mut self, _chat: &mut ChatArea, ctx: &AreaCtx<'_>) {
        if self.review.as_ref().is_some_and(ToastAction::take_press) {
            self.review = None;
            ctx.raise(ShellEvent::of(OpenDesign));
        }
    }

    fn thread_ui(&mut self, _chat: &mut ChatArea, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let Some(code) = ui.ctx().data_mut(|d| {
            d.remove_temp::<(Option<String>, Option<String>, Option<String>)>(open_in_editor_id())
        }) else {
            return;
        };
        let (path, content, patch) = code;
        ctx.raise(ShellEvent::of(OpenStep {
            path,
            content,
            patch,
        }));
        ui.ctx().request_repaint();
    }
}
