// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The report of one chat turn: `harness/brief/eval_report.ts`, the markdown of `evals.ts` and what
//! `POST /api/eval/report` reads from its body. Pure.

use lucid_base::number::to_fixed;
use lucid_session::util::{js_num, js_string, js_trim};
use serde_json::Value;

use super::metrics::{
    EvalMetrics, FileChange, FileTouch, Metric, MetricKey, MetricSource, MetricTier, RunRecord,
    Tokens, ToolFailure, ToolRecord, ToolStat, compute, tool_summary_line,
};
use super::{ascii, js_round, ktok, number_of, row, xychart};

/// One tool call as the chat window saw it. A write carries a path and a line count.
#[derive(Debug, Clone, Default, PartialEq)]
#[expect(missing_docs, reason = "as `ToolRecord`, plus the file change")]
pub struct ObservedTool {
    pub name: String,
    pub path: Option<String>,
    pub add: Option<f64>,
    pub del: Option<f64>,
    pub kind: Option<String>,
    pub detail: Option<String>,
    pub ok: Option<bool>,
    pub duration_ms: Option<f64>,
}

/// What is known of a settled chat turn.
#[derive(Debug, Clone, Default, PartialEq)]
#[expect(missing_docs, reason = "as the fields of the request body")]
pub struct ObservedTurn {
    pub run_id: String,
    pub model: String,
    pub ctx_tokens: f64,
    pub output_tokens: f64,
    pub total_tokens: f64,
    pub cost_usd: f64,
    pub tools: Vec<ObservedTool>,
    pub failures: Vec<ToolFailure>,
    /// The date line of the report.
    pub when: Option<String>,
}

impl ObservedTurn {
    /// Reads the body of `POST /api/eval/report`, coercing every field as the route does; `now_ms` names a turn
    /// that has no `runId`. A call keeps only its name, path and line counts.
    ///
    /// `None` when the body is not JSON or is `null`: the route answers an error.
    #[must_use]
    pub fn from_request(body: &str, now_ms: i64) -> Option<Self> {
        let body = lucid_base::json::parse(body).ok()?;
        if body.is_null() {
            return None;
        }
        let text = |key: &str| body.get(key).and_then(Value::as_str);
        let filled = |key: &str| text(key).filter(|t| !t.is_empty());
        // `Number(x) || 0`
        let number = |key: &str| {
            body.get(key)
                .map(number_of)
                .filter(|n| !n.is_nan())
                .unwrap_or(0.0)
        };
        let list = |key: &str| {
            body.get(key)
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or_default()
        };
        let present = |v: &Value, key: &str| v.get(key).filter(|x| !x.is_null()).cloned();
        let tools = list("tools")
            .iter()
            .filter_map(|x| {
                Some(ObservedTool {
                    name: x.get("name")?.as_str()?.to_owned(),
                    path: present(x, "path").map(|v| js_string(&v)),
                    add: present(x, "add").map(|v| number_of(&v)),
                    del: present(x, "del").map(|v| number_of(&v)),
                    ..ObservedTool::default()
                })
            })
            .collect();
        let failures = list("failures")
            .iter()
            .filter_map(|f| {
                Some(ToolFailure {
                    tool: f.get("tool")?.as_str()?.to_owned(),
                    reason: present(f, "reason").map_or_else(String::new, |v| js_string(&v)),
                    cmd: present(f, "cmd").map(|v| js_string(&v)),
                })
            })
            .collect();
        Some(Self {
            run_id: filled("runId").map_or_else(|| now_ms.to_string(), str::to_owned),
            model: filled("model").unwrap_or("model").to_owned(),
            ctx_tokens: number("ctxTokens"),
            output_tokens: number("outputTokens"),
            total_tokens: number("totalTokens"),
            cost_usd: number("costUsd"),
            tools,
            failures,
            when: text("when").map(str::to_owned),
        })
    }
}

fn positive(n: f64) -> f64 {
    if n.is_finite() && n > 0.0 { n } else { 0.0 }
}

/// A whole count: negative and not-a-number read as 0.
fn whole(n: f64) -> f64 {
    positive(n).floor()
}

fn filled(text: Option<&str>) -> Option<String> {
    text.map(js_trim)
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
}

/// The turn as a run: calls with a path and a line count are file changes, merged per file, and writes beyond
/// the distinct files count as re-edits.
#[must_use]
pub fn build_run_record(turn: &ObservedTurn) -> RunRecord {
    let mut files: Vec<FileChange> = Vec::new();
    let mut writes: usize = 0;
    for x in &turn.tools {
        let Some(path) = x.path.as_deref().filter(|p| !p.is_empty()) else {
            continue;
        };
        if x.add.is_none() && x.del.is_none() {
            continue;
        }
        writes += 1;
        let add = x.add.map_or(0.0, whole);
        let del = x.del.map_or(0.0, whole);
        // ponytail: linear lookup, a turn writes few files.
        if let Some(file) = files.iter_mut().find(|f| f.path == path) {
            file.add += add;
            file.del += del;
            file.ai_add = Some(file.add);
            file.ai_del = Some(file.del);
        } else {
            files.push(FileChange {
                path: path.to_owned(),
                add,
                del,
                ai_add: Some(add),
                ai_del: Some(del),
            });
        }
    }
    let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    RunRecord {
        run_id: turn.run_id.clone(),
        model: turn.model.clone(),
        tokens: Tokens {
            ctx: whole(turn.ctx_tokens),
            output: whole(turn.output_tokens),
            total: whole(turn.total_tokens),
        },
        cost_usd: positive(turn.cost_usd),
        tool_calls: count(turn.tools.len()),
        tool_failures: turn.failures.clone(),
        re_edits: Some(count(writes - files.len())),
        files,
        tools: turn
            .tools
            .iter()
            .map(|x| ToolRecord {
                name: filled(Some(&x.name)),
                kind: filled(x.kind.as_deref()),
                detail: filled(x.detail.as_deref()).or_else(|| filled(x.path.as_deref())),
                ok: x.ok,
                duration_ms: x
                    .duration_ms
                    .filter(|n| n.is_finite() && *n >= 0.0)
                    .map(js_round),
            })
            .collect(),
        ..RunRecord::default()
    }
}

/// A turn's report and the metrics that go into the ledger.
#[derive(Debug, Clone, PartialEq)]
pub struct TurnReport {
    /// The title in the reports list, also the markdown's heading.
    pub title: String,
    /// The report.
    pub markdown: String,
    /// The scored turn, for [`super::rollup::record_eval_metrics`].
    pub metrics: EvalMetrics,
}

/// Scores and renders a turn.
#[must_use]
pub fn render_turn_eval_report(turn: &ObservedTurn) -> TurnReport {
    let run = build_run_record(turn);
    let metrics = compute(&run);
    let meta = Meta {
        cost_usd: run.cost_usd,
        total_tokens: run.tokens.total,
        when: turn.when.as_deref(),
    };
    TurnReport {
        title: format!("Model Evaluation - {}", turn.model),
        markdown: render_markdown(&metrics, meta),
        metrics,
    }
}

/// The line under the report's heading.
#[derive(Debug, Clone, Copy, Default)]
#[expect(missing_docs, reason = "cost, tokens and date")]
pub struct Meta<'a> {
    pub cost_usd: f64,
    pub total_tokens: f64,
    pub when: Option<&'a str>,
}

const EFFICIENCY_ROWS: [(MetricKey, &str); 6] = [
    (MetricKey::TokensPerNetLoc, "Tokens per net line"),
    (MetricKey::TokensPerCleanLoc, "Tokens per clean line"),
    (MetricKey::ContextEfficiency, "Context efficiency"),
    (MetricKey::ToolFailRate, "Tool-call failure rate"),
    (MetricKey::WastedTokensEst, "Estimated wasted tokens"),
    (MetricKey::ChurnPct, "Code churn (deleted / added)"),
];
const CONFORMANCE_ROWS: [(MetricKey, &str); 5] = [
    (MetricKey::SpecConformance, "Spec conformance"),
    (MetricKey::TestPassRate, "Test pass rate"),
    (MetricKey::DodCompletion, "Definition of done"),
    (MetricKey::PredictedAcceptance, "Predicted acceptance"),
    (
        MetricKey::TokensPerQualityFeature,
        "Tokens per quality feature",
    ),
];
const NOT_MEASURED: &str = "not measured this run";

/// Which signal is missing, for a metric that could not be measured or derived.
const fn no_signal_reason(key: MetricKey) -> &'static str {
    match key {
        MetricKey::TokensPerNetLoc => "no lines were added or removed",
        MetricKey::TokensPerCleanLoc => {
            "no lint-clean LOC signal, and no surviving net lines to stand in for it"
        }
        MetricKey::ContextEfficiency => "the run generated no output tokens",
        MetricKey::TestPassRate => {
            "no test-runner invocation was observed, so this run neither passed nor failed tests"
        }
        MetricKey::SpecConformance => {
            "no acceptance criteria, and no tool activity to infer execution from"
        }
        MetricKey::DodCompletion => {
            "no definition-of-done checklist, and no tool activity to infer completion from"
        }
        MetricKey::PredictedAcceptance => {
            "its inputs (spec conformance and a verification signal) are both absent"
        }
        MetricKey::TokensPerQualityFeature => {
            "no acceptance criteria, and no file ended the run with surviving lines"
        }
        _ => "the signal it needs was not observed",
    }
}

/// The metric a row shows and where it came from: a substitute wins over a measurement without a signal.
fn resolve(m: &EvalMetrics, key: MetricKey) -> (Option<&Metric>, MetricSource) {
    let own = m.measured(key);
    let substitute = m.extras.as_ref().and_then(|e| e.derived.get(&key));
    let source = m
        .extras
        .as_ref()
        .and_then(|e| e.sources.get(&key).copied())
        .unwrap_or_else(|| {
            if own.is_some_and(|o| o.tier != MetricTier::NeedsSignal && o.value.is_some()) {
                MetricSource::Measured
            } else if substitute.is_some() {
                MetricSource::Derived
            } else {
                MetricSource::Absent
            }
        });
    match substitute {
        Some(s) if source == MetricSource::Derived => (Some(s), source),
        _ => (own.or(substitute), source),
    }
}

fn metric_table(lines: &mut Vec<String>, m: &EvalMetrics, rows: &[(MetricKey, &str)]) {
    lines.push(row(&["Metric", "Value", "Basis", "Source"]));
    lines.push(row(&["---", "---", "---", "---"]));
    for &(key, label) in rows {
        let (shown, source) = resolve(m, key);
        let value = shown
            .filter(|s| s.value.is_some())
            .map_or_else(|| NOT_MEASURED.to_owned(), |s| ascii(&s.display, 40));
        let tier = shown.map_or(MetricTier::NeedsSignal, |s| s.tier);
        let source = match source {
            MetricSource::Measured => "measured",
            MetricSource::Derived => "derived",
            MetricSource::Absent => "not measured",
        };
        lines.push(row(&[label, &value, tier.as_str(), source]));
    }
    lines.push(String::new());
}

fn fmt_ms(ms: f64) -> String {
    if ms >= 1000.0 {
        format!("{}s", js_num(super::round1(ms / 1000.0)))
    } else {
        format!("{}ms", js_num(ms))
    }
}

fn signed(n: f64) -> String {
    let sign = if n > 0.0 { "+" } else { "" };
    format!("{sign}{}", js_num(n))
}

/// The run's report as markdown: metric tables, a chart of kept lines, the tools, the files and every metric
/// that could not be measured. All text a caller supplied in a table or a label is ASCII.
#[must_use]
pub fn render_markdown(m: &EvalMetrics, meta: Meta<'_>) -> String {
    let when = meta
        .when
        .filter(|w| !w.is_empty())
        .map_or_else(String::new, |w| format!(" - {w}"));
    let mut lines = vec![
        format!("# Model Evaluation - {}", m.model),
        String::new(),
        format!(
            "_run {}{when} - ${} - {} tokens_",
            m.run_id,
            to_fixed(meta.cost_usd, 2),
            ktok(meta.total_tokens)
        ),
        String::new(),
        "## Efficiency".to_owned(),
        String::new(),
    ];
    metric_table(&mut lines, m, &EFFICIENCY_ROWS);

    if !m.provenance.is_empty() {
        lines.extend([
            "## Code provenance (net lines kept, by file)".to_owned(),
            String::new(),
        ]);
        xychart(
            &mut lines,
            &format!("{} net lines kept", m.model),
            m.provenance
                .iter()
                .map(|p| ascii(p.path.rsplit('/').next().unwrap_or(&p.path), 24)),
            m.provenance.iter().map(|p| p.net_kept),
        );
    }

    lines.extend([
        "## Specification conformance and acceptance".to_owned(),
        String::new(),
    ]);
    metric_table(&mut lines, m, &CONFORMANCE_ROWS);

    if let Some(extras) = &m.extras {
        tool_section(&mut lines, &extras.tool_stats);
        files_section(&mut lines, m, &extras.files_touched);
    }

    let gaps: Vec<(MetricKey, &str)> = EFFICIENCY_ROWS
        .into_iter()
        .chain(CONFORMANCE_ROWS)
        .filter(|&(key, _)| resolve(m, key).1 == MetricSource::Absent)
        .collect();
    if !gaps.is_empty() {
        lines.extend(["## Not measured this run".to_owned(), String::new()]);
        for (key, label) in gaps {
            lines.push(format!(
                "- {label}: {NOT_MEASURED}, {}.",
                no_signal_reason(key)
            ));
        }
        lines.push(String::new());
    }
    lines.join("\n")
}

fn tool_section(lines: &mut Vec<String>, stats: &[ToolStat]) {
    if !stats.is_empty() {
        lines.extend([
            "## Tool activity".to_owned(),
            String::new(),
            format!("_{}_", tool_summary_line(stats)),
            String::new(),
            row(&["Tool", "Kind", "Calls", "Failed", "Avg", "Detail"]),
            row(&["---", "---", "---", "---", "---", "---"]),
        ]);
        let dash = || "-".to_owned();
        for s in stats {
            lines.push(row(&[
                &ascii(&s.label, 32),
                &s.kind.as_deref().map_or_else(dash, |k| ascii(k, 16)),
                &s.calls.to_string(),
                &s.failures.to_string(),
                &s.avg_ms.map_or_else(dash, fmt_ms),
                &s.detail.as_deref().map_or_else(dash, |d| ascii(d, 60)),
            ]));
        }
        let calls: u64 = stats.iter().map(|s| u64::from(s.calls)).sum();
        let failures: u64 = stats.iter().map(|s| u64::from(s.failures)).sum();
        lines.extend([
            row(&[
                "Total",
                "-",
                &calls.to_string(),
                &failures.to_string(),
                "-",
                "-",
            ]),
            String::new(),
        ]);
    }
}

fn files_section(lines: &mut Vec<String>, m: &EvalMetrics, touched: &[FileTouch]) {
    if !touched.is_empty() {
        lines.extend([
            "## Files touched".to_owned(),
            String::new(),
            row(&["File", "Added", "Removed", "Net"]),
            row(&["---", "---", "---", "---"]),
        ]);
        for f in touched {
            lines.push(row(&[
                &ascii(&f.path, 72),
                &js_num(f.add),
                &js_num(f.del),
                &signed(f.net),
            ]));
        }
        lines.extend([
            row(&[
                "Total",
                &js_num(m.gross_add),
                &js_num(m.gross_del),
                &signed(m.net_loc),
            ]),
            String::new(),
        ]);
    }
}
