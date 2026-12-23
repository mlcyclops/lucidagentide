// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The judgment trace window of a turn (`judgment_trace_view.ts`): a one-line head (the latest
//! judgment while the turn runs, the summary once it ends) over one block per report with its
//! purpose, judge, latency, each question's answer and confidence, and the judged-state note.

use std::fmt::Write as _;

use egui::{Id, Role, Sense, Ui, vec2};
use lucid_ui_kit::look::look;
use lucid_ui_kit::paint::hairline;
use lucid_ui_kit::parts::thread::{Fold, Lead, Open, Run, runs_line};
use lucid_ui_kit::type_scale::{CAPTION, LABEL, SMALL, TypeStyle};
use serde_json::Value as Json;

use super::super::judgment::{
    JudgeSetting, JudgmentBackend, JudgmentReport, NO_QUESTIONS, TraceAnswer, TraceQuestion, Usage,
    answer_summary, failure_note, finish_summary, live_head, percent, report_head, state_note,
};
use super::common::{HEAD, flip, is_open, named, padded, text_width};

fn num(v: &Json, k: &str) -> f64 {
    v.get(k).and_then(Json::as_f64).unwrap_or(0.0)
}

fn opt_str(v: &Json, k: &str) -> Option<String> {
    v.get(k).and_then(Json::as_str).map(str::to_owned)
}

fn probs(v: &Json) -> Vec<(String, f64)> {
    v.get("probabilities")
        .and_then(Json::as_object)
        .map(|m| {
            m.iter()
                .map(|(k, p)| (k.clone(), p.as_f64().unwrap_or(0.0)))
                .collect()
        })
        .unwrap_or_default()
}

fn question(v: &Json) -> Option<TraceQuestion> {
    let instructions = opt_str(v, "instructions").unwrap_or_default();
    Some(match v.get("type")?.as_str()? {
        "choice" => TraceQuestion::Choice {
            instructions,
            criteria: v
                .get("criteria")?
                .as_object()?
                .iter()
                .map(|(k, d)| (k.clone(), d.as_str().map(str::to_owned)))
                .collect(),
        },
        "noul" => TraceQuestion::Noul { instructions },
        "score" => TraceQuestion::Score {
            instructions,
            criteria: v
                .get("criteria")?
                .as_array()?
                .iter()
                .filter_map(|c| c.as_str().map(str::to_owned))
                .collect(),
        },
        _ => return None,
    })
}

fn answer(v: &Json) -> Option<TraceAnswer> {
    Some(match v.get("type")?.as_str()? {
        "choice" => TraceAnswer::Choice {
            choice: opt_str(v, "choice")?,
            probabilities: probs(v),
            confidence: num(v, "confidence"),
        },
        "noul" => TraceAnswer::Noul {
            noul: num(v, "noul"),
        },
        "score" => TraceAnswer::Score {
            score: num(v, "score"),
            probabilities: probs(v),
            confidence: num(v, "confidence"),
        },
        _ => return None,
    })
}

/// The report of a `judgment` event line (`{type:"judgment", report:{...}}`). A shape a newer omp
/// renamed is `None` (shown as nothing), never a crash. Questions and answers that do not parse are
/// skipped. Quirk not reproduced: map order is `serde_json`'s (sorted keys), not wire order.
#[must_use]
pub fn parse_report(line: &str) -> Option<JudgmentReport> {
    let v: Json = serde_json::from_str(line).ok()?;
    let r = v.get("report")?;
    let backend = match r.get("backend")?.as_str()? {
        "typesafe" => JudgmentBackend::Typesafe,
        "text" => JudgmentBackend::Text,
        _ => return None,
    };
    let map = |k: &str| r.get(k).and_then(Json::as_object);
    Some(JudgmentReport {
        backend,
        label: opt_str(r, "label").unwrap_or_default(),
        provider: opt_str(r, "provider"),
        model: opt_str(r, "model"),
        ms: num(r, "ms"),
        state: opt_str(r, "state").unwrap_or_default(),
        state_chars: num(r, "stateChars"),
        state_truncated: r
            .get("stateTruncated")
            .and_then(Json::as_bool)
            .unwrap_or(false),
        questions: map("questions")
            .map(|m| {
                m.iter()
                    .filter_map(|(k, q)| Some((k.clone(), question(q)?)))
                    .collect()
            })
            .unwrap_or_default(),
        answers: map("answers").map(|m| {
            m.iter()
                .filter_map(|(k, a)| Some((k.clone(), answer(a)?)))
                .collect()
        }),
        error: opt_str(r, "error"),
        usage: r.get("usage").map(|u| Usage {
            input: num(u, "input"),
            output: num(u, "output"),
        }),
    })
}

/// Whether the turn still streams.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum TurnPhase {
    /// Streaming.
    Live,
    /// Ended.
    Settled,
}

/// The window head: the latest report while live, else the turn's summary.
#[must_use]
pub fn head(reports: &[JudgmentReport], phase: TurnPhase) -> String {
    match reports.last() {
        Some(r) if phase == TurnPhase::Live => live_head(r, JudgeSetting::Configured),
        _ => finish_summary(reports, JudgeSetting::Configured).text,
    }
}

/// Draws the window; nothing without reports. `id` must be unique to the turn. Open while the turn
/// runs, its summary after.
pub fn judgment_ui(ui: &mut Ui, id: Id, reports: &[JudgmentReport], phase: TurnPhase) {
    if reports.is_empty() {
        return;
    }
    let l = look(ui.ctx());
    let live = phase == TurnPhase::Live;
    let id = id.with(live);
    let title = head(reports, phase);
    let jev = reports
        .iter()
        .any(|r| r.backend == JudgmentBackend::Typesafe && r.error.is_none());
    let tint = if live || jev { l.violet_ic } else { l.txt_4 };
    let count = reports.len().to_string();
    let lines: Vec<ReportLines> = reports.iter().map(ReportLines::new).collect();
    let width = lines.iter().map(|r| r.width(ui)).fold(0.0, f32::max) + 24.0;
    let open = is_open(ui, id, if live { Open::Yes } else { Open::No });
    let pressed = Fold::new(
        id,
        &title,
        Lead::Icon("scale"),
        tint,
        vec![Run {
            text: &title,
            style: HEAD,
            color: if live { l.txt_2 } else { l.txt_3 },
        }],
    )
    .count(live.then_some(count.as_str()))
    .edge(l.violet)
    .body_width(width)
    .max_height(ui.ctx().content_rect().height() * 0.7)
    .show(ui, open, |ui| {
        for r in &lines {
            let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
            hairline(ui.painter(), line, l.line_soft);
            padded(ui, vec2(12.0, 8.0), |ui| r.show(ui));
        }
    });
    if pressed {
        flip(ui, id, open);
    }
}

/// `.jd-head`.
const PURPOSE: TypeStyle = LABEL.mono();

/// One report as its lines of text.
struct ReportLines {
    purpose: String,
    who: String,
    /// Latency and tokens.
    cost: String,
    failed: Option<String>,
    questions: Vec<String>,
    state: String,
}

impl ReportLines {
    fn new(r: &JudgmentReport) -> Self {
        let (purpose, who, mut cost, usage) = report_head(r);
        if let Some(u) = usage {
            let _ = write!(cost, " \u{b7} {u}");
        }
        let mut questions: Vec<String> = r
            .questions
            .iter()
            .map(|(qid, q)| {
                let s = answer_summary(q, r.answer(qid));
                let mut a = format!("{qid} ({}) \u{b7} {}", q.type_label(), s.headline);
                if let Some(c) = s.confidence {
                    let _ = write!(a, " \u{b7} {}%", percent(c));
                }
                a
            })
            .collect();
        if questions.is_empty() {
            questions.push(NO_QUESTIONS.to_owned());
        }
        Self {
            purpose: purpose.to_owned(),
            who,
            cost,
            failed: r.error.as_deref().map(failure_note),
            questions,
            state: state_note(r),
        }
    }

    fn head(&self) -> String {
        format!("{} \u{b7} {} \u{b7} {}", self.purpose, self.who, self.cost)
    }

    fn width(&self, ui: &Ui) -> f32 {
        self.questions
            .iter()
            .map(|q| text_width(ui, SMALL, q))
            .fold(
                text_width(ui, PURPOSE.weight(600.0), &self.head()),
                f32::max,
            )
    }

    fn show(&self, ui: &mut Ui) {
        let l = look(ui.ctx());
        let run = |text, weight, color| Run {
            text,
            style: PURPOSE.weight(weight),
            color,
        };
        let who = format!("  {}", self.who);
        let cost = format!("  {}", self.cost);
        let ink = if self.failed.is_some() {
            l.red_txt
        } else {
            l.cyan
        };
        let g = runs_line(
            ui.ctx(),
            &[
                run(&self.purpose, 600.0, l.violet_txt),
                run(&who, 400.0, ink),
                run(&cost, 400.0, l.txt_4),
            ],
            ui.available_width(),
        );
        let (rect, r) = ui.allocate_exact_size(g.size(), Sense::hover());
        named(&r, Role::Label, &self.head());
        ui.painter().galley(rect.min, g, l.txt_4);
        ui.add_space(6.0);
        if let Some(why) = &self.failed {
            SMALL.line(1.45).label(ui, why, l.amber_txt);
        }
        for q in &self.questions {
            SMALL.line_label(ui, q, l.txt_2);
        }
        ui.add_space(4.0);
        CAPTION.mono().line_label(ui, &self.state, l.txt_4);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_choice_report_and_heads_it() {
        let line = r#"{"type":"judgment","report":{"target":"master","backend":"typesafe","label":"typesafe/jev-latest","model":"jev-latest","ms":412,"state":"s","stateChars":1,"stateTruncated":false,"questions":{"level":{"type":"choice","instructions":"How hard?","criteria":{"low":null,"high":"deep"}}},"answers":{"level":{"type":"choice","choice":"high","probabilities":{"high":0.8,"low":0.2},"confidence":0.8}}}}"#;
        let r = parse_report(line).expect("report");
        assert_eq!(r.questions.len(), 1);
        assert!(r.answers.as_ref().is_some_and(|a| a.len() == 1));
        let reports = [r];
        assert_eq!(
            head(&reports, TurnPhase::Live),
            "Auto-thinking effort \u{b7} Jev (jev-latest)"
        );
        assert_eq!(
            head(&reports, TurnPhase::Settled),
            "Jev consulted \u{b7} 1 judgment"
        );
        assert!(parse_report(r#"{"type":"judgment","report":{"backend":"new"}}"#).is_none());
    }

    /// The workspace's `serde_json` `preserve_order` keeps ids and criteria in wire order, as
    /// `Object.entries` does in the TS. Pinned so a feature flip shows up here.
    #[test]
    fn map_order_is_wire_order() {
        let line = r#"{"report":{"backend":"text","label":"l","questions":{"zeta":{"type":"noul","instructions":"z"},"alpha":{"type":"choice","instructions":"a","criteria":{"yes":null,"maybe":null}}}}}"#;
        let r = parse_report(line).expect("report");
        let ids: Vec<_> = r.questions.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(ids, ["zeta", "alpha"]);
        let TraceQuestion::Choice { criteria, .. } = &r.questions[1].1 else {
            panic!("choice");
        };
        let labels: Vec<_> = criteria.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(labels, ["yes", "maybe"]);
    }
}
