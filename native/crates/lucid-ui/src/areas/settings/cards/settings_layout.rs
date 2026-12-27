// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The "Settings window" card (`secSettingsLayout` in `desktop/renderer/app.ts`): two radios,
//! window or side panel. Picking one switches the layout at once, as the header button does.

use egui::Ui;
use lucid_ui_kit::parts::form::{Span, choice};

use super::super::nav::SettingsLayout;

/// Draws the radios for `layout`; returns the layout picked this frame, if any.
pub(in crate::areas::settings) fn draw(
    ui: &mut Ui,
    layout: SettingsLayout,
) -> Option<SettingsLayout> {
    let mut picked = None;
    for (v, label, d) in [
        (
            SettingsLayout::Window,
            "Window",
            "a large window with the categories on the left (recommended)",
        ),
        (
            SettingsLayout::Panel,
            "Side panel",
            "a full-height panel on the right, over the other panels",
        ),
    ] {
        if choice(ui, layout == v, label, &[Span::T(d)]).clicked() {
            picked = Some(v);
        }
    }
    picked
}
