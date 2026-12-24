// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What an area says about the place the shell drew it in, kept in egui's own store so that the
//! `Area` contract stays as it is.

use egui::{Context, Id};

fn sidebar() -> Id {
    Id::unique("lucid-collapse-sidebar")
}

fn settings() -> Id {
    Id::unique("lucid-settings-panel")
}

/// The sidebar's own button puts it away (`#sideCollapse`).
pub(crate) fn collapse_sidebar(ctx: &Context) {
    ctx.data_mut(|d| d.insert_temp(sidebar(), true));
    ctx.request_repaint();
}

pub(super) fn take_collapse_sidebar(ctx: &Context) -> bool {
    ctx.data_mut(|d| d.remove_temp(sidebar())).unwrap_or(false)
}

/// Settings lies at the right edge instead of centered (`#settings[data-layout="panel"]`).
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "a plain on/off that every caller has as a bool"
)]
pub(crate) fn set_settings_panel(ctx: &Context, panel: bool) {
    if settings_panel(ctx) != panel {
        ctx.data_mut(|d| d.insert_temp(settings(), panel));
        ctx.request_repaint();
    }
}

pub(super) fn settings_panel(ctx: &Context) -> bool {
    ctx.data(|d| d.get_temp(settings())).unwrap_or(false)
}

fn agents() -> Id {
    Id::unique("lucid-agents-view")
}

/// The right rail shows the Agents instead of the metrics (`.agents-view`).
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "a plain on/off that every caller has as a bool"
)]
pub(crate) fn set_agents_view(ctx: &Context, shown: bool) {
    if agents_view(ctx) != shown {
        ctx.data_mut(|d| d.insert_temp(agents(), shown));
        ctx.request_repaint();
    }
}

pub(super) fn agents_view(ctx: &Context) -> bool {
    ctx.data(|d| d.get_temp(agents())).unwrap_or(false)
}

fn dock_pill() -> Id {
    Id::unique("lucid-dock-pill")
}

/// The Fleet is minimized: its dock is only the pill in the status bar (`#fleetDockPill`).
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "a plain on/off that every caller has as a bool"
)]
pub(crate) fn set_dock_pill(ctx: &Context, minimized: bool) {
    if is_dock_pill(ctx) != minimized {
        ctx.data_mut(|d| d.insert_temp(dock_pill(), minimized));
        ctx.request_repaint();
    }
}

pub(super) fn is_dock_pill(ctx: &Context) -> bool {
    ctx.data(|d| d.get_temp(dock_pill())).unwrap_or(false)
}

fn turn() -> Id {
    Id::unique("lucid-turn-runs")
}

/// Whether a turn runs in the conversation: only then can its agent ask the user for something.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "a plain on/off that every caller has as a bool"
)]
pub(crate) fn set_turn(ctx: &Context, runs: bool) {
    if turn_runs(ctx) != Some(runs) {
        ctx.data_mut(|d| d.insert_temp(turn(), runs));
        ctx.request_repaint();
    }
}

/// `None` where no conversation is drawn.
pub(crate) fn turn_runs(ctx: &Context) -> Option<bool> {
    ctx.data(|d| d.get_temp(turn()))
}

fn restore() -> Id {
    Id::unique("lucid-restoring")
}

/// Whether LUCID still looks for the session of the last run, or brings it back.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "a plain on/off that every caller has as a bool"
)]
pub(crate) fn set_restoring(ctx: &Context, on: bool) {
    if restoring(ctx) != on {
        ctx.data_mut(|d| d.insert_temp(restore(), on));
        ctx.request_repaint();
    }
}

pub(crate) fn restoring(ctx: &Context) -> bool {
    ctx.data(|d| d.get_temp(restore())).unwrap_or(false)
}
