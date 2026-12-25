// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the windows of a turn share: their mono text styles, their folded state and small rows.

use std::ops::Range;
use std::sync::Arc;

use egui::text::LayoutJob;
use egui::{
    Color32, Id, Label, Rect, Response, RichText, Role, ScrollArea, Sense, Ui, Vec2, WidgetInfo,
    pos2, vec2,
};
use lucid_ui_kit::look::{Part, look};
use lucid_ui_kit::paint::{alpha, hairline, paint_icon};
use lucid_ui_kit::parts::Button;
use lucid_ui_kit::parts::thread::{Open, Run, boxed, chevron, turned};
use lucid_ui_kit::type_scale::{self, TypeStyle};
use lucid_ui_kit::widgets::linediff::{DiffKind, PatchLineType, line_diff, patch_line_type};

use super::super::answer::ChipCode;
use crate::areas::ide::highlight::colorize;
use crate::areas::settings::form::clicked_once;
use lucid_ui_kit::widgets::tooltip;

/// `.thoughts-head`, `.subagent-head`: 12px mono in a button.
pub(in super::super) const HEAD: TypeStyle = type_scale::BUTTON_LARGE.weight(400.0).mono();
/// `.ts-row`: 12px mono at the message's line height.
pub(super) const ROW: TypeStyle = TypeStyle::new(12.0).line(1.68).spacing(0.07).mono();
/// `.hud`: 11px mono, one line.
pub(in super::super) const HUD: TypeStyle = TypeStyle::new(11.0).line(1.0).spacing(0.07).mono();
/// `.tc-code`, `.tinline-detail`.
const CODE: TypeStyle = TypeStyle::new(12.0).line(1.55).spacing(0.07).mono();

/// Whether the window `id` is open; `default` until someone presses its head.
pub(super) fn is_open(ui: &Ui, id: Id, default: Open) -> Open {
    ui.data(|d| d.get_temp::<bool>(id))
        .map_or(default, Open::from)
}

/// Remembers a press on the head of the window `id`.
pub(super) fn flip(ui: &Ui, id: Id, was: Open) {
    ui.data_mut(|d| d.insert_temp(id, was == Open::No));
}

/// Asks for the next frame of an animation in `rect`, unless it is scrolled out of sight.
pub(in super::super) fn animate(ui: &Ui, rect: Rect, ms: u64) {
    if ui.is_rect_visible(rect) {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(ms));
    }
}

/// A label of its own accessible name over a painted row.
pub(in super::super) fn named(r: &Response, role: Role, name: &str) {
    r.widget_info(|| WidgetInfo::labeled(role, true, name));
}

/// The natural width of `text` on one line.
pub(in super::super) fn text_width(ui: &Ui, style: TypeStyle, text: &str) -> f32 {
    text.lines()
        .map(|l| {
            style
                .one_line(ui.ctx(), l, Color32::WHITE, f32::INFINITY)
                .size()
                .x
        })
        .fold(0.0, f32::max)
}

/// One row of a window that folds a panel out: glyph, runs, state, chevron.
pub(super) struct FoldRow<'a> {
    pub(super) id: Id,
    pub(super) name: String,
    pub(super) icon: &'a str,
    /// The tool and what it does, [`GAP`] apart.
    pub(super) runs: Vec<Run<'a>>,
    pub(super) state: Option<RowState<'a>>,
    pub(super) indent: f32,
    pub(super) open: Open,
}

/// `.ts-state`.
#[derive(Clone, Copy)]
pub(super) enum RowState<'a> {
    /// Open, and how long it has run (empty until the second frame).
    Running(&'a str),
    /// Done, and how long it took.
    Done(&'a str),
    Failed,
    /// No report came.
    Unknown,
}

const PAD: Vec2 = vec2(11.0, 5.0);
const ICON: f32 = 13.0;
const GAP: f32 = 8.0;

impl FoldRow<'_> {
    /// The width the row wants.
    pub(super) fn width(&self, ui: &Ui) -> f32 {
        let text: f32 = self
            .runs
            .iter()
            .map(|r| text_width(ui, r.style, r.text) + GAP)
            .sum();
        let state = self.state.map_or(0.0, |s| state_width(ui, s) + GAP);
        PAD.x * 2.0 + self.indent + (ICON + GAP) * 2.0 - GAP + text + state + 1.0
    }

    /// Draws the row under a hairline; true when pressed.
    #[expect(
        clippy::many_single_char_names,
        reason = "one box drawn top to bottom; x, w, p, g and l are its own names"
    )]
    pub(super) fn show(&self, ui: &mut Ui) -> bool {
        let l = look(ui.ctx());
        let h = PAD.y * 2.0 + ROW.line_px();
        // The hairline is the row's own border: 1px more.
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), h + 1.0), Sense::hover());
        let r = ui.interact(rect, self.id, Sense::click());
        named(&r, Role::DisclosureTriangle, &self.name);
        ui.ctx()
            .accesskit_node_builder(self.id, |n| n.set_expanded(self.open == Open::Yes));
        let p = ui.painter();
        let line = rect.with_max_y(rect.top() + 1.0);
        hairline(p, line, l.line_soft);
        if r.hovered() || r.has_focus() {
            p.rect_filled(rect.with_min_y(line.bottom()), 0.0, l.line_soft);
        }
        let mid = rect.center().y + 0.5;
        let square = |x: f32| Rect::from_center_size(pos2(x + ICON / 2.0, mid), Vec2::splat(ICON));
        let mut x = rect.left() + PAD.x + self.indent;
        paint_icon(p, square(x), self.icon, l.txt_4);
        x += ICON + GAP;
        let mut right = rect.right() - PAD.x - ICON;
        let turn = turned(ui.ctx(), self.id, self.open);
        chevron(p, square(right), turn, l.txt_4);
        right -= GAP;
        if let Some(s) = self.state {
            right -= state_width(ui, s);
            paint_state(ui, pos2(right, mid), s);
            right -= GAP;
        }
        for run in &self.runs {
            let g = run
                .style
                .one_line(ui.ctx(), run.text, run.color, (right - x).max(0.0));
            let w = g.size().x;
            p.galley(pos2(x, mid - g.size().y / 2.0), g, run.color);
            x += w + GAP;
        }
        let r = r.on_hover_cursor(egui::CursorIcon::PointingHand);
        // app.ts `finish`: a call that never got its report says so.
        if matches!(self.state, Some(RowState::Unknown)) {
            return tooltip(r, "no result report").clicked();
        }
        r.clicked()
    }
}

const STATE: TypeStyle = type_scale::MICRO.mono();
/// The mark before a state's words, and its gap.
const MARK: f32 = 9.0;
const MARK_GAP: f32 = 4.0;

fn state_width(ui: &Ui, s: RowState<'_>) -> f32 {
    match s {
        RowState::Done(t) => MARK + MARK_GAP + text_width(ui, STATE, t),
        RowState::Running(t) if !t.is_empty() => MARK + MARK_GAP + text_width(ui, STATE, t),
        _ => 12.0,
    }
}

#[expect(
    clippy::many_single_char_names,
    reason = "one box drawn top to bottom; x, w, p, g and l are its own names"
)]
fn paint_state(ui: &Ui, left: egui::Pos2, s: RowState<'_>) {
    let l = look(ui.ctx());
    let at = Rect::from_center_size(pos2(left.x + MARK / 2.0, left.y), Vec2::splat(MARK));
    let p = ui.painter();
    match s {
        RowState::Running(ran) => {
            let t = if lucid_ui_kit::look::reduced_motion(ui.ctx()) {
                0.0
            } else {
                animate(ui, at, 40);
                ui.input(|i| i.time)
            };
            spinner(p, at, t, l.cyan);
            if !ran.is_empty() {
                let g = STATE.one_line(ui.ctx(), ran, l.txt_4, f32::INFINITY);
                let x = left.x + MARK + MARK_GAP;
                p.galley(pos2(x, left.y - g.size().y / 2.0), g, l.txt_4);
            }
        }
        RowState::Done(text) => {
            paint_icon(p, at.expand(1.5), "check", l.txt_4);
            let g = STATE.one_line(ui.ctx(), text, l.txt_4, f32::INFINITY);
            let x = left.x + MARK + MARK_GAP;
            p.galley(pos2(x, left.y - g.size().y / 2.0), g, l.txt_4);
        }
        RowState::Failed => paint_icon(p, at.expand(1.5), "close", l.txt_3),
        RowState::Unknown => {}
    }
}

/// `.ts-state[data-state=open]::before`: a ring with a bright quarter that turns once a second.
fn spinner(p: &egui::Painter, at: Rect, time: f64, color: Color32) {
    let r = at.width() / 2.0 - 0.75;
    p.circle_stroke(at.center(), r, egui::Stroke::new(1.5, alpha(color, 0.35)));
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "a turn's share, below 1"
    )]
    let from = (time / 0.9).fract() as f32 * std::f32::consts::TAU;
    let arc = (0..=8_u8)
        .map(|i| {
            let a = from + f32::from(i) / 8.0 * std::f32::consts::FRAC_PI_2;
            at.center() + vec2(a.cos(), a.sin()) * r
        })
        .collect::<Vec<_>>();
    p.add(egui::Shape::line(arc, egui::Stroke::new(1.5, color)));
}

/// A block of mono text that wraps, in the panel of a step or a chip.
pub(super) fn detail(ui: &mut Ui, text: &str) {
    let l = look(ui.ctx());
    padded(ui, vec2(12.0, 9.0), |ui| {
        CODE.label(ui, text, l.txt_2);
    });
}

/// `add` inside `pad`, over the full width.
pub(in super::super) fn padded<R>(ui: &mut Ui, pad: Vec2, add: impl FnOnce(&mut Ui) -> R) -> R {
    let all = ui.available_rect_before_wrap();
    let left = all.left() + pad.x;
    let room = Rect::from_min_max(
        pos2(left, all.top() + pad.y),
        pos2((all.right() - pad.x).max(left), all.bottom()),
    );
    let r = ui.scope_builder(egui::UiBuilder::new().max_rect(room), |ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        ui.set_min_width(room.width());
        add(ui)
    });
    ui.add_space(pad.y);
    // The right padding is part of the box around it.
    let end = pos2(all.right(), all.top());
    ui.expand_to_include_rect(Rect::from_min_max(all.min, end));
    r.inner
}

/// The code a call wrote or changed (`renderToolCode`): plain text, or lines marked added and removed.
pub(super) fn tool_code(ui: &mut Ui, id: Id, code: &ChipCode) {
    let l = look(ui.ctx());
    code_bar(ui, code);
    if code.patch.is_none()
        && let Some(content) = &code.content
    {
        let job = colorized(ui, id, code.path.as_deref().unwrap_or_default(), content);
        return code_body(ui, id, job);
    }
    let mut text = String::new();
    let mut marks: Vec<(Range<usize>, PatchLineType)> = Vec::new();
    let mut push = |sign: &str, line: &str, kind| {
        let from = text.len();
        text.push_str(sign);
        text.push_str(line);
        text.push('\n');
        marks.push((from..text.len(), kind));
    };
    if let Some(p) = &code.patch {
        for line in p.lines() {
            push("", line, patch_line_type(line));
        }
    } else {
        let (old, new) = (
            code.old_text.as_deref().unwrap_or_default(),
            code.new_text.as_deref().unwrap_or_default(),
        );
        for r in line_diff(old, new) {
            match r.kind {
                DiffKind::Add => push("+", r.text, PatchLineType::Add),
                DiffKind::Del => push("-", r.text, PatchLineType::Del),
                DiffKind::Ctx => push(" ", r.text, PatchLineType::Ctx),
            }
        }
    }
    let mut job = LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;
    for (at, kind) in marks {
        let (ink, ground) = match kind {
            PatchLineType::Add => (l.green_txt, alpha(l.green, 0.13)),
            PatchLineType::Del => (l.red_txt, alpha(l.red, 0.13)),
            PatchLineType::Meta => (l.txt_4, Color32::TRANSPARENT),
            PatchLineType::Ctx => (l.txt_2, Color32::TRANSPARENT),
        };
        let mut f = CODE.format(ui.ctx(), ink);
        f.background = ground;
        job.append(&text[at], 0.0, f);
    }
    code_body(ui, id, Arc::new(job));
}

fn code_body(ui: &mut Ui, id: Id, job: Arc<LayoutJob>) {
    ScrollArea::horizontal()
        .id_salt(id)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            padded(ui, vec2(12.0, 6.0), |ui| ui.add(Label::new(job).extend()));
        });
}

/// Where a press on "Open in editor" waits for the conversation's part to read it.
pub(in super::super) fn open_in_editor_id() -> Id {
    Id::unique("lucid-open-in-editor")
}

/// `.tc-bar`: the file's name and "Open in editor".
fn code_bar(ui: &mut Ui, code: &ChipCode) {
    let l = look(ui.ctx());
    let path = code.path.as_deref().unwrap_or_default();
    let name = match path.rsplit(['/', '\\']).next() {
        Some("") | None => "code",
        Some(n) => n,
    };
    padded(ui, vec2(10.0, 5.0), |ui| {
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let open = ui.add(
                    Button::new("Open in editor")
                        .icon("arrowRight")
                        .tip("Open in the editor for full context"),
                );
                if open.clicked() {
                    let what = (code.path.clone(), code.content.clone(), patch_of(code));
                    ui.data_mut(|d| d.insert_temp(open_in_editor_id(), what));
                    ui.ctx().request_repaint();
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(
                        Label::new(RichText::new(name).monospace().size(11.0).color(l.txt_3))
                            .truncate(),
                    );
                });
            });
        });
    });
    ui.add(egui::Separator::default().spacing(0.0));
}

/// The patch to fall back to in the editor; an old and new pair becomes one.
fn patch_of(code: &ChipCode) -> Option<String> {
    if code.patch.is_some() || code.content.is_some() {
        return code.patch.clone();
    }
    let old = code.old_text.as_deref()?;
    let new = code.new_text.as_deref().unwrap_or_default();
    let mut out = String::new();
    for r in line_diff(old, new) {
        out.push(match r.kind {
            DiffKind::Add => '+',
            DiffKind::Del => '-',
            DiffKind::Ctx => ' ',
        });
        out.push_str(r.text);
        out.push('\n');
    }
    Some(out)
}

/// Written content in the file's syntax colors (`colorizeCode`), colored once per text and theme.
fn colorized(ui: &Ui, id: Id, path: &str, content: &str) -> Arc<LayoutJob> {
    type Kept = ((usize, bool), Arc<LayoutJob>);
    let key = (content.len(), ui.visuals().dark_mode);
    let id = id.with("colorized");
    if let Some((k, job)) = ui.data(|d| d.get_temp::<Kept>(id))
        && k == key
    {
        return job;
    }
    let style = CODE.format(ui.ctx(), Color32::PLACEHOLDER);
    let text = content.strip_suffix('\n').unwrap_or(content);
    let mut job = colorize(path, ui.visuals(), text, &style.font_id);
    for s in &mut job.sections {
        s.format.line_height = style.line_height;
        s.format.extra_letter_spacing = style.extra_letter_spacing;
    }
    let job = Arc::new(job);
    ui.data_mut(|d| d.insert_temp::<Kept>(id, (key, Arc::clone(&job))));
    job
}

/// `.evt`: a glyph and what happened, in a box as wide as it needs; true when `dismiss` was pressed.
pub(in super::super) fn event_row(
    ui: &mut Ui,
    icon: &str,
    text: &str,
    dismiss: Option<&str>,
) -> bool {
    let l = look(ui.ctx());
    let mut gone = false;
    boxed(ui, &l.event, None, |ui| {
        let close = if dismiss.is_some() { 27.0 } else { 0.0 };
        let room = (ui.available_width() - 14.0 - l.event.gap - close).max(40.0);
        let g = l.event.text.wrapped(ui.ctx(), text, l.txt_2, room);
        ui.horizontal(|ui| {
            glyph(ui, icon, 14.0, l.txt_3);
            ui.add_space(l.event.gap);
            ui.add(Label::new(g));
            if let Some(tip) = dismiss {
                ui.add_space(l.event.gap);
                gone = close_button(ui, tip);
            }
        });
    });
    gone
}

/// `.evt.block`: the gate stopped a call. Loud on purpose.
pub(in super::super) fn block_row(ui: &mut Ui, tool: &str, reason: &str, name: &str) {
    let l = look(ui.ctx());
    let part = &l.event_block;
    boxed(ui, part, None, |ui| {
        let mut job = egui::text::LayoutJob::default();
        job.wrap.max_width = (ui.available_width() - 15.0 - part.gap).max(40.0);
        let ink = |c, w| part.text.weight(w).format(ui.ctx(), c);
        job.append("Blocked ", 0.0, ink(l.red_txt_2, 400.0));
        job.append(tool, 0.0, ink(l.red_txt_2, 700.0));
        job.append(" \u{b7} ", 0.0, ink(l.red_txt_2, 400.0));
        job.append(reason, 0.0, ink(l.txt_2, 400.0));
        let g = ui.ctx().fonts_mut(|f| f.layout_job(job));
        let size = vec2(15.0 + part.gap + g.size().x, g.size().y);
        let (rect, r) = ui.allocate_exact_size(size, Sense::hover());
        named(&r, Role::Label, name);
        let at =
            Rect::from_center_size(pos2(rect.left() + 7.5, rect.center().y), Vec2::splat(15.0));
        paint_icon(ui.painter(), at, "shield", l.red);
        ui.painter()
            .galley(rect.min + vec2(15.0 + part.gap, 0.0), g, l.txt_2);
    });
}

/// A glyph in the row's own height.
pub(in super::super) fn glyph(ui: &mut Ui, name: &str, size: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    paint_icon(ui.painter(), rect, name, color);
}

/// `.q-cancel`, `.note-chip-x`: a round 18px close button named `tip`.
pub(in super::super) fn close_button(ui: &mut Ui, tip: &str) -> bool {
    let l = look(ui.ctx());
    let (rect, r) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::click());
    named(&r, Role::Button, tip);
    let hot = r.hovered() || r.has_focus();
    let p = ui.painter();
    if hot {
        p.circle_filled(rect.center(), 9.0, l.bg_3);
    }
    if r.has_focus() {
        lucid_ui_kit::paint::box_shadows(p, rect, 9.0, l.ring.iter());
    }
    let at = Rect::from_center_size(rect.center(), Vec2::splat(12.0));
    paint_icon(p, at, "close", if hot { l.txt } else { l.txt_4 });
    let r = r.on_hover_cursor(egui::CursorIcon::PointingHand);
    // What it closes leaves, and the next one may move under the pointer.
    clicked_once(&lucid_ui_kit::widgets::tooltip(r, tip))
}

/// A button drawn as `part`: an optional glyph and its label, one line.
#[expect(
    clippy::many_single_char_names,
    reason = "one box drawn top to bottom; x, w, p, g and l are its own names"
)]
pub(in super::super) fn part_button(
    ui: &mut Ui,
    part: &Part,
    icon: Option<(&str, f32)>,
    label: &str,
    size: PartSize,
) -> Response {
    let m = part.margin();
    let lead = icon.map_or(0.0, |(_, s)| s + part.gap.max(4.0));
    let all = ui.available_width();
    let g = part
        .text
        .one_line(ui.ctx(), label, part.rest.text, all - m.sum().x - lead);
    let h = part.outer_height(g.size().y.max(icon.map_or(0.0, |i| i.1)));
    let w = match size {
        PartSize::Fit => m.sum().x + lead + g.size().x,
        PartSize::Full => all,
    };
    let (rect, r) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    named(&r, Role::Button, label);
    let face = if !ui.is_enabled() {
        &part.disabled
    } else if r.is_pointer_button_down_on() {
        &part.pressed
    } else if r.has_focus() {
        &part.focus
    } else if r.hovered() {
        &part.hover
    } else {
        &part.rest
    };
    let p = ui.painter();
    face.paint(p, rect);
    let mid = rect.center().y;
    let x = rect.left() + m.leftf();
    if let Some((name, s)) = icon {
        let at = Rect::from_center_size(pos2(x + s / 2.0, mid), Vec2::splat(s));
        paint_icon(p, at, name, face.text);
    }
    p.galley_with_override_text_color(pos2(x + lead, mid - g.size().y / 2.0), g, face.text);
    r.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// How wide a [`part_button`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in super::super) enum PartSize {
    /// As wide as its label.
    Fit,
    /// The whole row, its label at the left.
    Full,
}

/// Text shown in capitals (`text-transform`) and read out as it is written.
pub(in super::super) fn caps(ui: &mut Ui, style: TypeStyle, text: &str, color: Color32) {
    let g = style.one_line(ui.ctx(), text, color, ui.available_width());
    let (rect, r) = ui.allocate_exact_size(g.size(), Sense::hover());
    named(&r, Role::Label, text);
    ui.painter().galley(rect.min, g, color);
}
