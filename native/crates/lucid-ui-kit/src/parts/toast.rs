// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The toast card (`.toast-card`), drawn for [`ToastStack`](crate::widgets::ToastStack).

use egui::{Rect, Ui, Vec2, pos2, vec2};

use super::{Button, ButtonKind, IconButton, IconButtonKind};
use crate::look::{Look, ToastLook, look, over, toast_look};
use crate::paint::{Fill, alpha, box_shadows, fill_rect, paint_svg, paint_svg_glow};
use crate::type_scale::{CODE_SMALL, SMALL, TOAST_TITLE};
use crate::widgets::{ToastOpts, ToastTone};

/// `#toasts`: 340px wide, 18px from the right, 52px from the top.
pub(crate) const WIDTH: f32 = 340.0;
/// Distance from the right edge.
pub(crate) const RIGHT: f32 = 18.0;
/// Distance from the top edge.
pub(crate) const TOP: f32 = 52.0;

const OK: &str = r#"<svg viewBox="0 0 36 36" width="36" height="36" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><circle cx="18" cy="18" r="11.5" stroke-width="1.4" opacity=".6"/><path d="M12 18.6l4.3 4.2 7.9-9.2"/></svg>"#;
const INFO: &str = r#"<svg viewBox="0 0 36 36" width="36" height="36" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><ellipse cx="18" cy="18" rx="12" ry="6.6" stroke-width="1.2" opacity=".4"/><circle cx="18" cy="18" r="3.4" fill="currentColor" stroke="none"/></svg>"#;
const WARN: &str = r#"<svg viewBox="0 0 36 36" width="36" height="36" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M18 9.5 28 26.5H8z"/><path d="M18 16.5v5"/><path d="M18 24h.01"/></svg>"#;
const DANGER: &str = r#"<svg viewBox="0 0 36 36" width="36" height="36" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><g transform="translate(3.4 3.6) scale(1.2)" stroke-width="1.8"><path d="M12 3 5 5.6v5c0 4.3 3 7.6 7 9.4 4-1.8 7-5.1 7-9.4v-5z"/><path d="M12 8.6v4"/><path d="M12 15.6h.01"/></g></svg>"#;

fn tone_look(ui: &Ui, tone: ToastTone) -> (&'static ToastLook, &'static str) {
    let (i, art) = match tone {
        ToastTone::Ok => (0, OK),
        ToastTone::Info => (1, INFO),
        ToastTone::Warn => (2, WARN),
        ToastTone::Danger => (3, DANGER),
    };
    (toast_look(ui.ctx(), i), art)
}

/// The empty card of a toast tucked behind the front one.
pub(crate) fn tucked(painter: &egui::Painter, rect: Rect, tone: ToastTone, opacity: f32) {
    let i = match tone {
        ToastTone::Ok => 0,
        ToastTone::Info => 1,
        ToastTone::Warn => 2,
        ToastTone::Danger => 3,
    };
    let shape =
        card_face(look(painter.ctx()), toast_look(painter.ctx(), i)).shape(painter, rect, opacity);
    painter.add(shape);
}

/// `.toast-card` with its glass ground made opaque: CSS blurs the page behind the 93% ground by 14px,
/// which averages out to the page's color.
fn card_face(l: &Look, t: &ToastLook) -> crate::look::Face {
    let mut face = t.card.rest.clone();
    if let Some(Fill::Solid(ground)) = face.fills.first_mut() {
        *ground = over(*ground, l.bg_0);
    }
    face
}

/// What a toast's buttons did.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Pressed {
    pub(crate) closed: bool,
}

/// Draws the toast at the top of `ui`; `left` is the share of its time that remains, while it counts down.
pub(crate) fn draw(ui: &mut Ui, opts: &ToastOpts, left: Option<f32>) -> (Rect, Pressed) {
    const TILE: f32 = 36.0;
    let l = look(ui.ctx());
    let (tone, art) = tone_look(ui, opts.tone);
    let part = &tone.card;
    let margin = part.margin();
    let ctx = ui.ctx().clone();
    let body_w = WIDTH - margin.sum().x - TILE - part.gap;
    // The close button takes 22px less its -3px margin, and an 8px gap.
    let title = TOAST_TITLE.wrapped(&ctx, &opts.title, tone.title, body_w - 27.0);
    let desc =
        (!opts.desc.is_empty()).then(|| SMALL.line(1.5).wrapped(&ctx, &opts.desc, l.txt_2, body_w));
    let meta = opts
        .meta
        .as_deref()
        .map(|s| CODE_SMALL.wrapped(&ctx, s, l.txt_3, body_w));
    let head_h = title.size().y.max(20.0);
    let mut height = head_h;
    height += desc.as_ref().map_or(0.0, |g| 3.0 + g.size().y);
    height += meta.as_ref().map_or(0.0, |g| 6.0 + g.size().y);
    if !opts.actions.is_empty() {
        height += 10.0 + l.button.height();
    }
    let height = (height.max(TILE) + margin.sum().y).ceil();
    let (rect, _) = ui.allocate_exact_size(vec2(WIDTH, height), egui::Sense::hover());
    let painter = ui.painter().clone();
    card_face(l, tone).paint(&painter, rect);

    let art_box = Rect::from_min_size(
        rect.min + vec2(margin.leftf(), margin.topf()),
        Vec2::splat(TILE),
    );
    tone.art.rest.paint(&painter, art_box);
    paint_svg_glow(&painter, art_box, art, 3.0, alpha(tone.tone, 0.6));
    paint_svg(&painter, art_box, art, tone.tone);

    // Painted text is invisible to screen readers without a node of its own.
    let label = |ui: &Ui, at: egui::Pos2, size: Vec2, name: &'static str, text: &str| {
        ui.interact(
            Rect::from_min_size(at, size),
            ui.scope_id().with(name),
            egui::Sense::hover(),
        )
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
    };
    let x = art_box.right() + part.gap;
    let mut y = art_box.top();
    let mut pressed = Pressed::default();
    painter.galley(
        pos2(x, y + (head_h - title.size().y) / 2.0),
        title,
        tone.title,
    );
    let close = Rect::from_center_size(
        pos2(
            rect.right() - margin.rightf() + 3.0 - 11.0,
            y + head_h / 2.0,
        ),
        Vec2::splat(22.0),
    );
    let button = IconButton::new("close", "Dismiss notification").kind(IconButtonKind::Toast);
    pressed.closed = ui.put(close, button).clicked();
    y += head_h;
    if let Some(g) = desc {
        y += 3.0;
        let dy = g.size().y;
        label(ui, pos2(x, y), g.size(), "desc", &opts.desc);
        painter.galley(pos2(x, y), g, l.txt_2);
        y += dy;
    }
    if let Some(g) = meta {
        y += 6.0;
        let dy = g.size().y;
        label(
            ui,
            pos2(x, y),
            g.size(),
            "meta",
            opts.meta.as_deref().unwrap_or_default(),
        );
        painter.galley(pos2(x, y), g, l.txt_3);
        y += dy;
    }
    if !opts.actions.is_empty() {
        let row = Rect::from_min_size(pos2(x, y + 10.0), vec2(body_w, l.button.height()));
        let mut ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(row)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        ui.spacing_mut().item_spacing.x = 7.0;
        for a in &opts.actions {
            let kind = if a.is_danger() {
                ButtonKind::Danger
            } else {
                ButtonKind::Default
            };
            if ui.add(Button::new(a.label()).kind(kind)).clicked() {
                a.press();
                pressed.closed = true;
                ui.ctx().request_repaint();
            }
        }
    }
    if let Some(left) = left {
        progress(&painter, rect, tone, left);
    }
    (rect, pressed)
}

/// `.toast-prog`: 2px along the foot. The card's round corners cut its ends, 8px in at that height.
fn progress(p: &egui::Painter, card: Rect, t: &ToastLook, left: f32) {
    let foot = card.bottom() - 1.0;
    let full = Rect::from_min_max(
        pos2(card.left() + 9.0, foot - 2.0),
        pos2(card.right() - 9.0, foot),
    );
    let end = card.left() + 1.0 + (card.width() - 2.0) * left;
    let bar = Rect::from_min_max(full.min, pos2(end.min(full.right()), full.bottom()));
    if !bar.is_positive() {
        return;
    }
    let inside = p.with_clip_rect(card.shrink(1.0).intersect(p.clip_rect()));
    box_shadows(&inside, bar, 0.0, t.progress.rest.shadows.iter());
    for f in &t.progress.rest.fills {
        fill_rect(&inside, bar, 0.0, f);
    }
}
