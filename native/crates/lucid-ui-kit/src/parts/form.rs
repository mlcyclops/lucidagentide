// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What a settings card is made of: rich text, notes, switches, selects, field labels, waiting bars.

use egui::{
    Color32, ComboBox, CornerRadius, CursorIcon, InnerResponse, Rect, Response, Role, Sense, Shape,
    Stroke, StrokeKind, Ui, WidgetInfo, WidgetText, pos2, text::LayoutJob, vec2,
};

use super::surface::{NoteTone, surface};
use crate::look::{Part, State, look};
use crate::paint::{Fill, Gradient, alpha, fill_rect, hairline, paint_icon};
use crate::type_scale::{CAPTION, INPUT, SMALL, TypeStyle};

/// A stretch of text in one weight or font.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "text, `<b>` and `<code>`")]
pub enum Span<'a> {
    /// Text.
    T(&'a str),
    /// `<b>`.
    B(&'a str),
    /// `<code>`.
    C(&'a str),
}

impl<'a> Span<'a> {
    /// Its characters.
    pub fn text(self) -> &'a str {
        match self {
            Self::T(s) | Self::B(s) | Self::C(s) => s,
        }
    }
}

/// How the bold stretches of a text are drawn: weight and color.
type Bold = (f32, Color32);

fn spans_job(
    ui: &Ui,
    spans: &[Span<'_>],
    style: TypeStyle,
    color: Color32,
    bold: Bold,
    width: f32,
) -> LayoutJob {
    let ctx = ui.ctx();
    let mut job = LayoutJob::default();
    job.wrap.max_width = width;
    for s in spans {
        let format = match s {
            Span::T(_) => style.format(ctx, color),
            Span::B(_) => style.weight(bold.0).format(ctx, bold.1),
            // `.set-note code`: mono 11px in the lighter accent, on the line of the text around it.
            Span::C(_) => {
                let mut f = CAPTION.mono().format(ctx, look(ctx).accent_2);
                f.line_height = Some(style.line_px());
                f
            }
        };
        job.append(s.text(), 0.0, format);
    }
    job
}

/// `spans` as one wrapping paragraph in `style`; bold parts keep `color`.
pub fn rich(ui: &mut Ui, spans: &[Span<'_>], style: TypeStyle, color: Color32) -> Response {
    let job = spans_job(
        ui,
        spans,
        style,
        color,
        (700.0, color),
        ui.available_width(),
    );
    ui.add(egui::Label::new(job))
}

fn note_part(ui: &Ui, tone: NoteTone) -> &'static Part {
    let l = look(ui.ctx());
    match tone {
        NoteTone::Plain => &l.note,
        NoteTone::Ok => &l.note_ok,
        NoteTone::Warn => &l.note_warn,
    }
}

/// `.set-note` holding `spans` and, under them, what `add` draws.
pub fn note_with<R>(
    ui: &mut Ui,
    tone: NoteTone,
    icon: &str,
    spans: &[Span<'_>],
    add: impl FnOnce(&mut Ui) -> R,
) -> InnerResponse<R> {
    let l = look(ui.ctx());
    let part = note_part(ui, tone);
    let out = surface(ui, part, &part.rest, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 6.0;
        rich(ui, spans, part.text, part.rest.text);
        add(ui)
    });
    let at = Rect::from_min_size(
        out.response.rect.min + vec2(12.0, 13.0),
        egui::Vec2::splat(12.0),
    );
    let color = if tone == NoteTone::Warn {
        l.amber
    } else {
        l.green
    };
    paint_icon(ui.painter(), at, icon, color);
    out
}

/// `.set-note` with bold and code stretches.
pub fn note_rich(ui: &mut Ui, tone: NoteTone, icon: &str, spans: &[Span<'_>]) -> Response {
    note_with(ui, tone, icon, spans, |_| ()).response
}

/// `.set-note` that ends in a `.btn-link`; returns the link.
pub fn note_link(
    ui: &mut Ui,
    tone: NoteTone,
    icon: &str,
    spans: &[Span<'_>],
    link: &str,
) -> Response {
    let style = note_part(ui, tone).text;
    let size = link_size(ui, style, link);
    note_end(ui, tone, icon, spans, (size, 4.0), |ui, rect| {
        link_at(ui, rect, style, link)
    })
}

/// `.set-note` that ends in a badge.
pub fn note_badge(
    ui: &mut Ui,
    icon: &str,
    spans: &[Span<'_>],
    text: &str,
    tone: super::Tone,
) -> Response {
    let part = super::chip::badge_part(look(ui.ctx()), tone);
    let g = part
        .text
        .one_line(ui.ctx(), text, part.rest.text, f32::INFINITY);
    let size = vec2((g.size().x + part.margin().sum().x).ceil(), part.height());
    note_end(ui, NoteTone::Plain, icon, spans, (size, 4.0), |ui, rect| {
        let mut own = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        super::badge(&mut own, text, tone)
    })
}

/// A note whose last thing, `size` with its gap, goes on where the text ends, or on a line of its own.
fn note_end<R>(
    ui: &mut Ui,
    tone: NoteTone,
    icon: &str,
    spans: &[Span<'_>],
    (size, gap): (egui::Vec2, f32),
    add: impl FnOnce(&mut Ui, Rect) -> R,
) -> R {
    let l = look(ui.ctx());
    let part = note_part(ui, tone);
    let out = surface(ui, part, &part.rest, |ui| {
        let width = ui.available_width();
        ui.set_width(width);
        ui.spacing_mut().item_spacing.y = 0.0;
        let job = spans_job(
            ui,
            spans,
            part.text,
            part.rest.text,
            (700.0, part.rest.text),
            width,
        );
        let text = ui.painter().layout_job(job);
        let end = text.rows.last().map_or(0.0, |r| r.rect().right());
        let (rect, resp) = ui.allocate_exact_size(text.size(), Sense::hover());
        let whole: String = spans.iter().map(|s| s.text()).collect();
        resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, whole.trim_end()));
        ui.painter().galley(rect.min, text, part.rest.text);
        let line = part.text.line_px();
        let at = if end + gap + size.x <= width {
            let top = rect.bottom() - line.midpoint(size.y);
            pos2(rect.left() + end + gap, top)
        } else {
            let row = vec2(width, size.y.max(line));
            let (row, _) = ui.allocate_exact_size(row, Sense::hover());
            pos2(row.left(), row.center().y - size.y / 2.0)
        };
        add(ui, Rect::from_min_size(at, size))
    });
    let at = Rect::from_min_size(
        out.response.rect.min + vec2(12.0, 13.0),
        egui::Vec2::splat(12.0),
    );
    paint_icon(ui.painter(), at, icon, l.green);
    out.inner
}

fn link_size(ui: &Ui, style: TypeStyle, text: &str) -> egui::Vec2 {
    let g = style.one_line(ui.ctx(), text, Color32::PLACEHOLDER, f32::INFINITY);
    vec2(g.size().x.ceil(), style.line_px())
}

fn link_at(ui: &Ui, rect: Rect, style: TypeStyle, text: &str) -> Response {
    let l = look(ui.ctx());
    let resp = ui
        .interact(rect, ui.next_auto_id().with(("link", text)), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), text));
    let g = style.one_line(ui.ctx(), text, l.accent_2, f32::INFINITY);
    let y = rect.center().y + style.size * 0.45;
    let line = Rect::from_min_size(pos2(rect.left(), y), vec2(g.size().x, 1.0));
    hairline(ui.painter(), line, l.accent_2);
    ui.painter().galley(rect.min, g, l.accent_2);
    if resp.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(2.0),
            3.0,
            Stroke::new(2.0, l.accent_2),
            StrokeKind::Outside,
        );
    }
    resp
}

/// `.btn-link` in the font of the text around it.
pub fn link(ui: &mut Ui, style: TypeStyle, text: &str) -> Response {
    let (rect, _) = ui.allocate_exact_size(link_size(ui, style, text), Sense::hover());
    link_at(ui, rect, style, text)
}

const TICK: f32 = 16.0;

/// Chromium's own box for a checkbox or radio, tinted by `accent-color`.
fn tick_box(ui: &Ui, rect: Rect, resp: &Response, on: Tick, ring: Color32) {
    let l = look(ui.ctx());
    let p = ui.painter();
    let round = matches!(on, Tick::Dot | Tick::Ring);
    let radius = if round { TICK / 2.0 } else { 2.5 };
    let set = matches!(on, Tick::On | Tick::Dot);
    if set && ring.a() > 0 {
        p.rect_filled(
            rect.expand(3.0),
            if round { radius + 3.0 } else { 8.0 },
            ring,
        );
    }
    let (fill, edge) = if l.dark {
        (
            Color32::from_rgb(0x3b, 0x3b, 0x3b),
            Color32::from_rgb(0x85, 0x85, 0x85),
        )
    } else {
        (Color32::WHITE, Color32::from_rgb(0x76, 0x76, 0x76))
    };
    let edge = if resp.hovered() {
        crate::paint::mix(l.txt, 0.25, edge)
    } else {
        edge
    };
    match on {
        Tick::On => {
            p.rect_filled(rect, radius, l.accent);
            let at = |x: f32, y: f32| rect.min + vec2(x, y) * (TICK / 16.0);
            p.add(Shape::line(
                vec![at(3.6, 8.4), at(6.7, 11.4), at(12.4, 4.9)],
                Stroke::new(2.0, on_accent(l.accent)),
            ));
        }
        // As Chromium draws a chosen radio, in either scheme: a thin ring, white, the dot.
        Tick::Dot => {
            p.circle_filled(rect.center(), TICK / 2.0, l.accent);
            p.circle_filled(rect.center(), TICK / 2.0 - 1.0, Color32::WHITE);
            p.circle_filled(rect.center(), TICK * 0.3, l.accent);
        }
        Tick::Off | Tick::Ring => {
            p.rect(
                rect,
                radius,
                fill,
                Stroke::new(1.0, edge),
                StrokeKind::Inside,
            );
        }
    }
    if resp.has_focus() {
        p.rect_stroke(
            rect.expand(2.0),
            radius + 2.0,
            Stroke::new(2.0, l.accent_2),
            StrokeKind::Outside,
        );
    }
}

/// White or black, whichever reads on `c`, as Chromium picks the tick's color.
fn on_accent(c: Color32) -> Color32 {
    let bright = 0.299 * f32::from(c.r()) + 0.587 * f32::from(c.g()) + 0.114 * f32::from(c.b());
    if bright > 170.0 {
        Color32::BLACK
    } else {
        Color32::WHITE
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tick {
    Off,
    On,
    Ring,
    Dot,
}

/// What Chromium leaves on the left and right of a checkbox.
const TICK_X: f32 = 4.0;
const TICK_GAP: f32 = 3.0;

/// Where a switch's text goes and how it is drawn.
#[derive(Clone, Copy)]
struct TickLine {
    style: TypeStyle,
    gap: f32,
    ring: Color32,
}

/// `.set-toggle` without its state: `title` in bold, " - ", then `desc`. The whole row takes the press.
fn toggle_row(ui: &mut Ui, on: Tick, title: &str, desc: &[Span<'_>], line: TickLine) -> Response {
    let l = look(ui.ctx());
    let part = &l.toggle;
    let (pad_x, pad_y) = (part.pad.left, part.pad.top);
    let width = ui.available_width();
    let mut spans = vec![Span::B(title)];
    if !desc.is_empty() {
        spans.push(Span::T(" - "));
        spans.extend_from_slice(desc);
    }
    let text_w = (width - TICK_X - TICK - line.gap - pad_x).max(40.0);
    let job = spans_job(
        ui,
        &spans,
        line.style,
        part.rest.text,
        (650.0, l.txt),
        text_w,
    );
    let text = ui.painter().layout_job(job);
    // Chromium keeps 2px over a box and 3px under it; a radio has nothing under it, and stands a
    // pixel further in.
    let (under, inset) = if matches!(on, Tick::On | Tick::Off) {
        (3.0, TICK_X)
    } else {
        (0.0, TICK_X + 1.0)
    };
    let height = text.size().y.max(TICK + 2.0 + under) + 2.0 * pad_y;
    let (row, mut resp) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    let outer = row.with_min_x(row.left() - pad_x);
    let checked = matches!(on, Tick::On | Tick::Dot);
    let role = if matches!(on, Tick::On | Tick::Off) {
        Role::CheckBox
    } else {
        Role::RadioButton
    };
    resp.widget_info(|| WidgetInfo::selected(role, ui.is_enabled(), checked, title));
    let at = Rect::from_min_size(row.min + vec2(inset, pad_y + 2.0), egui::Vec2::splat(TICK));
    let text_at = pos2(at.right() + line.gap, row.top() + pad_y);
    if !desc.is_empty() {
        // A screen reader reads the description after the switch.
        let spoken: String = desc.iter().map(|s| s.text()).collect();
        let words = Rect::from_min_size(text_at, text.size());
        let node = ui.interact(words, resp.id.with("description"), Sense::hover());
        node.widget_info(|| WidgetInfo::labeled(Role::Label, true, &spoken));
    }
    if ui.is_rect_visible(outer) {
        let hover = resp.hovered() || super::forced(ui.ctx()) == Some(State::Hover);
        if hover && resp.enabled() {
            part.hover.paint(ui.painter(), outer);
        }
        tick_box(ui, at, &resp, on, line.ring);
        ui.painter().galley(text_at, text, part.rest.text);
    }
    resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    resp
}

/// `.set-toggle` with a checkbox; `changed()` when it flipped. The switch is named `title`.
pub fn toggle(ui: &mut Ui, on: &mut bool, title: &str, desc: &[Span<'_>]) -> Response {
    let l = look(ui.ctx());
    let line = TickLine {
        style: l.toggle.text,
        gap: l.toggle.gap + TICK_GAP,
        ring: l.accent_dim,
    };
    let tick = if *on { Tick::On } else { Tick::Off };
    let mut resp = toggle_row(ui, tick, title, desc, line);
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    resp
}

/// `.set-toggle` with a radio button.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "whether it is the chosen one"
)]
pub fn choice(ui: &mut Ui, on: bool, title: &str, desc: &[Span<'_>]) -> Response {
    let l = look(ui.ctx());
    let line = TickLine {
        style: l.toggle.text,
        gap: l.toggle.gap + TICK_GAP,
        ring: l.accent_dim,
    };
    toggle_row(
        ui,
        if on { Tick::Dot } else { Tick::Ring },
        title,
        desc,
        line,
    )
}

/// A checkbox with plain text beside it, 12px (`.voice-check`, `.lp-ext`), named `name`. `text` may be
/// empty: the box alone.
pub fn check(ui: &mut Ui, on: &mut bool, name: &str, text: &str) -> Response {
    let l = look(ui.ctx());
    let width = ui.available_width();
    let gap = if text.is_empty() { 0.0 } else { 8.0 };
    let g = SMALL.wrapped(ui.ctx(), text, l.txt_2, (width - TICK - gap).max(40.0));
    let size = vec2(TICK + gap + g.size().x, g.size().y.max(TICK) + 4.0);
    let (rect, mut resp) = ui.allocate_exact_size(size, Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    resp.widget_info(|| WidgetInfo::selected(Role::CheckBox, ui.is_enabled(), *on, name));
    let top = if g.rows.len() > 1 {
        rect.top() + 4.0
    } else {
        rect.center().y - TICK / 2.0
    };
    let at = Rect::from_min_size(pos2(rect.left(), top), egui::Vec2::splat(TICK));
    tick_box(
        ui,
        at,
        &resp,
        if *on { Tick::On } else { Tick::Off },
        Color32::TRANSPARENT,
    );
    let text_at = pos2(at.right() + gap, rect.center().y - g.size().y / 2.0);
    if name != text && !text.is_empty() {
        let r = Rect::from_min_size(text_at, g.size());
        let d = ui.interact(r, resp.id.with("description"), Sense::hover());
        d.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
    }
    ui.painter().galley(text_at, g, l.txt_2);
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// `select.prov-key`: egui's combo box in the box of a text field. Its options are drawn by `add`.
pub fn select<R>(
    ui: &mut Ui,
    salt: impl std::hash::Hash + std::fmt::Debug,
    width: f32,
    shown: impl Into<WidgetText>,
    add: impl FnOnce(&mut Ui) -> R,
) -> InnerResponse<Option<R>> {
    let l = look(ui.ctx());
    let part = &l.input;
    ui.scope(|ui| {
        // A long choice ends in an ellipsis, it does not widen the row.
        ui.set_max_width(width);
        let height = part.outer_height(INPUT.line_px());
        ui.spacing_mut().button_padding = vec2(part.margin().leftf(), 0.0);
        ui.spacing_mut().interact_size.y = height;
        ui.spacing_mut().icon_width = 10.0;
        let radius = CornerRadius::same(crate::paint::to_u8(part.rest.radius));
        let ground = |f: &crate::look::Face| match f.fills.first() {
            Some(Fill::Solid(c)) => *c,
            _ => l.bg_1,
        };
        let v = &mut ui.style_mut().visuals.widgets;
        for (w, f) in [
            (&mut v.inactive, &part.rest),
            (&mut v.hovered, &part.hover),
            (&mut v.active, &part.focus),
            (&mut v.open, &part.focus),
        ] {
            w.weak_bg_fill = ground(&part.rest);
            w.bg_fill = w.weak_bg_fill;
            w.bg_stroke = f.border;
            w.fg_stroke.color = part.rest.text;
            w.corner_radius = radius;
            w.expansion = 0.0;
        }
        ui.style_mut().override_font_id = Some(egui::FontId::proportional(INPUT.size));
        let out = ComboBox::from_id_salt(salt)
            .width(width)
            .truncate()
            .selected_text(shown)
            .icon(|ui, rect, _, _| {
                let at = Rect::from_center_size(rect.center(), egui::Vec2::splat(12.0));
                paint_icon(ui.painter(), at, "chevronDown", look(ui.ctx()).txt);
            })
            .show_ui(ui, |ui| {
                ui.spacing_mut().interact_size.y = 28.0;
                add(ui)
            });
        if out.response.has_focus() {
            ui.painter().rect_stroke(
                out.response.rect,
                part.rest.radius,
                part.focus.border,
                StrokeKind::Inside,
            );
        }
        out
    })
    .inner
}

/// `.prov-field-label`: the name of the field under it, on one line.
pub fn field_label(ui: &mut Ui, text: &str) -> Response {
    let color = look(ui.ctx()).txt_3;
    SMALL.line(1.3).line_label(ui, text, color)
}

/// `.pscope-lbl`, `.theme-grp-lbl`, `.triv-lbl`: the name of a group, in small capitals.
pub fn group_label(ui: &mut Ui, text: &str) -> Response {
    let l = look(ui.ctx());
    let style = CAPTION.spacing(0.55);
    let g = style
        .upper()
        .one_line(ui.ctx(), text, l.txt_4, ui.available_width());
    let (rect, resp) = ui.allocate_exact_size(g.size(), Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
    ui.painter().galley(rect.min, g, l.txt_4);
    resp
}

/// `.set-skel` twice: what a card shows until its state is read. A screen reader hears `name`.
pub fn skeleton(ui: &mut Ui, name: &str) -> Response {
    let l = look(ui.ctx());
    let part = &l.skeleton;
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 34.0 + 12.0 + 14.0), Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, name));
    let bars = [
        Rect::from_min_size(rect.min, vec2(width, 34.0)),
        Rect::from_min_size(rect.min + vec2(0.0, 46.0), vec2(width * 0.6, 14.0)),
    ];
    // `setSkelSweep`: a band of light every 1.6 s.
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "a phase in 0..1"
    )]
    let phase = (ui.input(|i| i.time) / 1.6).fract() as f32;
    let still = crate::look::motion(ui.ctx(), 1.0) <= 0.0;
    for bar in bars {
        part.rest.paint(ui.painter(), bar);
        if !still {
            let band = bar.width() * 0.4;
            let x = bar.left() - band + (bar.width() + band) * phase;
            let (left, right) = (
                Rect::from_min_size(pos2(x, bar.top()), vec2(band / 2.0, bar.height())),
                Rect::from_min_size(
                    pos2(x + band / 2.0, bar.top()),
                    vec2(band / 2.0, bar.height()),
                ),
            );
            let p = ui.painter().with_clip_rect(bar.intersect(ui.clip_rect()));
            let (none, lit) = (Color32::TRANSPARENT, alpha(l.bg_4, 0.7));
            fill_rect(
                &p,
                left,
                0.0,
                &Fill::Gradient(Gradient::linear(90.0, none, lit)),
            );
            fill_rect(
                &p,
                right,
                0.0,
                &Fill::Gradient(Gradient::linear(90.0, lit, none)),
            );
        }
    }
    if !still {
        ui.ctx().request_repaint_after_secs(1.0 / 30.0);
    }
    resp
}

/// `:focus-visible` for a control that is given the focus: whether the last input came from the keyboard.
/// Call it every frame the control may show.
pub fn focus_visible(ui: &Ui) -> bool {
    let id = egui::Id::unique("lucid-focus-visible");
    let seen = ui.input(|i| {
        i.events.iter().rev().find_map(|e| match e {
            egui::Event::Key { pressed: true, .. } => Some(true),
            egui::Event::PointerButton { pressed: true, .. } => Some(false),
            _ => None,
        })
    });
    ui.data_mut(|d| {
        if let Some(keyboard) = seen {
            d.insert_temp(id, keyboard);
        }
        d.get_temp(id).unwrap_or(false)
    })
}

/// `.info-dot`: a small "i" that explains what stands beside it.
pub fn info_dot(ui: &mut Ui, tip: &str) -> Response {
    let l = look(ui.ctx());
    let (rect, resp) = ui.allocate_exact_size(egui::Vec2::splat(18.0), Sense::click());
    let name = crate::widgets::tip_text::tip_name(tip);
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), &name));
    let on = resp.hovered() || resp.has_focus();
    if on {
        ui.painter().rect_filled(rect, 6.0, l.accent_dim);
    }
    let at = Rect::from_center_size(rect.center(), egui::Vec2::splat(12.0));
    paint_icon(
        ui.painter(),
        at,
        "info",
        if on { l.accent_2 } else { l.txt_4 },
    );
    crate::widgets::tooltip(resp.on_hover_cursor(CursorIcon::Help), tip)
}

/// A box the size of its content whose look is `part`, taking the press itself (`.role-seg`, chips).
/// `icon` goes before the text, `rest` after it in a quieter tone.
#[derive(Clone, Copy, Debug)]
#[must_use = "add it with `ui.add(..)`"]
pub struct Chip<'a> {
    part: &'a Part,
    label: &'a str,
    icon: Option<(&'a str, f32)>,
    rest: &'a str,
    width: Option<f32>,
    chosen: Option<super::Chosen>,
}

impl<'a> Chip<'a> {
    /// A chip drawn as `part`, reading `label`.
    pub fn new(part: &'a Part, label: &'a str) -> Self {
        Self {
            part,
            label,
            icon: None,
            rest: "",
            width: None,
            chosen: None,
        }
    }

    /// An `icons.ts` glyph of `px` before the label.
    pub fn icon(mut self, name: &'a str, px: f32) -> Self {
        self.icon = Some((name, px));
        self
    }

    /// Quieter text after the label.
    pub fn rest(mut self, text: &'a str) -> Self {
        self.rest = text;
        self
    }

    /// A fixed width; the content stays centered.
    pub fn width(mut self, px: f32) -> Self {
        self.width = Some(px);
        self
    }

    /// Whether it is the chosen one of its group.
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "reads as egui's own `selected(bool)`"
    )]
    pub fn selected(mut self, on: bool) -> Self {
        self.chosen = Some(on.into());
        self
    }
}

impl egui::Widget for Chip<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        let l = look(ui.ctx());
        let (part, m) = (self.part, self.part.margin());
        let icon_w = self.icon.map_or(0.0, |(_, px)| px + part.gap);
        let room = self.width.unwrap_or_else(|| ui.available_width());
        let mut job = part
            .text
            .job(ui.ctx(), self.label, Color32::PLACEHOLDER, f32::INFINITY);
        if !self.rest.is_empty() {
            job.append(self.rest, part.gap, CAPTION.format(ui.ctx(), l.txt_3));
        }
        job.wrap =
            egui::text::TextWrapping::truncate_at_width((room - m.sum().x - icon_w).max(0.0));
        let g = ui.painter().layout_job(job);
        let content = icon_w + g.size().x;
        let size = vec2(
            self.width.unwrap_or((content + m.sum().x).ceil()),
            part.outer_height(g.size().y.max(self.icon.map_or(0.0, |(_, px)| px))),
        );
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
        resp.widget_info(|| {
            let name = if self.rest.is_empty() {
                self.label.to_owned()
            } else {
                format!("{}   {}", self.label, self.rest)
            };
            let on = ui.is_enabled();
            match self.chosen {
                Some(chosen) => {
                    let chosen = chosen == super::Chosen::Yes;
                    WidgetInfo::selected(Role::Button, on, chosen, name)
                }
                None => WidgetInfo::labeled(Role::Button, on, name),
            }
        });
        if ui.is_rect_visible(rect) {
            let painted = super::paint_part(ui, rect, &resp, part, self.chosen.unwrap_or_default());
            let mut x = rect.center().x - content / 2.0;
            if let Some((name, px)) = self.icon {
                let at = Rect::from_center_size(
                    pos2(x + px / 2.0, rect.center().y),
                    egui::Vec2::splat(px),
                );
                paint_icon(&painted.painter, at, name, painted.text);
                x += icon_w;
            }
            painted
                .painter
                .galley(pos2(x, rect.center().y - g.size().y / 2.0), g, painted.text);
        }
        resp.on_hover_cursor(CursorIcon::PointingHand)
    }
}
