// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The two append-only ledgers and the rollup over them: `desktop/eval_metrics_log.ts`,
//! `harness/memory/eval_metrics_ingest.ts` and `latency_ingest.ts`, `harness/brief/eval_metrics_report.ts`, the
//! latency half of `evals.ts` and what `POST /api/eval/rollup` renders.
//!
//! The TypeScript loads the ledgers into a throwaway `DuckDB`; [`EvalLedger`] and [`LatencyLedger`] do the same in
//! memory. A line is left out where `DuckDB` would refuse it, and the first of two lines with one id wins. Rows of
//! equal time keep their ledger order.

use std::borrow::{Borrow, Cow};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write as _;
use std::path::Path;
use std::sync::LazyLock;

use lucid_session::util::{js_num, js_number, js_string, js_trim, truthy};
use serde::de::{Deserialize, Deserializer, Visitor};
use serde_json::Value;
use serde_json::value::RawValue;

use super::metrics::{EvalMetrics, MetricTier};
use super::{Keyed, fmt_ms, js_round, ktok, round1, row, xychart};

// ── the metrics ledger ───────────────────────────────────────────────────────

/// One run in the metrics ledger. A value that was not measured is `None`, never 0.
#[derive(Debug, Clone, Default, PartialEq)]
#[expect(missing_docs, reason = "the columns, named as the metrics")]
pub struct EvalMetricsSample {
    pub run_id: String,
    pub model: String,
    /// When the run was recorded, in ms since 1970.
    pub ts: i64,
    pub gross_add: f64,
    pub gross_del: f64,
    pub net_loc: f64,
    pub churn_pct: Option<f64>,
    pub tokens_per_net_loc: Option<f64>,
    pub tokens_per_clean_loc: Option<f64>,
    pub context_efficiency: Option<f64>,
    pub tool_fail_rate: Option<f64>,
    pub wasted_tokens_est: Option<f64>,
    pub test_pass_rate: Option<f64>,
    pub spec_conformance: Option<f64>,
    pub predicted_acceptance: Option<f64>,
    pub tokens_per_quality_feat: Option<f64>,
    /// The evidence behind each metric.
    pub tiers: Tiers,
}

/// The evidence tier of each stored metric, by its ledger name. Other names in a row's `tiers` are not kept.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tiers([Option<Cow<'static, str>>; 10]);

impl Tiers {
    fn column(metric: &str) -> Option<usize> {
        COLUMNS.iter().position(|&(key, _)| key == metric)
    }

    /// The tier of a metric such as `toolFailRate`.
    #[must_use]
    pub fn get(&self, metric: &str) -> Option<&str> {
        self.0.get(Self::column(metric)?)?.as_deref()
    }

    /// Sets the tier of a metric; a name the ledger has no column for is ignored.
    pub fn set(&mut self, metric: &str, tier: &str) {
        if let Some(slot) = Self::column(metric).and_then(|i| self.0.get_mut(i)) {
            *slot = Some(tier_text(tier.to_owned()));
        }
    }

    /// The tiers of a line's `tiers` value: what JavaScript counts as true, as the text the report shows.
    fn read(tiers: &Value) -> Self {
        Self(COLUMNS.map(|(key, _)| {
            tiers
                .get(key)
                .filter(|t| truthy(t))
                .map(|t| tier_text(js_string(t)))
        }))
    }
}

/// The usual tiers need no allocation per row.
fn tier_text(text: String) -> Cow<'static, str> {
    [
        MetricTier::Direct,
        MetricTier::Proxy,
        MetricTier::NeedsSignal,
    ]
    .into_iter()
    .map(MetricTier::as_str)
    .find(|known| *known == text)
    .map_or(Cow::Owned(text), Cow::Borrowed)
}

/// The stored metrics, in the order of the line and of the report.
const COLUMNS: [(&str, &str); 10] = [
    ("churnPct", "Churn"),
    ("tokensPerNetLoc", "Tokens per net line"),
    ("tokensPerCleanLoc", "Tokens per clean line"),
    ("contextEfficiency", "Context efficiency"),
    ("toolFailRate", "Tool-call failure rate"),
    ("wastedTokensEst", "Wasted tokens (avg)"),
    ("testPassRate", "Test pass rate"),
    ("specConformance", "Spec conformance"),
    ("predictedAcceptance", "Predicted acceptance"),
    ("tokensPerQualityFeat", "Tokens per quality feature"),
];
/// Indexes into [`COLUMNS`] in the order of the report's table.
const REPORT_ORDER: [usize; 10] = [1, 2, 3, 4, 5, 0, 6, 7, 8, 9];
const WASTED: usize = 5;

impl EvalMetricsSample {
    /// The stored values and tiers of a scored run. The report's substitutes are not among them.
    #[must_use]
    pub fn new(m: &EvalMetrics, ts: i64) -> Self {
        let metrics = [
            &m.churn_pct,
            &m.tokens_per_net_loc,
            &m.tokens_per_clean_loc,
            &m.context_efficiency,
            &m.tool_fail_rate,
            &m.wasted_tokens_est,
            &m.test_pass_rate,
            &m.spec_conformance,
            &m.predicted_acceptance,
            &m.tokens_per_quality_feature,
        ];
        let mut sample = Self {
            run_id: m.run_id.clone(),
            model: m.model.clone(),
            ts,
            gross_add: m.gross_add,
            gross_del: m.gross_del,
            net_loc: m.net_loc,
            tiers: Tiers(metrics.map(|m| Some(Cow::Borrowed(m.tier.as_str())))),
            ..Self::default()
        };
        sample.set_values(metrics.map(|m| m.value));
        sample
    }

    /// The metric values, in [`COLUMNS`] order.
    const fn values(&self) -> [Option<f64>; 10] {
        [
            self.churn_pct,
            self.tokens_per_net_loc,
            self.tokens_per_clean_loc,
            self.context_efficiency,
            self.tool_fail_rate,
            self.wasted_tokens_est,
            self.test_pass_rate,
            self.spec_conformance,
            self.predicted_acceptance,
            self.tokens_per_quality_feat,
        ]
    }

    fn set_values(&mut self, values: [Option<f64>; 10]) {
        [
            self.churn_pct,
            self.tokens_per_net_loc,
            self.tokens_per_clean_loc,
            self.context_efficiency,
            self.tool_fail_rate,
            self.wasted_tokens_est,
            self.test_pass_rate,
            self.spec_conformance,
            self.predicted_acceptance,
            self.tokens_per_quality_feat,
        ] = values;
    }

    /// The ledger line without its newline. For a scored run it is byte for byte what `JSON.stringify` writes.
    #[must_use]
    pub fn to_line(&self) -> String {
        let mut out = String::from("{\"runId\":");
        write_text(&mut out, &self.run_id);
        out.push_str(",\"model\":");
        write_text(&mut out, &self.model);
        out.push_str(",\"ts\":");
        out.push_str(&self.ts.to_string());
        let counts = [
            ("grossAdd", Some(self.gross_add)),
            ("grossDel", Some(self.gross_del)),
            ("netLoc", Some(self.net_loc)),
        ];
        let values = COLUMNS.iter().map(|&(key, _)| key).zip(self.values());
        for (key, value) in counts.into_iter().chain(values) {
            out.push_str(",\"");
            out.push_str(key);
            out.push_str("\":");
            write_number(&mut out, value);
        }
        out.push_str(",\"tiers\":{");
        let tiers = COLUMNS
            .iter()
            .zip(&self.tiers.0)
            .filter_map(|(&(key, _), tier)| Some((key, tier.as_deref()?)));
        for (i, (key, tier)) in tiers.enumerate() {
            if i > 0 {
                out.push(',');
            }
            write_text(&mut out, key);
            out.push(':');
            write_text(&mut out, tier);
        }
        out.push_str("}}");
        out
    }
}

fn write_text(out: &mut String, text: &str) {
    out.push_str(&serde_json::to_string(text).expect("a string always serializes"));
}

fn write_number(out: &mut String, n: Option<f64>) {
    match n.filter(|n| n.is_finite()) {
        Some(n) => out.push_str(&js_num(n)),
        None => out.push_str("null"),
    }
}

/// Appends the run's line to the ledger at `path`, creating its folder. `ts` is the time of the run in ms.
///
/// `None` when nothing was recorded: a run without id or model, or a file that cannot be written. A capture
/// failure never fails the report.
pub fn record_eval_metrics(m: &EvalMetrics, ts: i64, path: &Path) -> Option<EvalMetricsSample> {
    if m.run_id.is_empty() || m.model.is_empty() {
        return None;
    }
    let sample = EvalMetricsSample::new(m, ts);
    let mut line = sample.to_line();
    line.push('\n');
    if let Some(folder) = path.parent().filter(|f| !f.as_os_str().is_empty()) {
        std::fs::create_dir_all(folder).ok()?;
    }
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(path)
        .ok()?;
    file.write_all(line.as_bytes()).ok()?;
    Some(sample)
}

// ── reading a ledger ─────────────────────────────────────────────────────────

/// What one ledger text held.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IngestStats {
    /// Lines that are valid rows.
    pub processed: usize,
    /// Rows newly added.
    pub inserted: usize,
    /// Valid rows whose id was already there.
    pub duplicates: usize,
    /// Lines left out: not JSON, a field missing, or a value the column cannot hold.
    pub skipped: usize,
}

/// Runs `add` on every line that holds something; it says `None` for a line to leave out and `Some(true)` for a
/// new row.
fn ingest(text: &str, mut add: impl FnMut(&str, &Value) -> Option<bool>) -> IngestStats {
    let mut stats = IngestStats::default();
    for line in text.split('\n').map(js_trim).filter(|l| !l.is_empty()) {
        let new = lucid_base::json::parse(line)
            .ok()
            .and_then(|v| add(line, &v));
        match new {
            Some(new) => {
                stats.processed += 1;
                stats.inserted += usize::from(new);
                stats.duplicates += usize::from(!new);
            }
            None => stats.skipped += 1,
        }
    }
    stats
}

/// The span of `new Date(ms)` that `DuckDB` takes as a timestamp: from the first JavaScript date to the end of
/// the year 9999.
const TIMES: std::ops::RangeInclusive<f64> = -8.64e15..=253_402_300_799_999.0;

/// A time column: whole ms, or `None` when the column cannot hold it.
fn timestamp(v: &Value) -> Option<i64> {
    let ms = v.as_f64()?.trunc();
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "a whole number inside TIMES fits i64 exactly"
    )]
    TIMES.contains(&ms).then_some(ms as i64)
}

/// An `INTEGER` column: the truncated number, or `None` outside 32 bits (and for NaN).
fn int32(n: f64) -> Option<f64> {
    let n = n.trunc();
    // Adding 0 turns -0 into 0, as the column does.
    (f64::from(i32::MIN)..=f64::from(i32::MAX))
        .contains(&n)
        .then_some(n + 0.0)
}

/// Whether a `DOUBLE` column takes `n`: a whole number is bound as an integer, which must fit 64 bits.
fn fits_double(n: f64) -> bool {
    const BOUND: f64 = 9_223_372_036_854_775_808.0;
    !n.is_finite() || n.fract() != 0.0 || (-BOUND..BOUND).contains(&n)
}

/// The metric columns of a line. `None` when one cannot be stored.
fn metric_columns(v: &Value) -> Option<[Option<f64>; 10]> {
    let mut values = [None; 10];
    for (i, (&(key, _), slot)) in COLUMNS.iter().zip(&mut values).enumerate() {
        let Some(n) = v.get(key).and_then(Value::as_f64).filter(|n| n.is_finite()) else {
            continue;
        };
        *slot = Some(if i == WASTED {
            int32(n)?
        } else if fits_double(n) {
            n + 0.0
        } else {
            return None;
        });
    }
    Some(values)
}

/// A key of a JSON object, which may hold half a surrogate pair.
#[derive(PartialEq, Eq, Hash)]
struct Key(Vec<u8>);

impl Borrow<[u8]> for Key {
    fn borrow(&self) -> &[u8] {
        &self.0
    }
}

impl<'de> Deserialize<'de> for Key {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Bytes;
        impl Visitor<'_> for Bytes {
            type Value = Key;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a key")
            }

            fn visit_bytes<E>(self, bytes: &[u8]) -> Result<Key, E> {
                Ok(Key(bytes.to_vec()))
            }
        }
        deserializer.deserialize_bytes(Bytes)
    }
}

/// Whether the line's `tiers` hold half a surrogate pair, which `DuckDB` refuses as JSON. The rest of the line
/// may hold one. Of several `tiers` the last counts.
fn broken_tiers(line: &str) -> bool {
    // Only an escape of this form can spell half a pair.
    if !(line.contains("\\ud") || line.contains("\\uD")) {
        return false;
    }
    serde_json::from_str::<HashMap<Key, &RawValue>>(line)
        .ok()
        .and_then(|fields| fields.get(b"tiers".as_slice()).copied())
        .is_some_and(|tiers| serde_json::from_str::<Value>(tiers.get()).is_err())
}

fn eval_row(line: &str, v: &Value) -> Option<EvalMetricsSample> {
    let text = |key: &str| v.get(key).and_then(Value::as_str);
    let count = |key: &str| v.get(key).and_then(Value::as_f64).and_then(int32);
    let tiers = v.get("tiers").filter(|t| t.is_object() || t.is_array())?;
    let mut sample = EvalMetricsSample {
        run_id: text("runId").filter(|id| !id.is_empty())?.to_owned(),
        model: text("model")?.to_owned(),
        ts: timestamp(v.get("ts")?)?,
        gross_add: count("grossAdd")?,
        gross_del: count("grossDel")?,
        net_loc: count("netLoc")?,
        tiers: Tiers::read(tiers),
        ..EvalMetricsSample::default()
    };
    sample.set_values(metric_columns(v)?);
    (!broken_tiers(line)).then_some(sample)
}

/// Which rows of a ledger to read.
#[derive(Debug, Clone, Copy, Default)]
pub struct Window<'a> {
    /// From this time on, in ms.
    pub since_ms: Option<i64>,
    /// Before this time, in ms.
    pub until_ms: Option<i64>,
    /// This model alone.
    pub model: Option<&'a str>,
}

impl Window<'_> {
    fn holds(&self, ts: i64, model: &str) -> bool {
        self.since_ms.is_none_or(|since| ts >= since)
            && self.until_ms.is_none_or(|until| ts < until)
            && self.model.is_none_or(|m| m == model)
    }
}

/// The metrics rows of one or more ledger texts.
#[derive(Debug, Clone, Default)]
pub struct EvalLedger {
    ids: HashSet<String>,
    rows: Vec<EvalMetricsSample>,
}

impl EvalLedger {
    /// Adds every row of a ledger text. A run id already there is not added again.
    pub fn ingest(&mut self, text: &str) -> IngestStats {
        ingest(text, |line, v| {
            let row = eval_row(line, v)?;
            let new = self.ids.insert(row.run_id.clone());
            if new {
                self.rows.push(row);
            }
            Some(new)
        })
    }

    /// The rows in `window`, oldest first.
    #[must_use]
    pub fn rows(&self, window: Window<'_>) -> Vec<&EvalMetricsSample> {
        let mut rows: Vec<&EvalMetricsSample> = self
            .rows
            .iter()
            .filter(|r| window.holds(r.ts, &r.model))
            .collect();
        rows.sort_by_key(|r| r.ts);
        rows
    }
}

/// One model call of the latency ledger.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ApiLatencyCall {
    /// The model.
    pub model: String,
    /// When the prompt was sent, in ms since 1970.
    pub ts: i64,
    /// Time to the first token.
    pub ttft_ms: f64,
    /// Time to the end.
    pub total_ms: f64,
    /// Whether the turn ended without an error.
    pub ok: bool,
}

/// `Number(v)` of a column that may be any JSON; `None` where JavaScript throws.
fn coerced(v: &Value) -> Option<f64> {
    match v {
        Value::Object(o) if o.contains_key("toString") => None,
        _ => Some(js_number(v)),
    }
}

/// The columns nothing reads back still decide whether the row is stored.
fn provenance_fits(v: &Value) -> bool {
    let given = |key: &str| v.get(key).filter(|x| !x.is_null());
    ["tokensIn", "tokensOut"]
        .iter()
        .all(|key| given(key).is_none_or(|x| coerced(x).and_then(int32).is_some()))
        && given("costUsd").is_none_or(|x| coerced(x).is_some_and(fits_double))
        && given("sessionId").is_none_or(|x| match x {
            Value::Array(_) | Value::Object(_) => false,
            Value::Number(n) => n.as_f64().is_some_and(fits_double),
            _ => true,
        })
}

fn latency_row(v: &Value) -> Option<(&str, ApiLatencyCall)> {
    let text = |key: &str| v.get(key).and_then(Value::as_str);
    let ms = |key: &str| {
        v.get(key)
            .and_then(Value::as_f64)
            .and_then(|n| int32(n.max(0.0)))
    };
    let call = ApiLatencyCall {
        model: text("model")?.to_owned(),
        ts: timestamp(v.get("ts")?)?,
        ttft_ms: ms("ttftMs")?,
        total_ms: ms("totalMs")?,
        ok: v.get("ok")?.as_bool()?,
    };
    let id = text("id").filter(|id| !id.is_empty())?;
    provenance_fits(v).then_some((id, call))
}

/// The calls of one or more latency ledger texts.
#[derive(Debug, Clone, Default)]
pub struct LatencyLedger {
    ids: HashSet<String>,
    calls: Vec<ApiLatencyCall>,
}

/// Which turns [`LatencyLedger::calls`] reads.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Turns {
    /// The successful ones: a stall is not a latency.
    #[default]
    Successful,
    /// Failed ones too.
    All,
}

impl LatencyLedger {
    /// Adds every call of a ledger text. An id already there is not added again.
    pub fn ingest(&mut self, text: &str) -> IngestStats {
        ingest(text, |_, v| {
            let (id, call) = latency_row(v)?;
            let new = self.ids.insert(id.to_owned());
            if new {
                self.calls.push(call);
            }
            Some(new)
        })
    }

    /// The calls in `window`, oldest first.
    #[must_use]
    pub fn calls(&self, window: Window<'_>, turns: Turns) -> Vec<&ApiLatencyCall> {
        let mut calls: Vec<&ApiLatencyCall> = self
            .calls
            .iter()
            .filter(|c| (turns == Turns::All || c.ok) && window.holds(c.ts, &c.model))
            .collect();
        calls.sort_by_key(|c| c.ts);
        calls
    }
}

// ── the rollup of the metrics ledger ─────────────────────────────────────────

/// One metric over a model's runs.
#[derive(Debug, Clone, PartialEq)]
pub struct MetricAgg {
    /// Mean over the runs that had a value, to one decimal.
    pub mean: Option<f64>,
    /// How many runs had one.
    pub n: usize,
    /// Their evidence tier.
    pub tier: String,
}

/// One model's runs.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelEvalRollup {
    /// The model.
    pub model: String,
    /// Its runs.
    pub runs: usize,
    /// Net lines over all of them.
    pub total_net_loc: f64,
    /// Indexed as [`COLUMNS`].
    metrics: [MetricAgg; 10],
}

impl ModelEvalRollup {
    /// The aggregate of a metric by its ledger name, such as `toolFailRate`.
    #[must_use]
    pub fn metric(&self, key: &str) -> Option<&MetricAgg> {
        let at = COLUMNS.iter().position(|&(k, _)| k == key)?;
        self.metrics.get(at)
    }
}

fn mean(values: &[f64]) -> Option<f64> {
    let count = u32::try_from(values.len()).unwrap_or(u32::MAX);
    (count > 0).then(|| round1(values.iter().fold(0.0, |s, x| s + x) / f64::from(count)))
}

fn aggregate_one(rows: &[&EvalMetricsSample], column: usize) -> MetricAgg {
    let mut values = Vec::new();
    let mut tier = None;
    for r in rows {
        if let Some(v) = r.values()[column] {
            values.push(v);
            tier = r.tiers.0[column].as_deref().or(tier);
        }
    }
    if values.is_empty() {
        tier = rows.iter().find_map(|r| r.tiers.0[column].as_deref());
    }
    MetricAgg {
        mean: mean(&values),
        n: values.len(),
        tier: tier.unwrap_or("needs_signal").to_owned(),
    }
}

/// Every model's runs, means over the runs that had a signal (an absent one is never 0), most runs first.
#[must_use]
pub fn aggregate_eval_metrics<'a>(
    rows: impl IntoIterator<Item = &'a EvalMetricsSample>,
) -> Vec<ModelEvalRollup> {
    let mut by_model: Keyed<'_, Vec<&EvalMetricsSample>> = Keyed::new();
    for r in rows {
        by_model.entry(&r.model, Vec::new).push(r);
    }
    let mut models = by_model.entries;
    models.sort_by_key(|(_, runs)| std::cmp::Reverse(runs.len()));
    models
        .into_iter()
        .map(|(model, runs)| ModelEvalRollup {
            model: model.to_owned(),
            runs: runs.len(),
            total_net_loc: runs.iter().fold(0.0, |s, r| s + r.net_loc),
            metrics: std::array::from_fn(|column| aggregate_one(&runs, column)),
        })
        .collect()
}

/// A mean with its unit.
fn mean_text(column: usize, v: f64) -> String {
    match COLUMNS[column].0 {
        "tokensPerNetLoc" | "tokensPerCleanLoc" => format!("{} gen/line", js_num(round1(v))),
        "contextEfficiency" => format!("{}x", js_num(round1(v))),
        "wastedTokensEst" => format!("~{}", ktok(js_round(v))),
        "predictedAcceptance" => format!("{}/100", js_num(round1(v))),
        "tokensPerQualityFeat" => format!("{}/feature", ktok(js_round(v))),
        _ => format!("{}%", js_num(round1(v))),
    }
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

/// The cross-run rollup: net lines by model and one table of means per model.
#[must_use]
pub fn render_eval_metrics_markdown<'a>(
    rows: impl IntoIterator<Item = &'a EvalMetricsSample>,
    when: Option<&str>,
) -> String {
    let rows: Vec<&EvalMetricsSample> = rows.into_iter().collect();
    let models = aggregate_eval_metrics(rows.iter().copied());
    let when = when
        .filter(|w| !w.is_empty())
        .map_or_else(String::new, |w| format!(" - {w}"));
    let mut lines = vec![
        "# Model Evaluation Rollup".to_owned(),
        String::new(),
        format!(
            "_{} run{} across {} model{}{when}_",
            rows.len(),
            plural(rows.len()),
            models.len(),
            plural(models.len())
        ),
        String::new(),
    ];
    if models.is_empty() {
        lines.extend([
            "_No runs recorded yet. Generate a run report to start the ledger._".to_owned(),
            String::new(),
        ]);
        return lines.join("\n");
    }
    lines.extend(["## Net lines kept by model".to_owned(), String::new()]);
    xychart(
        &mut lines,
        "Net LOC by model",
        models.iter().map(|m| m.model.clone()),
        models.iter().map(|m| m.total_net_loc),
    );
    for m in &models {
        lines.extend([
            format!(
                "## {} ({} run{} - {} net LOC)",
                m.model,
                m.runs,
                plural(m.runs),
                js_num(m.total_net_loc)
            ),
            String::new(),
            row(&["Metric", "Mean", "Signal", "Basis"]),
            row(&["---", "---", "---", "---"]),
        ]);
        for column in REPORT_ORDER {
            let a = &m.metrics[column];
            let value = a
                .mean
                .map_or_else(|| "no signal".to_owned(), |v| mean_text(column, v));
            let coverage = format!("{}/{}", a.n, m.runs);
            lines.push(row(&[COLUMNS[column].1, &value, &coverage, &a.tier]));
        }
        lines.push(String::new());
    }
    lines.join("\n")
}

// ── latency by model and Eastern hour ────────────────────────────────────────

const ZONE: &str = "America/New_York";
const BUSINESS: (u8, u8) = (8, 17);
/// 1883-11-18T17:00:00Z, when New York left local mean time (-04:56:02).
const STANDARD_TIME_FROM_MS: i64 = -2_717_650_800_000;

static EASTERN: LazyLock<jiff::tz::TimeZone> =
    LazyLock::new(|| jiff::tz::TimeZone::get(ZONE).expect("jiff bundles the time zone database"));

/// The hour of the day in New York at `ts`, and whether it is in business hours (08:00 to 17:00).
///
/// # Panics
///
/// Only without the `America/New_York` zone, which the database bundled with jiff holds.
#[must_use]
pub fn hour_et(ts: i64) -> (u8, bool) {
    let offset = if ts < STANDARD_TIME_FROM_MS {
        // Also for the times jiff cannot hold, before the year -9999.
        -17_762
    } else {
        // Only the last day of 9999 is past jiff's range, and it is winter time.
        jiff::Timestamp::from_millisecond(ts).map_or(-18_000, |t| EASTERN.to_offset(t).seconds())
    };
    let in_day = ts
        .saturating_add(i64::from(offset) * 1000)
        .rem_euclid(86_400_000);
    let hour = u8::try_from(in_day / 3_600_000).expect("an hour of a day is below 24");
    (hour, (BUSINESS.0..BUSINESS.1).contains(&hour))
}

/// The nearest-rank percentile; 0 for no numbers.
#[must_use]
pub fn percentile(numbers: &[f64], p: f64) -> f64 {
    let mut sorted = numbers.to_vec();
    sorted.sort_by(f64::total_cmp);
    let Some(last) = sorted.len().checked_sub(1) else {
        return 0.0;
    };
    let len = f64::from(u32::try_from(sorted.len()).unwrap_or(u32::MAX));
    let rank = ((p / 100.0) * len).ceil() - 1.0;
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a float to usize cast saturates, and NaN and negatives give 0"
    )]
    let at = rank as usize;
    sorted[at.min(last)]
}

/// The calls of one hour of the day.
#[derive(Debug, Clone, PartialEq)]
#[expect(missing_docs, reason = "hour, count, mean and percentiles")]
pub struct LatencyBucket {
    pub hour_et: u8,
    pub calls: usize,
    pub avg: f64,
    pub p50: f64,
    pub p95: f64,
}

/// One model's calls.
#[derive(Debug, Clone, PartialEq)]
#[expect(missing_docs, reason = "model, count, percentiles and hours")]
pub struct ModelLatency {
    pub model: String,
    pub calls: usize,
    pub p50: f64,
    pub p95: f64,
    pub by_hour: Vec<LatencyBucket>,
}

/// What a rollup covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(missing_docs, reason = "a week or a month")]
#[non_exhaustive]
pub enum Period {
    Weekly,
    Monthly,
}

/// Which time of a call is measured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum LatencyMetric {
    /// To the first token.
    Ttft,
    /// The whole round trip.
    Total,
}

impl LatencyMetric {
    const fn label(self) -> &'static str {
        match self {
            Self::Ttft => "TTFT",
            Self::Total => "total",
        }
    }
}

/// Which hours count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Hours {
    /// 08:00 to 17:00 Eastern.
    Business,
    /// Round the clock.
    All,
}

/// Latency per model and Eastern hour.
#[derive(Debug, Clone, PartialEq)]
pub struct LatencyRollup {
    /// The period.
    pub period: Period,
    /// The measured time.
    pub metric: LatencyMetric,
    /// Most calls first.
    pub models: Vec<ModelLatency>,
}

/// Rolls calls up into per-model, per-hour percentiles.
#[must_use]
pub fn rollup_latency<'a>(
    calls: impl IntoIterator<Item = &'a ApiLatencyCall>,
    period: Period,
    metric: LatencyMetric,
    hours: Hours,
) -> LatencyRollup {
    #[derive(Default)]
    struct Times {
        all: Vec<f64>,
        by_hour: BTreeMap<u8, Vec<f64>>,
    }
    let mut by_model: Keyed<'_, Times> = Keyed::new();
    for c in calls {
        let (hour, business) = hour_et(c.ts);
        if hours == Hours::Business && !business {
            continue;
        }
        let v = match metric {
            LatencyMetric::Ttft => c.ttft_ms,
            LatencyMetric::Total => c.total_ms,
        };
        let times = by_model.entry(&c.model, Times::default);
        times.all.push(v);
        times.by_hour.entry(hour).or_default().push(v);
    }
    let mut models = by_model.entries;
    models.sort_by_key(|(_, m)| std::cmp::Reverse(m.all.len()));
    let at = |times: &[f64], p: f64| js_round(percentile(times, p));
    let models = models
        .into_iter()
        .map(|(model, m)| ModelLatency {
            model: model.to_owned(),
            calls: m.all.len(),
            p50: at(&m.all, 50.0),
            p95: at(&m.all, 95.0),
            by_hour: m
                .by_hour
                .into_iter()
                .map(|(hour_et, times)| LatencyBucket {
                    hour_et,
                    calls: times.len(),
                    avg: js_round(
                        times.iter().fold(0.0, |s, x| s + x)
                            / f64::from(u32::try_from(times.len()).unwrap_or(u32::MAX)),
                    ),
                    p50: at(&times, 50.0),
                    p95: at(&times, 95.0),
                })
                .collect(),
        })
        .collect();
    LatencyRollup {
        period,
        metric,
        models,
    }
}

/// A model's change against the period before; `None` for a model new in this one.
#[derive(Debug, Clone, PartialEq)]
#[expect(
    missing_docs,
    reason = "percentiles now, before and the change in percent"
)]
pub struct LatencyDelta {
    pub model: String,
    pub p50: f64,
    pub p95: f64,
    pub prev_p50: Option<f64>,
    pub prev_p95: Option<f64>,
    pub delta_p50_pct: Option<f64>,
    pub delta_p95_pct: Option<f64>,
}

/// Week over week or month over month, per model of `current`.
#[must_use]
pub fn compare_rollup(
    current: &LatencyRollup,
    previous: Option<&LatencyRollup>,
) -> Vec<LatencyDelta> {
    let change = |a: f64, b: f64| {
        if b > 0.0 {
            js_round(((a - b) / b) * 100.0)
        } else {
            0.0
        }
    };
    let before: HashMap<&str, &ModelLatency> = previous
        .iter()
        .flat_map(|r| &r.models)
        .map(|p| (p.model.as_str(), p))
        .collect();
    current
        .models
        .iter()
        .map(|m| {
            let p = before.get(m.model.as_str());
            LatencyDelta {
                model: m.model.clone(),
                p50: m.p50,
                p95: m.p95,
                prev_p50: p.map(|p| p.p50),
                prev_p95: p.map(|p| p.p95),
                delta_p50_pct: p.map(|p| change(m.p50, p.p50)),
                delta_p95_pct: p.map(|p| change(m.p95, p.p95)),
            }
        })
        .collect()
}

/// The rollup as markdown: a chart of the median by hour per model, and a comparison when there is a period
/// before.
#[must_use]
pub fn render_latency_markdown(rollup: &LatencyRollup, previous: Option<&LatencyRollup>) -> String {
    let (period, versus) = match rollup.period {
        Period::Weekly => ("Weekly", "Week-over-week"),
        Period::Monthly => ("Monthly", "Month-over-month"),
    };
    let kind = rollup.metric.label();
    let mut lines = vec![
        format!("# Model Latency Rollup - {period}"),
        String::new(),
        format!(
            "_business hours {:02}:00-{:02}:00 {ZONE} - {kind} p50 by hour_",
            BUSINESS.0, BUSINESS.1
        ),
        String::new(),
    ];
    for m in &rollup.models {
        lines.extend([
            format!(
                "## {} - {kind} p50 by hour ({} calls - p50 {} - p95 {})",
                m.model,
                m.calls,
                fmt_ms(m.p50),
                fmt_ms(m.p95)
            ),
            String::new(),
        ]);
        xychart(
            &mut lines,
            &format!("{} {kind} p50 (ms) by hour ET", m.model),
            m.by_hour.iter().map(|b| format!("{:02}:00", b.hour_et)),
            m.by_hour.iter().map(|b| b.p50),
        );
    }
    if previous.is_some() {
        lines.extend([
            format!("## {versus} comparison"),
            String::new(),
            row(&["Model", "p50", "prev p50", "change", "p95 change"]),
            row(&["---", "---", "---", "---", "---"]),
        ]);
        let percent = |n: Option<f64>| {
            n.map_or_else(
                || "-".to_owned(),
                |n| {
                    let sign = if n > 0.0 { "+" } else { "" };
                    format!("{sign}{}%", js_num(n))
                },
            )
        };
        for d in compare_rollup(rollup, previous) {
            lines.push(row(&[
                &d.model,
                &fmt_ms(d.p50),
                &d.prev_p50.map_or_else(|| "-".to_owned(), fmt_ms),
                &percent(d.delta_p50_pct),
                &percent(d.delta_p95_pct),
            ]));
        }
        lines.push(String::new());
    }
    lines.join("\n")
}

/// What `POST /api/eval/rollup` saves, from the texts of the two ledgers (`None` for a ledger that does not
/// exist): the metrics rollup, then the weekly TTFT rollup when a successful call fell in business hours.
#[must_use]
pub fn rollup_markdown(metrics: Option<&str>, latency: Option<&str>) -> String {
    let mut evals = EvalLedger::default();
    if let Some(text) = metrics {
        evals.ingest(text);
    }
    let mut markdown = render_eval_metrics_markdown(evals.rows(Window::default()), None);
    let mut calls = LatencyLedger::default();
    if let Some(text) = latency {
        calls.ingest(text);
    }
    let rollup = rollup_latency(
        calls.calls(Window::default(), Turns::Successful),
        Period::Weekly,
        LatencyMetric::Ttft,
        Hours::Business,
    );
    if !rollup.models.is_empty() {
        markdown.push_str("\n\n");
        markdown.push_str(&render_latency_markdown(&rollup, None));
    }
    markdown
}
