// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `/api/eval/report`, the evaluation of one chat turn, and `/api/eval/rollup`, the one of all recorded turns. Both
//! are saved as a brief of the role `evals`.

use std::path::Path;

use lucid_features::evals::report::{ObservedTurn, render_turn_eval_report};
use lucid_features::evals::rollup::{record_eval_metrics, rollup_markdown};
use serde::Serialize;

use super::{Answer, Reports, internal_error, json, now_ms};

/// The ledger of the evaluated turns, in `~/.omp`.
const METRICS: &str = "lucid-eval-metrics.jsonl";
/// The ledger of the API calls, in `~/.omp`.
const LATENCY: &str = "lucid-latency.jsonl";

#[derive(Serialize)]
struct Saved<'a> {
    ok: bool,
    data: Report<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<&'static str>,
}

#[derive(Serialize)]
struct Report<'a> {
    kind: &'static str,
    id: &'a str,
    rel: Option<&'a str>,
    title: &'a str,
}

impl Reports {
    /// `POST /api/eval/report`. Blocks.
    pub(super) fn eval_report(&self, body: &[u8]) -> Answer {
        let text = String::from_utf8_lossy(body);
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        let now = now_ms();
        let Some(turn) = ObservedTurn::from_request(text, now) else {
            return internal_error();
        };
        let report = render_turn_eval_report(&turn);
        record_eval_metrics(&report.metrics, now, &self.ledger(METRICS));
        self.save_evaluation(&report.markdown, &report.title)
    }

    /// `POST /api/eval/rollup`. Blocks.
    pub(super) fn rollup(&self) -> Answer {
        // `None` for a ledger that is not there, `Err` for one that cannot be read.
        let read = |name| {
            let file = self.ledger(name);
            if !file.exists() {
                return Ok(None);
            }
            std::fs::read(&file).map(|bytes| Some(String::from_utf8_lossy(&bytes).into_owned()))
        };
        match (read(METRICS), read(LATENCY)) {
            (Ok(metrics), Ok(latency)) => {
                let markdown = rollup_markdown(metrics.as_deref(), latency.as_deref());
                self.save_evaluation(&markdown, "Model Evaluation Rollup")
            }
            _ => internal_error(),
        }
    }

    fn ledger(&self, name: &str) -> std::path::PathBuf {
        Path::new(&self.config.home).join(".omp").join(name)
    }

    fn save_evaluation(&self, markdown: &str, title: &str) -> Answer {
        let id = now_ms().to_string();
        let rel = self.briefs.save(&id, "evals", markdown).ok();
        json(&Saved {
            ok: rel.is_some(),
            error: rel.is_none().then_some("could not save report"),
            data: Report {
                kind: "brief",
                id: &id,
                rel: rel.as_deref(),
                title,
            },
        })
    }
}
