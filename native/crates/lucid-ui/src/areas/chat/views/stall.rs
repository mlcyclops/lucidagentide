// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The slow-provider notice of a live turn (`stall_notice.ts`): the phase line and, with open
//! calls, the "Waiting on:" line. The once-per-turn toast is the area's.

use egui::{RichText, Ui};
use lucid_ui_kit::widgets::one_line_label;

use super::super::stall::{SlowPending, pending_summary_line, slow_phase_label};

/// How many open calls the line names before "+N more".
const SHOWN: usize = 3;

/// Draws the notice.
pub fn stall_ui(ui: &mut Ui, waited_ms: f64, pending: &[SlowPending]) {
    let warn = ui.visuals().warn_fg_color;
    let phase = slow_phase_label(waited_ms, pending);
    ui.add(
        egui::Label::new(RichText::new(phase).color(warn))
            .truncate()
            .show_tooltip_when_elided(true),
    );
    if let Some(line) = pending_summary_line(pending, SHOWN) {
        one_line_label(ui, &line);
    }
}
