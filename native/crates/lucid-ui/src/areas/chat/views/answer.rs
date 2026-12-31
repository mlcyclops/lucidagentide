// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A settled answer (`answer_sections.ts`, `answer_chips.ts`): tool chips at the block boundary each
//! call fired at, and an answer with headed parts as sections behind chevrons (open by default).

use std::fmt::Write as _;

use egui::{
    Color32, CursorIcon, Id, Rect, Role, Sense, Stroke, StrokeKind, Ui, UiBuilder, pos2, vec2,
};
use lucid_ui_kit::look::{Look, look};
use lucid_ui_kit::markdown::prose::{Ends, PROSE};
use lucid_ui_kit::markdown::{self, Doc};
use lucid_ui_kit::paint::hairline;
use lucid_ui_kit::parts::thread::{self, Open, chevron, turned};
use lucid_ui_kit::type_scale::{BODY, CODE_SMALL, SMALL};

use super::super::answer::{
    ChipCode, ChipKind, ToolChip, ToolMark, ToolOutcome, TurnPart, chips_interleave,
    interleave_chips, phase_icon, sectionize_answer, should_sectionize, tool_chip,
};
use super::super::steps::{ToolCall, describe_tool};
use super::super::subagent::human_ms;
use super::super::transcript::{ToolStep, chat_prose as prose};
use super::common::{detail, flip, is_open, named, padded, tool_code};

/// One drawn piece of a settled answer, parsed once.
#[derive(Debug)]
#[non_exhaustive]
pub enum Part {
    /// Plain markdown.
    Prose(Doc),
    /// A titled section behind a chevron.
    Section {
        /// Heading text.
        title: String,
        /// Its body.
        doc: Doc,
    },
    /// A tool chip and what its panel shows.
    Chip(Box<ChipPart>),
}

/// A chip in the answer with the panel behind it.
#[derive(Debug)]
#[non_exhaustive]
pub struct ChipPart {
    /// What the chip shows.
    pub chip: ToolChip,
    /// What the call did, in plain words.
    pub doing: String,
    /// "Tool: bash \u{b7} took 4 s".
    pub tool: String,
    /// Its arguments, or its detail.
    pub text: String,
    /// The code it wrote or changed.
    pub code: Option<ChipCode>,
}

impl ChipPart {
    fn new(chip: ToolChip, step: &ToolStep) -> Self {
        let doing = describe_tool(&ToolCall {
            name: &chip.k,
            title: Some(&step.detail),
            intent: step.intent.as_deref(),
            input: step.input.as_deref(),
            ..ToolCall::default()
        })
        .doing;
        let mut tool = format!("Tool: {}", chip.k);
        if let Some(ms) = step.elapsed_ms {
            let verb = if chip.failed { "failed after" } else { "took" };
            let _ = write!(tool, " \u{b7} {verb} {}", human_ms(ms));
        }
        let text = [step.input.as_deref(), Some(&step.detail)]
            .into_iter()
            .flatten()
            .find(|t| !t.is_empty())
            .unwrap_or("(no details)")
            .to_owned();
        Self {
            chip,
            doing,
            tool,
            text,
            code: step.code.clone().filter(ChipCode::shows),
        }
    }
}

/// Builds the parts of a settled answer `text` whose tool calls are `tools`.
#[must_use]
pub fn build_parts(text: &str, tools: &[ToolStep]) -> Vec<Part> {
    let marks = tools
        .iter()
        .map(|t| {
            let outcome = if t.ok == Some(false) {
                ToolOutcome::Failed
            } else {
                ToolOutcome::Ran
            };
            // The call's first name says its kind; the real one, reported later, is what it is called.
            let mut chip = tool_chip(&t.kind, &t.detail, t.code.as_ref(), outcome);
            if !t.name.is_empty() {
                t.name.trim().clone_into(&mut chip.k);
            }
            ToolMark {
                offset: t.offset,
                chip,
                data: t,
            }
        })
        .collect();
    // renderAnswerBody: chips only when they sit between prose blocks (the step window then goes);
    // otherwise the answer splits on its headings when worthwhile, else stays one markdown block.
    let parts = interleave_chips(text, marks);
    if chips_interleave(&parts) {
        return parts
            .into_iter()
            .flat_map(|p| match p {
                TurnPart::Prose(md) => sections_of(&md),
                TurnPart::Chip { chip, data } => {
                    vec![Part::Chip(Box::new(ChipPart::new(chip, data)))]
                }
            })
            .collect();
    }
    sections_of(text)
}

/// `renderProse`: an answer (or one run of it between chips) split on its own headings when worthwhile.
fn sections_of(text: &str) -> Vec<Part> {
    let sections = sectionize_answer(text);
    if !should_sectionize(&sections) {
        return vec![Part::Prose(markdown::parse_chat(text))];
    }
    sections
        .into_iter()
        .map(|s| {
            let doc = markdown::parse_chat(&s.body);
            match s.title {
                Some(title) => Part::Section { title, doc },
                None => Part::Prose(doc),
            }
        })
        .collect()
}

/// True when the answer carries chips (only built when they sit between prose); the settled turn
/// then drops its step window.
#[must_use]
pub fn chips_between(parts: &[Part]) -> bool {
    parts.iter().any(|p| matches!(p, Part::Chip(_)))
}

/// Draws `parts`; `id` must be unique to the turn.
pub fn parts_ui(ui: &mut Ui, id: Id, parts: &[Part]) {
    if let [Part::Prose(doc)] = parts {
        prose(ui, doc, Ends::Trim);
        return;
    }
    // `.answer-chipped { gap: 2px }`, `.answer-sectioned { gap: 1px }`.
    let gap = if chips_between(parts) { 2.0 } else { 1.0 };
    for (i, p) in parts.iter().enumerate() {
        if i > 0 {
            ui.add_space(gap);
        }
        match p {
            Part::Prose(doc) => prose(ui, doc, Ends::Keep),
            Part::Section { title, doc } => {
                // `.answer-sec:first-child`, and the one after an intro, carry no rule.
                let first = i == 0 || i == 1 && matches!(parts.first(), Some(Part::Prose(_)));
                let rule = (!first).then(|| look(ui.ctx()).line_soft);
                section(ui, id.with(i), title, doc, rule);
            }
            Part::Chip(chip) => chip_ui(ui, id.with(i), chip),
        }
    }
}

/// `.answer-sec`: a heading that folds what is under it.
fn section(ui: &mut Ui, id: Id, title: &str, doc: &Doc, rule: Option<Color32>) {
    const ICON: f32 = 13.0;
    let l = look(ui.ctx());
    if let Some(c) = rule {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
        hairline(ui.painter(), r, c);
    }
    let open = is_open(ui, id, Open::Yes);
    let style = BODY.weight(680.0).spacing(0.0);
    let width = ui.available_width();
    let text = style.wrapped(ui.ctx(), title, l.txt, (width - 4.0 - ICON - 8.0).max(40.0));
    // A button: `line-height: normal`, 9px above and below.
    let line = 18.0 + text.size().y - style.line_px() + 18.0;
    let (rect, _) = ui.allocate_exact_size(vec2(width, line), Sense::hover());
    let r = ui.interact(rect, id, Sense::click());
    named(&r, Role::DisclosureTriangle, title);
    ui.ctx()
        .accesskit_node_builder(id, |n| n.set_expanded(open == Open::Yes));
    let p = ui.painter();
    let mid = rect.center().y;
    let at = Rect::from_center_size(pos2(rect.left() + 2.0 + ICON / 2.0, mid), vec2(ICON, ICON));
    chevron(p, at, turned(ui.ctx(), id, open), l.txt_3);
    p.galley(
        pos2(at.right() + 8.0, mid - text.size().y / 2.0),
        text,
        l.txt,
    );
    if r.has_focus() {
        lucid_ui_kit::paint::box_shadows(p, rect, 4.0, l.ring.iter());
    }
    if r.on_hover_cursor(CursorIcon::PointingHand).clicked() {
        flip(ui, id, open);
    }
    if open == Open::Yes {
        prose(ui, doc, Ends::Keep);
    }
}

/// `.tchip.<kind> .ic`.
fn tint(l: &Look, chip: &ToolChip) -> Color32 {
    if chip.failed {
        return l.amber;
    }
    match chip.kind {
        ChipKind::Read | ChipKind::Search | ChipKind::Fetch => l.cyan,
        ChipKind::Run => l.amber,
        ChipKind::Task => l.accent_2,
        ChipKind::Write | ChipKind::Edit => l.txt_2,
        ChipKind::Other => l.txt_3,
    }
}

/// `.answer-chip`: the chip in its line of the answer, and the panel under it.
fn chip_ui(ui: &mut Ui, id: Id, part: &ChipPart) {
    /// Where a 20px button sits on the baseline of a 16px line.
    const DROP: f32 = 5.3;
    let l = look(ui.ctx());
    let chip = &part.chip;
    let open = is_open(ui, id, Open::No);
    let mut name = format!("{} {}", chip.k, chip.detail);
    if let Some(d) = chip.diffstat {
        let _ = write!(name, " +{} -{}", d.add, d.del);
    }
    ui.add_space(2.0);
    let line = PROSE.line_px();
    let all = ui.available_rect_before_wrap();
    let row = Rect::from_min_size(all.min + vec2(0.0, DROP), vec2(all.width(), line - DROP));
    let count = |n: usize| u64::try_from(n).unwrap_or(u64::MAX);
    let r = ui
        .scope_builder(UiBuilder::new().max_rect(row), |ui| {
            ui.set_min_height(line - DROP);
            thread::tool_chip(
                ui,
                id,
                &thread::ToolChip {
                    icon: phase_icon(&chip.k),
                    tint: tint(l, chip),
                    tool: &chip.k,
                    detail: &chip.detail,
                    diff: chip.diffstat.map(|d| (count(d.add), count(d.del))),
                    failed: chip.failed,
                    open,
                    name: &name,
                },
            )
        })
        .inner;
    if r.clicked() {
        flip(ui, id, open);
    }
    ui.add_space(3.0);
    if open == Open::Yes {
        panel(ui, id, part);
    } else {
        // `.tinline` keeps its two borders while its height is 0: the rule between chips.
        let (rule, _) = ui.allocate_exact_size(vec2(ui.available_width(), 2.0), Sense::hover());
        hairline(ui.painter(), rule, l.line);
    }
    ui.add_space(6.0 + 2.0);
}

/// `.tinline.open`: what the call did, the tool and its time, then its arguments or its code.
fn panel(ui: &mut Ui, id: Id, part: &ChipPart) {
    let l = look(ui.ctx());
    let ground = ui.painter().add(egui::Shape::Noop);
    let r = egui::Frame::new().inner_margin(1).show(ui, |ui| {
        ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
        egui::ScrollArea::vertical()
            .id_salt(id.with("panel"))
            .max_height(458.0)
            .min_scrolled_height(0.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                padded(ui, vec2(10.0, 5.0), |ui| {
                    SMALL.line(1.68).label(ui, &part.doing, l.txt);
                    ui.add_space(2.0);
                    CODE_SMALL.line(1.68).label(ui, &part.tool, l.txt_4);
                });
                let (line, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
                hairline(ui.painter(), line, l.line_soft);
                match &part.code {
                    Some(code) => tool_code(ui, id.with("code"), code),
                    None => detail(ui, &part.text),
                }
            });
    });
    ui.painter().set(
        ground,
        egui::Shape::Vec(vec![
            egui::Shape::rect_filled(r.response.rect, 9.0, l.bg_0),
            egui::Shape::rect_stroke(
                r.response.rect,
                9.0,
                Stroke::new(1.0, l.line),
                StrokeKind::Inside,
            ),
        ]),
    );
}
