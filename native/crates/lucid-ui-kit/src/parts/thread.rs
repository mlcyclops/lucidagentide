// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Parts of the conversation: the message row, tool chips, the windows of a turn that fold
//! (`.thoughts`, `.reasoning`, `.subagent`) and the box with a colored left edge they share.

use std::sync::Arc;

use egui::text::{LayoutJob, TextWrapping};
use egui::{
    Color32, Context, CornerRadius, CursorIcon, Galley, Id, Painter, Rect, Response, Role,
    ScrollArea, Sense, Shape, Stroke, StrokeKind, Ui, UiBuilder, Vec2, WidgetInfo, pos2, vec2,
};

use super::{Chosen, paint_part};
use crate::look::{Face, Part, T, look, motion};
use crate::paint::{alpha, box_shadows, paint_icon, paint_svg};
use crate::type_scale::{MICRO, NOTE, TypeStyle};
use crate::widgets::icons::PI_MARK;
use crate::widgets::tooltip;

/// `.thread`: `max-width: min(1320px, 96vw); padding: 0 22px`.
pub const THREAD_WIDTH: f32 = 1320.0;
/// See [`THREAD_WIDTH`].
pub const THREAD_PAD: f32 = 22.0;
/// `.thread { gap }`.
pub const THREAD_GAP: f32 = 20.0;

/// `.msg .who`, `.msg .av` and the row's gap.
const WHO_W: f32 = 84.0;
const AVATAR: f32 = 28.0;
const MSG_GAP: f32 = 11.0;

/// Whose message a row holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the two sides of a conversation")]
pub enum Speaker {
    /// The person at the keyboard.
    User,
    /// The agent.
    Agent,
}

/// `.msg`: the name, the avatar and, beside them, the text column `add` fills.
pub fn message<R>(ui: &mut Ui, who: Speaker, name: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    let l = look(ui.ctx());
    let all = ui.available_rect_before_wrap();
    let av = Rect::from_min_size(all.min + vec2(WHO_W + MSG_GAP, 1.0), Vec2::splat(AVATAR));
    let color = match who {
        Speaker::User => l.txt_2,
        Speaker::Agent => l.accent_2,
    };
    let label = NOTE
        .weight(600.0)
        .spacing(0.3)
        .one_line(ui.ctx(), name, color, WHO_W);
    let at = pos2(all.left() + WHO_W - label.size().x, all.top() + 5.0);
    let spoken = Rect::from_min_size(at, label.size());
    ui.interact(spoken, ui.next_auto_id().with("who"), Sense::hover())
        .widget_info(|| WidgetInfo::labeled(Role::Label, true, name));
    ui.painter().galley(at, label, color);
    let radius = 8.0;
    let p = ui.painter();
    let glyph = Rect::from_center_size(av.center(), Vec2::splat(16.0));
    match who {
        Speaker::User => {
            p.rect(
                av,
                radius,
                l.bg_3,
                Stroke::new(1.0, l.line),
                StrokeKind::Inside,
            );
            paint_icon(p, glyph, "user", l.txt_2);
        }
        Speaker::Agent => {
            use crate::paint::{BoxShadow, Gradient, fill_rect};
            let glow = BoxShadow {
                offset: Vec2::ZERO,
                blur: 14.0,
                spread: 0.0,
                color: alpha(l.accent, 0.38),
                inset: false,
            };
            let top = BoxShadow {
                offset: vec2(0.0, 1.0),
                blur: 0.0,
                color: alpha(l.tint, 0.18),
                inset: true,
                ..glow
            };
            box_shadows(p, av, radius, [glow].iter());
            fill_rect(
                p,
                av,
                radius,
                &Gradient::linear(150.0, l.accent, l.accent_deep).into(),
            );
            box_shadows(p, av, radius, [top].iter());
            paint_svg(p, glyph, PI_MARK, l.on_fill);
        }
    }
    let left = av.right() + MSG_GAP;
    let column = Rect::from_min_max(
        pos2(left, all.top() + 2.0),
        pos2(
            all.right().max(left + 1.0),
            all.bottom().max(all.top() + 2.0),
        ),
    );
    let out = ui.scope_builder(UiBuilder::new().max_rect(column), |ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        ui.set_min_height(AVATAR);
        add(ui)
    });
    out.inner
}

/// The `chevron` glyph turned by `turn` quarter turns clockwise (0 points right, 1 down).
pub fn chevron(painter: &Painter, rect: Rect, turn: f32, color: Color32) {
    let scale = rect.width() / 24.0;
    let (sin, cos) = (turn * std::f32::consts::FRAC_PI_2).sin_cos();
    let at = |x: f32, y: f32| {
        let v = vec2(x - 12.0, y - 12.0) * scale;
        rect.center() + vec2(v.x * cos - v.y * sin, v.x * sin + v.y * cos)
    };
    let points = vec![at(9.5, 6.0), at(15.0, 12.0), at(9.5, 18.0)];
    painter.add(Shape::line(points, Stroke::new(1.7 * scale, color)));
}

/// How far the chevron of `id` has turned on its way to `open`.
pub fn turned(ctx: &Context, id: Id, open: impl Into<Open>) -> f32 {
    let open = open.into() == Open::Yes;
    ctx.animate_bool_with_time(id.with("lucid-chevron"), open, motion(ctx, T))
}

/// Whether something that folds is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "a yes or no with a name")]
pub enum Open {
    /// Its body shows.
    Yes,
    /// Only its head shows.
    No,
}

impl From<bool> for Open {
    fn from(open: bool) -> Self {
        if open { Self::Yes } else { Self::No }
    }
}

/// One tool call as `.tchip` shows it.
#[derive(Clone, Copy, Debug)]
#[expect(clippy::exhaustive_structs, reason = "the chip's own fields")]
pub struct ToolChip<'a> {
    /// Glyph name.
    pub icon: &'a str,
    /// Color of the glyph and the chevron.
    pub tint: Color32,
    /// The tool, in bold.
    pub tool: &'a str,
    /// What it did; ellipsized.
    pub detail: &'a str,
    /// Lines added and deleted.
    pub diff: Option<(u64, u64)>,
    /// The call failed or did not run.
    pub failed: bool,
    /// Its panel is open.
    pub open: Open,
    /// The accessible name.
    pub name: &'a str,
}

/// Draws a tool chip that is a button; the caller shows the panel under it.
#[expect(
    clippy::many_single_char_names,
    reason = "one box drawn top to bottom; x, y, w, h and l are its own names"
)]
pub fn tool_chip(ui: &mut Ui, id: Id, chip: &ToolChip<'_>) -> Response {
    const ICON: f32 = 12.0;
    let l = look(ui.ctx());
    let part = if chip.failed {
        &l.tool_chip_fail
    } else {
        &l.tool_chip
    };
    let ctx = ui.ctx().clone();
    let m = part.margin();
    let all = ui.available_width();
    let strong = if chip.failed { l.amber } else { l.txt_2 };
    let tool = part
        .text
        .weight(600.0)
        .one_line(&ctx, chip.tool, strong, all);
    let counts = chip.diff.map(|(add, del)| {
        let line = |t: String, c| part.text.one_line(&ctx, &t, c, all);
        [
            line(format!("+{add}"), l.green),
            line(format!("\u{2212}{del}"), l.red),
        ]
    });
    let gap = part.gap;
    let fixed = m.leftf()
        + m.rightf()
        + ICON
        + gap
        + tool.size().x
        + gap
        + counts
            .iter()
            .flatten()
            .map(|g| g.size().x + gap)
            .sum::<f32>()
        + gap
        + 2.0
        + ICON;
    let detail = part
        .text
        .one_line(&ctx, chip.detail, l.txt_3, (all - fixed).max(0.0));
    let size = vec2((fixed + detail.size().x).min(all), part.height());
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let r = ui.interact(rect, id, Sense::click());
    r.widget_info(|| WidgetInfo::labeled(Role::Button, true, chip.name));
    ctx.accesskit_node_builder(id, |n| n.set_expanded(chip.open == Open::Yes));
    if ui.is_rect_visible(rect) {
        let painted = paint_part(ui, rect, &r, part, Chosen::No);
        let p = &painted.painter;
        let mid = rect.center().y;
        let mut x = rect.left() + m.leftf();
        let square = |x: f32| Rect::from_center_size(pos2(x + ICON / 2.0, mid), Vec2::splat(ICON));
        paint_icon(p, square(x), chip.icon, chip.tint);
        x += ICON + gap;
        let mut put = |g: Arc<Galley>| {
            let w = g.size().x;
            p.galley(pos2(x, mid - g.size().y / 2.0), g, l.txt_3);
            x += w + gap;
        };
        put(tool);
        put(Arc::clone(&detail));
        for g in counts.into_iter().flatten() {
            put(g);
        }
        chevron(p, square(x + 2.0), turned(&ctx, id, chip.open), chip.tint);
    }
    let r = r.on_hover_cursor(CursorIcon::PointingHand);
    if detail.elided {
        tooltip(r, chip.detail)
    } else {
        r
    }
}

/// A run of one style in a head line.
#[derive(Clone, Debug)]
#[expect(clippy::exhaustive_structs, reason = "text, style and color")]
pub struct Run<'a> {
    /// The text.
    pub text: &'a str,
    /// Its style.
    pub style: TypeStyle,
    /// Its color.
    pub color: Color32,
}

/// `runs` on one line, cut with an ellipsis at `max`.
pub fn runs_line(ctx: &Context, runs: &[Run<'_>], max: f32) -> Arc<Galley> {
    let mut job = LayoutJob {
        wrap: TextWrapping::truncate_at_width(max),
        ..LayoutJob::default()
    };
    for r in runs {
        job.append(r.text, 0.0, r.style.format(ctx, r.color));
    }
    ctx.fonts_mut(|f| f.layout_job(job))
}

/// What leads the head of a [`Fold`].
#[derive(Clone, Copy, Debug)]
#[expect(clippy::exhaustive_enums, reason = "a table glyph or a whole drawing")]
pub enum Lead {
    /// A glyph of the icon table, 13 px.
    Icon(&'static str),
    /// The clipboard of a delegation, 15 px, with its glow.
    Clipboard,
}

/// The clipboard of a delegation (`CLIPBOARD_SVG`, app.ts).
const CLIPBOARD: &str = "<svg viewBox=\"0 0 24 24\" width=\"15\" height=\"15\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.7\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><rect x=\"5\" y=\"4.2\" width=\"14\" height=\"17\" rx=\"2.2\"/><rect x=\"9\" y=\"2.4\" width=\"6\" height=\"3.6\" rx=\"1.1\"/><path d=\"M8.6 10.4 H15.4\"/><path d=\"M8.6 13.9 H15.4\"/><path d=\"M8.6 17.4 H13\"/></svg>";

/// A window of a turn that folds: `.thoughts`, `.reasoning`, `.subagent`. As wide as its head or its
/// body needs, never wider than the column less the 64 px the message's own buttons take.
#[derive(Clone, Debug)]
pub struct Fold<'a> {
    id: Id,
    name: &'a str,
    lead: (Lead, Color32),
    head: Vec<Run<'a>>,
    count: Option<&'a str>,
    trail: Option<Run<'a>>,
    edge: Option<Color32>,
    body_width: f32,
    max_height: f32,
    follow: bool,
}

/// `.msg .thoughts { max-width: calc(100% - 64px) }`.
const FOLD_GUTTER: f32 = 64.0;

impl<'a> Fold<'a> {
    /// A window whose accessible name is `name`.
    pub fn new(id: Id, name: &'a str, lead: Lead, tint: Color32, head: Vec<Run<'a>>) -> Self {
        Self {
            id,
            name,
            lead: (lead, tint),
            head,
            count: None,
            trail: None,
            edge: None,
            body_width: 0.0,
            max_height: f32::INFINITY,
            follow: false,
        }
    }

    /// The pill with a number (`.thoughts-count`).
    #[must_use]
    pub fn count(mut self, count: Option<&'a str>) -> Self {
        self.count = count;
        self
    }

    /// Text before the chevron.
    #[must_use]
    pub fn trail(mut self, run: Option<Run<'a>>) -> Self {
        self.trail = run;
        self
    }

    /// `border-left: 2px solid`.
    #[must_use]
    pub fn edge(mut self, color: Color32) -> Self {
        self.edge = Some(color);
        self
    }

    /// The width the open body wants, inside the border.
    #[must_use]
    pub fn body_width(mut self, px: f32) -> Self {
        self.body_width = px;
        self
    }

    /// `max-height` of the body; past it the body scrolls.
    #[must_use]
    pub fn max_height(mut self, px: f32) -> Self {
        self.max_height = px;
        self
    }

    /// Keeps the end of the body in view while it grows.
    #[must_use]
    pub fn follow(mut self) -> Self {
        self.follow = true;
        self
    }

    /// Draws the window; true when the head was pressed.
    #[expect(
        clippy::many_single_char_names,
        clippy::too_many_lines,
        reason = "one box drawn top to bottom; x, y, w, h and l are its own names"
    )]
    pub fn show(self, ui: &mut Ui, open: Open, body: impl FnOnce(&mut Ui)) -> bool {
        const CHEVRON: f32 = 14.0;
        let l = look(ui.ctx());
        let ctx = ui.ctx().clone();
        let (part, head) = (&l.fold, &l.fold_head);
        let line = part.rest.border.width;
        let left = if self.edge.is_some() { 2.0 } else { line };
        let max = (ui.available_width() - FOLD_GUTTER).max(120.0);
        let inner_max = max - left - line;
        let icon = match self.lead.0 {
            Lead::Icon(_) => 13.0,
            Lead::Clipboard => 15.0,
        };
        let count = self.count.map(|c| {
            let g = COUNT.one_line(&ctx, c, l.accent_2, 80.0);
            let w = (g.size().x + 14.0).max(18.0);
            (g, w)
        });
        let trail = self
            .trail
            .as_ref()
            .map(|r| r.style.one_line(&ctx, r.text, r.color, inner_max / 2.0));
        let gap = head.gap;
        let m = head.margin();
        let fixed = m.leftf()
            + m.rightf()
            + icon
            + gap
            + gap
            + CHEVRON
            + count.as_ref().map_or(0.0, |c| c.1 + gap)
            + trail.as_ref().map_or(0.0, |t| t.size().x + gap);
        let text = runs_line(&ctx, &self.head, (inner_max - fixed).max(40.0));
        // The body keeps its say in the width while it is folded away (`max-height: 0`).
        let width = (fixed + text.size().x)
            .max(self.body_width)
            .min(inner_max)
            .ceil();
        // `.thoughts-count`: one line of 10.5px mono, 1px above and below it.
        let count_h = count.as_ref().map_or(0.0, |_| COUNT_H);
        let head_h = m.topf()
            + m.bottomf()
            + icon
                .max(CHEVRON)
                .max(head.text.line_px())
                .max(text.size().y)
                .max(count_h);

        let bg = ui.painter().add(Shape::Noop);
        let top = ui.cursor().min;
        let inner = Rect::from_min_size(top + vec2(left, line), vec2(width, head_h));
        let r = ui.interact(inner, self.id, Sense::click());
        r.widget_info(|| WidgetInfo::labeled(Role::DisclosureTriangle, true, self.name));
        ctx.accesskit_node_builder(self.id, |n| n.set_expanded(open == Open::Yes));
        // The shape under the head is added once the height is known: keep its place.
        let over = ui.painter().add(Shape::Noop);

        let p = ui.painter().clone();
        let mid = inner.center().y;
        let mut x = inner.left() + m.leftf();
        let at = Rect::from_center_size(pos2(x + icon / 2.0, mid), Vec2::splat(icon));
        match self.lead.0 {
            Lead::Icon(name) => paint_icon(&p, at, name, self.lead.1),
            Lead::Clipboard => {
                crate::paint::paint_svg_glow(&p, at, CLIPBOARD, 2.0, self.lead.1);
                paint_svg(&p, at, CLIPBOARD, self.lead.1);
            }
        }
        x += icon + gap;
        p.galley(pos2(x, mid - text.size().y / 2.0), text, l.txt_2);
        let mut right = inner.right() - m.rightf() - CHEVRON;
        let square = Rect::from_center_size(pos2(right + CHEVRON / 2.0, mid), Vec2::splat(CHEVRON));
        chevron(&p, square, turned(&ctx, self.id, open), l.txt_4);
        if let Some(t) = trail {
            right -= gap + t.size().x;
            p.galley(pos2(right, mid - t.size().y / 2.0), t, l.txt_3);
        }
        if let Some((g, w)) = count {
            right -= gap + w;
            let pill = Rect::from_center_size(pos2(right + w / 2.0, mid), vec2(w, COUNT_H));
            p.rect_filled(pill, 999.0, l.accent_dim);
            p.galley(pill.center() - g.size() / 2.0, g, l.accent_2);
        }

        let mut bottom = inner.bottom();
        if open == Open::Yes {
            let room = Rect::from_min_size(
                inner.left_bottom(),
                vec2(width, self.max_height.min(100_000.0)),
            );
            let shown = ui.scope_builder(UiBuilder::new().max_rect(room), |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                ScrollArea::vertical()
                    .id_salt(self.id.with("body"))
                    .max_height(self.max_height)
                    .min_scrolled_height(0.0)
                    .auto_shrink([false, true])
                    .stick_to_bottom(self.follow)
                    .show(ui, |ui| {
                        ui.set_width(width);
                        body(ui);
                    });
            });
            bottom = shown.response.rect.bottom().max(bottom);
        }
        let outer = Rect::from_min_max(top, pos2(inner.right() + line, bottom + line));
        let mut shapes = vec![part.rest.shape(&p, outer, 1.0)];
        if let Some(edge) = self.edge {
            shapes = vec![edge_shape(&p, outer, &part.rest, (2.0, edge))];
        }
        p.set(bg, Shape::Vec(shapes));
        if r.hovered() {
            let corner = crate::paint::to_u8(part.rest.radius - 1.0);
            let bottom = if open == Open::Yes { 0 } else { corner };
            let round = CornerRadius {
                nw: corner,
                ne: corner,
                sw: bottom,
                se: bottom,
            };
            p.set(over, Shape::rect_filled(inner, round, l.bg_2));
        }
        if r.has_focus() {
            box_shadows(&p, outer, part.rest.radius, l.ring.iter());
        }
        // The column goes on under the window.
        ui.allocate_rect(outer, Sense::hover());
        r.on_hover_cursor(CursorIcon::PointingHand).clicked()
    }
}

const COUNT_H: f32 = 15.0;
/// `.thoughts-count`: 10.5px, 600, mono (it inherits the head's font).
const COUNT: TypeStyle = MICRO.weight(600.0).spacing(0.0).mono();

/// `face`'s box with a `border-left` of its own color and `width`, which runs into the two left corners
/// up to where CSS hands them over to the other borders.
pub(crate) fn edge_shape(
    painter: &Painter,
    rect: Rect,
    face: &Face,
    (width, color): (f32, Color32),
) -> Shape {
    const STEPS: u8 = 8;
    let r = face.radius.min(rect.height() / 2.0);
    let mid = (r - width / 2.0).max(0.0);
    let turn = std::f32::consts::FRAC_PI_4;
    let mut path = Vec::with_capacity(usize::from(STEPS) * 2 + 2);
    let mut arc = |center: egui::Pos2, from: f32, to: f32| {
        for i in 0..=STEPS {
            let a = from + (to - from) * f32::from(i) / f32::from(STEPS);
            path.push(center + vec2(a.cos(), a.sin()) * mid);
        }
    };
    let left = std::f32::consts::PI;
    arc(rect.left_top() + Vec2::splat(r), left + turn, left);
    arc(rect.left_bottom() + vec2(r, -r), left, left - turn);
    Shape::Vec(vec![
        face.shape(painter, rect, 1.0),
        Shape::line(path, Stroke::new(width, color)),
    ])
}

/// A framed box of `part` around what `add` draws, with an optional colored left edge of 2 px; its
/// width is what `add` takes, up to the room there is.
pub fn boxed<R>(
    ui: &mut Ui,
    part: &Part,
    edge: Option<Color32>,
    add: impl FnOnce(&mut Ui) -> R,
) -> R {
    let mut margin = part.margin();
    if edge.is_some() {
        margin.left += 1;
    }
    let bg = ui.painter().add(Shape::Noop);
    let r = egui::Frame::new().inner_margin(margin).show(ui, |ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        add(ui)
    });
    let p = ui.painter();
    let rect = r.response.rect;
    let shape = match edge {
        Some(c) => edge_shape(p, rect, &part.rest, (2.0, c)),
        None => part.rest.shape(p, rect, 1.0),
    };
    p.set(bg, shape);
    r.inner
}
