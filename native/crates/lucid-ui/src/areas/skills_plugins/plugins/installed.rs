// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Installed tab of the Plugins drawer. This layer shows a placeholder; the next PR of the
//! stack ports the tab and its restore flow.

use egui::Ui;

use crate::areas::AreaCtx;

/// The Installed tab.
#[derive(Debug, Default)]
pub(crate) struct InstalledTab;

#[expect(
    clippy::unused_self,
    reason = "the API the next PR of the stack fills in"
)]
impl InstalledTab {
    /// Reloads the installed list (next PR).
    pub(crate) fn refresh(&mut self, _ctx: &AreaCtx<'_>) {}

    /// The quiet restore pass every drawer open runs (next PR).
    pub(crate) fn restore_auto(&mut self, _ctx: &AreaCtx<'_>) {}

    /// An add-on the Installed tab asked the drawer to open (next PR).
    pub(crate) fn take_open_addon(&mut self) -> Option<String> {
        None
    }

    /// Draws the tab.
    pub(crate) fn ui(&mut self, ui: &mut Ui, _ctx: &AreaCtx<'_>, _query: &str) {
        ui.label("The Installed tab is ported in the next PR of this stack.");
    }
}
