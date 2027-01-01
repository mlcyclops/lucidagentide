// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The visible rects of scroll viewports, for the box audit. accesskit keeps the full rect of a
//! control scrolled out of sight, so without this the audit counts it against what sits there.
//!
//! Also the controls that stand closer than the audit's smallest gap because the original sets
//! them so ([`report_tight`]).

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

/// The tight groups reported this pass: their rect and the gap the original gives them.
#[derive(Debug, Clone, Default)]
struct TightRegistry {
    pass: u64,
    groups: Vec<(Rect, Option<f32>)>,
}

fn tight_id() -> Id {
    Id::unique("lucid-ui-kit-audit-tight")
}

/// Reports that the controls inside `rect` stand `gap` apart on purpose, as in the original: a
/// list, a segmented control, a chip with its remove button. The audit then asks for that gap
/// between two of them, and for the usual one to everything else.
pub fn report_tight(ctx: &egui::Context, rect: Rect, gap: f32) {
    tight_entry(ctx, rect, Some(gap));
}

/// Reports that the control at `rect` has its room inside its own rect, so what follows may start
/// right at its edge: a card's header over the card's body.
pub fn report_padded(ctx: &egui::Context, rect: Rect) {
    tight_entry(ctx, rect, None);
}

fn tight_entry(ctx: &egui::Context, rect: Rect, gap: Option<f32>) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| {
        let reg = d.get_temp_mut_or_default::<TightRegistry>(tight_id());
        if reg.pass != pass {
            reg.pass = pass;
            reg.groups.clear();
        }
        reg.groups.push((rect, gap));
    });
}

/// What [`report_tight`] collected.
#[cfg(feature = "kittest")]
pub(crate) fn tight(ctx: &egui::Context) -> Vec<(Rect, Option<f32>)> {
    ctx.data(|d| d.get_temp::<TightRegistry>(tight_id()))
        .map(|r| r.groups)
        .unwrap_or_default()
}

/// What [`report_clip`] collected.
#[cfg(feature = "kittest")]
pub(crate) fn reported(ctx: &egui::Context) -> Vec<(NodeId, Rect)> {
    ctx.data(|d| d.get_temp::<ClipRegistry>(clip_id()))
        .map(|r| r.clips)
        .unwrap_or_default()
}
