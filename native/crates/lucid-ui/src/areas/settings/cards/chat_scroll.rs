// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `chatScroll` card (`secChatScroll`, P-SCROLL.1): where switching between Main and an agent
//! lands the chat. The choice is kept in the UI preferences under the original's key
//! (`spoke_prefs.ts`). The conversation does not read it yet.

use egui::Ui;

use super::super::form::{goal_row, note, pick};
use super::{Card, CardReq, keep};
use crate::areas::AreaCtx;

/// Creates this card.
pub(in crate::areas::settings) fn create() -> Box<dyn Card> {
    Box::new(ChatScroll)
}

/// `SWITCH_SCROLL_KEY`: `latest` or `resume`.
const KEY: &str = "lucid.spoke-switch-scroll";

/// A `goal-row`: a one-line label over a select of `(value, label)` options. Returns true when the
/// user picked a different value. Shared by the Appearance cards.
pub(super) fn select_row(
    ui: &mut Ui,
    label: &str,
    value: &mut &'static str,
    opts: &[(&'static str, &'static str)],
) -> bool {
    let picked = goal_row(ui, label, |ui, _| {
        let width = ui.available_width();
        pick(ui, label, value, width, opts).1
    });
    if let Some(v) = picked {
        *value = v;
    }
    picked.is_some()
}

#[derive(Debug)]
struct ChatScroll;

impl Card for ChatScroll {
    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        let mut at = match ctx.prefs().get(KEY).as_deref() {
            Some("resume") => "resume",
            _ => "latest",
        };
        if select_row(
            ui,
            "Switching agents",
            &mut at,
            &[
                ("latest", "Jump to the newest message"),
                ("resume", "Return to where I left off"),
            ],
        ) {
            keep(ctx, KEY, at);
        }
        note(
            ui,
            "The chat always follows new output while you are at the bottom. Scrolling up to re-read \
             pauses it until you scroll back down or press the jump-to-newest arrow. This choice \
             decides where you land when you switch between Main and an agent, or from one agent to \
             another.",
        );
    }
}
