// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the Fleet's head, cards and forms are drawn with, on top of the kit: the small icon buttons,
//! the full-width bands of a card, the mono tags and the wrapping row of a head (`.fleet-*` in
//! `desktop/renderer/styles.css`).

use egui::{
    Color32, ComboBox, CornerRadius, CursorIcon, InnerResponse, Rect, Response, Role, Sense, Shape,
    Stroke, StrokeKind, Ui, UiBuilder, Vec2, WidgetInfo, pos2, vec2,
};
use lucid_ui_kit::look::{Face, Look, Part, look};
use lucid_ui_kit::paint::{Fill, hairline, paint_icon};
use lucid_ui_kit::parts::{Button, ButtonKind, Chosen, paint_part};
use lucid_ui_kit::type_scale::TypeStyle;
use lucid_ui_kit::widgets::tooltip;

/// An icon button of a card or a head.
#[derive(Clone, Copy)]
pub(super) struct IconBtn<'a> {
    /// Its look.
    pub(super) part: &'a Part,
    /// An `icons.ts` name and its size.
    pub(super) icon: (&'a str, f32),
    /// The accessible name.
    pub(super) name: &'a str,
    /// `Title|Description`.
    pub(super) tip: &'a str,
    /// The glyph's color, when it says more than the part's state does.
    pub(super) ink: Option<Color32>,
}

impl IconBtn<'_> {
    /// Draws it in the part's own size.
    pub(super) fn show(self, ui: &mut Ui) -> Response {
        let size = self.part.size;
        self.sized(ui, size)
    }

    /// Draws it `size` large.
    pub(super) fn sized(self, ui: &mut Ui, size: Vec2) -> Response {
        let (rect, r) = ui.allocate_exact_size(size, Sense::click());
        let on = ui.is_enabled();
        r.widget_info(|| WidgetInfo::labeled(Role::Button, on, self.name));
        if ui.is_rect_visible(rect) {
            let painted = paint_part(ui, rect, &r, self.part, Chosen::No);
            let (name, px) = self.icon;
            let at = Rect::from_center_size(rect.center(), Vec2::splat(px));
            let ink = self.ink.unwrap_or(painted.text);
            paint_icon(&painted.painter, at, name, ink);
        }
        tooltip(r.on_hover_cursor(CursorIcon::PointingHand), self.tip)
    }
}

/// `.btn-mini` with an icon, read out as `name`.
pub(super) fn mini(
    ui: &mut Ui,
    label: &str,
    icon: (&str, f32),
    kind: ButtonKind,
    name: &str,
) -> Response {
    let r = ui.add(mini_part(label, icon, kind));
    let on = r.enabled();
    r.widget_info(|| WidgetInfo::labeled(Role::Button, on, name));
    r
}

fn mini_part<'a>(label: &'a str, (icon, px): (&'a str, f32), kind: ButtonKind) -> Button<'a> {
    let b = Button::new(label).kind(kind);
    if icon.is_empty() {
        b
    } else {
        b.icon(icon).icon_size(px)
    }
}

/// How wide [`mini`] draws itself.
pub(super) fn mini_width(ui: &Ui, label: &str, icon: (&str, f32), kind: ButtonKind) -> f32 {
    mini_part(label, icon, kind).measure(ui)
}

/// A button drawn as `part`, `width` wide or as wide as its words, which stand in its middle; `down` puts a
/// small arrow after them, pointing down or on. `name` is what is read out.
pub(super) fn part_button(
    ui: &mut Ui,
    part: &Part,
    (words, name): (&str, &str),
    width: Option<f32>,
    arrow: Option<Vec2>,
    chosen: Chosen,
) -> Response {
    let m = part.margin();
    let size = vec2(
        width.unwrap_or_else(|| part_button_width(ui, part, words, arrow)),
        part.outer_height(part.text.line_px()),
    );
    let (rect, r) = ui.allocate_exact_size(size, Sense::click());
    let on = ui.is_enabled();
    r.widget_info(|| WidgetInfo::selected(Role::Button, on, chosen == Chosen::Yes, name));
    let painted = paint_part(ui, rect, &r, part, chosen);
    let tail = if arrow.is_some() { ARROW } else { 0.0 };
    let room = rect.width() - m.sum().x - tail;
    let g = part
        .text
        .one_line(ui.ctx(), words, painted.text, room.max(0.0));
    let left = rect.center().x - (g.size().x + tail) / 2.0;
    let at = pos2(left, rect.center().y - g.size().y / 2.0);
    let end = left + g.size().x + tail - 3.5;
    painted.painter.galley(at, g, painted.text);
    if let Some(way) = arrow {
        let c = pos2(end, rect.center().y);
        let side = vec2(-way.y, way.x);
        let points = vec![
            c + way * 2.6,
            c - way * 2.0 + side * 2.6,
            c - way * 2.0 - side * 2.6,
        ];
        let p = &painted.painter;
        p.add(Shape::convex_polygon(points, painted.text, Stroke::NONE));
    }
    r.on_hover_cursor(CursorIcon::PointingHand)
}

/// The room an arrow after a button's words takes.
const ARROW: f32 = 10.0;

/// How wide [`part_button`] draws itself.
pub(super) fn part_button_width(ui: &Ui, part: &Part, words: &str, arrow: Option<Vec2>) -> f32 {
    let tail = if arrow.is_some() { ARROW } else { 0.0 };
    (text_width(ui, part.text, words) + tail + part.margin().sum().x).ceil()
}

/// The width of `text` on one line.
pub(super) fn text_width(ui: &Ui, style: TypeStyle, text: &str) -> f32 {
    let g = style.one_line(ui.ctx(), text, Color32::WHITE, f32::INFINITY);
    g.size().x
}

/// `text` on one line in `rect`, centered over its height, cut with an ellipsis (Invariant 11), and read
/// out as a label.
pub(super) fn line_in(
    ui: &mut Ui,
    rect: Rect,
    style: TypeStyle,
    text: &str,
    ink: Color32,
) -> Response {
    let g = style.one_line(ui.ctx(), text, ink, rect.width());
    let at = Rect::from_min_size(
        pos2(rect.left(), rect.center().y - g.size().y / 2.0),
        g.size(),
    );
    // Like [`at`], it leaves the cursor of `ui` alone.
    let id = ui.next_auto_id();
    ui.skip_ahead_auto_ids(1);
    let r = ui.interact(at, id, Sense::hover());
    r.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
    ui.painter().galley(at.min, g, ink);
    r
}

/// [`line_in`] over the room left in the row; its full text on hover when `tip` says so.
pub(super) fn line(ui: &mut Ui, style: TypeStyle, text: &str, ink: Color32, tip: &str) -> Response {
    let room = ui.available_rect_before_wrap();
    let rect = Rect::from_min_size(room.min, vec2(room.width(), style.line_px()));
    let r = line_in(ui, rect, style, text, ink);
    ui.advance_cursor_after_rect(rect.with_max_x(r.rect.right()));
    if tip.is_empty() {
        r
    } else {
        r.on_hover_text(tip)
    }
}

/// The width of [`tag`].
pub(super) fn tag_width(ui: &Ui, part: &Part, text: &str) -> f32 {
    (text_width(ui, part.text, text) + part.margin().sum().x).ceil()
}

/// A read-only box around one line of text.
pub(super) fn tag(ui: &mut Ui, part: &Part, text: &str) -> Response {
    let m = part.margin();
    let w = tag_width(ui, part, text).min(ui.available_width());
    let (rect, r) = ui.allocate_exact_size(vec2(w, part.height()), Sense::hover());
    r.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
    part.rest.paint(ui.painter(), rect);
    let g = part
        .text
        .one_line(ui.ctx(), text, part.rest.text, w - m.sum().x);
    ui.painter()
        .galley(rect.center() - g.size() / 2.0, g, part.rest.text);
    r
}

/// The fill of a face, or nothing.
pub(super) fn ground(face: &Face) -> Color32 {
    match face.fills.first() {
        Some(Fill::Solid(c)) => *c,
        _ => Color32::TRANSPARENT,
    }
}

/// Paints a card's ground into `slot`, behind what was drawn since the slot was taken.
pub(super) fn card_ground(ui: &Ui, slot: egui::layers::ShapeIdx, rect: Rect, face: &Face) {
    lucid_ui_kit::parts::set_face(ui, slot, rect, face);
}

/// A card's head: its fill, an inner glow where it asks for something, and the line under it. The top
/// corners follow the card's.
pub(super) fn head_ground(ui: &Ui, rect: Rect, part: &Part) {
    let l = look(ui.ctx());
    let round = CornerRadius {
        nw: 9,
        ne: 9,
        ..CornerRadius::ZERO
    };
    let p = ui.painter();
    p.rect_filled(rect, round, ground(&part.rest));
    lucid_ui_kit::paint::box_shadows(p, rect, 0.0, part.rest.shadows.iter());
    hairline(p, rect.with_min_y(rect.bottom() - 1.0), l.line_soft);
}

/// A full-width band of a card with a line over it (`.fleet-approve`, `.fleet-queue`, `.lane-progress`).
pub(super) fn band<R>(
    ui: &mut Ui,
    part: &Part,
    edge: Color32,
    add: impl FnOnce(&mut Ui) -> R,
) -> R {
    let slot = ui.painter().add(Shape::Noop);
    let mut m = part.margin();
    m.top += 1;
    let out = egui::Frame::new().inner_margin(m).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui)
    });
    let rect = out.response.rect;
    let fill = Shape::rect_filled(rect, CornerRadius::ZERO, ground(&part.rest));
    ui.painter().set(slot, fill);
    hairline(ui.painter(), rect.with_max_y(rect.top() + 1.0), edge);
    out.inner
}

/// Where one item of a [`flow`] goes: its left edge, its width and its row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Spot {
    pub(super) x: f32,
    pub(super) w: f32,
    pub(super) row: u8,
}

/// `display: flex; flex-wrap: wrap`: `items` one after the other, `gap` apart, in as many rows as `room`
/// needs. `grow` takes what is left of its row (`flex: 1`).
pub(super) fn flow(items: &[f32], gap: f32, room: f32, grow: usize) -> Vec<Spot> {
    let mut out: Vec<Spot> = Vec::with_capacity(items.len());
    let (mut x, mut row) = (0.0_f32, 0);
    for &w in items {
        let w = w.min(room);
        if x > 0.0 && x + w > room + 0.01 {
            x = 0.0;
            row += 1;
        }
        out.push(Spot { x, w, row });
        x += w + gap;
    }
    let Some(at) = out.get(grow).copied() else {
        return out;
    };
    let end = out
        .iter()
        .filter(|s| s.row == at.row)
        .map(|s| s.x + s.w)
        .fold(0.0, f32::max);
    let spare = (room - end).max(0.0);
    for (i, s) in out.iter_mut().enumerate() {
        if i == grow {
            s.w += spare;
        } else if s.row == at.row && i > grow {
            s.x += spare;
        }
    }
    out
}

/// A child of `ui` in `rect` whose ids hang on `key`, so an item that comes or goes beside it never moves
/// its focus.
pub(super) fn at<R>(
    ui: &mut Ui,
    rect: Rect,
    key: &'static str,
    add: impl FnOnce(&mut Ui) -> R,
) -> R {
    let b = UiBuilder::new()
        .id_salt(key)
        .max_rect(rect)
        .layout(egui::Layout::left_to_right(egui::Align::Center));
    // Laid over what is allocated already: the cursor of `ui` stays where it is.
    let mut child = ui.new_child(b);
    child.spacing_mut().item_spacing = Vec2::ZERO;
    add(&mut child)
}

/// A `<select>` drawn as `part`: egui's combo box, `width` wide. Its options are drawn by `add`.
pub(super) fn select<R>(
    ui: &mut Ui,
    salt: impl std::hash::Hash + std::fmt::Debug,
    part: &Part,
    (width, height): (f32, f32),
    shown: &str,
    add: impl FnOnce(&mut Ui) -> R,
) -> InnerResponse<Option<R>> {
    let l = look(ui.ctx());
    ui.scope(|ui| {
        let sp = ui.spacing_mut();
        // A native select keeps 4 px more before its words.
        sp.button_padding = vec2(part.margin().leftf() + 4.0, 0.0);
        sp.interact_size.y = height;
        sp.icon_width = 10.0;
        sp.icon_spacing = 4.0;
        let radius = CornerRadius::from(part.rest.radius);
        let fill = ground(&part.rest);
        let v = &mut ui.style_mut().visuals.widgets;
        for (w, f) in [
            (&mut v.inactive, &part.rest),
            (&mut v.hovered, &part.hover),
            (&mut v.active, &part.focus),
            (&mut v.open, &part.focus),
        ] {
            w.weak_bg_fill = fill;
            w.bg_fill = fill;
            w.bg_stroke = f.border;
            w.fg_stroke.color = part.rest.text;
            w.corner_radius = radius;
            w.expansion = 0.0;
        }
        let font = egui::FontId::proportional(part.text.size);
        ui.style_mut().override_font_id = Some(font);
        let out = ComboBox::from_id_salt(salt)
            .width(width)
            .truncate()
            .selected_text(shown)
            .icon(|ui, rect, _, _| {
                // The browser's own arrow, in the text's color.
                let c = rect.center() + vec2(3.0, 0.5);
                let points = [vec2(-3.7, -1.9), vec2(0.0, 1.8), vec2(3.7, -1.9)];
                let line = Stroke::new(1.7, look(ui.ctx()).txt);
                ui.painter()
                    .add(Shape::line(points.iter().map(|v| c + *v).collect(), line));
            })
            .show_ui(ui, |ui| {
                ui.style_mut().override_font_id = Some(egui::FontId::proportional(12.0));
                ui.spacing_mut().interact_size.y = 26.0;
                add(ui)
            });
        if out.response.has_focus() {
            let edge = Stroke::new(1.0, l.accent);
            let kind = StrokeKind::Inside;
            ui.painter()
                .rect_stroke(out.response.rect, part.rest.radius, edge, kind);
        }
        out
    })
    .inner
}

/// A `.prov-key` text area of at least `rows` lines; past `most` px it scrolls.
pub(super) fn text_area(
    ui: &mut Ui,
    text: &mut String,
    name: &str,
    hint: &str,
    lines: (usize, f32),
) -> Response {
    let (rows, most) = lines;
    let part = &look(ui.ctx()).input;
    area_in(ui, part, text, (name, hint), (rows, 0.0, most))
}

/// [`text_area`] drawn as `part`, at least `least` high inside its padding.
pub(super) fn area_in(
    ui: &mut Ui,
    part: &Part,
    text: &mut String,
    (name, hint): (&str, &str),
    (rows, least, most): (usize, f32, f32),
) -> Response {
    let l = look(ui.ctx());
    let slot = ui.painter().add(Shape::Noop);
    let out = egui::Frame::new()
        .inner_margin(part.margin())
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_min_height(least);
            egui::ScrollArea::vertical()
                .id_salt(("area", name))
                .max_height(most)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.add(
                        egui::TextEdit::multiline(text)
                            .frame(egui::Frame::NONE)
                            .font(egui::FontId::proportional(part.text.size))
                            .text_color(l.txt)
                            .desired_rows(rows)
                            .desired_width(f32::INFINITY)
                            .hint_text(hint),
                    )
                })
                .inner
        });
    ui.ctx()
        .accesskit_node_builder(out.inner.id, |n| n.set_label(name));
    let face = if out.inner.has_focus() {
        &part.focus
    } else {
        &part.rest
    };
    lucid_ui_kit::parts::set_face(ui, slot, out.response.rect, face);
    out.inner
}

/// A sheet in the middle of the window, drawn as `part`, at most `share` of the window high; what it
/// holds scrolls. True when Escape or a press beside it asks to close it.
pub(super) fn sheet(
    ui: &Ui,
    id: egui::Id,
    name: &str,
    part: &Part,
    (width, share): (f32, f32),
    add: impl FnOnce(&mut Ui),
) -> bool {
    let window = ui.ctx().content_rect();
    let pad = part.margin().sum();
    let width = width.min(window.width() * 0.94) - pad.x;
    let area = egui::Modal::default_area(id)
        .role(egui::accesskit::Role::Dialog)
        .accessible_name(name);
    egui::Modal::new(id)
        .area(area)
        .frame(egui::Frame::NONE)
        .backdrop_color(lucid_ui_kit::parts::Scrim::Dialog.color(look(ui.ctx())))
        .show(ui.ctx(), |ui| {
            lucid_ui_kit::parts::surface(ui, part, &part.rest, |ui| {
                ui.set_width(width);
                let most = (window.height() * share - pad.y).max(120.0);
                egui::ScrollArea::vertical()
                    .max_height(most)
                    // Or the area keeps the height of its first, still empty frame.
                    .min_scrolled_height(most)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        lucid_ui_kit::clip::report_clip(ui);
                        ui.set_width(width);
                        ui.spacing_mut().item_spacing = Vec2::ZERO;
                        add(ui);
                    });
            });
        })
        .should_close()
}

/// A checkbox with its sentence, which toggles it too (`<label><input type="checkbox"><span>`): Chromium's
/// 13 px box in the accent, `gap` before the words, on the first line of them. `name` is the accessible
/// name; the words wrap (Invariant 11).
pub(super) fn check(
    ui: &mut Ui,
    on: &mut bool,
    name: &str,
    text: &str,
    style: (TypeStyle, Color32),
) -> Response {
    let l = look(ui.ctx());
    check_in(ui, on, name, text, style, (l.accent, l.on_fill))
}

/// [`check`] with the box in the browser's own blue, where the original names no accent.
pub(super) fn plain_check(
    ui: &mut Ui,
    on: &mut bool,
    name: &str,
    text: &str,
    style: (TypeStyle, Color32),
) -> Response {
    let tint = if look(ui.ctx()).dark {
        (
            Color32::from_rgb(0x99, 0xc8, 0xff),
            Color32::from_gray(0x3b),
        )
    } else {
        (Color32::from_rgb(0x00, 0x75, 0xff), Color32::WHITE)
    };
    check_in(ui, on, name, text, style, tint)
}

fn check_in(
    ui: &mut Ui,
    on: &mut bool,
    name: &str,
    text: &str,
    (style, ink): (TypeStyle, Color32),
    (tint, mark): (Color32, Color32),
) -> Response {
    const BOX: f32 = 13.0;
    const GAP: f32 = 6.0;
    let l = look(ui.ctx());
    let room = ui.available_width();
    let g = style.wrapped(ui.ctx(), text, ink, (room - BOX - GAP).max(40.0));
    let size = vec2(BOX + GAP + g.size().x, g.size().y.max(BOX));
    let (rect, mut r) = ui.allocate_exact_size(size, Sense::click());
    if r.clicked() {
        *on = !*on;
        r.mark_changed();
    }
    let enabled = ui.is_enabled();
    r.widget_info(|| WidgetInfo::selected(Role::CheckBox, enabled, *on, name));
    let first = rect.top() + style.line_px() / 2.0;
    let at = Rect::from_center_size(pos2(rect.left() + BOX / 2.0, first), Vec2::splat(BOX));
    let p = ui.painter();
    if *on {
        p.rect_filled(at, 2.5, tint);
        let pt = |x: f32, y: f32| at.min + vec2(x, y) * (BOX / 16.0);
        let tick = vec![pt(3.6, 8.4), pt(6.7, 11.4), pt(12.4, 4.9)];
        p.add(Shape::line(tick, Stroke::new(1.8, mark)));
    } else {
        let (fill, edge) = if l.dark {
            (Color32::from_gray(0x3b), Color32::from_gray(0x85))
        } else {
            (Color32::WHITE, Color32::from_gray(0x76))
        };
        p.rect(at, 2.5, fill, Stroke::new(1.0, edge), StrokeKind::Inside);
    }
    if r.has_focus() {
        let ring = Stroke::new(2.0, l.accent_2);
        p.rect_stroke(at.expand(2.0), 4.0, ring, StrokeKind::Outside);
    }
    let words = Rect::from_min_size(pos2(at.right() + GAP, rect.top()), g.size());
    if name != text {
        let d = ui.interact(words, r.id.with("description"), Sense::hover());
        d.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
    }
    ui.painter().galley(words.min, g, ink);
    r.on_hover_cursor(CursorIcon::PointingHand)
}

/// The card of an agent whose shown status is `shown`, and the color of its LED (`--lane`).
pub(super) fn lane_look<'a>(l: &'a Look, shown: &str) -> (&'a Part, Color32) {
    match shown {
        "working" => (&l.lane_working, l.cyan),
        "awaiting-input" => (&l.lane_awaiting, l.blue),
        "needs-approval" => (&l.lane_approval, l.red),
        "likely-stuck" => (&l.lane_stuck, l.red),
        "error" => (&l.lane_error, l.red),
        "done" => (&l.lane_done, l.green),
        "stopped" => (&l.lane_stopped, l.txt_4),
        _ => (&l.lane, l.txt_4),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flow_wraps_and_its_growing_item_fills_the_row() {
        let s = flow(&[10.0, 90.0, 40.0, 30.0], 7.0, 200.0, 1);
        let got: Vec<(f32, f32, u8)> = s.iter().map(|s| (s.x, s.w, s.row)).collect();
        assert_eq!(
            got,
            [
                (0.0, 10.0, 0),
                (17.0, 99.0, 0),
                (123.0, 40.0, 0),
                (170.0, 30.0, 0)
            ]
        );
        let s = flow(&[10.0, 90.0, 40.0, 30.0], 7.0, 150.0, 1);
        assert_eq!((s[1].w, s[2].row, s[3].x), (133.0, 1, 47.0));
        // An item wider than the room is cut to it, never pushed out of the box.
        assert_eq!(flow(&[300.0], 7.0, 150.0, 9)[0].w, 150.0);
    }
}
