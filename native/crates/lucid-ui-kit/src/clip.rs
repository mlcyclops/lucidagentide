// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The visible rects of scroll viewports, for the box audit. accesskit keeps the full rect of a
//! control scrolled out of sight, so without this the audit counts it against what sits there.

use egui::accesskit::NodeId;
use egui::{Id, Rect, Ui};

/// The viewports reported this pass, by their `Ui`'s node.
#[derive(Debug, Clone, Default)]
struct ClipRegistry {
    pass: u64,
    clips: Vec<(NodeId, Rect)>,
}

fn clip_id() -> Id {
    Id::unique("lucid-ui-kit-audit-clips")
}

/// Reports that what `ui` draws is cut to its clip rect (call it first inside a scroll area).
pub fn report_clip(ui: &Ui) {
    let pass = ui.ctx().cumulative_pass_nr();
    let entry = (ui.unique_id().accesskit_id(), ui.clip_rect());
    ui.ctx().data_mut(|d| {
        let reg = d.get_temp_mut_or_default::<ClipRegistry>(clip_id());
        if reg.pass != pass {
            reg.pass = pass;
            reg.clips.clear();
        }
        reg.clips.push(entry);
    });
}

/// What [`report_clip`] collected.
#[cfg(feature = "kittest")]
pub(crate) fn reported(ctx: &egui::Context) -> Vec<(NodeId, Rect)> {
    ctx.data(|d| d.get_temp::<ClipRegistry>(clip_id()))
        .map(|r| r.clips)
        .unwrap_or_default()
}
