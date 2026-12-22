// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The "Settings window" card (`secSettingsLayout` in `desktop/renderer/app.ts`): two radios,
//! window or side panel. Picking one switches the layout at once, as the header button does.

use egui::{Label, RadioButton, RichText, Ui};

use super::super::SettingsArea;
use super::super::nav::SettingsLayout;

pub(super) fn body(area: &mut SettingsArea, ui: &mut Ui) {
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
        if ui
            .add(RadioButton::new(area.layout() == v, label))
            .clicked()
        {
            area.set_layout(v);
        }
        ui.add(Label::new(RichText::new(d).weak()).truncate());
    }
}
