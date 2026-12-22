// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A settled answer (`answer_sections.ts`, `answer_chips.ts`): tool chips at the block boundary each
//! call fired at, and an answer with headed parts as sections behind chevrons (open by default).

use std::fmt::Write as _;

use egui::{CollapsingHeader, Frame, Id, RichText, Ui};
use lucid_ui_kit::markdown::{self, Doc};
use lucid_ui_kit::widgets::one_line_label;

use super::super::answer::{
    ToolChip, ToolMark, ToolOutcome, TurnPart, chips_interleave, interleave_chips,
    sectionize_answer, should_sectionize, tool_chip,
};
use super::super::transcript::{ToolStep, prose};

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
    /// A tool chip.
    Chip(ToolChip),
}

/// Builds the parts of a settled answer `text` whose tool calls are `tools`.
#[must_use]
pub fn build_parts(text: &str, tools: &[ToolStep]) -> Vec<Part> {
    let marks = tools
        .iter()
        .map(|t| ToolMark {
            offset: t.offset,
            chip: tool_chip(
                &t.name,
                &t.detail,
                t.code.as_ref(),
                if t.ok == Some(false) {
                    ToolOutcome::Failed
                } else {
                    ToolOutcome::Ran
                },
            ),
            data: (),
        })
        .collect();
    // renderAnswerBody: chips only when they sit between prose blocks (the step window then goes);
    // otherwise the answer splits on its headings when worthwhile, else stays one markdown block.
    let parts = interleave_chips(text, marks);
    if chips_interleave(&parts) {
        return parts
            .into_iter()
            .map(|p| match p {
                TurnPart::Prose(md) => Part::Prose(markdown::parse(&md)),
                TurnPart::Chip { chip, .. } => Part::Chip(chip),
            })
            .collect();
    }
    let sections = sectionize_answer(text);
    if !should_sectionize(&sections) {
        return vec![Part::Prose(markdown::parse(text))];
    }
    sections
        .into_iter()
        .map(|s| {
            let doc = markdown::parse(&s.body);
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
    for (i, p) in parts.iter().enumerate() {
        match p {
            Part::Prose(doc) => prose(ui, doc),
            Part::Section { title, doc } => {
                CollapsingHeader::new(RichText::new(title).strong())
                    .id_salt(id.with(i))
                    .default_open(true)
                    .show(ui, |ui| prose(ui, doc));
            }
            Part::Chip(chip) => chip_ui(ui, chip),
        }
    }
}

fn chip_ui(ui: &mut Ui, chip: &ToolChip) {
    let color = if chip.failed {
        ui.visuals().warn_fg_color
    } else {
        ui.visuals().weak_text_color()
    };
    Frame::new()
        .stroke((1.0, color))
        .corner_radius(6.0)
        .inner_margin(egui::Margin::symmetric(6, 2))
        .show(ui, |ui| {
            let mut text = format!("{} {}", chip.k, chip.detail);
            if let Some(d) = chip.diffstat {
                let _ = write!(text, " +{} -{}", d.add, d.del);
            }
            one_line_label(ui, &text);
        });
}
