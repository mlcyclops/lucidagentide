// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The failed-tool badge (`toolfailGroupHtml`): a red toolbox badge with the count; a click opens
//! the "Tool Call Actions" list (tool, reason, the attempted command, the full error). Never styled
//! as a security block.

use egui::{Button, Frame, Id, RichText, Ui, WidgetInfo};
use lucid_ui_kit::widgets::{one_line_label, tooltip};

use super::super::toolfail::{GroupState, TOOL_CALL_ACTIONS, ToolFailEntry, group_tooltip};

/// Draws the badge and, when open, the list. `id` must be unique to the group.
pub fn toolfail_ui(ui: &mut Ui, id: Id, entries: &[ToolFailEntry]) {
    let open = ui.data(|d| d.get_temp::<bool>(id).unwrap_or(false));
    let state = if open {
        GroupState::Open
    } else {
        GroupState::Collapsed
    };
    let n = entries.len();
    let red = ui.visuals().error_fg_color;
    let badge = ui.add(Button::new(RichText::new(format!("! {n}")).color(red)).stroke((1.0, red)));
    badge.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, TOOL_CALL_ACTIONS));
    let badge = tooltip(
        badge,
        &format!("{TOOL_CALL_ACTIONS}|{}", group_tooltip(n, state)),
    );
    if badge.clicked() {
        ui.data_mut(|d| d.insert_temp(id, !open));
    }
    if !open {
        return;
    }
    Frame::group(ui.style()).show(ui, |ui| {
        ui.label(RichText::new(TOOL_CALL_ACTIONS).strong());
        for e in entries {
            one_line_label(ui, &format!("{} \u{b7} {}", e.tool, e.reason));
            if let Some(cmd) = e.command_line() {
                one_line_label(ui, &cmd);
            }
            if let Some(detail) = e.shown_detail() {
                ui.label(RichText::new(detail).monospace());
            }
        }
    });
}
