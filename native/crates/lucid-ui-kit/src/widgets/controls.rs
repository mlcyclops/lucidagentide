// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Buttons, the one-line label and the tooltip (`desktop/renderer/ui.ts` tooltip, #773).

use egui::{Button, Label, Response, RichText, Role, Ui, WidgetInfo, vec2};

use super::tip_text::{Tip, parse_tip, tip_name};

/// Height of a standard control.
pub(super) const CONTROL_H: f32 = 28.0;
/// Widest a tooltip card grows before wrapping.
const TIP_MAX_W: f32 = 340.0;

/// A labelled button.
pub fn button(ui: &mut Ui, label: &str) -> Response {
    ui.add(Button::new(label).min_size(vec2(0.0, CONTROL_H)))
}

/// An icon-only button. `tip` is a tip value (`Title|Description`, see [`super::tip_text`]): it
/// shows on hover and its title (else body) is the button's accessible name, which screen readers
/// and tests read instead of the glyph. An icon button with no name is a bug (#773).
pub fn icon_button(ui: &mut Ui, glyph: &str, tip: &str) -> Response {
    let name = tip_name(tip);
    debug_assert!(
        !name.is_empty(),
        "icon_button needs an accessible name in its tip"
    );
    let resp = ui.add(
        Button::new(glyph)
            .frame(false)
            .min_size(vec2(CONTROL_H, CONTROL_H)),
    );
    let enabled = resp.enabled();
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, &name));
    tooltip(resp, tip)
}

/// A label that never wraps (CLAUDE.md invariant 11): text wider than the room is cut with an
/// ellipsis and the full text shows on hover.
pub fn one_line_label(ui: &mut Ui, text: &str) -> Response {
    ui.add(Label::new(text).truncate().show_tooltip_when_elided(true))
}

/// Attach the tip `tip` (`Title|Description`, title optional) to `resp`; an empty tip adds nothing.
pub fn tooltip(resp: Response, tip: &str) -> Response {
    let Tip { title, desc } = parse_tip(tip);
    if title.is_empty() && desc.is_empty() {
        return resp;
    }
    resp.on_hover_ui(|ui| {
        ui.set_max_width(TIP_MAX_W);
        if !title.is_empty() {
            ui.label(RichText::new(title).strong());
        }
        if !desc.is_empty() {
            ui.label(desc);
        }
    })
}
