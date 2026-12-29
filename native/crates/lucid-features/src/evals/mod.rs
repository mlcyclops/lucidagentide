// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Model evaluation: the report of one run and the rollup over many runs, a port of `harness/brief/evals.ts`,
//! `eval_report.ts`, `eval_metrics_report.ts`, the two ledger readers under `harness/memory/` and
//! `desktop/eval_metrics_log.ts`.
//!
//! [`metrics`] scores a run, [`report`] is what `POST /api/eval/report` makes of one chat turn, [`rollup`] is the two
//! JSONL ledgers and what `POST /api/eval/rollup` renders from them. Every number is an `f64` and is printed as
//! JavaScript prints it.

pub mod metrics;
pub mod report;
pub mod rollup;

use std::collections::HashMap;

use lucid_session::util::{js_num, js_trim};

/// Values under text keys, in the order each key first came, as a JavaScript `Map` holds them.
struct Keyed<'a, T> {
    at: HashMap<&'a str, usize>,
    entries: Vec<(&'a str, T)>,
}

impl<'a, T> Keyed<'a, T> {
    fn new() -> Self {
        Self {
            at: HashMap::new(),
            entries: Vec::new(),
        }
    }

    /// The value of `key`, added with `make` when the key is new.
    fn entry(&mut self, key: &'a str, make: impl FnOnce() -> T) -> &mut T {
        let Self { at, entries } = self;
        let i = *at.entry(key).or_insert_with(|| {
            entries.push((key, make()));
            entries.len() - 1
        });
        &mut entries[i].1
    }
}

/// JS `Math.round`: halves go up.
fn js_round(x: f64) -> f64 {
    let floor = x.floor();
    if x - floor >= 0.5 { floor + 1.0 } else { floor }
}

fn round1(x: f64) -> f64 {
    js_round(x * 10.0) / 10.0
}

/// A duration: seconds from 1000 ms up.
fn fmt_ms(ms: f64) -> String {
    if ms >= 1000.0 {
        format!("{}s", js_num(round1(ms / 1000.0)))
    } else {
        format!("{}ms", js_num(ms))
    }
}

/// A count in thousands from 1000 up.
fn ktok(n: f64) -> String {
    if n >= 1000.0 {
        format!("{}k", js_num(round1(n / 1000.0)))
    } else {
        js_num(n)
    }
}

/// A caller's text as table-safe ASCII of at most `max` characters: every run of other characters is one `?`,
/// `|` is `/`, `"` is `'`, and an empty text is `-`.
fn ascii(text: &str, max: usize) -> String {
    let mut clean = String::with_capacity(text.len());
    let mut replaced = false;
    for c in text.chars() {
        if matches!(c, ' '..='~') {
            clean.push(match c {
                '|' => '/',
                '"' => '\'',
                other => other,
            });
            replaced = false;
        } else if !replaced {
            clean.push('?');
            replaced = true;
        }
    }
    let trimmed = js_trim(&clean);
    if trimmed.len() > max {
        format!("{}...", &trimmed[..max.saturating_sub(3)])
    } else if trimmed.is_empty() {
        "-".to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// One markdown table row.
fn row(cells: &[&str]) -> String {
    format!("| {} |", cells.join(" | "))
}

/// A mermaid bar chart and the empty line after it, which the report viewer draws as bars.
fn xychart(
    lines: &mut Vec<String>,
    title: &str,
    labels: impl Iterator<Item = String>,
    values: impl Iterator<Item = f64>,
) {
    let labels: Vec<String> = labels.map(|l| format!("\"{l}\"")).collect();
    let values: Vec<String> = values.map(js_num).collect();
    lines.extend([
        "```mermaid".to_owned(),
        "xychart-beta".to_owned(),
        format!("  title \"{title}\""),
        format!("  x-axis [{}]", labels.join(", ")),
        format!("  bar [{}]", values.join(", ")),
        "```".to_owned(),
        String::new(),
    ]);
}
