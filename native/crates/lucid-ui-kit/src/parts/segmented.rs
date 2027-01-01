// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The segmented control (`.seg`) and the tab strip (`.insp-tabs`).

use egui::{Key, Rect, Response, Role, Sense, Ui, Vec2, WidgetInfo, pos2, vec2};

use super::{Chosen, Tone, paint_part};
use crate::look::{Part, State, look};
use crate::paint::{BoxShadow, alpha, box_shadows, fill_rect, paint_icon};

/// Splits `width` into `n` equal cells with `gap` between.
fn cells(area: Rect, n: usize, gap: f32) -> impl Iterator<Item = Rect> {
    let count = f32::from(u16::try_from(n.max(1)).unwrap_or(u16::MAX));
    let w = (area.width() - gap * (count - 1.0)) / count;
    (0..n).scan(area.left(), move |x, _| {
        let cell = Rect::from_min_size(pos2(*x, area.top()), vec2(w, area.height()));
        *x += w + gap;
        Some(cell)
    })
}

/// Left and right arrows move the choice while one of the group has the focus.
fn arrows(ui: &Ui, group: &[Response], index: &mut usize) -> bool {
    if group.is_empty() || !group.iter().any(Response::has_focus) {
        return false;
    }
    let step = ui.input(|i| {
        (
            i.key_pressed(Key::ArrowLeft),
            i.key_pressed(Key::ArrowRight),
        )
    });
    let last = group.len() - 1;
    // The choices may have become fewer since the index was set.
    let at = (*index).min(last);
    let next = match step {
        (true, _) => at.checked_sub(1).unwrap_or(last),
        (_, true) if at == last => 0,
        (_, true) => at + 1,
        _ => return false,
    };
    *index = next;
    group[next].request_focus();
    true
}

/// `.seg`: one choice out of a few, drawn as a trough with a raised chosen segment. `name` is the group's
/// accessible name. Returns a response that is `changed` when the choice moved.
pub fn segmented(ui: &mut Ui, name: &str, index: &mut usize, labels: &[&str]) -> Response {
    segmented_tips(ui, name, index, labels, &[])
}

/// [`segmented`] with a `data-tip` for each segment, in the order of `labels`.
pub fn segmented_tips(
    ui: &mut Ui,
    name: &str,
    index: &mut usize,
    labels: &[&str],
    tips: &[&str],
) -> Response {
    draw(ui, name, index, labels, tips, None)
}

/// Room of a segment's chevron.
const CHEVRON_W: f32 = 14.0;

/// [`segmented_tips`] whose segment `menu` opens a menu: a chevron stands after its label. The caller
/// reads that segment's presses off the response of `group.id.with(menu)`.
pub fn segmented_menu(
    ui: &mut Ui,
    name: &str,
    index: &mut usize,
    labels: &[&str],
    tips: &[&str],
    menu: usize,
) -> Response {
    draw(ui, name, index, labels, tips, Some(menu))
}

fn draw(
    ui: &mut Ui,
    name: &str,
    index: &mut usize,
    labels: &[&str],
    tips: &[&str],
    menu: Option<usize>,
) -> Response {
    let l = look(ui.ctx());
    let (trough, item) = (&l.seg, &l.seg_item);
    let m = trough.margin();
    let item_m = item.margin().sum().x;
    let extra = |i: usize| if menu == Some(i) { CHEVRON_W } else { 0.0 };
    let natural = labels.iter().enumerate().fold(38.0_f32, |w, (i, s)| {
        let g = item
            .text
            .one_line(ui.ctx(), s, item.rest.text, f32::INFINITY);
        w.max((g.size().x + item_m + extra(i)).ceil())
    });
    let count = f32::from(u16::try_from(labels.len()).unwrap_or(u16::MAX));
    let want = natural * count + trough.gap * (count - 1.0).max(0.0) + m.sum().x;
    let size = vec2(
        want.min(ui.available_width()),
        trough.outer_height(item.height()),
    );
    let (rect, mut group) = ui.allocate_exact_size(size, Sense::hover());
    ui.ctx().accesskit_node_builder(group.id, |n| {
        n.set_role(egui::accesskit::Role::RadioGroup);
        n.set_label(name);
    });
    trough.rest.paint(ui.painter(), rect);
    let inner = rect - m;
    let mut resps = Vec::with_capacity(labels.len());
    for (i, (cell, label)) in cells(inner, labels.len(), trough.gap)
        .zip(labels)
        .enumerate()
    {
        let resp = ui.interact(cell, group.id.with(i), Sense::click());
        let on = *index == i;
        resp.widget_info(|| WidgetInfo::selected(Role::RadioButton, ui.is_enabled(), on, *label));
        if resp.clicked() && !on {
            *index = i;
            group.mark_changed();
        }
        let painted = paint_part(ui, cell, &resp, item, Chosen::from(*index == i));
        let room = (cell.width() - item_m - extra(i)).max(0.0);
        let g = item.text.one_line(ui.ctx(), label, painted.text, room);
        let at = cell.center() - vec2(extra(i) / 2.0, 0.0) - g.size() / 2.0;
        let after = at.x + g.size().x + CHEVRON_W / 2.0 + 1.0;
        painted.painter.galley(at, g, painted.text);
        if menu == Some(i) {
            let at = pos2(after, cell.center().y);
            let at = Rect::from_center_size(at, Vec2::splat(10.0));
            paint_icon(&painted.painter, at, "chevron", painted.text);
        }
        let resp = match tips.get(i) {
            Some(t) => super::tip(resp, t),
            None => resp,
        };
        resps.push(resp.on_hover_cursor(egui::CursorIcon::PointingHand));
    }
    if arrows(ui, &resps, index) {
        group.mark_changed();
    }
    group
}

/// One tab of a [`tab_strip`].
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct Tab<'a> {
    label: &'a str,
    icon: Option<&'a str>,
    tone: Tone,
}

impl<'a> Tab<'a> {
    /// A tab reading `label`.
    pub fn new(label: &'a str) -> Self {
        Self {
            label,
            icon: None,
            tone: Tone::Neutral,
        }
    }

    /// An `icons.ts` glyph before the label.
    #[must_use]
    pub fn icon(mut self, name: &'a str) -> Self {
        self.icon = Some(name);
        self
    }

    /// Its color while open: `Accent` (`.sec`), `Cyan` (`.mem`), else plain text.
    #[must_use]
    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = tone;
        self
    }
}

/// `.insp-tabs`: tabs that share the width, with a glowing underline on the open one. `name` is the strip's
/// accessible name. Returns a response that is `changed` when another tab opened.
pub fn tab_strip(ui: &mut Ui, name: &str, index: &mut usize, tabs: &[Tab<'_>]) -> Response {
    let l = look(ui.ctx());
    let (strip, part) = (&l.tabs, &l.tab);
    let m = strip.margin();
    let size = vec2(
        ui.available_width(),
        strip.outer_height(part.outer_height(TAB_ICON.max(part.text.line_px()))),
    );
    let (rect, mut group) = ui.allocate_exact_size(size, Sense::hover());
    ui.ctx().accesskit_node_builder(group.id, |n| {
        n.set_role(egui::accesskit::Role::TabList);
        n.set_label(name);
    });
    let mut resps = Vec::with_capacity(tabs.len());
    for (i, (cell, tab)) in cells(rect - m, tabs.len(), strip.gap).zip(tabs).enumerate() {
        let resp = ui.interact(cell, group.id.with(i), Sense::click());
        let on = *index == i;
        resp.widget_info(|| WidgetInfo::selected(Role::Tab, ui.is_enabled(), on, tab.label));
        if resp.clicked() && !on {
            *index = i;
            group.mark_changed();
        }
        tab_face(ui, cell, &resp, part, tab, Chosen::from(*index == i));
        resps.push(resp.on_hover_cursor(egui::CursorIcon::PointingHand));
    }
    if arrows(ui, &resps, index) {
        group.mark_changed();
    }
    group
}

const TAB_ICON: f32 = 15.0;

fn tab_face(ui: &Ui, cell: Rect, resp: &Response, part: &Part, tab: &Tab<'_>, chosen: Chosen) {
    let l = look(ui.ctx());
    let painted = paint_part(ui, cell, resp, part, chosen);
    let open = chosen == Chosen::Yes || painted.state == State::Selected;
    let color = match (open, tab.tone) {
        (true, Tone::Accent) => l.accent_2,
        (true, Tone::Cyan) => l.cyan,
        _ => painted.text,
    };
    let lead = tab.icon.map_or(0.0, |_| TAB_ICON + part.gap);
    let room = (cell.width() - part.margin().sum().x - lead).max(0.0);
    let g = part.text.one_line(ui.ctx(), tab.label, color, room);
    let shift = part.face(painted.state).shift_y;
    let mid = cell.center() + vec2(0.0, shift);
    let x = mid.x - f32::midpoint(g.size().x, lead);
    if let Some(name) = tab.icon {
        let at =
            Rect::from_center_size(pos2(x + TAB_ICON / 2.0, mid.y), egui::Vec2::splat(TAB_ICON));
        paint_icon(&painted.painter, at, name, color);
    }
    let text_h = g.size().y;
    painted
        .painter
        .galley(pos2(x + lead, mid.y - text_h / 2.0), g, color);
    if open {
        // `.insp-tab.active::after`: 24% in from both sides, 2px, on the bottom border, .85 opacity.
        let border = part.rest.border.width;
        let inner = cell.shrink(border);
        let bar = Rect::from_min_max(
            pos2(inner.left() + inner.width() * 0.24, inner.bottom() - 1.0),
            pos2(inner.right() - inner.width() * 0.24, inner.bottom() + 1.0),
        );
        let glow = BoxShadow {
            offset: egui::Vec2::ZERO,
            blur: 8.0,
            spread: 0.0,
            color: alpha(color, 0.85),
            inset: false,
        };
        box_shadows(&painted.painter, bar, 2.0, [&glow].into_iter());
        fill_rect(&painted.painter, bar, 2.0, &alpha(color, 0.85).into());
    }
}
