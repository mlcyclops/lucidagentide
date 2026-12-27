// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The tools under the message box (`.composer-tools`), in the original's order.

use egui::Ui;
use lucid_ui_kit::parts::{IconButton, IconButtonKind};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};

use super::{ChatArea, timeline};
use crate::areas::{AreaCtx, AreaId, PressArea, ShellEvent};

/// A tool button; true when pressed.
fn tool(ui: &mut Ui, icon: &str, tip: &str) -> bool {
    ui.add(IconButton::new(icon, tip).kind(IconButtonKind::Tool))
        .clicked()
}

/// A tool whose feature is not ported yet says so.
fn later(ui: &mut Ui, ctx: &AreaCtx<'_>, icon: &str, tip: &str, what: &str) {
    if tool(ui, icon, tip) {
        let title = format!("{what} is not in this version yet");
        let why = "The Rust app does not have it so far. Use the Electron app for it.";
        ctx.toast(ToastOpts::new(title, why).tone(ToastTone::Info));
    }
}

/// What the dictation button says: this window has no dictation, so the button is off.
const NO_DICTATION: &str = "Dictation is not part of this preview.";

impl ChatArea {
    pub(super) fn tools_row(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        // `margin-top: 9px`, 8 of which the column leaves between its parts.
        ui.add_space(1.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 7.0;
            self.composer.plus_ui(ui, ctx);
            // Off, with the sentence as its name and its tip: a press starts nothing.
            let mic = IconButton::new("mic", NO_DICTATION).kind(IconButtonKind::Tool);
            ui.add_enabled(false, mic)
                .on_disabled_hover_text(NO_DICTATION);
            later(
                ui,
                ctx,
                "volume",
                "Voice - read aloud|Choose the speech engine and voice, and switch on auto-speak to have replies read to you as they stream.",
                "Reading aloud",
            );
            if tool(
                ui,
                "bolt",
                "LUCID Fleet - hub and agents|Your agents around the Main hub.",
            ) {
                // ponytail: the Orbit map once it is ported; the Fleet panel holds the same agents.
                ctx.raise(ShellEvent::of(PressArea(AreaId::Fleet)));
            }
            let t = timeline::toggle_button(ui);
            if t.clicked() {
                self.timeline.toggle(t.id, ctx);
            }
            later(
                ui,
                ctx,
                "visualize",
                "Visualize|Main, your agents and their subagents in 2D or 3D, with estimated tokens flowing between them.",
                "Visualize",
            );
            self.each_part(|p, chat| p.tools_ui(chat, ui, ctx));
        });
    }
}
