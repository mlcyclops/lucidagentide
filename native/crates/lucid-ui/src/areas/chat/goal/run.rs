// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A goal loop inside its turn of the thread (`runGoalLoop` in app.ts): the memory file, one box
//! per iteration with the agent's text, its tool lines and the checker's verdict, the closing
//! banner and the After-Action Report.

use egui::{Id, Ui};
use lucid_ui_kit::look::look;
use lucid_ui_kit::markdown::{self, Doc, prose::Ends};
use lucid_ui_kit::paint::{alpha, paint_icon};
use lucid_ui_kit::type_scale::{CAPTION, LABEL, NOTE, ROW, TypeStyle};

use super::super::answer::phase_icon;
use super::super::events::ChatEvent;
use super::super::hud::phase_for_tool;
use super::super::toolfail::ToolFailEntry;
use super::super::transcript::prose;
use super::super::views::common::block_row;
use super::super::views::toolfail::toolfail_ui;
use crate::areas::reports::{Outcome as Mark, Piece, outcome, split_outcome};

/// Markdown that is parsed again only after it grew.
#[derive(Debug, Default)]
struct Markdown {
    text: String,
    doc: Option<Doc>,
}

impl Markdown {
    fn push(&mut self, more: &str) {
        self.text.push_str(more);
        self.doc = None;
    }

    fn ui(&mut self, ui: &mut Ui) {
        if !self.text.is_empty() {
            prose(
                ui,
                self.doc.get_or_insert_with(|| markdown::parse(&self.text)),
                Ends::Trim,
            );
        }
    }
}

#[derive(Debug)]
enum Line {
    /// Icon and text of a tool call or delegation.
    Act(&'static str, String),
    Blocked(String, String),
    /// Calls that failed or did not run, one after the other: not a security block.
    Failed(Vec<ToolFailEntry>),
    Verdict(bool, String),
}

/// The checker's verdict as its row says it.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "one flag, the event's own"
)]
fn verdict(done: bool, reason: &str) -> String {
    let word = if done { "condition met" } else { "not yet" };
    format!("checker: {word} \u{b7} {reason}")
}

#[derive(Debug)]
struct Iteration {
    head: String,
    text: Markdown,
    lines: Vec<Line>,
}

/// How the loop closed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Outcome {
    /// The checker said the goal is met.
    Met(String),
    /// It stopped, or its end is not known.
    Stopped(String),
}

#[derive(Debug)]
struct Report {
    head: String,
    badge: Option<(Mark, String)>,
    /// The markdown, for [`RunView::words`].
    text: String,
    body: Vec<Piece>,
}

/// What one goal loop has shown so far.
#[derive(Debug, Default)]
pub(in crate::areas::chat) struct RunView {
    memory: String,
    iterations: Vec<Iteration>,
    outcome: Option<Outcome>,
    report: Option<Report>,
}

fn whole(n: f64) -> String {
    format!("{n:.0}")
}

impl RunView {
    /// The loop said how it ended.
    pub(super) fn closed(&self) -> bool {
        self.outcome.is_some()
    }

    /// Closes a loop that did not say how it ended.
    pub(super) fn stop(&mut self, why: String) {
        self.outcome.get_or_insert(Outcome::Stopped(why));
    }

    /// What a screen reader finds while the turn stands too far from the window to be drawn.
    pub(in crate::areas::chat) fn words(&self) -> String {
        let mut out = Vec::new();
        if !self.memory.is_empty() {
            out.push(format!("loop memory: {}", self.memory));
        }
        for i in &self.iterations {
            out.push(i.head.clone());
            out.push(i.text.text.clone());
            out.extend(i.lines.iter().map(|line| match line {
                Line::Act(_, text) => text.clone(),
                Line::Blocked(tool, why) => format!("{tool}: {why}"),
                Line::Failed(calls) => {
                    let calls = calls.iter().map(|c| format!("{}: {}", c.tool, c.reason));
                    calls.collect::<Vec<_>>().join("\n")
                }
                Line::Verdict(done, reason) => verdict(*done, reason),
            }));
        }
        if let Some(Outcome::Met(text) | Outcome::Stopped(text)) = &self.outcome {
            out.push(text.clone());
        }
        if let Some(r) = &self.report {
            out.push(r.head.clone());
            out.push(r.text.clone());
        }
        out.join("\n")
    }

    fn line(&mut self, line: Line) {
        if let Some(i) = self.iterations.last_mut() {
            i.lines.push(line);
        }
    }

    /// Applies one event of the loop's stream.
    pub(super) fn apply(&mut self, event: ChatEvent) {
        match event {
            ChatEvent::GoalMemory { path } => self.memory = path,
            ChatEvent::GoalIter { n, max } => self.iterations.push(Iteration {
                head: format!("Iteration {} of {}", whole(n), whole(max)),
                text: Markdown::default(),
                lines: Vec::new(),
            }),
            ChatEvent::Token(t) => {
                if let Some(i) = self.iterations.last_mut() {
                    i.text.push(&t);
                }
            }
            ChatEvent::Tool { name, detail, .. } => {
                self.line(Line::Act(phase_icon(&name), phase_for_tool(&name, &detail)));
            }
            ChatEvent::Subagent { agent, .. } => {
                self.line(Line::Act("bolt", format!("Delegated to {agent}")));
            }
            ChatEvent::Block {
                tool,
                reason,
                quarantined: Some(false),
                command,
                detail,
                ..
            } => {
                let call = ToolFailEntry {
                    tool,
                    reason,
                    command,
                    detail,
                };
                match self.iterations.last_mut().and_then(|i| i.lines.last_mut()) {
                    Some(Line::Failed(calls)) => calls.push(call),
                    _ => self.line(Line::Failed(vec![call])),
                }
            }
            ChatEvent::Block { tool, reason, .. } => self.line(Line::Blocked(tool, reason)),
            ChatEvent::GoalCheck { done, reason, .. } => self.line(Line::Verdict(done, reason)),
            ChatEvent::GoalDone { iters, reason } => {
                let s = if (iters - 1.0).abs() < f64::EPSILON {
                    ""
                } else {
                    "s"
                };
                self.outcome = Some(Outcome::Met(format!(
                    "Goal met in {} iteration{s}. {reason}",
                    whole(iters)
                )));
            }
            ChatEvent::GoalStop { reason } => self.outcome = Some(Outcome::Stopped(reason)),
            ChatEvent::GoalReport {
                path,
                summary,
                markdown,
            } => {
                let mut head = format!("After-Action Report \u{b7} {summary}");
                if !path.is_empty() {
                    head.push_str(" \u{b7} ");
                    head.push_str(&path);
                }
                let (badge, body) = split_outcome(&markdown);
                self.report = Some(Report {
                    head,
                    badge,
                    text: markdown,
                    body,
                });
            }
            ChatEvent::Error(message) => self.stop(message),
            _ => {}
        }
    }

    pub(in crate::areas::chat) fn ui(&mut self, ui: &mut Ui, id: Id) {
        let l = look(ui.ctx());
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 10.0;
            if !self.memory.is_empty() {
                icon_line(
                    ui,
                    "folder",
                    &format!("loop memory: {}", self.memory),
                    CAPTION,
                    l.txt_4,
                );
            }
            for (n, i) in self.iterations.iter_mut().enumerate() {
                egui::Frame::new()
                    .fill(l.bg_1)
                    .stroke(egui::Stroke::new(1.0, l.line_soft))
                    .corner_radius(11)
                    .inner_margin(egui::Margin::symmetric(13, 10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 6.0;
                        icon_line(
                            ui,
                            "refresh",
                            &i.head,
                            LABEL.weight(600.0).mono(),
                            l.accent_2,
                        );
                        i.text.ui(ui);
                        for (at, line) in i.lines.iter().enumerate() {
                            line_ui(ui, line, id.with((n, at)));
                        }
                    });
            }
            match &self.outcome {
                Some(Outcome::Met(text)) => banner(ui, "check", text, l.green),
                Some(Outcome::Stopped(text)) => banner(ui, "info", text, l.txt_2),
                None => {}
            }
            if let Some(r) = &self.report {
                egui::CollapsingHeader::new(&r.head)
                    .id_salt(id.with("aar"))
                    .default_open(true)
                    .show(ui, |ui| {
                        if let Some((o, text)) = &r.badge {
                            outcome(ui, l, *o, text);
                        }
                        super::report_ui(ui, &r.body);
                    });
            }
        });
    }
}

/// An icon and a wrapping text beside it.
fn icon_line(ui: &mut Ui, icon: &str, text: &str, style: TypeStyle, color: egui::Color32) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 7.0;
        let (at, _) =
            ui.allocate_exact_size(egui::vec2(13.0, style.line_px()), egui::Sense::hover());
        paint_icon(
            ui.painter(),
            egui::Rect::from_center_size(at.center(), egui::Vec2::splat(12.0)),
            icon,
            color,
        );
        ui.vertical(|ui| style.label(ui, text, color));
    });
}

fn boxed(ui: &mut Ui, fill: egui::Color32, add: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(fill)
        .corner_radius(8)
        .inner_margin(egui::Margin::symmetric(9, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
}

fn line_ui(ui: &mut Ui, line: &Line, id: Id) {
    let l = look(ui.ctx());
    match line {
        Line::Act(icon, text) => icon_line(ui, icon, text, LABEL.mono(), l.txt_3),
        Line::Blocked(tool, why) => block_row(ui, tool, why, why),
        Line::Failed(calls) => toolfail_ui(ui, id, calls),
        Line::Verdict(done, reason) => {
            let (icon, color) = if *done {
                ("check", l.green)
            } else {
                ("refresh", l.amber)
            };
            boxed(ui, alpha(color, 0.11), |ui| {
                icon_line(ui, icon, &verdict(*done, reason), NOTE, color);
            });
        }
    }
}

fn banner(ui: &mut Ui, icon: &str, text: &str, color: egui::Color32) {
    boxed(ui, alpha(color, 0.12), |ui| {
        icon_line(ui, icon, text, ROW.weight(600.0), color);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_loop_out_of_reach_keeps_its_words() {
        let mut run = RunView::default();
        run.apply(ChatEvent::GoalIter { n: 1.0, max: 6.0 });
        run.apply(ChatEvent::Token("Looking.".to_owned()));
        run.stop("cancelled".to_owned());
        assert_eq!(run.words(), "Iteration 1 of 6\nLooking.\ncancelled");
    }
}
