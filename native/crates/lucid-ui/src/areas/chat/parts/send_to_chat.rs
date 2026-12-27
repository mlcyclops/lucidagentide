// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Editor's "Send to chat" (`setIdeHooks`, app.ts): the text is appended to the draft,
//! never replacing it, and the composer takes focus with the caret after it.

use egui::Ui;
use lucid_ui_kit::widgets::ToastOpts;

use super::{ChatArea, ChatPart};
use crate::areas::{AreaCtx, ShellEvent};

/// Append this text to the conversation's composer. The Editor panel raises it
/// (`ShellEvent::of(SendToChat(text))`).
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct SendToChat(pub(crate) String);

#[derive(Debug, Default)]
pub(super) struct Part {
    /// Text arrived from another area: focus the composer on its next draw.
    focus: bool,
}

impl ChatPart for Part {
    fn on_shell_event(&mut self, chat: &mut ChatArea, event: &ShellEvent, ctx: &AreaCtx<'_>) {
        let Some(SendToChat(text)) = event.get() else {
            return;
        };
        let add = text.trim_start();
        let draft = chat.composer.text();
        let next = if draft.is_empty() {
            add.to_owned()
        } else {
            format!("{}\n{add}", draft.trim_end())
        };
        chat.composer.set_text(next);
        self.focus = true;
        ctx.toast(
            ToastOpts::new(
                "Added to the composer",
                "Review it and press send when ready.",
            )
            .timeout(2500.0),
        );
    }

    fn composer_ui(&mut self, chat: &mut ChatArea, ui: &mut Ui, _ctx: &AreaCtx<'_>) {
        if !std::mem::take(&mut self.focus) {
            return;
        }
        let id = chat.composer.field_id();
        ui.memory_mut(|m| m.request_focus(id));
        // The caret goes after what arrived, as assigning `textarea.value` leaves it.
        let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
        let end = egui::text::CCursor::new(chat.composer.text().chars().count());
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::one(end)));
        state.store(ui.ctx(), id);
    }
}
