// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `workingStatus` card (`secWorkingStatus`, P-PROGRESS.3): how much the working line shows
//! while the agent runs. The original keeps all three choices in localStorage (`status_prefs.ts`);
//! there is no prefs store in the Rust app yet, so they live in the card's memory for now.

use egui::{Checkbox, RichText, Ui};

use super::chat_scroll::{note, select_row};
use super::{Card, CardReq};
use crate::areas::AreaCtx;

/// Creates this card.
pub(in crate::areas::settings) fn create() -> Box<dyn Card> {
    // status_prefs.ts: detail defaults to "line", the estimate to off, the ring to on.
    Box::new(WorkingStatus {
        detail: "line",
        eta: false,
        ring: true,
    })
}

#[derive(Debug)]
struct WorkingStatus {
    /// `line` or `full`.
    detail: &'static str,
    eta: bool,
    ring: bool,
}

/// A `set-toggle`: a checkbox with a bold one-line title and its wrapping explanation under it.
fn toggle(ui: &mut Ui, on: &mut bool, title: &str, body: &str) {
    ui.add(Checkbox::new(on, RichText::new(title).strong()));
    ui.label(RichText::new(body).weak());
}

impl Card for WorkingStatus {
    fn reopen(&mut self) -> bool {
        true
    }

    fn ui(&mut self, ui: &mut Ui, _ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        select_row(
            ui,
            "While the agent works",
            &mut self.detail,
            &[
                ("line", "One status line (Details opens more)"),
                ("full", "Full detail: progress, liveness, folder queue"),
            ],
        );
        ui.add_space(8.0);
        toggle(
            ui,
            &mut self.eta,
            "Show a time estimate (experimental)",
            "How long the work probably has left, from how long your recent turns and helper runs \
             took on this machine. It cannot see how big the task is, so treat it as a rough guess. \
             Nothing is shown until there is enough history for a number.",
        );
        ui.add_space(8.0);
        toggle(
            ui,
            &mut self.ring,
            "Show a progress ring",
            "A small ring at the right end of the working line (and in each running fleet agent's \
             header) that fills as the turn goes, measured against your recent turns. Hover it for \
             the details. It stays empty until there is enough history.",
        );
        ui.add_space(8.0);
        note(
            ui,
            "If the agent process stops, the Restart line always appears, whichever you choose.",
        );
    }
}
