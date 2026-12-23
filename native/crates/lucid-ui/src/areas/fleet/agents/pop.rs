// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the Agents rail's popouts are made of (`.agr-pop`): the head with the Agent's art, sections,
//! menu rows, fields, the segmented choice, messages. `g` is the Agent's own color (`--G`).

use egui::{
    Color32, Rect, Response, Role, Sense, Stroke, StrokeKind, Ui, Vec2, WidgetInfo, pos2, vec2,
};
use lucid_ui_kit::look::look;
use lucid_ui_kit::paint::{BoxShadow, Gradient, box_shadows, fill_rect, hairline, mix, paint_icon};
use lucid_ui_kit::type_scale::{CAPTION, MICRO, NOTE, TypeStyle};

use super::super::skin::{line_in, text_width};
use super::art::{AgentPalette, ArtState, agent_art};

/// `.agr-ph-name`, `.agr-ph-path`, `.agr-tx i`, `.agr-field > span`, `.agr-check`.
pub(super) const NAME: TypeStyle = TypeStyle::new(13.5).weight(700.0);
pub(super) const PATH: TypeStyle = MICRO.mono();
const SUB: TypeStyle = MICRO;
const FIELD: TypeStyle = CAPTION.weight(600.0);
/// `.agr-pop .cfg-lbl` and its `.cur`.
const LABEL: TypeStyle = MICRO.spacing(1.3).upper();
const CUR: TypeStyle = TypeStyle::new(11.5).weight(600.0).spacing(0.0);

/// A one-line text with the full text as its tip.
pub(super) fn text(ui: &mut Ui, style: TypeStyle, words: &str, ink: Color32) {
    super::super::skin::line(ui, style, words, ink, words);
}

/// `.agr-ph`: the art on its plate, beside what `add` draws; a line under both.
pub(super) fn head<R>(
    ui: &mut Ui,
    pal: &AgentPalette,
    st: ArtState,
    add: impl FnOnce(&mut Ui) -> R,
) -> R {
    let l = look(ui.ctx());
    let height = 62.0 + 12.0 + 10.0 + 1.0;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    hairline(
        ui.painter(),
        rect.with_min_y(rect.bottom() - 1.0),
        l.line_soft,
    );
    let plate = Rect::from_min_size(rect.min + Vec2::splat(12.0), vec2(80.0, 62.0));
    let fill = Gradient::linear(162.0, l.bg_3, l.bg_2);
    fill_rect(ui.painter(), plate, 11.0, &fill.into());
    let edge = Stroke::new(1.0, l.line);
    ui.painter()
        .rect_stroke(plate, 11.0, edge, StrokeKind::Inside);
    let art = Rect::from_center_size(plate.center(), vec2(46.0 * 37.0 / 28.0, 46.0));
    agent_art(ui.painter(), art, pal, st);
    let room = Rect::from_min_max(
        pos2(plate.right() + 11.0, plate.top()),
        pos2(rect.right() - 12.0, plate.bottom()),
    );
    // What stands beside the art is centered against it by its height last frame.
    let key = ui.scope_id().with("agr-ph");
    let tall: f32 = ui.data(|d| d.get_temp(key)).unwrap_or(0.0);
    let b = egui::UiBuilder::new()
        .id_salt("agr-ph")
        .max_rect(room.with_min_y(room.top() + ((room.height() - tall) / 2.0).max(0.0)))
        .layout(egui::Layout::top_down(egui::Align::Min));
    let mut child = ui.new_child(b);
    child.spacing_mut().item_spacing = Vec2::ZERO;
    let out = add(&mut child);
    let now = child.min_rect().height();
    if (now - tall).abs() > 0.5 {
        ui.data_mut(|d| d.insert_temp(key, now));
        ui.ctx().request_repaint();
    }
    out
}

/// `.agr-ph-state`: the dot, lit while an agent types there, and where.
pub(super) fn state(ui: &mut Ui, words: &str, lit: Option<Color32>) {
    let l = look(ui.ctx());
    ui.add_space(3.0);
    let size = vec2(ui.available_width(), CAPTION.line_px());
    let (row, _) = ui.allocate_exact_size(size, Sense::hover());
    let at = pos2(row.left() + 3.0, row.center().y);
    if let Some(c) = lit {
        let dot = Rect::from_center_size(at, Vec2::splat(6.0));
        let glow = BoxShadow {
            offset: Vec2::ZERO,
            blur: 6.0,
            spread: 0.0,
            color: c,
            inset: false,
        };
        box_shadows(ui.painter(), dot, 3.0, [glow].iter());
    }
    ui.painter().circle_filled(at, 3.0, lit.unwrap_or(l.txt_4));
    let rest = row.with_min_x(row.left() + 12.0);
    line_in(ui, rest, CAPTION, words, l.txt_2).on_hover_text(words);
}

/// `.cfg-sec` in a popout: 10 by 12 px around what it holds, `pad` for the menu rows' 6; a line under it
/// unless it is the `last`.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "one flag, named where it is passed"
)]
pub(in super::super) fn section<R>(
    ui: &mut Ui,
    pad: (i8, i8),
    last: bool,
    add: impl FnOnce(&mut Ui) -> R,
) -> R {
    let out = egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(pad.0, pad.1))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            add(ui)
        });
    if !last {
        let size = vec2(ui.available_width(), 1.0);
        let (rule, _) = ui.allocate_exact_size(size, Sense::hover());
        hairline(ui.painter(), rule, look(ui.ctx()).line_soft);
    }
    out.inner
}

/// `.cfg-lbl`: a section's name in capitals, its current value at the right.
pub(in super::super) fn label(ui: &mut Ui, words: &str, cur: &str) {
    let l = look(ui.ctx());
    let size = vec2(ui.available_width(), CUR.line_px());
    let (row, _) = ui.allocate_exact_size(size, Sense::hover());
    let w = text_width(ui, CUR, cur).min(row.width() * 0.6);
    if !cur.is_empty() {
        line_in(ui, row.with_min_x(row.right() - w - 0.5), CUR, cur, l.cyan);
    }
    line_in(
        ui,
        row.with_max_x(row.right() - w - 8.0),
        LABEL,
        words,
        l.txt_3,
    );
}

/// `.ctx-it` with an icon, one line; `on` is its fold or choice, `trail` draws at its right end.
pub(super) fn item(ui: &mut Ui, icon: &str, words: &str) -> Response {
    let l = look(ui.ctx());
    let (rect, r) = row(ui, NOTE.line_px() + 14.0, words, l.bg_3);
    let glyph =
        Rect::from_center_size(pos2(rect.left() + 17.5, rect.center().y), Vec2::splat(15.0));
    paint_icon(ui.painter(), glyph, icon, l.txt_3);
    let room = rect.with_min_x(glyph.right() + 10.0);
    let g = NOTE.one_line(ui.ctx(), words, l.txt, room.width() - 28.0);
    let at = pos2(room.left(), room.center().y - g.size().y / 2.0);
    ui.painter().galley(at, g, l.txt);
    r
}

/// `.ctx-it` with its icon on a plate in the Agent's color (`.agr-ic`), and a quieter line under the words
/// when `sub` has one. `on` fills it as the choice made.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "one flag, named where it is passed"
)]
pub(super) fn plate_item(
    ui: &mut Ui,
    g: Color32,
    icon: &str,
    (words, sub): (&str, &str),
    on: bool,
) -> Response {
    const TITLE: TypeStyle = NOTE.weight(600.0);
    let l = look(ui.ctx());
    let two = if sub.is_empty() { 0.0 } else { SUB.line_px() };
    let height = (TITLE.line_px() + two).max(26.0) + 14.0;
    let (rect, r) = row(ui, height, words, l.bg_3);
    if on {
        let p = ui.painter();
        p.rect_filled(rect, 7.0, mix(g, 0.14, l.bg_3));
        let edge = Stroke::new(1.0, mix(g, 0.45, l.line));
        p.rect_stroke(rect, 7.0, edge, StrokeKind::Inside);
    }
    let plate =
        Rect::from_center_size(pos2(rect.left() + 23.0, rect.center().y), Vec2::splat(26.0));
    let p = ui.painter();
    let edge = Stroke::new(1.0, mix(g, 0.25, l.line));
    p.rect(plate, 7.0, mix(g, 0.12, l.bg_3), edge, StrokeKind::Inside);
    let glyph = Rect::from_center_size(plate.center(), Vec2::splat(15.0));
    paint_icon(p, glyph, icon, mix(g, 0.70, l.txt));
    let left = plate.right() + 10.0;
    let room = rect.right() - 10.0 - left;
    let top = rect.center().y - f32::midpoint(TITLE.line_px(), two);
    let t = TITLE.one_line(ui.ctx(), words, l.txt, room);
    ui.painter().galley(pos2(left, top), t, l.txt);
    if !sub.is_empty() {
        let t = SUB.one_line(ui.ctx(), sub, l.txt_3, room);
        let at = pos2(left, top + TITLE.line_px());
        ui.painter().galley(at, t, l.txt_3);
    }
    r
}

fn row(ui: &mut Ui, height: f32, name: &str, hover: Color32) -> (Rect, Response) {
    let l = look(ui.ctx());
    let size = vec2(ui.available_width(), height);
    let (rect, r) = ui.allocate_exact_size(size, Sense::click());
    r.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    if r.hovered() {
        ui.painter().rect_filled(rect, 7.0, hover);
    }
    if r.has_focus() {
        let ring = Stroke::new(2.0, l.accent);
        ui.painter()
            .rect_stroke(rect, 7.0, ring, StrokeKind::Inside);
    }
    (rect, r.on_hover_cursor(egui::CursorIcon::PointingHand))
}

/// Tells the box audit that rows of a menu touch, as `.ctx-it` rows do.
pub(super) fn close_rows(ui: &Ui, from: egui::Pos2) {
    let rect = Rect::from_min_max(from, ui.min_rect().max);
    lucid_ui_kit::clip::report_tight(ui.ctx(), rect, 0.0);
}

/// `.agr-field > span`: a field's name over it.
pub(in super::super) fn field_label(ui: &mut Ui, words: &str) {
    let l = look(ui.ctx());
    let size = vec2(ui.available_width(), FIELD.line_px() + 3.0);
    let (row, _) = ui.allocate_exact_size(size, Sense::hover());
    let spot = Rect::from_min_max(row.min + vec2(2.0, 0.0), row.max - vec2(0.0, 3.0));
    line_in(ui, spot, FIELD, words, l.txt_3);
}

/// `.agr-seg`: one of a few, side by side; returns the one pressed.
pub(in super::super) fn segments(
    ui: &mut Ui,
    g: Color32,
    names: &[&str],
    chosen: usize,
) -> Option<usize> {
    const SEG: TypeStyle = CAPTION.weight(600.0);
    let l = look(ui.ctx());
    let height = SEG.line_px() + 10.0 + 6.0;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let edge = Stroke::new(1.0, l.line);
    ui.painter()
        .rect(rect, 8.0, l.bg_2, edge, StrokeKind::Inside);
    lucid_ui_kit::clip::report_tight(ui.ctx(), rect, 2.0);
    let room = rect.shrink(3.0);
    let n = u8::try_from(names.len()).unwrap_or(1).max(1);
    let w = (room.width() - 2.0 * (f32::from(n) - 1.0)) / f32::from(n);
    let mut hit = None;
    for (i, name) in (0_u8..).zip(names) {
        let on = usize::from(i) == chosen;
        let left = room.left() + f32::from(i) * (w + 2.0);
        let spot = Rect::from_min_size(pos2(left, room.top()), vec2(w, room.height()));
        let r = ui.interact(spot, ui.scope_id().with(("seg", i)), Sense::click());
        r.widget_info(|| WidgetInfo::selected(Role::Button, ui.is_enabled(), on, *name));
        let p = ui.painter();
        if on {
            let edge = Stroke::new(1.0, mix(g, 0.50, l.line));
            p.rect(spot, 6.0, mix(g, 0.18, l.bg_3), edge, StrokeKind::Inside);
        } else if r.hovered() {
            p.rect_filled(spot, 6.0, l.bg_3);
        }
        if r.has_focus() {
            let ring = Stroke::new(2.0, l.accent);
            p.rect_stroke(spot, 6.0, ring, StrokeKind::Outside);
        }
        let ink = if on || r.hovered() { l.txt } else { l.txt_2 };
        let t = SEG.one_line(ui.ctx(), name, ink, w);
        ui.painter().galley(spot.center() - t.size() / 2.0, t, ink);
        if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            hit = Some(usize::from(i));
        }
    }
    hit
}

/// `.agr-msg`: what happened, in the tone of it.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "one flag, named where it is passed"
)]
pub(in super::super) fn message(ui: &mut Ui, words: &str, good: bool) {
    const MSG: TypeStyle = TypeStyle::new(11.5).line(1.45);
    let l = look(ui.ctx());
    let (fill, ink) = if good {
        (mix(l.green, 0.14, l.bg_2), l.green_txt)
    } else {
        (l.amber_dim, l.amber_txt)
    };
    egui::Frame::new()
        .fill(fill)
        .corner_radius(7)
        .inner_margin(egui::Margin::symmetric(9, 7))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            MSG.label(ui, words, ink);
        });
}

/// Buttons at the right end of their row, 6 px apart.
pub(in super::super) fn ends(ui: &mut Ui, used: f32, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.add_space((ui.available_width() - used).max(0.0));
        ui.spacing_mut().item_spacing.x = 6.0;
        add(ui);
    });
}
