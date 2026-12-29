// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! "View in IDE" on a code block (app.ts:21302-21310): the snippet opens in the Editor panel.

use egui::Ui;
use lucid_ui_kit::markdown::CodeView;

use super::{ChatArea, ChatPart};
use crate::areas::chat::transcript;
use crate::areas::{AreaCtx, ShellEvent};

#[derive(Debug)]
pub(super) struct Part;

impl ChatPart for Part {
    fn thread_ui(&mut self, _chat: &mut ChatArea, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let Some(code) = ui
            .ctx()
            .data_mut(|d| d.remove_temp::<CodeView>(transcript::view_code_id()))
        else {
            return;
        };
        let title = if code.lang.is_empty() {
            "Snippet".to_owned()
        } else {
            format!("Snippet \u{b7} {}", code.lang)
        };
        ctx.raise(ShellEvent::OpenInIde {
            title,
            code: code.text,
            language: code.lang,
        });
        ui.ctx().request_repaint();
    }
}
