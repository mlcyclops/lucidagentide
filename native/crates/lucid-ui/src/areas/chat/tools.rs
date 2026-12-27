// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The tools under the message box (`.composer-tools`), in the original's order.

use egui::Ui;
use lucid_ui_kit::parts::{IconButton, IconButtonKind};

use super::{ChatArea, timeline};
use crate::areas::{AreaCtx, AreaId, PressArea, ShellEvent};
use crate::old_window::{self, Place};

/// A tool button; true when pressed.
fn tool(ui: &mut Ui, icon: &str, tip: &str) -> bool {
    ui.add(IconButton::new(icon, tip).kind(IconButtonKind::Tool))
        .clicked()
}

/// A tool whose feature is not ported yet: it opens in the old window, or says so.
fn later(ui: &mut Ui, ctx: &AreaCtx<'_>, icon: &str, tip: &str, (what, at): (&str, &str)) {
    if tool(ui, icon, tip) {
        old_window::open_or(ctx, Place::new(what, at), || old_window::missing(what));
    }
}

/// What the dictation button says without the old window: this window has no dictation, so the button is off.
const NO_DICTATION: &str = "Dictation is not part of this preview.";

impl ChatArea {
    pub(super) fn tools_row(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        // `margin-top: 9px`, 8 of which the column leaves between its parts.
        ui.add_space(1.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 7.0;
            self.composer.plus_ui(ui, ctx);
            if ctx.old_window() {
                later(
                    ui,
                    ctx,
                    "mic",
                    "Dictate|Speak your prompt instead of typing it.",
                    ("Dictation", "chat"),
                );
            } else {
                // Off, with the sentence as its name and its tip: a press starts nothing.
                let mic = IconButton::new("mic", NO_DICTATION).kind(IconButtonKind::Tool);
                ui.add_enabled(false, mic)
                    .on_disabled_hover_text(NO_DICTATION);
            }
            later(
                ui,
                ctx,
                "volume",
                "Voice - read aloud|Choose the speech engine and voice, and switch on auto-speak to have replies read to you as they stream.",
                ("Reading aloud", "settings/voice"),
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
                ("Visualize", "viz"),
            );
            self.each_part(|p, chat| p.tools_ui(chat, ui, ctx));
        });
    }
}
