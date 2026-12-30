// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A report's markdown with the viewer's changes (`enhanceReportBody`, app.ts): no leading title,
//! an outcome badge for the emoji, bar charts for the text and mermaid charts. Parsed once.

use egui::{Color32, Label, RichText, Role, Sense, Ui, vec2};
use lucid_ui_kit::look::{Look, look};
use lucid_ui_kit::markdown::{self, Block, Doc, Span};
use lucid_ui_kit::paint::paint_icon;
use lucid_ui_kit::parts::Button;

use crate::areas::AreaCtx;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Row {
    label: String,
    value: String,
    number: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
    Met,
    Stopped,
    Cancelled,
    Error,
}

#[derive(Debug)]
pub(super) enum Segment {
    Text(Doc),
    Badge(Outcome, String),
    Chart(Vec<Row>),
    /// Mermaid of a change graph or schema map.
    Graph(String),
}

#[derive(Debug, Default)]
pub(super) struct Body(Vec<Segment>);

/// A part of a goal loop's report: its form and thread draw the text their own way.
#[derive(Debug)]
pub(crate) enum Piece {
    Text(Doc),
    Chart(Vec<Row>),
}

const OUTCOMES: [(&str, Outcome); 5] = [
    ("\u{2705}", Outcome::Met),
    ("\u{23f9}\u{fe0f}", Outcome::Stopped),
    ("\u{23f9}", Outcome::Stopped),
    ("\u{1f6d1}", Outcome::Cancelled),
    ("\u{2757}", Outcome::Error),
];

impl Body {
    pub(super) fn parse(markdown: &str) -> Self {
        let mut doc = markdown::parse(markdown);
        let mut blocks = std::mem::take(&mut doc.blocks);
        if matches!(blocks.first(), Some(Block::Heading { level: 1, .. })) {
            blocks.remove(0);
        }
        let mut out = Vec::new();
        let mut run = Vec::new();
        let mut strong = 0;
        for mut block in blocks {
            let special = match &mut block {
                Block::Paragraph(spans) => badge(spans, &mut strong),
                Block::Code { text, .. } => special(text),
                _ => None,
            };
            let Some(segment) = special else {
                run.push(block);
                continue;
            };
            flush(&mut out, &mut run);
            let badge = matches!(segment, Segment::Badge(..));
            out.push(segment);
            // What else the badge's line said stays under it.
            if badge && matches!(&block, Block::Paragraph(s) if !s.is_empty()) {
                run.push(block);
            }
        }
        flush(&mut out, &mut run);
        Self(out)
    }

    pub(super) fn ui(&self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let l = look(ui.ctx());
        for (i, s) in self.0.iter().enumerate() {
            ui.push_id(i, |ui| match s {
                Segment::Text(doc) => {
                    if let Some(url) = markdown::show_links(ui, doc)
                        && ctx.open_external(&url).is_err()
                    {
                        ctx.toast(super::warn("Link not opened", "Only web links open here."));
                    }
                }
                Segment::Badge(o, text) => outcome(ui, l, *o, text),
                Segment::Chart(rows) => chart(ui, l, rows),
                Segment::Graph(source) => {
                    let copy = Button::new("Copy Mermaid (draw.io)").icon("copy");
                    if ui.add(copy).clicked() {
                        super::copy(ui, ctx, source);
                    }
                    egui::CollapsingHeader::new("Mermaid source").show(ui, |ui| {
                        ui.add(Label::new(RichText::new(source).monospace()).wrap());
                    });
                }
            });
            ui.add_space(8.0);
        }
    }
}

/// A goal loop's report for its form and thread: no leading title, its outcome mark as the badge
/// of this area, none of the other marks of `renderLoopReport`, which the app's fonts lack too,
/// and its charts as the bars of the report viewer.
pub(crate) fn split_outcome(markdown: &str) -> (Option<(Outcome, String)>, Vec<Piece>) {
    let plain = markdown
        .replace("\u{2705} met", "met")
        .replace(" \u{2705}_", "_")
        .replace(" \u{1f389}_", "_");
    let mut doc = markdown::parse(&plain);
    if matches!(doc.blocks.first(), Some(Block::Heading { level: 1, .. })) {
        doc.blocks.remove(0);
    }
    let mut strong = 0;
    let found = doc.blocks.iter_mut().find_map(|block| match block {
        Block::Paragraph(spans) => badge(spans, &mut strong),
        _ => None,
    });
    let found = match found {
        Some(Segment::Badge(o, text)) => Some((o, text)),
        _ => None,
    };
    let mut pieces = Vec::new();
    let mut run = Vec::new();
    for block in std::mem::take(&mut doc.blocks) {
        let rows = match &block {
            Block::Code { text, .. } => chart_rows(text),
            _ => None,
        };
        let Some(rows) = rows else {
            run.push(block);
            continue;
        };
        if !run.is_empty() {
            pieces.push(Piece::Text(doc_of(&mut run)));
        }
        pieces.push(Piece::Chart(rows));
    }
    if !run.is_empty() {
        pieces.push(Piece::Text(doc_of(&mut run)));
    }
    (found, pieces)
}

fn doc_of(run: &mut Vec<Block>) -> Doc {
    let mut doc = Doc::default();
    doc.blocks = std::mem::take(run);
    doc
}

fn flush(out: &mut Vec<Segment>, run: &mut Vec<Block>) {
    if !run.is_empty() {
        out.push(Segment::Text(doc_of(run)));
    }
}

/// The first of the first four bold runs that starts with an outcome emoji, taken out of `spans`.
fn badge(spans: &mut Vec<Span>, strong: &mut usize) -> Option<Segment> {
    for i in 0..spans.len() {
        let span = spans.get(i)?;
        if !span.strong {
            continue;
        }
        *strong += 1;
        if *strong > 4 {
            return None;
        }
        if let Some((emoji, o)) = OUTCOMES.iter().find(|(e, _)| span.text.starts_with(e)) {
            let text = span.text.get(emoji.len()..)?.trim().to_owned();
            spans.remove(i);
            if let Some(next) = spans.get_mut(i) {
                next.text = next.text.trim_start().to_owned();
            }
            return Some(Segment::Badge(*o, text));
        }
    }
    None
}

fn special(code: &str) -> Option<Segment> {
    let marked = |name: &str| {
        code.lines().any(|l| {
            l.trim()
                .strip_prefix("%%")
                .is_some_and(|r| r.trim_start().starts_with(name))
        })
    };
    if marked("lucid:changegraph") || marked("lucid:schema") {
        return Some(Segment::Graph(code.to_owned()));
    }
    chart_rows(code).map(Segment::Chart)
}

/// `parseChartRows`: an ASCII scoreboard, a mermaid pie or a mermaid xychart.
fn chart_rows(code: &str) -> Option<Vec<Row>> {
    let t = code.trim();
    let bar = |c: char| c == '\u{2588}' || c == '\u{2591}';
    let rows: Vec<Row> = if t.contains(bar) {
        t.lines().filter_map(score_row).collect()
    } else if t
        .strip_prefix("pie")
        .is_some_and(|r| !r.starts_with(|c: char| c.is_alphanumeric()))
    {
        t.lines()
            .filter_map(|line| {
                let rest = line.trim_start().strip_prefix('"')?;
                let (label, rest) = rest.split_once('"')?;
                let value = rest.trim_start().strip_prefix(':')?.trim();
                let number = value.parse().ok()?;
                Some(Row {
                    label: label.to_owned(),
                    value: value.to_owned(),
                    number,
                })
            })
            .collect()
    } else if t.contains("xychart") {
        let list = |key: &str| {
            let rest = t.get(t.find(key)? + key.len()..)?.trim_start();
            Some(rest.strip_prefix('[')?.split_once(']')?.0)
        };
        let (labels, bars) = (list("x-axis")?, list("bar")?);
        let mut values = bars.split(',').map(|s| s.trim().parse::<f64>().ok());
        labels
            .split(',')
            .map(|l| {
                let number = values.next().flatten().unwrap_or_default();
                Row {
                    label: l.trim().trim_matches('"').to_owned(),
                    value: number.to_string(),
                    number,
                }
            })
            .collect()
    } else {
        return None;
    };
    (!rows.is_empty()).then_some(rows)
}

/// `Label   ██░░  value`.
fn score_row(line: &str) -> Option<Row> {
    let line = line.trim_end();
    let (head, value) = line.rsplit_once(char::is_whitespace)?;
    let digits = value.strip_prefix(['+', '-']).unwrap_or(value);
    if !digits.starts_with(|c: char| c.is_ascii_digit())
        || !digits.chars().all(|c| c.is_ascii_digit() || c == ',')
    {
        return None;
    }
    let head = head.trim_end();
    let label = head.trim_end_matches(['\u{2588}', '\u{2591}']);
    if label.len() == head.len() || !label.ends_with(char::is_whitespace) {
        return None;
    }
    let label = label.trim();
    Some(Row {
        label: label.to_owned(),
        value: value.to_owned(),
        number: value.replace(['+', ','], "").parse().ok()?,
    })
    .filter(|r| !r.label.is_empty())
}

fn row_color(l: &Look, label: &str, i: usize) -> Color32 {
    let low = label.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| low.contains(w));
    if has(&["add"]) {
        l.green
    } else if has(&["remov", "delet"]) {
        l.red
    } else if has(&["error"]) {
        l.amber
    } else if has(&["website", "site", "visit"]) {
        l.accent_2
    } else if has(&["tool", "call"]) {
        l.blue
    } else {
        let palette = [
            l.blue,
            l.green,
            l.accent_2,
            l.cyan,
            l.amber,
            Color32::from_rgb(0x8a, 0xa6, 0xf5),
            Color32::from_rgb(0xe0, 0x7b, 0xf0),
        ];
        palette.iter().cycle().nth(i).copied().unwrap_or(l.blue)
    }
}

/// `.rchart`: one row per value, the bar against the largest.
pub(crate) fn chart(ui: &mut Ui, l: &Look, rows: &[Row]) {
    let max = rows.iter().fold(1.0_f64, |m, r| m.max(r.number.abs()));
    egui::Frame::new()
        .fill(l.bg_2)
        .stroke((1.0, l.line))
        .corner_radius(13)
        .inner_margin(egui::Margin::symmetric(17, 15))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(13.0, 11.0);
            for (i, r) in rows.iter().enumerate() {
                let color = row_color(l, &r.label, i);
                ui.horizontal(|ui| {
                    ui.allocate_ui_with_layout(
                        vec2(104.0, 18.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.set_min_width(104.0);
                            let text = RichText::new(&r.label).size(12.5).color(l.txt_2);
                            ui.add(Label::new(text).truncate()).on_hover_text(&r.label);
                        },
                    );
                    let track = (ui.available_width() - 34.0 - 13.0).max(20.0);
                    let (rect, resp) = ui.allocate_exact_size(vec2(track, 15.0), Sense::hover());
                    resp.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            Role::Image,
                            true,
                            format!("{}: {}", r.label, r.value),
                        )
                    });
                    #[expect(
                        clippy::as_conversions,
                        clippy::cast_possible_truncation,
                        reason = "a share between 0 and 1"
                    )]
                    let share = (r.number.abs() / max).max(0.025) as f32;
                    ui.painter()
                        .rect_filled(rect, 9, color.gamma_multiply(0.18));
                    let mut fill = rect;
                    fill.set_width((rect.width() * share).max(5.0));
                    ui.painter().rect_filled(fill, 9, color);
                    ui.label(
                        RichText::new(&r.value)
                            .monospace()
                            .size(13.5)
                            .color(color)
                            .strong(),
                    );
                });
            }
        });
}

pub(crate) fn outcome(ui: &mut Ui, l: &Look, o: Outcome, text: &str) {
    let (glyph, color) = match o {
        Outcome::Met => ("checkBadge", l.green),
        Outcome::Stopped => ("stopBadge", l.amber),
        Outcome::Cancelled => ("stopBadge", l.red),
        Outcome::Error => ("alertBadge", l.red),
    };
    egui::Frame::new()
        .fill(color.gamma_multiply(0.15))
        .stroke((1.0, color.gamma_multiply(0.4)))
        .corner_radius(9)
        .inner_margin(egui::Margin::symmetric(9, 3))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let (at, _) = ui.allocate_exact_size(vec2(17.0, 17.0), Sense::hover());
                paint_icon(ui.painter(), at, glyph, color);
                ui.label(RichText::new(text).strong().color(l.txt));
            });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(code: &str) -> Vec<(String, String)> {
        chart_rows(code)
            .unwrap_or_default()
            .into_iter()
            .map(|r| (r.label, r.value))
            .collect()
    }

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
            .collect()
    }

    #[test]
    fn the_three_chart_forms_become_rows_and_code_stays_code() {
        assert_eq!(
            labels("Lines added   ███░  +1,204\nTool calls █ 7\nnot a row ███"),
            pairs(&[("Lines added", "+1,204"), ("Tool calls", "7")])
        );
        assert_eq!(
            labels("pie title x\n  \"read\" : 3\n  \"edit\" : 1.5"),
            pairs(&[("read", "3"), ("edit", "1.5")])
        );
        assert_eq!(
            labels("xychart-beta\n x-axis [\"a\", b]\n bar [2, 5]"),
            pairs(&[("a", "2"), ("b", "5")])
        );
        assert!(chart_rows("fn main() {}").is_none());
        assert!(chart_rows("pierce(1)").is_none());
    }

    #[test]
    fn the_title_goes_and_the_outcome_and_graph_stand_alone() {
        let b = Body::parse(
            "# Title\n\n**\u{2705} Condition met** after 2 turns\n\n```mermaid\n%% lucid:schema\nflowchart LR\n```\n",
        );
        assert!(matches!(
            b.0.as_slice(),
            [Segment::Badge(Outcome::Met, t), Segment::Text(_), Segment::Graph(_)]
                if t == "Condition met"
        ));
    }
}
