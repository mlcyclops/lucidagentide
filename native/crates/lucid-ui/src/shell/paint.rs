// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Shorthands over the kit's painting (`lucid_ui_kit::paint`) for the parts of the frame that are
//! no kit part, taking token names as `styles.css` writes them.

use std::sync::Arc;

use egui::text::{LayoutJob, TextWrapping};
use egui::{
    Color32, CornerRadius, FontId, Galley, Painter, Pos2, Rect, Stroke, StrokeKind, TextFormat, Ui,
    pos2, vec2,
};
pub(super) use lucid_ui_kit::paint::mix;
use lucid_ui_kit::paint::{BoxShadow, Fill, Gradient, GradientShape, box_shadows, fill_rect};
use lucid_ui_kit::theme::Palette;

/// `var(--token)`.
pub(super) fn color(p: &Palette, token: &str) -> Color32 {
    p.color(token).unwrap_or(Color32::GRAY)
}

/// `rgb(var(--token) / alpha)`.
pub(super) fn alpha(p: &Palette, token: &str, a: f32) -> Color32 {
    lucid_ui_kit::paint::alpha(color(p, token), a)
}

/// `linear-gradient(180deg, top, bottom)` in a rounded box.
pub(super) fn gradient(painter: &Painter, rect: Rect, radius: f32, top: Color32, bottom: Color32) {
    fill_rect(
        painter,
        rect,
        radius,
        &Gradient::linear(180.0, top, bottom).into(),
    );
}

/// `linear-gradient(90deg, ...)` as a one-pixel line: transparent at both ends.
pub(super) fn hairline(painter: &Painter, rect: Rect, inset: f32, tint: Color32) {
    let fade = Gradient {
        shape: GradientShape::Linear { deg: 90.0 },
        stops: vec![
            (0.0, Color32::TRANSPARENT),
            (inset, tint),
            (1.0 - inset, tint),
            (1.0, Color32::TRANSPARENT),
        ],
    };
    let line = rect.with_max_y(rect.top() + 1.0);
    fill_rect(painter, line, 0.0, &Fill::Gradient(fade));
}

/// `box-shadow: 0 y blur -shrink color`.
pub(super) fn shadow(
    painter: &Painter,
    rect: Rect,
    radius: u8,
    (y, blur, shrink): (i8, u8, f32),
    color: Color32,
) {
    let s = BoxShadow {
        offset: vec2(0.0, f32::from(y)),
        blur: f32::from(blur),
        spread: -shrink,
        color,
        inset: false,
    };
    box_shadows(painter, rect, f32::from(radius), [s].iter());
}

/// `border: 1px solid`.
pub(super) fn border(painter: &Painter, rect: Rect, radius: u8, color: Color32) {
    painter.rect_stroke(
        rect,
        CornerRadius::same(radius),
        Stroke::new(1.0, color),
        StrokeKind::Inside,
    );
}

/// The raised pill of the title bar (`.titlebar .tb-chip`, `.model-badge`).
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "a plain on/off that every caller has as a bool"
)]
pub(super) fn pill(painter: &Painter, p: &Palette, rect: Rect, hot: bool) {
    let r = rect.height() / 2.0;
    let radius = 14;
    shadow(painter, rect, radius, (2, 6, 1.0), alpha(p, "sh-rgb", 0.32));
    gradient(painter, rect, r, color(p, "bg-3"), color(p, "bg-2"));
    let line = if hot { "line-strong" } else { "line" };
    border(painter, rect, radius, color(p, line));
}

/// `:focus-visible`: `--ring`.
pub(super) fn focus_ring(painter: &Painter, p: &Palette, rect: Rect, radius: u8) {
    painter.rect_stroke(
        rect,
        CornerRadius::same(radius),
        Stroke::new(2.0, color(p, "accent-2")),
        StrokeKind::Outside,
    );
}

/// One line of text, cut with an ellipsis at `max_w`, with CSS `letter-spacing`.
pub(super) fn line(
    ui: &Ui,
    text: &str,
    font: FontId,
    color: Color32,
    spacing: f32,
    max_w: f32,
) -> Arc<Galley> {
    let mut format = TextFormat::simple(font, color);
    format.extra_letter_spacing = spacing;
    let mut job = LayoutJob::single_section(text.to_owned(), format);
    job.wrap = TextWrapping::truncate_at_width(max_w.max(0.0));
    ui.painter().layout_job(job)
}

/// Paints `galley` centered on `y` from `x`.
pub(super) fn put(painter: &Painter, x: f32, y: f32, galley: Arc<Galley>) {
    let at = pos2(x, y - galley.size().y / 2.0);
    painter.galley(at, galley, Color32::PLACEHOLDER);
}

/// The glyph `name` of `icons.ts` in a `size` square around `center`.
pub(super) fn icon(painter: &Painter, center: Pos2, size: f32, name: &str, color: Color32) {
    let rect = Rect::from_center_size(center, vec2(size, size));
    lucid_ui_kit::paint::paint_icon(painter, rect, name, color);
}
