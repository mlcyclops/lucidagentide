// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Boxes that hold content: cards, sections, notes, empty states.

use egui::{
    InnerResponse, Rect, Response, Role, Sense, Shape, Ui, UiBuilder, WidgetInfo, pos2, vec2,
};

use super::{Chosen, forced, paint_part};
use crate::look::{Face, Part, State, look};
use crate::paint::paint_icon;

/// Lays `add` out inside `part`'s padding, then paints the box behind it with `face`.
pub fn surface<R>(
    ui: &mut Ui,
    part: &Part,
    face: &Face,
    add: impl FnOnce(&mut Ui) -> R,
) -> InnerResponse<R> {
    let slot = ui.painter().add(Shape::Noop);
    let out = egui::Frame::new().inner_margin(part.margin()).show(ui, add);
    let shape = face.shape(ui.painter(), out.response.rect, 1.0);
    ui.painter().set(slot, shape);
    out
}

/// `.prov`: a card the width of its column. Its border lights up under the pointer and while something in
/// it has the focus.
pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
    let part = &look(ui.ctx()).card;
    let slot = ui.painter().add(Shape::Noop);
    let out = egui::Frame::new()
        .inner_margin(part.margin())
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        });
    let rect = out.response.rect;
    let state = forced(ui.ctx()).unwrap_or_else(|| {
        // Focus inside: the focused widget sits in the card.
        let focused = ui
            .memory(egui::Memory::focused)
            .and_then(|id| ui.ctx().read_response(id))
            .is_some_and(|r| rect.contains_rect(r.rect) && r.layer_id == ui.layer_id());
        if focused {
            State::Focus
        } else if ui.rect_contains_pointer(rect) {
            State::Hover
        } else {
            State::Rest
        }
    });
    let shape = part.face(state).shape(ui.painter(), rect, 1.0);
    ui.painter().set(slot, shape);
    out
}

/// [`card`] with a dashed border: the form that adds one more (`.prov` with `border-style: dashed`).
pub fn card_dashed<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
    dashed(ui, &look(ui.ctx()).card, add)
}

/// A full-width surface drawn as `part` at rest, with its border dashed.
pub fn dashed<R>(ui: &mut Ui, part: &Part, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
    let mut face = part.rest.clone();
    let border = std::mem::take(&mut face.border);
    let out = surface(ui, part, &face, |ui| {
        ui.set_width(ui.available_width());
        add(ui)
    });
    let edge = out.response.rect.shrink(border.width / 2.0);
    dashed_rect(ui, edge, face.radius, border);
    out
}

/// `.acc`: a collapsible section. Its header names it and carries `count`; `add` draws the body while open.
pub fn section<R>(
    ui: &mut Ui,
    title: &str,
    count: &str,
    open: &mut bool,
    add: impl FnOnce(&mut Ui) -> R,
) -> Option<R> {
    section_sub(ui, title, "", count, open, add)
}

/// [`section`] with a quiet line beside the title (`.acc-head .sub`). With one, the accessible
/// name is `title (count)`.
pub fn section_sub<R>(
    ui: &mut Ui,
    title: &str,
    sub: &str,
    count: &str,
    open: &mut bool,
    add: impl FnOnce(&mut Ui) -> R,
) -> Option<R> {
    let l = look(ui.ctx());
    let face = if *open {
        &l.section.selected
    } else {
        &l.section.rest
    };
    let slot = ui.painter().add(Shape::Noop);
    let width = ui.available_width();
    let border = face.border.width;
    let out = egui::Frame::new().inner_margin(border).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.set_width(width - 2.0 * border);
        header(ui, title, sub, count, open);
        open.then(|| {
            // `.acc-pad`.
            let pad = crate::look::MarginPx {
                top: 2.0,
                right: 12.0,
                bottom: 12.0,
                left: 12.0,
            };
            egui::Frame::new()
                .inner_margin(pad.with_border(0.0))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    add(ui)
                })
                .inner
        })
    });
    let shape = face.shape(ui.painter(), out.response.rect, 1.0);
    ui.painter().set(slot, shape);
    out.inner
}

fn header(ui: &mut Ui, title: &str, sub: &str, count: &str, open: &mut bool) -> Response {
    const CHEVRON: f32 = 14.0;
    let l = look(ui.ctx());
    let part = &l.section_head;
    let title_style = crate::type_scale::NOTE.weight(600.0);
    let size = vec2(
        ui.available_width(),
        part.outer_height(title_style.line_px()),
    );
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    resp.widget_info(|| {
        let name = match (sub.is_empty(), count.is_empty()) {
            (_, true) => title.to_owned(),
            (true, false) => format!("{title} {count}"),
            (false, false) => format!("{title} ({count})"),
        };
        WidgetInfo::selected(Role::Button, ui.is_enabled(), *open, name)
    });
    if resp.clicked() {
        *open = !*open;
    }
    let face = paint_part(ui, rect, &resp, part, Chosen::No);
    let inner = rect - part.margin();
    let painter = &face.painter;
    let chevron = Rect::from_center_size(
        pos2(inner.right() - CHEVRON / 2.0, inner.center().y),
        egui::Vec2::splat(CHEVRON),
    );
    let color = crate::paint::mix(l.txt_2, if *open { 1.0 } else { face.hover }, l.txt_3);
    paint_icon(
        painter,
        chevron,
        if *open { "chevronDown" } else { "chevron" },
        color,
    );
    let mut right = chevron.left() - part.gap;
    if !count.is_empty() {
        let quiet = &l.count_quiet;
        let g = quiet
            .text
            .one_line(ui.ctx(), count, quiet.rest.text, inner.width() / 2.0);
        let w = g.size().x + quiet.margin().sum().x;
        let at = Rect::from_min_size(
            pos2(right - w, inner.center().y - quiet.height() / 2.0),
            vec2(w, quiet.height()),
        );
        quiet.rest.paint(painter, at);
        painter.galley(at.center() - g.size() / 2.0, g, quiet.rest.text);
        right = at.left() - part.gap;
    }
    let g = title_style.one_line(ui.ctx(), title, l.txt, (right - inner.left()).max(0.0));
    let after = inner.left() + g.size().x + part.gap;
    painter.galley(
        pos2(inner.left(), inner.center().y - g.size().y / 2.0),
        g,
        l.txt,
    );
    if !sub.is_empty() {
        let style = crate::type_scale::CAPTION;
        let g = style.one_line(ui.ctx(), sub, l.txt_4, (right - after).max(0.0));
        painter.galley(pos2(after, inner.center().y - g.size().y / 2.0), g, l.txt_4);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// What a note says.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum NoteTone {
    /// `.set-note`.
    #[default]
    Plain,
    /// `.set-note.ok`.
    Ok,
    /// `.set-note.warn`.
    Warn,
}

/// `.set-note`: a paragraph with an icon in its left padding. The text wraps as one block (AGENTS.md
/// invariant 11).
pub fn note(ui: &mut Ui, tone: NoteTone, icon: &str, text: &str) -> Response {
    let l = look(ui.ctx());
    let part = match tone {
        NoteTone::Plain => &l.note,
        NoteTone::Ok => &l.note_ok,
        NoteTone::Warn => &l.note_warn,
    };
    let out = surface(ui, part, &part.rest, |ui| {
        ui.set_width(ui.available_width());
        part.text.label(ui, text, part.rest.text);
    });
    let at = Rect::from_min_size(
        out.response.rect.min + vec2(12.0, 13.0),
        egui::Vec2::splat(13.0),
    );
    let color = if tone == NoteTone::Warn {
        l.amber
    } else {
        l.green
    };
    paint_icon(ui.painter(), at, icon, color);
    out.response
}

/// `.empty`: says why a list is empty, in a dashed box.
pub fn empty_state(ui: &mut Ui, text: &str) -> Response {
    let part = &look(ui.ctx()).empty;
    let mut face = part.rest.clone();
    let border = std::mem::take(&mut face.border);
    let out = surface(ui, part, &face, |ui| {
        ui.set_width(ui.available_width());
        part.text.label(ui, text, part.rest.text);
    });
    let edge = out.response.rect.shrink(border.width / 2.0);
    dashed_rect(ui, edge, face.radius, border);
    out.response
}

fn dashed_rect(ui: &Ui, rect: Rect, radius: f32, stroke: egui::Stroke) {
    let mut path = Vec::new();
    let r = radius.min(rect.size().min_elem() / 2.0);
    let corners = [
        (pos2(rect.right() - r, rect.top() + r), -90.0_f32),
        (pos2(rect.right() - r, rect.bottom() - r), 0.0),
        (pos2(rect.left() + r, rect.bottom() - r), 90.0),
        (pos2(rect.left() + r, rect.top() + r), 180.0),
    ];
    for (c, from) in corners {
        for step in 0..=8_u8 {
            let a = (from + 90.0 * f32::from(step) / 8.0).to_radians();
            path.push(c + r * vec2(a.cos(), a.sin()));
        }
    }
    path.push(path[0]);
    ui.painter()
        .extend(Shape::dashed_line(&path, stroke, 3.0, 3.0));
}

/// A child `Ui` in `rect`, laid out top down.
pub(super) fn child(ui: &mut Ui, rect: Rect) -> Ui {
    ui.new_child(
        UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    )
}
