// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `chatScroll` card (`secChatScroll`, P-SCROLL.1): where switching between Main and an agent
//! lands the chat. The original keeps the choice in localStorage (`spokeSwitchScroll`); there is no
//! prefs store in the Rust app yet, so it lives in the card's memory for now.

use egui::{ComboBox, RichText, Ui};
use lucid_ui_kit::widgets::one_line_label;

use super::{Card, CardReq};
use crate::areas::AreaCtx;

/// Widest a card's select grows (`.prov-key`).
const SELECT_MAX_W: f32 = 340.0;

/// Creates this card.
pub(in crate::areas::settings) fn create() -> Box<dyn Card> {
    Box::new(ChatScroll { pick: "latest" })
}

/// A `goal-row`: a one-line label over a select of `(value, label)` options. Returns true when the
/// user picked a different value. Shared by the Appearance cards.
pub(super) fn select_row(
    ui: &mut Ui,
    label: &str,
    value: &mut &'static str,
    opts: &[(&'static str, &'static str)],
) -> bool {
    let name = one_line_label(ui, label);
    let shown = opts
        .iter()
        .find(|(v, _)| v == value)
        .map_or("", |(_, l)| *l);
    let before = *value;
    let combo = ComboBox::from_id_salt(label)
        .width(ui.available_width().min(SELECT_MAX_W))
        .selected_text(shown)
        .truncate()
        .show_ui(ui, |ui| {
            for (v, l) in opts {
                ui.selectable_value(value, v, *l);
            }
        });
    combo.response.labelled_by(name.id);
    *value != before
}

/// The `set-note` paragraph under a card's controls.
pub(super) fn note(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).weak());
}

#[derive(Debug)]
struct ChatScroll {
    /// `latest` or `resume`.
    pick: &'static str,
}

impl Card for ChatScroll {
    fn reopen(&mut self) -> bool {
        true
    }

    fn ui(&mut self, ui: &mut Ui, _ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        select_row(
            ui,
            "Switching agents",
            &mut self.pick,
            &[
                ("latest", "Jump to the newest message"),
                ("resume", "Return to where I left off"),
            ],
        );
        ui.add_space(8.0);
        note(
            ui,
            "The chat always follows new output while you are at the bottom. Scrolling up to re-read \
             pauses it until you scroll back down or press the jump-to-newest arrow. This choice \
             decides where you land when you switch between Main and an agent, or from one agent to \
             another.",
        );
    }
}
