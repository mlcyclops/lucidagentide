// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What global search puts in the composer (`runCommand` and `insertTaskProforma`, app.ts).

use egui::Ui;
use lucid_ui_kit::widgets::ToastOpts;

use super::{ChatArea, ChatPart};
use crate::areas::palette::Compose;
use crate::areas::skills_plugins::bundled::task_proforma;
use crate::areas::{AreaCtx, EngineCall, ShellEvent};

#[derive(Debug, Default)]
pub(super) struct Part {
    /// Text arrived: focus the composer on its next draw.
    focus: bool,
}

impl ChatPart for Part {
    fn on_shell_event(&mut self, chat: &mut ChatArea, event: &ShellEvent, ctx: &AreaCtx<'_>) {
        match event.get() {
            Some(Compose::Command {
                name,
                description,
                hint,
            }) => {
                // What was typed stays, behind the command.
                let draft = chat.composer.text().trim_start().to_owned();
                chat.composer.set_text(format!("/{name} {draft}"));
                let what = if description.is_empty() {
                    "omp command"
                } else {
                    description
                };
                let args = if hint.is_empty() {
                    String::new()
                } else {
                    format!(" (args: {hint})")
                };
                ctx.toast(
                    ToastOpts::new(
                        format!("/{name}"),
                        format!("{what} - press Enter to run{args}."),
                    )
                    .timeout(3400.0),
                );
            }
            Some(Compose::Task) => {
                let draft = chat.composer.text().trim_end().to_owned();
                let gap = if draft.is_empty() { "" } else { "\n\n" };
                chat.composer
                    .set_text(format!("{draft}{gap}{}", task_proforma(3)));
                // Telemetry, as the original sends it (metadata only, nothing waits on it).
                let body = r#"{"command":"task","name":"/task","source":"task"}"#;
                ctx.engine().call(
                    EngineCall::post("/api/skill/activated", body),
                    Box::new(|_| {}),
                );
            }
            None => return,
        }
        self.focus = true;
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
