// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The delegation card (`createSubagentCard` in app.ts): `"Delegated to <agent>"`, the assignments,
//! and once `/api/subagents` reports them, one row per run of this batch with its latest step, its
//! length and tool count, and its steps under a chevron.

use std::fmt::Write as _;

use egui::{CollapsingHeader, Frame, Id, RichText, Ui};
use lucid_ui_kit::widgets::one_line_label;
use serde_json::Value as Json;

use super::super::subagent::{BatchRun, SubagentBatch, TimedRun, filter_runs_for_batch, run_eta};

/// One step of a run.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct RunStep {
    /// "thinking", "tool" or "text".
    pub kind: String,
    /// Tool name of a tool step.
    pub tool: Option<String>,
    /// What it did.
    pub label: String,
}

/// One subagent run as `/api/subagents` reports it.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct RunView {
    /// Lengths, liveness.
    pub timed: TimedRun,
    /// Full assignment.
    pub assignment: String,
    /// Tool calls so far.
    pub tools: u64,
    /// Recent steps.
    pub steps: Vec<RunStep>,
}

impl BatchRun for RunView {
    fn name(&self) -> &str {
        &self.timed.name
    }
    fn assignment(&self) -> &str {
        &self.assignment
    }
}

fn s(v: &Json, k: &str) -> String {
    v.get(k).and_then(Json::as_str).unwrap_or("").to_owned()
}

/// The runs of a `/api/subagents` reply (`{ok, data: {runs: [...]}}`); a malformed body is no runs.
#[must_use]
pub fn parse_runs(body: &str) -> Vec<RunView> {
    let v: Json = serde_json::from_str(body).unwrap_or(Json::Null);
    let runs = v
        .pointer("/data/runs")
        .and_then(Json::as_array)
        .map_or(&[][..], Vec::as_slice);
    runs.iter()
        .map(|r| RunView {
            timed: TimedRun {
                name: s(r, "name"),
                done: r.get("done").and_then(Json::as_bool).unwrap_or(false),
                last_at: r.get("lastAt").and_then(Json::as_f64).unwrap_or(0.0),
                started_at: r.get("startedAt").and_then(Json::as_f64),
                ended_at: r.get("endedAt").and_then(Json::as_f64),
            },
            assignment: s(r, "assignment"),
            tools: r.get("tools").and_then(Json::as_u64).unwrap_or(0),
            steps: r
                .get("steps")
                .and_then(Json::as_array)
                .map_or(&[][..], Vec::as_slice)
                .iter()
                .map(|st| RunStep {
                    kind: s(st, "kind"),
                    tool: st.get("tool").and_then(Json::as_str).map(str::to_owned),
                    label: s(st, "label"),
                })
                .collect(),
        })
        .collect()
}

/// One delegation of a turn.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct Delegation {
    /// The agent delegated to.
    pub agent: String,
    /// Fallback row when no assignments came.
    pub title: String,
    /// Which runs are this card's.
    pub batch: SubagentBatch,
    /// Every run in the session, as last polled.
    pub runs: Vec<RunView>,
}

impl Delegation {
    /// A card for a `subagent` event.
    #[must_use]
    pub fn new(
        agent: String,
        title: String,
        assignments: Vec<String>,
        names: Option<Vec<String>>,
    ) -> Self {
        Self {
            agent,
            title,
            batch: SubagentBatch {
                names,
                assignments,
                sole_card: true,
            },
            runs: Vec::new(),
        }
    }

    /// The head line.
    #[must_use]
    pub fn head(&self) -> String {
        let n = self.batch.assignments.len();
        if n > 1 {
            format!("Delegated to {} \u{b7} {n} subtasks", self.agent)
        } else {
            format!("Delegated to {}", self.agent)
        }
    }
}

/// The latest-step line of a run.
fn now_line(r: &RunView) -> String {
    r.steps.last().map_or_else(
        || "starting\u{2026}".to_owned(),
        |st| match (st.kind.as_str(), &st.tool) {
            ("tool", t) => format!("{} \u{b7} {}", t.as_deref().unwrap_or("tool"), st.label),
            _ => st.label.clone(),
        },
    )
}

/// Draws the card; `now` is epoch ms.
pub fn card_ui(ui: &mut Ui, id: Id, d: &Delegation, now: f64) {
    Frame::group(ui.style()).show(ui, |ui| {
        CollapsingHeader::new(RichText::new(d.head()).strong())
            .id_salt(id)
            .default_open(true)
            .show(ui, |ui| {
                let mine = filter_runs_for_batch(&d.runs, &d.batch);
                if mine.is_empty() {
                    let rows = if d.batch.assignments.is_empty() {
                        std::slice::from_ref(&d.title)
                    } else {
                        &d.batch.assignments[..]
                    };
                    for a in rows {
                        one_line_label(ui, &format!("\u{203a} {a}"));
                    }
                    return;
                }
                let samples: Vec<f64> = d
                    .runs
                    .iter()
                    .filter_map(|r| super::super::subagent::run_length_ms(&r.timed))
                    .collect();
                for (i, r) in mine.into_iter().enumerate() {
                    let eta = run_eta(&r.timed, &samples, now);
                    let mut head = format!("{} \u{b7} {}", r.timed.name, now_line(r));
                    // P-PROGRESS.3: a live run's ETA is opt-in; a finished run's length is a fact.
                    if !eta.live && !eta.label.is_empty() {
                        let _ = write!(head, " \u{b7} {}", eta.label);
                    }
                    let _ = write!(
                        head,
                        " \u{b7} {} tool{}",
                        r.tools,
                        if r.tools == 1 { "" } else { "s" }
                    );
                    CollapsingHeader::new(head)
                        .id_salt(id.with(i))
                        .default_open(false)
                        .show(ui, |ui| {
                            if !r.assignment.is_empty() {
                                one_line_label(ui, &r.assignment);
                            }
                            if r.steps.is_empty() {
                                one_line_label(ui, "no activity yet");
                            }
                            for st in &r.steps {
                                let t = st.tool.as_deref().filter(|_| st.kind == "tool");
                                one_line_label(
                                    ui,
                                    &t.map_or_else(
                                        || st.label.clone(),
                                        |t| format!("{t} {}", st.label),
                                    ),
                                );
                            }
                        });
                }
            });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_runs_and_scopes_by_name() {
        let body = r#"{"ok":true,"data":{"runs":[{"name":"a","done":true,"lastAt":5,"startedAt":0,"endedAt":65000,"assignment":"x","tools":1,"steps":[{"kind":"tool","tool":"read","label":"a.ts"}]},{"name":"b","assignment":"y"}]}}"#;
        let mut d = Delegation::new(
            "task".into(),
            "t".into(),
            vec!["x".into()],
            Some(vec!["a".into()]),
        );
        d.runs = parse_runs(body);
        assert_eq!(d.runs.len(), 2);
        let mine = filter_runs_for_batch(&d.runs, &d.batch);
        assert_eq!(mine.len(), 1);
        assert_eq!(now_line(mine[0]), "read \u{b7} a.ts");
        assert_eq!(parse_runs("nope").len(), 0);
    }
}
