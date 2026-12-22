// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The tool step window of an assistant turn (`tool_describe.ts`, `tool_fold.ts`): each call in
//! plain words, short and repeated calls folded into one summary line, long and open calls on their
//! own row with their duration, and the arguments under a chevron.

use std::collections::HashSet;

use egui::{CollapsingHeader, Id, RichText, Ui};
use lucid_ui_kit::widgets::one_line_label;

use super::super::steps::{
    FateInput, StepFate, ToolCall, describe_tool, fold_summary, step_fate, step_key,
};
use super::super::subagent::human_ms;
use super::super::transcript::ToolStep;

/// One row of the window.
#[derive(Debug, Clone, PartialEq)]
pub struct StepRow {
    /// Index into the turn's steps.
    pub index: usize,
    /// The plain-words line.
    pub doing: String,
    /// "1 s", "running", "failed".
    pub state: String,
}

/// The window's model: the fold line (empty when nothing folds) and the rows in call order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StepWindow {
    /// [`fold_summary`] of the quick and processing calls.
    pub fold: String,
    /// The folded calls' plain-words lines, listed under the fold's chevron.
    pub folded: Vec<String>,
    /// Calls with their own row.
    pub rows: Vec<StepRow>,
}

/// Sorts `steps` into the fold and the rows. An open call always has its own row.
#[must_use]
pub fn window(steps: &[ToolStep]) -> StepWindow {
    let mut seen = HashSet::new();
    let mut quick = Vec::new();
    let mut processing = 0.0;
    let mut rows = Vec::new();
    let mut folded = Vec::new();
    for (index, s) in steps.iter().enumerate() {
        let d = describe_tool(&ToolCall {
            name: &s.name,
            title: Some(&s.detail),
            intent: s.intent.as_deref(),
            input: s.input.as_deref(),
            ..ToolCall::default()
        });
        let key = step_key(&s.name, s.input.as_deref(), s.intent.as_deref());
        let redundant = !key.is_empty() && !seen.insert(key);
        let state = match (s.ok, s.elapsed_ms) {
            (None, _) => "running".to_owned(),
            (Some(false), _) => "failed".to_owned(),
            (Some(true), Some(ms)) => human_ms(ms),
            (Some(true), None) => "done".to_owned(),
        };
        let fate = if s.ok.is_none() {
            StepFate::Row
        } else {
            step_fate(&FateInput {
                informative: d.informative,
                redundant,
                ok: s.ok,
                elapsed_ms: s.elapsed_ms,
            })
        };
        match fate {
            StepFate::Quick => {
                quick.push(s.name.as_str());
                folded.push(d.doing);
            }
            StepFate::Processing => {
                processing += 1.0;
                folded.push(d.doing);
            }
            StepFate::Row => rows.push(StepRow {
                index,
                doing: d.doing,
                state,
            }),
        }
    }
    StepWindow {
        fold: fold_summary(&quick, processing),
        folded,
        rows,
    }
}

/// Draws the window for `steps`; `id` must be unique to the turn.
pub fn steps_ui(ui: &mut Ui, id: Id, steps: &[ToolStep]) {
    if steps.is_empty() {
        return;
    }
    let w = window(steps);
    if !w.fold.is_empty() {
        CollapsingHeader::new(w.fold.as_str())
            .id_salt(id.with("fold"))
            .default_open(false)
            .show(ui, |ui| {
                for line in &w.folded {
                    one_line_label(ui, line);
                }
            });
    }
    for row in &w.rows {
        let Some(step) = steps.get(row.index) else {
            continue;
        };
        let head = format!("{} \u{b7} {}", row.doing, row.state);
        let args = step.input.as_deref().unwrap_or("").trim();
        if args.is_empty() {
            one_line_label(ui, &head);
            continue;
        }
        CollapsingHeader::new(RichText::new(head))
            .id_salt(id.with(row.index))
            .default_open(false)
            .show(ui, |ui| {
                ui.label(RichText::new(args).monospace().small());
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(name: &str, input: &str, ok: Option<bool>, ms: Option<f64>) -> ToolStep {
        ToolStep::new(None, name, "", Some(input.to_owned()), None).settled(ok, ms)
    }

    #[test]
    fn short_calls_fold_long_and_open_calls_get_rows() {
        let w = window(&[
            step("read", "a.ts", Some(true), Some(200.0)),
            step("read", "b.ts", Some(true), Some(300.0)),
            step("bash", "cargo test", Some(true), Some(65_000.0)),
            step("read", "a.ts", Some(true), Some(100.0)),
            step("bash", "ls", None, None),
        ]);
        assert_eq!(w.fold, "Read 2 files, processing 1");
        let rows: Vec<_> = w.rows.iter().map(|r| r.state.as_str()).collect();
        assert_eq!(rows, ["1 m 5 s", "running"]);
    }
}
