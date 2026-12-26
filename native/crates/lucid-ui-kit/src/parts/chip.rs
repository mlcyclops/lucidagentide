// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Figures, facts, pills and badges: `.chip`, `.kv`, `.pill`, `.abadge`, `.tb-chip`.

use egui::{Color32, Rect, Response, Role, Sense, Ui, Widget, WidgetInfo, pos2, vec2};

use super::{Chosen, paint_part};
use crate::look::{Look, Part, look};
use crate::paint::paint_icon;
use crate::widgets::tooltip;

/// What a colored part says.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Tone {
    /// Nothing in particular.
    #[default]
    Neutral,
    /// A plain word, not a state.
    Plain,
    /// The brand.
    Accent,
    /// Data.
    Cyan,
    /// Good.
    Green,
    /// Needs a look.
    Amber,
    /// Bad.
    Red,
    /// Untrusted, or information.
    Blue,
}

/// A read-only box around one line of text, sized by its CSS.
fn label_box(ui: &mut Ui, part: &Part, text: &str) -> Response {
    let m = part.margin();
    let room = (ui.available_width() - m.sum().x).max(0.0);
    let g = part.text.one_line(ui.ctx(), text, part.rest.text, room);
    let w = (g.size().x + m.sum().x).ceil().max(part.size.x);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, part.height()), Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
    if ui.is_rect_visible(rect) {
        part.rest.paint(ui.painter(), rect);
        ui.painter()
            .galley(rect.center() - g.size() / 2.0, g, part.rest.text);
    }
    resp
}

/// `.pill`: a verdict such as "Trusted" or "Quarantined", at least 56px wide.
pub fn pill(ui: &mut Ui, text: &str, tone: Tone) -> Response {
    let l = look(ui.ctx());
    let part = match tone {
        Tone::Red => &l.pill_red,
        Tone::Amber => &l.pill_amber,
        Tone::Green => &l.pill_green,
        Tone::Blue | Tone::Cyan => &l.pill_blue,
        Tone::Neutral | Tone::Plain | Tone::Accent => &l.pill_neutral,
    };
    label_box(ui, part, text)
}

pub(super) fn badge_part(l: &Look, tone: Tone) -> &Part {
    match tone {
        Tone::Neutral => &l.badge_neutral,
        Tone::Plain => &l.badge_plain,
        Tone::Accent => &l.badge_accent,
        Tone::Cyan | Tone::Blue => &l.badge_cyan,
        Tone::Green => &l.badge_green,
        Tone::Amber => &l.badge_amber,
        Tone::Red => &l.badge_red,
    }
}

/// `.abadge`: a small status tag beside a name.
pub fn badge(ui: &mut Ui, text: &str, tone: Tone) -> Response {
    label_box(ui, badge_part(look(ui.ctx()), tone), text)
}

/// `.lp-pill`: a quieter, outlined tag.
pub fn tag(ui: &mut Ui, text: &str, tone: Tone) -> Response {
    let l = look(ui.ctx());
    let part = match tone {
        Tone::Green => &l.tag_ok,
        Tone::Amber | Tone::Red => &l.tag_warn,
        _ => &l.tag,
    };
    label_box(ui, part, text)
}

/// [`badge`] with an 11px `icons.ts` glyph before the text.
pub fn badge_icon(ui: &mut Ui, icon: &str, text: &str, tone: Tone) -> Response {
    const ICON: f32 = 11.0;
    let part = badge_part(look(ui.ctx()), tone);
    let (m, ink) = (part.margin(), part.rest.text);
    let room = ui.available_width() - m.sum().x - ICON - part.gap;
    let g = part.text.one_line(ui.ctx(), text, ink, room.max(0.0));
    let w = (g.size().x + m.sum().x + ICON + part.gap).ceil();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, part.height()), Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
    if ui.is_rect_visible(rect) {
        part.rest.paint(ui.painter(), rect);
        let mid = rect.center().y;
        let left = rect.left() + m.leftf();
        let at = Rect::from_center_size(pos2(left + ICON / 2.0, mid), vec2(ICON, ICON));
        paint_icon(ui.painter(), at, icon, ink);
        let at = pos2(at.right() + part.gap, mid - g.size().y / 2.0);
        ui.painter().galley(at, g, ink);
    }
    resp
}

/// `.acc-head .count`: a quiet count in a header.
pub fn count_badge(ui: &mut Ui, text: &str) -> Response {
    label_box(ui, &look(ui.ctx()).count_quiet, text)
}

/// `.rail-btn .badge` on the corner of `host`; past 99 it reads `99+`.
pub(super) fn corner_count(ui: &Ui, host: Rect, n: u32, part: &Part) {
    let text = if n > 99 {
        "99+".to_owned()
    } else {
        n.to_string()
    };
    let g = part
        .text
        .one_line(ui.ctx(), &text, part.rest.text, f32::INFINITY);
    let w = (g.size().x + part.margin().sum().x).ceil().max(part.size.x);
    let top_right = host.right_top() + vec2(-3.0, 3.0);
    let rect = Rect::from_min_size(top_right - vec2(w, 0.0), vec2(w, part.size.y));
    part.rest.paint(ui.painter(), rect);
    ui.painter()
        .galley(rect.center() - g.size() / 2.0, g, part.rest.text);
}

/// `.kv`: a small fact, `label` then its `value` in the mono font.
pub fn fact(ui: &mut Ui, label: &str, value: &str) -> Response {
    fact_toned(ui, label, value, Tone::Neutral)
}

/// [`fact`] with its value in the color of `tone`.
pub fn fact_toned(ui: &mut Ui, label: &str, value: &str, tone: Tone) -> Response {
    let l = look(ui.ctx());
    let part = &l.kv;
    let ctx = ui.ctx();
    let mut job = part
        .text
        .job(ctx, &format!("{label} "), part.rest.text, f32::INFINITY);
    let mono = part.text.mono().weight(700.0);
    let ink = tone_color(l, tone).unwrap_or(l.txt);
    job.append(value, 0.0, mono.format(ctx, ink));
    let m = part.margin();
    job.wrap =
        egui::text::TextWrapping::truncate_at_width((ui.available_width() - m.sum().x).max(0.0));
    let g = ui.painter().layout_job(job);
    let size = vec2((g.size().x + m.sum().x).ceil(), part.height());
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{label} {value}")));
    if ui.is_rect_visible(rect) {
        part.rest.paint(ui.painter(), rect);
        ui.painter()
            .galley(rect.center() - g.size() / 2.0, g, part.rest.text);
    }
    resp
}

/// `.chip`: one large figure over its label, `width` wide. `Tone::Red`, `Amber`, `Cyan` and `Green` color the
/// figure.
pub fn stat_chip(ui: &mut Ui, figure: &str, label: &str, tone: Tone, width: f32) -> Response {
    let l = look(ui.ctx());
    let part = &l.chip;
    let m = part.margin();
    let color = tone_color(l, tone).unwrap_or(l.txt);
    let inner = (width - m.sum().x).max(0.0);
    let figure_g = l.chip_figure.text.one_line(ui.ctx(), figure, color, inner);
    let label_g = l.chip_label.text.one_line(ui.ctx(), label, l.txt_3, inner);
    let (figure_h, label_h) = (l.chip_figure.text.line_px(), l.chip_label.text.line_px());
    let h = part.outer_height(figure_h + 2.0 + label_h);
    let (rect, resp) = ui.allocate_exact_size(vec2(width, h), Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{figure} {label}")));
    if ui.is_rect_visible(rect) {
        part.rest.paint(ui.painter(), rect);
        let at = rect.min + vec2(m.leftf(), m.topf());
        ui.painter().galley(at, figure_g, color);
        ui.painter()
            .galley(at + vec2(0.0, figure_h + 2.0), label_g, l.txt_3);
    }
    resp
}

fn tone_color(l: &Look, tone: Tone) -> Option<Color32> {
    Some(match tone {
        Tone::Neutral | Tone::Plain => return None,
        Tone::Accent => l.accent_2,
        Tone::Cyan => l.cyan,
        Tone::Green => l.green,
        Tone::Amber => l.amber,
        Tone::Red => l.red,
        Tone::Blue => l.blue,
    })
}

/// `.tb-chip` and `.model-badge`: the title bar's pill buttons.
#[derive(Clone, Debug)]
#[must_use = "add it with `ui.add(..)`"]
pub struct PillButton<'a> {
    label: &'a str,
    icon: Option<&'a str>,
    tip: &'a str,
    live: bool,
}

impl<'a> PillButton<'a> {
    /// A pill reading `label`.
    pub fn new(label: &'a str) -> Self {
        Self {
            label,
            icon: None,
            tip: "",
            live: false,
        }
    }

    /// An `icons.ts` glyph before the label.
    pub fn icon(mut self, name: &'a str) -> Self {
        self.icon = Some(name);
        self
    }

    /// The green live dot of the model badge before the label.
    pub fn live(mut self) -> Self {
        self.live = true;
        self
    }

    /// A tip (`Title|Description`).
    pub fn tip(mut self, tip: &'a str) -> Self {
        self.tip = tip;
        self
    }
}

impl Widget for PillButton<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        const ICON: f32 = 13.0;
        const DOT: f32 = 6.0;
        let l = look(ui.ctx());
        let part = if self.live {
            &l.model_badge
        } else {
            &l.pill_button
        };
        let m = part.margin();
        let lead = match (self.live, self.icon) {
            (true, _) => DOT + part.gap,
            (false, Some(_)) => ICON + part.gap,
            (false, None) => 0.0,
        };
        let room = (ui.available_width() - m.sum().x - lead).max(0.0);
        let g = part
            .text
            .one_line(ui.ctx(), self.label, Color32::PLACEHOLDER, room);
        let size = vec2((g.size().x + lead + m.sum().x).ceil(), part.height());
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), self.label));
        if ui.is_rect_visible(rect) {
            let painted = paint_part(ui, rect, &resp, part, Chosen::No);
            let x = rect.left() + m.leftf();
            let mid = rect.center().y;
            if self.live {
                let dot = Rect::from_center_size(pos2(x + DOT / 2.0, mid), egui::Vec2::splat(DOT));
                l.model_dot.rest.paint(&painted.painter, dot);
            } else if let Some(name) = self.icon {
                let at = Rect::from_center_size(pos2(x + ICON / 2.0, mid), egui::Vec2::splat(ICON));
                // `.tb-chip .ic`: .85 opacity, accent when hovered.
                let color = crate::paint::mix(l.accent_2, painted.hover, painted.text);
                paint_icon(&painted.painter, at, name, crate::paint::alpha(color, 0.85));
            }
            let at = pos2(x + lead, mid - g.size().y / 2.0);
            painted
                .painter
                .galley_with_override_text_color(at, g, painted.text);
        }
        tooltip(
            resp.on_hover_cursor(egui::CursorIcon::PointingHand),
            self.tip,
        )
    }
}
