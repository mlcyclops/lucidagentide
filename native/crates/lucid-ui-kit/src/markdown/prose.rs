// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A reply as the conversation shows it (`.msg .text`): 16px at 1.68 in a 72ch column, CSS margins and
//! their collapsing, bold lead-ins, accent list marks, framed code and tables.
//!
//! Each paragraph is one text run, so it wraps, selects and is read out as one; links on it are nodes of
//! their own.

use std::ops::Range;
use std::sync::Arc;

use egui::text::{LayoutJob, TextWrapping};
use egui::text_selection::LabelSelectionState;
use egui::{
    Align as EAlign, Color32, Context, CursorIcon, Galley, Id, Pos2, Rect, Role, ScrollArea, Sense,
    Stroke, StrokeKind, Ui, UiBuilder, Vec2, WidgetInfo, pos2, vec2,
};

use super::{Block, CodeView, Doc, MAX_RENDER_DEPTH, Span, SpanKind, Table, js_trim};
use crate::fonts::{MONO_EM, SANS_EM};
use crate::look::{Look, look};
use crate::paint::{Gradient, GradientShape, alpha, fill_rect, hairline, mix, paint_icon};
use crate::parts::thread::edge_shape;
use crate::parts::{Chosen, paint_part};
use crate::type_scale::TypeStyle;
use crate::widgets::tooltip;

/// `.msg .text`.
pub const PROSE: TypeStyle = TypeStyle::new(16.0).line(1.68).spacing(0.07);
/// `.msg .text p, ul, ol, blockquote { max-width: 72ch }`: Inter's "0" is 0.6365em wide.
const MEASURE: f32 = 72.0 * 0.6365 * 16.0;
/// `.msg .text ul { padding-left: 24px }` and `li { padding-left: 2px }`.
const INDENT: f32 = 26.0;
const LI_PAD: f32 = 2.0;
/// `.msg .text table`.
const TABLE: TypeStyle = TypeStyle::new(13.5).line(1.68).spacing(0.07);
const CELL_PAD: Vec2 = vec2(12.0, 7.0);

/// What was pressed in a reply this frame.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ProseOutput {
    /// A link's sanitized target. Nothing is opened here: the caller routes it.
    pub link: Option<String>,
    /// The code block whose "View in IDE" was pressed.
    pub code: Option<CodeView>,
}

/// Whether the first block's top margin and the last one's bottom margin show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "a yes or no with a name")]
pub enum Ends {
    /// Dropped (`.stream > :first-child { margin-top: 0 }`).
    Trim,
    /// Kept inside the block (a flex item or a clipped box).
    Keep,
}

/// Where [`hovered_code`] keeps the block under the pointer, with the pass that saw it there.
fn hovered_code_id() -> Id {
    Id::unique("lucid-prose-hovered-code")
}

/// The text of the code block the pointer was over in this pass (the "Copy code block" of the
/// thread's right-click menu).
#[must_use]
pub fn hovered_code(ctx: &Context) -> Option<String> {
    let pass = ctx.cumulative_pass_nr();
    let (seen, code) = ctx.data(|d| d.get_temp::<(u64, Arc<Galley>)>(hovered_code_id()))?;
    (seen == pass).then(|| code.text().to_owned())
}

/// Draws a parsed reply in the conversation's type.
pub fn prose(ui: &mut Ui, doc: &Doc, ends: Ends) -> ProseOutput {
    draw(ui, doc, ends, &THREAD)
}

/// Draws a parsed reply as an agent's card in the Fleet does (`.fleet-md`): 12px at 1.5 over the whole
/// width, with the browser's own margins for everything `.fleet-md` leaves alone.
pub fn prose_lane(ui: &mut Ui, doc: &Doc) -> ProseOutput {
    draw(ui, doc, Ends::Keep, &LANE)
}

/// What differs between the places a reply is drawn in.
struct Scale {
    /// The running text.
    text: TypeStyle,
    /// The widest a line gets.
    measure: f32,
    /// Bottom margin of a paragraph, and of what the CSS gives no own.
    after: f32,
    /// Margins of a list, and from its left edge to its text.
    list: (f32, f32),
    indent: f32,
    /// Between two items of a list.
    item: f32,
    /// List marks in the lighter accent; the text's own color otherwise.
    marks: bool,
    /// Sizes of a heading by level, its weight, and whether it takes the thread's own look.
    heading: [f32; 4],
    /// A table's text and the room in its cells.
    table: TypeStyle,
    cell: Vec2,
    /// The least a table's text column gets (`min-width: 9ch`).
    column: f32,
    /// Code in the thread's boxes, quotes beside its bar. Without them code is mono text and a quote
    /// stands in by the browser's 40px.
    framed: bool,
}

const THREAD: Scale = Scale {
    text: PROSE,
    measure: MEASURE,
    after: 12.0,
    list: (4.0, 12.0),
    indent: INDENT,
    item: 4.0,
    marks: true,
    heading: [1.42, 1.24, 1.09, 1.0],
    table: TABLE,
    cell: CELL_PAD,
    column: 0.0,
    framed: true,
};

const LANE: Scale = Scale {
    text: TypeStyle::new(12.0).line(1.5),
    measure: f32::INFINITY,
    after: 4.0,
    list: (12.0, 12.0),
    indent: 40.0,
    item: 0.0,
    marks: false,
    heading: [2.0, 1.5, 1.17, 1.0],
    table: TypeStyle::new(12.0).line(1.5),
    cell: vec2(9.0, 4.0),
    column: 9.0 * 0.6365 * 12.0,
    framed: false,
};

fn draw(ui: &mut Ui, doc: &Doc, ends: Ends, scale: &'static Scale) -> ProseOutput {
    let mut out = ProseOutput::default();
    let salt = ui.next_auto_id().with("lucid-prose");
    let l = look(ui.ctx());
    let width = ui.available_width();
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        let mut flow = Flow {
            l,
            out: &mut out,
            s: scale,
            measure: scale.measure.min(width),
            color: l.txt,
            slant: Slant::Upright,
        };
        let lead = (ends == Ends::Keep).then_some(0.0);
        let rest = flow.blocks(ui, &doc.blocks, salt, 0, lead);
        if ends == Ends::Keep {
            ui.add_space(rest);
        }
    });
    out
}

/// Whether a text stands or leans (a quote).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Slant {
    Upright,
    Italic,
}

struct Flow<'a> {
    l: &'static Look,
    s: &'static Scale,
    out: &'a mut ProseOutput,
    /// The widest a line of text gets, from the column's left edge.
    measure: f32,
    color: Color32,
    slant: Slant,
}

/// `(margin-top, margin-bottom)`.
fn margins(s: &Scale, b: &Block) -> (f32, f32) {
    if !s.framed {
        // The browser's own: `1em` around lists and code, `.67em` to `1.33em` of a heading's size.
        let em = s.text.size;
        return match b {
            Block::Heading { level, .. } => {
                let i = usize::from(*level).clamp(1, 4) - 1;
                let m = [0.67, 0.83, 1.0, 1.33][i] * em * s.heading[i];
                (m, m)
            }
            Block::Paragraph(_) => (0.0, s.after),
            Block::Table(_) => (2.0, 6.0),
            Block::Rule => (6.0, 6.0),
            _ => s.list,
        };
    }
    match b {
        Block::Heading { .. } => (20.0, 9.0),
        Block::Code { .. } => (0.0, 14.0),
        Block::Rule => (18.0, 18.0),
        // `li { margin: 4px 0 }`: the first one's top margin reaches out through the list's.
        Block::List { .. } => (4.0, 12.0),
        _ => (0.0, 12.0),
    }
}

impl Flow<'_> {
    /// Draws `bs` with collapsed margins and returns the bottom margin still owed. `lead` is the margin
    /// owed above, `None` where the first block's own top margin is dropped.
    fn blocks(&mut self, ui: &mut Ui, bs: &[Block], id: Id, depth: u32, lead: Option<f32>) -> f32 {
        if depth >= MAX_RENDER_DEPTH {
            ui.label(super::plain_text(bs));
            return 0.0;
        }
        let mut owed = lead;
        for (i, b) in bs.iter().enumerate() {
            let (top, bottom) = margins(self.s, b);
            match owed {
                Some(owed) => ui.add_space(owed.max(top)),
                None if matches!(b, Block::List { .. }) => ui.add_space(top),
                None => {}
            }
            let inner = self.block(ui, b, id.with(i), depth);
            owed = Some(bottom.max(inner));
        }
        owed.unwrap_or(0.0)
    }

    /// A quote as the browser sets it: in by the list indent on both sides.
    fn indented(&mut self, ui: &mut Ui, inner: &[Block], id: Id, depth: u32) -> f32 {
        let all = ui.available_rect_before_wrap();
        let side = self.s.indent.min(all.width() / 4.0);
        let room = all.shrink2(vec2(side, 0.0));
        let measure = self.measure;
        self.measure = room.width();
        let mut rest = 0.0;
        ui.scope_builder(UiBuilder::new().max_rect(room), |ui| {
            rest = self.blocks(ui, inner, id, depth + 1, None);
        });
        self.measure = measure;
        rest
    }

    /// Draws one block; returns the margin its last child leaves past it.
    fn block(&mut self, ui: &mut Ui, b: &Block, id: Id, depth: u32) -> f32 {
        let l = self.l;
        match b {
            Block::Paragraph(spans) => self.paragraph(ui, spans, id),
            Block::Heading { level, spans } if !self.s.framed => {
                let i = usize::from(*level).clamp(1, 4) - 1;
                let size = self.s.text.size * self.s.heading[i];
                let style = TypeStyle::new(size).line(1.5).weight(700.0);
                self.line(ui, spans, style, self.color, ui.available_width(), id);
            }
            Block::Heading { level, spans } => {
                let (color, spacing) = match level {
                    1..=3 => (l.txt, -0.01),
                    _ => (l.txt_2, 0.01),
                };
                let size = 16.0 * self.s.heading[usize::from(*level).clamp(1, 4) - 1];
                let style = TypeStyle::new(size)
                    .line(1.3)
                    .weight(660.0)
                    .spacing(size * spacing);
                let color = if self.color == l.txt {
                    color
                } else {
                    self.color
                };
                self.line(ui, spans, style, color, ui.available_width(), id);
                if *level == 1 {
                    ui.add_space(6.0);
                    let (r, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
                    hairline(ui.painter(), r, l.line_soft);
                }
            }
            Block::Code { text, .. } if !self.s.framed => {
                let style = self.s.text.mono();
                let body = text.trim_end_matches('\n');
                let g = style.wrapped(ui.ctx(), body, self.color, f32::INFINITY);
                ScrollArea::horizontal()
                    .id_salt(id)
                    .auto_shrink([false, true])
                    .show(ui, |ui| ui.add(egui::Label::new(g).extend()));
            }
            Block::Code { lang, text } => self.code(ui, lang, text, id),
            Block::List {
                start,
                items,
                loose,
            } => return self.list(ui, (*start, items, *loose), id, depth),
            Block::Quote(inner) if !self.s.framed => return self.indented(ui, inner, id, depth),
            Block::Quote(inner) => {
                let edge = mix(l.accent, 0.6, l.line_strong);
                let all = ui.available_rect_before_wrap();
                let room = Rect::from_min_max(all.min + vec2(18.0, 6.0), all.max);
                let (color, slant, measure) = (self.color, self.slant, self.measure);
                (self.color, self.slant) = (l.txt_2, Slant::Italic);
                self.measure = (measure - 18.0).max(40.0);
                let r = ui.scope_builder(UiBuilder::new().max_rect(room), |ui| {
                    self.blocks(ui, inner, id, depth + 1, Some(0.0));
                });
                (self.color, self.slant, self.measure) = (color, slant, measure);
                let bottom = r.response.rect.bottom() + 6.0;
                let bar = Rect::from_min_max(all.min, pos2(all.left() + 3.0, bottom));
                ui.painter().rect_filled(bar, 0.0, edge);
                ui.add_space(6.0);
            }
            Block::Table(t) => self.table(ui, t, id),
            Block::Rule => {
                let (r, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
                if !self.s.framed {
                    hairline(ui.painter(), r, l.line_strong);
                    return 0.0;
                }
                let line = Gradient {
                    shape: GradientShape::Linear { deg: 90.0 },
                    stops: vec![
                        (0.0, Color32::TRANSPARENT),
                        (0.18, l.line_strong),
                        (0.82, l.line_strong),
                        (1.0, Color32::TRANSPARENT),
                    ],
                };
                let ppp = ui.ctx().pixels_per_point();
                let top = (r.top() * ppp).round() / ppp;
                let r = Rect::from_min_size(pos2(r.left(), top), vec2(r.width(), 1.0 / ppp));
                fill_rect(ui.painter(), r, 0.0, &line.into());
            }
            Block::Html(h) => {
                let style = self.s.text.mono();
                let g = style.wrapped(ui.ctx(), h.trim_end(), self.color, self.measure);
                ui.add(egui::Label::new(g));
            }
        }
        0.0
    }

    fn paragraph(&mut self, ui: &mut Ui, spans: &[Span], id: Id) {
        if let [
            s @ Span {
                kind: SpanKind::Math { display: true },
                ..
            },
        ] = spans
        {
            let mut s = s.clone();
            s.kind = SpanKind::Math { display: false };
            let style = TypeStyle {
                size: self.s.text.size * 1.15,
                ..self.s.text
            };
            let measure = self.measure;
            let line = layout(
                ui.ctx(),
                (self.l, self.s),
                &[s],
                style,
                self.color,
                Slant::Upright,
                measure,
            );
            let left = ((measure - line.galley.size().x) / 2.0).max(0.0);
            ui.horizontal(|ui| {
                ui.add_space(left);
                self.put(ui, &line, id);
            });
            return;
        }
        // Task boxes only exist in documents (`parse_document`), which `show` draws.
        self.line(ui, spans, self.s.text, self.color, self.measure, id);
    }

    fn line(
        &mut self,
        ui: &mut Ui,
        spans: &[Span],
        style: TypeStyle,
        color: Color32,
        width: f32,
        id: Id,
    ) {
        let width = width.min(ui.available_width());
        let line = layout(
            ui.ctx(),
            (self.l, self.s),
            spans,
            style,
            color,
            self.slant,
            width,
        );
        self.put(ui, &line, id);
    }

    /// Paints a laid-out line with its code boxes and links.
    fn put(&mut self, ui: &mut Ui, line: &Line, id: Id) {
        let g = &line.galley;
        let sense = if ui.input(egui::InputState::any_touches) {
            Sense::click()
        } else {
            Sense::click_and_drag()
        } - Sense::FOCUSABLE;
        let (rect, r) = ui.allocate_exact_size(g.size(), sense);
        // A text that is one link is read out as the link alone.
        let chars = g.text().chars().count();
        if !line.links.iter().any(|(at, _)| at.len() == chars) {
            r.widget_info(|| WidgetInfo::labeled(Role::Label, true, g.text()));
        }
        for (i, (at, url)) in line.links.iter().enumerate() {
            self.link(ui, rect.min, line, (at, url), id.with(("link", i)));
        }
        // egui drops a selection as soon as the line with one of its ends is not handed to it, and copies only
        // the lines that are.
        let selecting = || {
            ui.ctx()
                .plugin::<LabelSelectionState>()
                .lock()
                .has_selection()
        };
        if !ui.is_rect_visible(rect) && !selecting() {
            return;
        }
        let l = self.l;
        for at in &line.codes {
            let parts = pieces(g, at);
            let last = parts.len().saturating_sub(1);
            for (i, (x, y)) in parts.into_iter().enumerate() {
                let size = line.style.size * 0.86;
                let left = if i == 0 { 7.0 } else { 0.0 };
                let right = if i == last { 7.0 } else { 0.0 };
                let chip = Rect::from_min_max(
                    rect.min + vec2(x.min - left, y - MONO_EM.0 * size - 2.5),
                    rect.min + vec2(x.max + right, y + MONO_EM.1 * size + 2.5),
                );
                l.code_inline.rest.paint(ui.painter(), chip);
            }
        }
        LabelSelectionState::label_text_selection(
            ui,
            &r,
            rect.min,
            Arc::clone(g),
            l.txt,
            Stroke::NONE,
        );
    }

    fn link(
        &mut self,
        ui: &Ui,
        origin: Pos2,
        line: &Line,
        (at, url): (&Range<usize>, &str),
        id: Id,
    ) {
        let l = self.l;
        let g = &line.galley;
        let name: String = g
            .text()
            .chars()
            .skip(at.start)
            .take(at.end - at.start)
            .collect();
        let size = line.style.size;
        for (i, (x, y)) in pieces(g, at).into_iter().enumerate() {
            let below = y + SANS_EM.1 * size;
            let hit = Rect::from_min_max(
                origin + vec2(x.min, y - SANS_EM.0 * size),
                origin + vec2(x.max, below + 1.0),
            );
            let r = ui.interact(hit, id.with(i), Sense::click());
            if i == 0 {
                r.widget_info(|| WidgetInfo::labeled(Role::Link, true, &name));
            }
            let ink = link_ink(l, self.s);
            let ink = if !self.s.framed || r.hovered() || r.has_focus() {
                ink
            } else {
                alpha(ink, 0.38)
            };
            let under =
                Rect::from_min_size(hit.left_bottom() - vec2(0.0, 1.0), vec2(hit.width(), 1.0));
            ui.painter().rect_filled(under, 0.0, ink);
            let r = r
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(url);
            // `openAppLink` also takes the middle button (`auxclick`).
            if r.clicked() || r.middle_clicked() {
                self.out.link = Some(url.to_owned());
            }
        }
    }

    fn list(
        &mut self,
        ui: &mut Ui,
        (start, items, loose): (Option<u64>, &[Vec<Block>], bool),
        id: Id,
        depth: u32,
    ) -> f32 {
        let l = self.l;
        let measure = self.measure;
        let indent = self.s.indent;
        let text = self.s.text;
        self.measure = (measure - indent).max(40.0);
        let line = text.line_px();
        let mut owed: Option<f32> = None;
        for (n, item) in (start.unwrap_or(1)..).zip(items) {
            if let Some(owed) = owed {
                ui.add_space(owed.max(self.s.item));
            }
            let all = ui.available_rect_before_wrap();
            let room = Rect::from_min_max(all.min + vec2(indent, 0.0), all.max);
            let mut rest = 0.0;
            ui.scope_builder(UiBuilder::new().max_rect(room), |ui| {
                ui.set_min_height(line);
                rest = if loose {
                    self.blocks(ui, item, id.with(n), depth + 1, None)
                } else {
                    self.tight(ui, item, id.with(n), depth + 1)
                };
            });
            owed = Some(rest.max(self.s.item));
            let p = ui.painter();
            let base = all.top() + line / 2.0 + (SANS_EM.0 - SANS_EM.1) / 2.0 * text.size;
            let ink = if self.s.marks { l.accent_2 } else { self.color };
            let k = text.size / PROSE.size;
            if start.is_some() {
                let mark = text
                    .tabular()
                    .one_line(ui.ctx(), &format!("{n}."), ink, indent * 2.0);
                let space = 4.5 * k;
                let at = pos2(room.left() - LI_PAD - space - mark.size().x, all.top());
                p.galley(at, mark, ink);
            } else {
                // Chromium's disc: 6px, its middle a third of the ascent above the baseline.
                let c = pos2(room.left() - 15.8 * k, base - 5.0 * k);
                match depth {
                    0 => p.circle_filled(c, 3.0 * k, ink),
                    1 => p.circle_stroke(c, 2.6 * k, Stroke::new(1.0, ink)),
                    _ => p.rect_filled(Rect::from_center_size(c, Vec2::splat(5.0 * k)), 0.0, ink),
                };
            }
        }
        self.measure = measure;
        owed.unwrap_or(0.0)
    }

    /// A tight item: its text has no paragraph around it, so no margin either.
    fn tight(&mut self, ui: &mut Ui, item: &[Block], id: Id, depth: u32) -> f32 {
        let mut owed = 0.0_f32;
        for (i, b) in item.iter().enumerate() {
            let text = matches!(b, Block::Paragraph(_));
            let (top, bottom) = if text { (0.0, 0.0) } else { margins(self.s, b) };
            if i > 0 {
                ui.add_space(owed.max(top));
            }
            let inner = self.block(ui, b, id.with(i), depth);
            owed = bottom.max(inner);
        }
        owed
    }

    /// `pre`, with Copy and View in IDE while the pointer or the focus is in it.
    #[expect(
        clippy::many_single_char_names,
        clippy::too_many_lines,
        reason = "one box drawn top to bottom; x, y, w, h and l are its own names"
    )]
    fn code(&mut self, ui: &mut Ui, lang: &str, text: &str, id: Id) {
        const EDGE: f32 = 3.0;
        const CODE: TypeStyle = TypeStyle::new(13.0).line(1.65).spacing(0.07).mono();
        let l = self.l;
        let part = &l.code_block;
        let body = text.trim_end_matches('\n');
        let g = CODE.wrapped(ui.ctx(), body, l.txt_code, f32::INFINITY);
        let pad = vec2(16.0, 14.0);
        let ide = &l.code_ide;
        let label = ide
            .text
            .one_line(ui.ctx(), "View in IDE", l.txt_3, f32::INFINITY);
        let m = ide.margin();
        let size = vec2(
            m.leftf() + 12.0 + ide.gap + label.size().x + m.rightf(),
            ide.outer_height(label.size().y),
        );
        let mut height = g.size().y + 2.0 * pad.y + 2.0;
        // A block of one or two lines has no room for both buttons at the right edge: they stand side
        // by side, and code that would reach under them starts below.
        let short = height - 9.0 - size.y < 9.0 + 26.0 + 4.0;
        let buttons = 9.0 + 26.0 + 6.0 + size.x;
        let under = short && EDGE + pad.x + g.size().x + buttons > ui.available_width();
        let strip = if under {
            9.0 + size.y.max(26.0) + 2.0 - pad.y
        } else {
            0.0
        };
        height += strip;
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        let hot = ui.rect_contains_pointer(rect);
        if hot {
            let seen = (ui.ctx().cumulative_pass_nr(), Arc::clone(&g));
            ui.data_mut(|d| d.insert_temp(hovered_code_id(), seen));
        }
        let share = if hot { 0.72 } else { 0.58 };
        let edge = mix(l.accent, share, l.line_strong);
        let p = ui.painter();
        p.add(edge_shape(p, rect, &part.rest, (EDGE, edge)));
        let inside = Rect::from_min_max(rect.min + vec2(EDGE, 1.0), rect.max - Vec2::splat(1.0));
        ui.scope_builder(UiBuilder::new().max_rect(inside), |ui| {
            ScrollArea::horizontal()
                .id_salt(id)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let size = g.size() + 2.0 * pad + vec2(0.0, strip);
                    let size = vec2(size.x.max(inside.width()), size.y);
                    let (r, _) = ui.allocate_exact_size(size, Sense::hover());
                    let at = Rect::from_min_size(r.min + pad + vec2(0.0, strip), g.size());
                    ui.put(at, egui::Label::new(Arc::clone(&g)).extend());
                });
        });
        if js_trim(text).is_empty() {
            return;
        }
        let copy = Rect::from_min_size(
            pos2(rect.right() - 9.0 - 26.0, rect.top() + 9.0),
            Vec2::splat(26.0),
        );
        let mut corner = rect.max - Vec2::splat(9.0);
        if short {
            corner = pos2(copy.left() - 6.0, copy.center().y + size.y / 2.0);
        }
        let view = Rect::from_min_max(corner - size, corner);
        let (copy_r, view_r) = (
            ui.interact(copy, id.with("copy"), Sense::click()),
            ui.interact(view, id.with("ide"), Sense::click()),
        );
        copy_r.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Copy code"));
        view_r.widget_info(|| WidgetInfo::labeled(Role::Button, true, "View in IDE"));
        if hot || copy_r.has_focus() || view_r.has_focus() {
            let done = id.with("copied");
            let now = ui.input(|i| i.time);
            let ok = ui
                .data(|d| d.get_temp::<f64>(done))
                .is_some_and(|t| now - t < 1.2);
            let painted = paint_part(ui, copy, &copy_r, &l.code_copy, Chosen::No);
            let glyph = Rect::from_center_size(copy.center(), Vec2::splat(12.0));
            if ok {
                paint_icon(&painted.painter, glyph, "check", l.green);
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(200));
            } else {
                paint_icon(&painted.painter, glyph, "copy", painted.text);
            }
            let painted = paint_part(ui, view, &view_r, ide, Chosen::No);
            let mid = view.center().y;
            let x = view.left() + m.leftf();
            let glyph = Rect::from_center_size(pos2(x + 6.0, mid), Vec2::splat(12.0));
            paint_icon(&painted.painter, glyph, "layout", painted.text);
            painted.painter.galley_with_override_text_color(
                pos2(x + 12.0 + ide.gap, mid - label.size().y / 2.0),
                label,
                painted.text,
            );
        }
        if tooltip(
            copy_r.on_hover_cursor(CursorIcon::PointingHand),
            "Copy code",
        )
        .clicked()
        {
            ui.ctx().copy_text(text.to_owned());
            let now = ui.input(|i| i.time);
            ui.data_mut(|d| d.insert_temp(id.with("copied"), now));
        }
        if view_r.on_hover_cursor(CursorIcon::PointingHand).clicked() {
            self.out.code = Some(CodeView {
                lang: lang.to_owned(),
                text: text.to_owned(),
            });
        }
    }

    /// A table: content-sized columns that give way by their words, in a frame as wide as the column.
    #[expect(
        clippy::many_single_char_names,
        clippy::too_many_lines,
        reason = "one box drawn top to bottom; x, y, w, h and l are its own names"
    )]
    fn table(&mut self, ui: &mut Ui, t: &Table, id: Id) {
        let l = self.l;
        let ctx = ui.ctx().clone();
        let (table, cell, column) = (self.s.table, self.s.cell, self.s.column);
        let columns = t.head.len();
        if columns == 0 {
            return;
        }
        let none: &[Span] = &[];
        let rows: Vec<&[Vec<Span>]> = std::iter::once(&t.head[..])
            .chain(t.rows.iter().map(|r| &r[..]))
            .collect();
        let styled = |head: bool| {
            if head {
                (table.weight(650.0), l.txt)
            } else {
                (table, l.txt_2)
            }
        };
        let fit = |spans: &[Span], head: bool, width: f32| {
            let (style, color) = styled(head);
            layout(
                &ctx,
                (l, self.s),
                spans,
                style,
                color,
                Slant::Upright,
                width,
            )
        };
        let mut most = vec![0.0_f32; columns];
        let mut least = vec![0.0_f32; columns];
        for (r, row) in rows.iter().enumerate() {
            for c in 0..columns {
                let spans = row.get(c).map_or(none, |s| &s[..]);
                let natural = fit(spans, r == 0, f32::INFINITY);
                let w = natural.galley.size().x + natural.tail;
                most[c] = most[c].max(w);
                let fixed = t.compact.get(c).copied().unwrap_or(false);
                let word = if fixed {
                    w
                } else {
                    widest_word(&natural.galley).max(column)
                };
                least[c] = least[c].max(word);
            }
        }
        let pads = cell.x * 2.0;
        let span_of = |w: &[f32]| w.iter().map(|x| x + pads).sum::<f32>();
        let inner = ui.available_width() - 2.0;
        let widths: Vec<f32> = if span_of(&most) <= inner {
            most.iter().map(|w| w.ceil()).collect()
        } else if span_of(&least) >= inner {
            least
        } else {
            let spare = inner - span_of(&least);
            let want: f32 = most.iter().zip(&least).map(|(a, b)| a - b).sum();
            most.iter()
                .zip(&least)
                .map(|(a, b)| (b + spare * (a - b) / want.max(1.0)).floor())
                .collect()
        };
        let total = span_of(&widths);
        let drawn_rows: Vec<Vec<Line>> = rows
            .iter()
            .enumerate()
            .map(|(r, row)| {
                (0..columns)
                    .map(|c| {
                        let spans = row.get(c).map_or(none, |s| &s[..]);
                        fit(spans, r == 0, widths[c] + 0.5)
                    })
                    .collect()
            })
            .collect();
        let final_row = drawn_rows.len().saturating_sub(1);
        let heights: Vec<f32> = drawn_rows
            .iter()
            .enumerate()
            .map(|(r, row)| {
                let text = row
                    .iter()
                    .map(|c| c.galley.size().y)
                    .fold(table.line_px(), f32::max);
                let line = if r == final_row { 0.0 } else { 1.0 };
                text + 2.0 * cell.y + line
            })
            .collect();
        let height = heights.iter().sum::<f32>();
        let (rect, _) =
            ui.allocate_exact_size(vec2(ui.available_width(), height + 2.0), Sense::hover());
        let inside = rect.shrink(1.0);
        ui.scope_builder(UiBuilder::new().max_rect(inside), |ui| {
            ScrollArea::horizontal()
                .id_salt(id)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let (area, _) = ui.allocate_exact_size(vec2(total, height), Sense::hover());
                    let mut y = area.top();
                    for (r, row) in drawn_rows.iter().enumerate() {
                        let h = heights[r];
                        let band = Rect::from_min_size(pos2(area.left(), y), vec2(total, h));
                        if r == 0 {
                            let corner = egui::CornerRadius {
                                nw: 8,
                                ne: if total >= inner - 1.0 { 8 } else { 0 },
                                ..egui::CornerRadius::ZERO
                            };
                            ui.painter().rect_filled(band, corner, l.bg_2);
                        }
                        if r != final_row {
                            let under = band.with_min_y(band.bottom() - 1.0);
                            let ink = if r == 0 { l.line } else { l.line_soft };
                            hairline(ui.painter(), under, ink);
                        }
                        let mut x = area.left();
                        for (c, line) in row.iter().enumerate() {
                            // `th, td { text-align: left }` wins over the column's own alignment.
                            let text_h = h - 2.0 * cell.y - if r == final_row { 0.0 } else { 1.0 };
                            let down = (text_h - line.galley.size().y) / 2.0;
                            let at = pos2(x + cell.x, y + cell.y + down);
                            let spot = Rect::from_min_size(at, line.galley.size());
                            ui.scope_builder(UiBuilder::new().max_rect(spot), |ui| {
                                self.put(ui, line, id.with((r, c)));
                            });
                            x += widths[c] + pads;
                        }
                        y += h;
                    }
                });
        });
        ui.painter()
            .rect_stroke(rect, 9.0, Stroke::new(1.0, l.line), StrokeKind::Inside);
    }
}

/// A link: the thread's cyan, or the browser's own color in the scheme.
fn link_ink(l: &Look, scale: &Scale) -> Color32 {
    match (scale.framed, l.dark) {
        (true, _) => l.cyan,
        (false, true) => Color32::from_rgb(0x9e, 0x9e, 0xff),
        (false, false) => Color32::from_rgb(0x00, 0x00, 0xee),
    }
}

/// Spans laid out as one text.
struct Line {
    galley: Arc<Galley>,
    style: TypeStyle,
    /// Character ranges of inline code.
    codes: Vec<Range<usize>>,
    /// Character ranges of links and their targets.
    links: Vec<(Range<usize>, String)>,
    /// Room the last code box takes past the text.
    tail: f32,
}

fn layout(
    ctx: &Context,
    (l, scale): (&Look, &Scale),
    spans: &[Span],
    style: TypeStyle,
    color: Color32,
    slant: Slant,
    width: f32,
) -> Line {
    let mut job = LayoutJob {
        wrap: TextWrapping::wrap_at_width(width),
        break_on_newline: true,
        ..LayoutJob::default()
    };
    let mut chars = 0;
    let (mut codes, mut links) = (Vec::new(), Vec::<(Range<usize>, String)>::new());
    let mut lead = 0.0;
    for s in spans {
        let mut text = match s.kind {
            SpanKind::Break => "\n".to_owned(),
            _ => s.text.clone(),
        };
        let mut code = s.kind == SpanKind::Code;
        let mut slanted = s.emphasis || slant == Slant::Italic;
        if matches!(s.kind, SpanKind::Math { .. }) {
            let font = style.format(ctx, color).font_id;
            match super::tex_to_unicode(&text) {
                Ok(u) if ctx.fonts_mut(|f| f.has_glyphs(&font, &u)) => {
                    text = u;
                    slanted = true;
                }
                _ => code = true,
            }
        }
        if text.is_empty() {
            continue;
        }
        let weight = if s.strong {
            style.weight.max(680.0)
        } else {
            style.weight
        };
        let boxed = code && scale.framed;
        let ink = if s.link.is_some() {
            link_ink(l, scale)
        } else if boxed {
            l.txt_2
        } else if s.strong && style.size >= PROSE.size {
            l.txt
        } else {
            color
        };
        let mut format = if code && !boxed {
            style.mono().weight(weight).format(ctx, ink)
        } else if code {
            let small = TypeStyle {
                size: style.size * 0.86,
                ..style
            };
            let mut f = small.mono().weight(weight).format(ctx, ink);
            // Its baseline sits on the line's: a box this much lower, held at the bottom.
            let up = |(a, d): (f32, f32), size: f32| (a - d) / 2.0 * size;
            let drop = up(SANS_EM, style.size) - up(MONO_EM, small.size);
            f.line_height = Some(style.line_px() - 2.0 * drop);
            f.valign = EAlign::Max;
            f
        } else {
            style.weight(weight).format(ctx, ink)
        };
        format.italics = slanted && !code;
        if s.strike {
            format.strikethrough = Stroke::new(1.0, ink);
        }
        let n = text.chars().count();
        let at = chars..chars + n;
        chars += n;
        if boxed {
            lead += 7.0;
            codes.push(at.clone());
        }
        if let Some(url) = &s.link {
            match links.last_mut() {
                Some((r, u)) if r.end == at.start && u == url => r.end = at.end,
                _ => links.push((at, url.clone())),
            }
        }
        job.append(&text, lead, format);
        lead = if boxed { 7.0 } else { 0.0 };
    }
    Line {
        galley: ctx.fonts_mut(|f| f.layout_job(job)),
        style,
        codes,
        links,
        tail: lead,
    }
}

/// Where the characters `at` are drawn: per row, their horizontal range and the baseline.
#[expect(
    clippy::many_single_char_names,
    reason = "one box drawn top to bottom; x, y, w, h and l are its own names"
)]
fn pieces(g: &Galley, at: &Range<usize>) -> Vec<(egui::Rangef, f32)> {
    let mut out = Vec::new();
    let mut n = 0;
    for row in &g.rows {
        let mut span: Option<(egui::Rangef, f32)> = None;
        for glyph in &row.glyphs {
            if at.contains(&n) {
                let x = row.pos.x + glyph.pos.x;
                let y = row.pos.y + glyph.pos.y;
                let end = x + glyph.advance_width;
                match &mut span {
                    Some((r, _)) => r.max = end,
                    None => span = Some((egui::Rangef::new(x, end), y)),
                }
            }
            n += 1;
        }
        n += usize::from(row.ends_with_newline);
        out.extend(span);
    }
    out
}

/// The widest run without a space: the least a column can be.
fn widest_word(g: &Galley) -> f32 {
    let mut widest = 0.0_f32;
    for row in &g.rows {
        let mut start: Option<f32> = None;
        for glyph in &row.glyphs {
            if glyph.chr.is_whitespace() {
                start = None;
            } else {
                let from = *start.get_or_insert(glyph.pos.x);
                widest = widest.max(glyph.pos.x + glyph.advance_width - from);
            }
        }
    }
    widest + 1.0
}

#[cfg(test)]
mod tests {
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    use super::*;
    use crate::markdown::parse;

    fn drawn(md: &'static str, width: f32) -> Harness<'static, ProseOutput> {
        let doc = parse(md);
        let mut h = Harness::builder()
            .with_size(vec2(width, 600.0))
            .build_ui_state(
                move |ui, out: &mut ProseOutput| {
                    crate::look::enable(ui.ctx());
                    let got = prose(ui, &doc, Ends::Trim);
                    if got != ProseOutput::default() {
                        *out = got;
                    }
                },
                ProseOutput::default(),
            );
        crate::fonts::install(&h.ctx);
        h.run_steps(3);
        h
    }

    #[test]
    fn margins_collapse_as_in_css() {
        let h = drawn("one\n\n- a\n- b\n\ntwo\n\n# head", 700.0);
        let top = |t: &str| h.get_by_label(t).rect().top();
        let line = 16.0 * 1.68;
        let near = |a: f32, b: f32| assert!((a - b).abs() < 1.0, "{a} against {b}");
        // p to ul: 12; li to li: 4; ul to p: 12; p to h1: 20.
        near(top("a") - top("one"), line + 12.0);
        near(top("b") - top("a"), line + 4.0);
        near(top("two") - top("b"), line + 12.0);
        near(top("head") - top("two"), line + 20.0);
    }

    #[test]
    fn a_paragraph_is_one_label_and_its_link_a_node() {
        let mut h = drawn(
            "Read **the** `code` in [the docs](https://example.com/d) first.",
            700.0,
        );
        h.get_by_label("Read the code in the docs first.");
        h.get_by_label("the docs").click();
        h.run_steps(2);
        assert_eq!(h.state().link.as_deref(), Some("https://example.com/d"));
    }

    #[test]
    fn a_narrow_table_wraps_between_words_only() {
        let h = drawn(
            "| Change | Control |\n|---|---|\n| Session cookie rename | access enforcement |",
            220.0,
        );
        let cell = h.get_by_label("Session cookie rename").rect();
        assert!(cell.height() > 30.0, "wrapped");
        assert!(cell.width() > 45.0, "never narrower than a word");
    }

    #[test]
    fn a_short_blocks_buttons_leave_its_code_readable() {
        let h = drawn(
            "```html\n<!doctype html><title>From a code block</title><h1>Hello</h1>\n```",
            360.0,
        );
        let code = h
            .output()
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.job.text.starts_with("<!doctype") => {
                    Some(Rect::from_min_size(t.pos, t.galley.size()).intersect(s.clip_rect))
                }
                _ => None,
            })
            .expect("the code is drawn");
        for label in ["Copy code", "View in IDE"] {
            let button = h.get_by_label(label).rect();
            assert!(!button.intersects(code), "{label} {button:?} over {code:?}");
        }
    }

    #[test]
    fn code_offers_copy_and_the_ide() {
        let mut h = drawn("```rust\nfn main() {}\n```", 500.0);
        h.get_by_label("View in IDE").click();
        h.run_steps(2);
        let code = h.state().code.clone().expect("view pressed");
        assert_eq!(
            (code.lang.as_str(), code.text.as_str()),
            ("rust", "fn main() {}\n")
        );
    }
}
