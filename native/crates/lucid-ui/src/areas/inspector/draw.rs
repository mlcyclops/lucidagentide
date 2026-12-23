// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The widgets of the inspector's tabs, after `dom.ts` (`accordion`, `gauge`, `table`, `spark`)
//! and their rules in `styles.css`.

use std::collections::HashSet;

use egui::epaint::{Mesh, PathStroke};
use egui::{
    Align, Color32, CornerRadius, FontId, Frame, Label, Layout, Margin, Rect, Response, RichText,
    Role, Sense, Shape, Stroke, StrokeKind, Ui, WidgetInfo, pos2, vec2,
};
use lucid_ui_kit::theme::Palette;

/// `var(--token)`.
pub(super) fn color(p: &Palette, token: &str) -> Color32 {
    p.color(token).unwrap_or(Color32::GRAY)
}

pub(super) fn text(p: &Palette, s: impl Into<String>, size: f32, token: &str) -> RichText {
    RichText::new(s.into()).size(size).color(color(p, token))
}

pub(super) fn mono(p: &Palette, s: impl Into<String>, size: f32, token: &str) -> RichText {
    text(p, s, size, token).monospace()
}

/// One line that ends in an ellipsis; egui shows the whole text on hover when it was cut.
pub(super) fn line(ui: &mut Ui, t: RichText) -> Response {
    ui.add(Label::new(t).truncate())
}

/// A paragraph that wraps as a block.
pub(super) fn prose(ui: &mut Ui, p: &Palette, s: &str, size: f32, token: &str) -> Response {
    ui.add(Label::new(text(p, s, size, token)).wrap())
}

/// A bordered box (`.ledger-card`, `.empty`, `.set-note`).
pub(super) fn card<R>(ui: &mut Ui, p: &Palette, fill: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::new()
        .fill(color(p, fill))
        .stroke(Stroke::new(1.0, color(p, "line")))
        .corner_radius(11)
        .inner_margin(Margin::symmetric(13, 11))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// `.empty`: what stands where there is nothing to show.
pub(super) fn empty(ui: &mut Ui, p: &Palette, s: &str) {
    card(ui, p, "bg-1", |ui| {
        prose(ui, p, s, 12.0, "txt-2");
    });
}

/// `.acc`: a section that folds. Returns the header's response.
pub(super) fn accordion(
    ui: &mut Ui,
    p: &Palette,
    open: &mut HashSet<&'static str>,
    key: &'static str,
    (title, sub, count): (&str, &str, Option<&str>),
    add: impl FnOnce(&mut Ui),
) -> Response {
    let was = open.contains(key);
    let frame = Frame::new()
        .fill(color(p, "bg-1"))
        .stroke(Stroke::new(
            1.0,
            color(p, if was { "line-strong" } else { "line" }),
        ))
        .corner_radius(12);
    let head = frame
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let width = ui.available_width();
            let (rect, r) = ui.allocate_exact_size(vec2(width, 40.0), Sense::click());
            let name = [title, sub].join(", ");
            r.widget_info(|| WidgetInfo::selected(Role::Button, true, was, &name));
            let painter = ui.painter();
            if r.hovered() {
                painter.rect_filled(rect, 12, color(p, "bg-2"));
            }
            if r.has_focus() {
                painter.rect_stroke(
                    rect,
                    CornerRadius::same(12),
                    Stroke::new(2.0, color(p, "accent-2")),
                    StrokeKind::Inside,
                );
            }
            // `.chev`: a right arrow, turned down when open.
            let c = pos2(rect.right() - 19.0, rect.center().y);
            let pts = if was {
                [vec2(-5.0, -2.5), vec2(0.0, 3.0), vec2(5.0, -2.5)]
            } else {
                [vec2(-2.5, -5.0), vec2(3.0, 0.0), vec2(-2.5, 5.0)]
            };
            painter.add(Shape::line(
                pts.iter().map(|v| c + *v).collect(),
                Stroke::new(1.6, color(p, if was { "txt-2" } else { "txt-3" })),
            ));
            let mut right = rect.right() - 36.0;
            if let Some(n) = count {
                let g = painter.layout_no_wrap(
                    n.to_owned(),
                    FontId::monospace(11.0),
                    color(p, "txt-2"),
                );
                let badge = Rect::from_min_max(
                    pos2(right - g.size().x - 14.0, rect.center().y - 9.0),
                    pos2(right, rect.center().y + 9.0),
                );
                painter.rect_filled(badge, 6, color(p, "bg-3"));
                painter.galley(badge.center() - g.size() / 2.0, g, Color32::PLACEHOLDER);
                right = badge.left() - 8.0;
            }
            let room = Rect::from_min_max(
                pos2(rect.left() + 12.0, rect.top()),
                pos2(right, rect.bottom()),
            );
            let mut row = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(room)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            row.add(Label::new(text(p, title, 12.5, "txt").strong()).selectable(false));
            if !sub.is_empty() {
                row.add(
                    Label::new(text(p, sub, 11.0, "txt-4"))
                        .selectable(false)
                        .truncate(),
                );
            }
            if was {
                Frame::new()
                    .inner_margin(Margin {
                        left: 12,
                        right: 12,
                        top: 2,
                        bottom: 12,
                    })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 6.0;
                        add(ui);
                    });
            }
            r
        })
        .inner;
    if head.clicked() && !open.remove(key) {
        open.insert(key);
    }
    head
}

/// `.gauge-row`: label, bar, percent and `value`.
pub(super) fn gauge(ui: &mut Ui, p: &Palette, label: &str, share: f64, ink: &str, value: &str) {
    let pct = lucid_ui_kit::widgets::format::pct(share);
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
    let said = format!("{label}: {pct}% {value}");
    r.widget_info(|| WidgetInfo::labeled(Role::Label, true, &said));
    let painter = ui.painter();
    let y = rect.center().y;
    let put = |x: f32, align: egui::Align2, s: String, mono: bool, token: &str| {
        let font = if mono {
            FontId::monospace(11.5)
        } else {
            FontId::proportional(11.5)
        };
        painter.text(pos2(x, y), align, s, font, color(p, token))
    };
    put(
        rect.left(),
        egui::Align2::LEFT_CENTER,
        label.to_owned(),
        false,
        "txt-3",
    );
    let val = if value.is_empty() {
        rect.right()
    } else {
        put(
            rect.right(),
            egui::Align2::RIGHT_CENTER,
            value.to_owned(),
            true,
            "txt-2",
        )
        .left()
            - 6.0
    };
    let val = put(
        val,
        egui::Align2::RIGHT_CENTER,
        format!("{pct}%"),
        true,
        ink,
    )
    .left();
    let right = val.min(rect.right() - 112.0) - 10.0;
    let bar = Rect::from_min_max(pos2(rect.left() + 88.0, y - 6.5), pos2(right, y + 6.5));
    if bar.width() > 0.0 {
        painter.rect_filled(bar, 7, color(p, "bg-sunk"));
        let fill = bar.with_max_x(bar.left() + bar.width() * f32::from(pct) / 100.0);
        if pct > 0 {
            painter.rect_filled(fill, 7, color(p, ink));
        }
    }
}

/// `.kv`: a small pill, "name **value**".
pub(super) fn chip(ui: &mut Ui, p: &Palette, name: &str, value: &str, ink: &str) -> Response {
    let painter = ui.painter();
    let named = painter.layout_no_wrap(
        name.to_owned(),
        FontId::proportional(11.5),
        color(p, "txt-2"),
    );
    let figure = painter.layout_no_wrap(value.to_owned(), FontId::monospace(11.5), color(p, ink));
    let gap = if value.is_empty() { 0.0 } else { 4.0 };
    let (rect, r) = ui.allocate_exact_size(
        vec2(named.size().x + figure.size().x + gap + 18.0, 26.0),
        Sense::hover(),
    );
    let said = format!("{name} {value}");
    r.widget_info(|| WidgetInfo::labeled(Role::Label, true, said.trim_end()));
    let painter = ui.painter();
    painter.rect(
        rect,
        8,
        color(p, "bg-2"),
        Stroke::new(1.0, color(p, "line")),
        StrokeKind::Inside,
    );
    let y = |h: f32| rect.center().y - h / 2.0;
    let next = rect.left() + 9.0 + named.size().x + gap;
    painter.galley(
        pos2(rect.left() + 9.0, y(named.size().y)),
        named,
        Color32::PLACEHOLDER,
    );
    painter.galley(pos2(next, y(figure.size().y)), figure, Color32::PLACEHOLDER);
    r
}

/// A column of [`table`]: its title, share of the width, and whether it holds numbers.
pub(super) type Col = (&'static str, f32, bool);

/// One cell: its text and ink.
pub(super) type Cell = (String, &'static str);

#[derive(Clone, Copy, PartialEq)]
enum Line {
    Head,
    Body,
}

/// Each column's width: a number column is as wide as its longest figure, the others share the
/// rest by their weight.
fn widths(ui: &Ui, p: &Palette, cols: &[Col], rows: &[Vec<Cell>], room: f32) -> Vec<f32> {
    let measure = |s: String, font: FontId| {
        ui.painter()
            .layout_no_wrap(s, font, color(p, "txt"))
            .size()
            .x
            .ceil()
            + 12.0
    };
    let fixed: Vec<Option<f32>> = cols
        .iter()
        .enumerate()
        .map(|(i, (title, _, number))| {
            number.then(|| {
                rows.iter()
                    .filter_map(|r| r.get(i))
                    .map(|c| measure(c.0.clone(), FontId::monospace(11.5)))
                    .fold(
                        measure(title.to_uppercase(), FontId::proportional(10.0)),
                        f32::max,
                    )
            })
        })
        .collect();
    let taken: f32 = fixed.iter().flatten().sum();
    let weight: f32 = cols.iter().filter(|c| !c.2).map(|c| c.1).sum();
    let all: f32 = cols.iter().map(|c| c.1).sum();
    // Too narrow for the figures: fall back to the weights, and the cells cut.
    let tight = room - taken < 60.0;
    cols.iter()
        .zip(fixed)
        .map(|(c, w)| match w {
            _ if tight => room * c.1 / all,
            Some(w) => w,
            None => (room - taken) * c.1 / weight,
        })
        .collect()
}

fn row(ui: &mut Ui, p: &Palette, cols: &[Col], widths: &[f32], cells: &[Cell], kind: Line) {
    let head = kind == Line::Head;
    let height = if head { 22.0 } else { 26.0 };
    let room = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(room, height), Sense::hover());
    let mut left = rect.left();
    for (((_, _, number), cw), (s, ink)) in cols.iter().zip(widths).zip(cells) {
        let cell = Rect::from_min_size(pos2(left + 5.0, rect.top()), vec2(cw - 10.0, height));
        left += *cw;
        let side = if *number && !head {
            Layout::right_to_left(Align::Center)
        } else {
            Layout::left_to_right(Align::Center)
        };
        let t = if head {
            text(p, s.to_uppercase(), 10.0, "txt-3").strong()
        } else if *number {
            mono(p, s.clone(), 11.5, ink)
        } else {
            text(p, s.clone(), 12.0, ink)
        };
        ui.new_child(egui::UiBuilder::new().max_rect(cell).layout(side))
            .add(Label::new(t).truncate());
    }
    ui.painter().hline(
        rect.x_range(),
        rect.bottom() - 0.5,
        Stroke::new(
            1.0,
            color(p, if head { "line-strong" } else { "line-soft" }),
        ),
    );
}

/// `.tbl`: one line per cell, cut with an ellipsis.
pub(super) fn table(ui: &mut Ui, p: &Palette, cols: &[Col], rows: &[Vec<Cell>]) {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let head: Vec<Cell> = cols.iter().map(|c| (c.0.to_owned(), "txt-3")).collect();
        let widths = widths(ui, p, cols, rows, ui.available_width());
        row(ui, p, cols, &widths, &head, Line::Head);
        for cells in rows {
            row(ui, p, cols, &widths, cells, Line::Body);
        }
    });
}

/// `.spark`: the values as a filled line, scaled to their own maximum.
pub(super) fn spark(ui: &mut Ui, p: &Palette, vals: &[f64]) {
    if vals.is_empty() {
        empty(ui, p, "no turns yet");
        return;
    }
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::hover());
    let said = format!("Prompt tokens per turn, {} turns", vals.len());
    r.widget_info(|| WidgetInfo::labeled(Role::Image, true, &said));
    let max = vals.iter().copied().fold(1.0, f64::max);
    let count = vals.len();
    let step = |i: usize| {
        if count <= 1 { 1.0 } else { share(i, count - 1) }
    };
    let points: Vec<_> = vals
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let h = narrow(v / max);
            pos2(
                rect.left() + rect.width() * step(i),
                rect.bottom() - 2.0 - h * (rect.height() - 6.0),
            )
        })
        .collect();
    let ink = color(p, "cyan");
    let mut mesh = Mesh::default();
    let fade = lucid_ui_kit::paint::alpha(ink, 0.2);
    for at in &points {
        mesh.colored_vertex(*at, fade);
        mesh.colored_vertex(pos2(at.x, rect.bottom()), Color32::TRANSPARENT);
    }
    for i in 0..u32::try_from(points.len().saturating_sub(1)).unwrap_or(0) {
        let b = i * 2;
        mesh.add_triangle(b, b + 1, b + 2);
        mesh.add_triangle(b + 2, b + 1, b + 3);
    }
    let painter = ui.painter();
    painter.add(Shape::mesh(mesh));
    painter.add(Shape::line(points, PathStroke::new(2.0, ink)));
}

/// `i` of `n` as a share.
fn share(i: usize, n: usize) -> f32 {
    let f = |v: usize| f32::from(u16::try_from(v).unwrap_or(u16::MAX));
    f(i) / f(n)
}

/// A screen quantity from engine arithmetic.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a share or pixel count; precision beyond f32 cannot be seen"
)]
pub(super) fn narrow(v: f64) -> f32 {
    v as f32
}

/// `.skel`: placeholder chips and rows before the first reply.
pub(super) fn skeleton(ui: &mut Ui, p: &Palette) {
    let w = ui.available_width();
    let fill = color(p, "bg-2");
    let (rect, r) = ui.allocate_exact_size(vec2(w, 54.0), Sense::hover());
    r.widget_info(|| WidgetInfo::labeled(Role::Label, true, "Loading"));
    let each = (w - 27.0) / 4.0;
    let mut left = rect.left();
    for _ in 0..4 {
        ui.painter().rect_filled(
            Rect::from_min_size(pos2(left, rect.top()), vec2(each, 54.0)),
            11,
            fill,
        );
        left += each + 9.0;
    }
    ui.add_space(6.0);
    for _ in 0..5 {
        let (rect, _) = ui.allocate_exact_size(vec2(w, 32.0), Sense::hover());
        ui.painter().rect_filled(rect, 8, fill);
        ui.add_space(3.0);
    }
}
