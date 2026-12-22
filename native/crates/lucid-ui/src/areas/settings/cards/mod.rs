// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Card bodies, one file per card (`SET_SHELL` in `desktop/renderer/app.ts`). A card whose port
//! has not landed shows one honest line instead of the original's loading skeleton.

use egui::{RichText, Ui};
use lucid_ui_kit::widgets::one_line_label;

use super::SettingsArea;
use crate::areas::AreaCtx;

mod settings_layout;

/// Draws the body of card `sec`.
pub(super) fn body(area: &mut SettingsArea, ui: &mut Ui, _ctx: &AreaCtx<'_>, sec: &str) {
    if sec == "settingsLayout" {
        settings_layout::body(area, ui);
    } else {
        one_line_label(ui, "This card is not ported to the Rust app yet.");
        ui.label(RichText::new("Use the Electron app to change it.").weak());
    }
}
