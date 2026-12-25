// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `workingStatus` card (`secWorkingStatus`, P-PROGRESS.3): how much the working line shows
//! while the agent runs. The three choices are kept in the UI preferences under the original's keys
//! (`status_prefs.ts`). The conversation does not read them yet.

use egui::Ui;

use super::super::form::note;
use super::chat_scroll::select_row;
use super::notifications::switch;
use super::{Card, CardReq, keep};
use crate::areas::AreaCtx;

/// Creates this card.
pub(in crate::areas::settings) fn create() -> Box<dyn Card> {
    Box::new(WorkingStatus)
}

/// `status_prefs.ts`: the detail ("line" unless "full"), the estimate (off unless "1") and the
/// ring (on unless "0").
const DETAIL_KEY: &str = "lucid.status-detail";
const ETA_KEY: &str = "lucid.status-eta";
const RING_KEY: &str = "lucid.status-ring";

#[derive(Debug)]
struct WorkingStatus;

impl Card for WorkingStatus {
    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        let mut detail = match ctx.prefs().get(DETAIL_KEY).as_deref() {
            Some("full") => "full",
            _ => "line",
        };
        if select_row(
            ui,
            "While the agent works",
            &mut detail,
            &[
                ("line", "One status line (Details opens more)"),
                ("full", "Full detail: progress, liveness, folder queue"),
            ],
        ) {
            keep(ctx, DETAIL_KEY, detail);
        }
        let mut eta = ctx.prefs().get(ETA_KEY).as_deref() == Some("1");
        if switch(
            ui,
            &mut eta,
            "Show a time estimate (experimental)",
            "how long the work probably has left, from how long your recent turns and helper runs \
             took on this machine. It cannot see how big the task is, so treat it as a rough guess. \
             Nothing is shown until there is enough history for a number.",
        ) {
            keep(ctx, ETA_KEY, if eta { "1" } else { "0" });
        }
        let mut ring = ctx.prefs().get(RING_KEY).as_deref() != Some("0");
        if switch(
            ui,
            &mut ring,
            "Show a progress ring",
            "a small ring at the right end of the working line (and in each running fleet agent's \
             header) that fills as the turn goes, measured against your recent turns. Hover it for \
             the details. It stays empty until there is enough history.",
        ) {
            keep(ctx, RING_KEY, if ring { "1" } else { "0" });
        }
        note(
            ui,
            "If the agent process stops, the Restart line always appears, whichever you choose.",
        );
    }
}
