// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The panel's small buttons (`.preview-panel .btn-mini`), its tabs (`.prev-tab`) and its menu rows
//! (`.pdev-opt`): the kit's look with the sizes this panel has of its own.

use egui::accesskit::Role;
use egui::{
    Color32, CursorIcon, Rect, Response, Sense, Stroke, StrokeKind, Ui, WidgetInfo, pos2, vec2,
};
use lucid_ui_kit::look::{State, look};
use lucid_ui_kit::paint::{paint_icon, paint_svg};
use lucid_ui_kit::type_scale::{CAPTION, SMALL, TypeStyle};
use lucid_ui_kit::widgets::tooltip;

/// A picture in front of a label.
#[derive(Debug, Clone, Copy)]
pub(super) enum Glyph {
    /// An `icons.ts` name.
    Icon(&'static str),
    /// A whole `<svg>`.
    Svg(&'static str),
}

impl Glyph {
    fn paint(self, ui: &Ui, center: egui::Pos2, size: f32, color: Color32) {
        let rect = Rect::from_center_size(center, vec2(size, size));
        match self {
            Self::Icon(name) => paint_icon(ui.painter(), rect, name, color),
            Self::Svg(svg) => paint_svg(ui.painter(), rect, svg, color),
        }
    }
}

/// `font-size: 11px; font-weight: 600`.
const TEXT: TypeStyle = CAPTION.weight(600.0);
const GLYPH: f32 = 13.0;
const GAP: f32 = 5.0;
const CHEVRON: f32 = 10.0;

/// One small button.
#[derive(Debug, Clone, Copy)]
pub(super) struct Tool<'a> {
    pub(super) glyph: Option<Glyph>,
    /// Shown, and its name.
    pub(super) label: &'a str,
    pub(super) tip: &'a str,
    /// Only the glyph is shown.
    pub(super) bare: bool,
    pub(super) on: bool,
    pub(super) chevron: bool,
    pub(super) min_width: f32,
}

impl<'a> Tool<'a> {
    pub(super) fn new(glyph: Glyph, label: &'a str, tip: &'a str) -> Self {
        Self {
            glyph: Some(glyph),
            ..Self::text(label, tip)
        }
    }

    pub(super) fn text(label: &'a str, tip: &'a str) -> Self {
        Self {
            glyph: None,
            label,
            tip,
            bare: false,
            on: false,
            chevron: false,
            min_width: 0.0,
        }
    }

    pub(super) fn show(self, ui: &mut Ui) -> Response {
        let l = look(ui.ctx());
        let ctx = ui.ctx().clone();
        let text = (!self.bare).then(|| {
            // The device names are the longest labels there are.
            TEXT.one_line(&ctx, self.label, Color32::PLACEHOLDER, 160.0)
        });
        let pad = if self.bare { 7.0 } else { 8.0 };
        let mut parts = Vec::with_capacity(3);
        parts.extend(self.glyph.map(|_| GLYPH));
        parts.extend(text.as_ref().map(|t| t.size().x));
        parts.extend(self.chevron.then_some(CHEVRON));
        let gaps = parts.iter().skip(1).fold(0.0, |w, _| w + GAP);
        let content = parts.iter().sum::<f32>() + gaps;
        let size = vec2(
            (content + 2.0 * pad + 2.0).ceil().max(self.min_width),
            (TEXT.line_px() + 10.0).round(),
        );
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
        resp.widget_info(|| {
            WidgetInfo::selected(Role::Button, ui.is_enabled(), self.on, self.label)
        });
        if ui.is_rect_visible(rect) {
            let state = if !ui.is_enabled() {
                State::Disabled
            } else if resp.is_pointer_button_down_on() {
                State::Pressed
            } else if resp.has_focus() {
                State::Focus
            } else if resp.hovered() {
                State::Hover
            } else {
                State::Rest
            };
            let face = l.button.face(state);
            face.paint(ui.painter(), rect);
            let ink = if self.on { l.accent } else { face.text };
            if self.on {
                let line = Stroke::new(1.0, l.accent);
                ui.painter()
                    .rect_stroke(rect, 7.0, line, StrokeKind::Inside);
            }
            let y = rect.center().y;
            let mut x = rect.center().x - content / 2.0;
            if let Some(glyph) = self.glyph {
                glyph.paint(ui, pos2(x + GLYPH / 2.0, y), GLYPH, ink);
                x += GLYPH + GAP;
            }
            if let Some(text) = text {
                let at = pos2(x, y - text.size().y / 2.0);
                x += text.size().x + GAP;
                ui.painter().galley_with_override_text_color(at, text, ink);
            }
            if self.chevron {
                let at = Rect::from_center_size(pos2(x + CHEVRON / 2.0, y), vec2(CHEVRON, CHEVRON));
                paint_icon(ui.painter(), at, "chevron", ink);
            }
        }
        tooltip(resp.on_hover_cursor(CursorIcon::PointingHand), self.tip)
    }
}

/// The widest a dynamic tab gets (`.prev-tab-lane{max-width:170px}`).
const TAB_MAX: f32 = 170.0;

/// One tab of the strip, as tall as the row, underlined when it shows.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "a plain on/off that every caller has as a bool"
)]
pub(super) fn tab(ui: &mut Ui, icon: Option<&str>, label: &str, on: bool, pad: f32) -> Response {
    const ICON: f32 = 10.0;
    let l = look(ui.ctx());
    let ctx = ui.ctx().clone();
    let lead = if icon.is_some() { ICON + GAP } else { 0.0 };
    let room = TAB_MAX - 2.0 * pad - lead;
    let text = SMALL
        .weight(600.0)
        .one_line(&ctx, label, Color32::PLACEHOLDER, room);
    let size = vec2(
        (text.size().x + lead + 2.0 * pad).ceil(),
        ui.available_height(),
    );
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    resp.widget_info(|| WidgetInfo::selected(Role::Tab, true, on, label));
    let ink = if on || resp.hovered() { l.txt } else { l.txt_2 };
    let y = rect.center().y;
    let mut x = rect.left() + pad;
    if let Some(icon) = icon {
        let at = Rect::from_center_size(pos2(x + ICON / 2.0, y), vec2(ICON, ICON));
        paint_icon(ui.painter(), at, icon, ink);
        x += lead;
    }
    let at = pos2(x, y - text.size().y / 2.0);
    ui.painter().galley_with_override_text_color(at, text, ink);
    if on {
        let bar = rect.with_min_y(rect.bottom() - 2.0);
        ui.painter().rect_filled(bar, 0.0, l.accent);
    }
    if resp.has_focus() {
        let ring = Stroke::new(2.0, l.accent_2);
        ui.painter()
            .rect_stroke(rect.shrink(2.0), 4.0, ring, StrokeKind::Inside);
    }
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// One row of a menu of the panel, with `trail` at its right end.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "a plain on/off that every caller has as a bool"
)]
pub(super) fn row(
    ui: &mut Ui,
    glyph: Option<Glyph>,
    label: &str,
    trail: &str,
    on: bool,
) -> Response {
    const ICON: f32 = 14.0;
    const GAP: f32 = 9.0;
    let l = look(ui.ctx());
    let ctx = ui.ctx().clone();
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
    resp.widget_info(|| {
        let name = format!("{label} {trail}");
        WidgetInfo::selected(Role::MenuItem, true, on, name.trim_end())
    });
    if resp.hovered() || resp.has_focus() {
        ui.painter().rect_filled(rect, 7.0, l.bg_3);
    }
    let ink = if on { l.accent } else { l.txt };
    let y = rect.center().y;
    let mut x = rect.left() + 10.0;
    if let Some(glyph) = glyph {
        glyph.paint(ui, pos2(x + ICON / 2.0, y), ICON, ink);
        x += ICON + GAP;
    }
    let end = CAPTION.one_line(&ctx, trail, l.txt_2, 90.0);
    let right = rect.right() - 10.0 - end.size().x;
    let text = SMALL
        .weight(500.0)
        .one_line(&ctx, label, ink, (right - x - GAP).max(0.0));
    ui.painter()
        .galley(pos2(x, y - text.size().y / 2.0), text, ink);
    ui.painter()
        .galley(pos2(right, y - end.size().y / 2.0), end, l.txt_2);
    resp.on_hover_cursor(CursorIcon::PointingHand)
}
