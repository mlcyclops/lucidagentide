// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/loop_runlog.ts` (ADR-0055): one JSON line per finished loop and the pure
//! aggregator over that history. No I/O and no clock; `goal_memory` appends and reads the file.

use crate::js;
use crate::loop_report::{LoopMetrics, LoopOutcome, stall_signature};
use lucid_policy::json::Value;
use std::collections::HashMap;
use std::fmt;

/// One finished loop. The numbers are `f64` because a line read back can hold any JSON number.
/// `Debug` leaves out the goal, reason and command.
#[derive(Clone, PartialEq)]
pub struct LoopRunRecord {
    /// Completion time, epoch ms.
    pub ts: f64,
    /// The loop id.
    pub id: String,
    /// The goal.
    pub goal: String,
    /// `met`, `stopped`, `cancelled`, `error`, or whatever an older line holds.
    pub outcome: String,
    /// Why it ended.
    pub outcome_reason: String,
    /// Iterations run.
    pub iterations: f64,
    /// Iteration cap.
    pub max_iters: f64,
    /// Wall time in ms.
    pub duration_ms: f64,
    /// Total tool calls.
    pub tools: f64,
    /// Tool calls by type, in first-seen order.
    pub tools_by_type: Vec<(String, f64)>,
    /// Lines added; 0 outside a git repo.
    pub added: f64,
    /// Lines removed.
    pub removed: f64,
    /// `false`: added and removed are unknown, not zero.
    pub has_loc: bool,
    /// Errors recorded.
    pub errors: f64,
    /// Websites touched.
    pub websites: f64,
    /// Dollars spent; 0 when unknown.
    pub spend_usd: f64,
    /// `false`: the spend is unknown, not $0.
    pub has_spend: bool,
    /// The verification command.
    pub command: Option<String>,
}

impl fmt::Debug for LoopRunRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LoopRunRecord")
            .field("ts", &self.ts)
            .field("id", &self.id)
            .field("outcome", &self.outcome)
            .field("iterations", &self.iterations)
            .finish_non_exhaustive()
    }
}

/// A count of items as a JS number.
fn count(n: usize) -> f64 {
    u32::try_from(n).map_or(f64::from(u32::MAX), f64::from)
}

/// The ledger record of a finished run; the caller supplies the loop id and the time.
pub fn to_run_record(m: &LoopMetrics, id: &str, ts: f64) -> LoopRunRecord {
    let tools_by_type: Vec<(String, f64)> = m
        .tool_calls
        .iter()
        .map(|(k, v)| (k.clone(), f64::from(*v)))
        .collect();
    LoopRunRecord {
        ts,
        id: id.to_owned(),
        goal: m.goal.clone(),
        outcome: m.outcome.as_str().to_owned(),
        outcome_reason: m.outcome_reason.clone(),
        iterations: f64::from(m.iterations),
        max_iters: f64::from(m.max_iters),
        duration_ms: m.duration_ms,
        tools: tools_by_type.iter().map(|(_, v)| v).sum(),
        tools_by_type,
        added: f64::from(m.loc.map_or(0, |l| l.added)),
        removed: f64::from(m.loc.map_or(0, |l| l.removed)),
        has_loc: m.loc.is_some(),
        errors: count(m.errors.len()),
        websites: count(m.websites.len()),
        spend_usd: m.spend_usd.unwrap_or(0.0),
        has_spend: m.spend_usd.is_some(),
        command: m.command.clone(),
    }
}

/// The record as one JSONL line without the newline, byte for byte what `JSON.stringify` writes.
pub fn run_record_line(r: &LoopRunRecord) -> String {
    let text = |s: &str| serde_json::Value::from(s).to_string();
    let number = |x: f64| {
        if x.is_finite() {
            js::number_to_string(x)
        } else {
            "null".to_owned()
        }
    };
    let by_type: Vec<String> = r
        .tools_by_type
        .iter()
        .map(|(k, v)| format!("{}:{}", text(k), number(*v)))
        .collect();
    let mut fields = vec![
        ("ts", number(r.ts)),
        ("id", text(&r.id)),
        ("goal", text(&r.goal)),
        ("outcome", text(&r.outcome)),
        ("outcomeReason", text(&r.outcome_reason)),
        ("iterations", number(r.iterations)),
        ("maxIters", number(r.max_iters)),
        ("durationMs", number(r.duration_ms)),
        ("tools", number(r.tools)),
        ("toolsByType", format!("{{{}}}", by_type.join(","))),
        ("added", number(r.added)),
        ("removed", number(r.removed)),
        ("hasLoc", r.has_loc.to_string()),
        ("errors", number(r.errors)),
        ("websites", number(r.websites)),
        ("spendUsd", number(r.spend_usd)),
        ("hasSpend", r.has_spend.to_string()),
    ];
    if let Some(command) = &r.command {
        fields.push(("command", text(command)));
    }
    let body: Vec<String> = fields
        .into_iter()
        .map(|(k, v)| format!("\"{k}\":{v}"))
        .collect();
    format!("{{{}}}", body.join(","))
}

/// `String(v)`, with null as `""` (the TS `?? ""`, and how `Array#join` prints it).
fn js_text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => js::number_to_string(*n),
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(js_text).collect::<Vec<_>>().join(","),
        Value::Object(_) => "[object Object]".to_owned(),
    }
}

/// `Number(v) || 0`.
fn number_or_zero(v: Option<&Value>) -> f64 {
    let n = match v {
        None | Some(Value::Object(_)) => f64::NAN,
        Some(Value::Null) => 0.0,
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        Some(Value::Number(n)) => *n,
        Some(Value::String(s)) => js::string_to_number(s),
        Some(array @ Value::Array(_)) => js::string_to_number(&js_text(array)),
    };
    if n.is_nan() || n == 0.0 { 0.0 } else { n }
}

/// One line, or `None` when it is not a record.
fn parse_record(line: &str) -> Option<LoopRunRecord> {
    let o = Value::parse(line).ok()?;
    let text = |k: &str| o.get(k).and_then(Value::as_str).map(str::to_owned);
    let number = |k: &str| number_or_zero(o.get(k));
    let flag = |k: &str| o.get(k).and_then(Value::as_bool) == Some(true);
    let tools_by_type = match o.get("toolsByType") {
        Some(Value::Object(rows)) => rows
            .iter()
            .map(|(k, v)| (k.clone(), number_or_zero(Some(v))))
            .collect(),
        Some(Value::Array(rows)) => rows
            .iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), number_or_zero(Some(v))))
            .collect(),
        _ => Vec::new(),
    };
    Some(LoopRunRecord {
        ts: number("ts"),
        id: text("id")?,
        goal: text("goal")?,
        outcome: text("outcome")?,
        outcome_reason: o.get("outcomeReason").map_or_else(String::new, js_text),
        iterations: number("iterations"),
        max_iters: number("maxIters"),
        duration_ms: number("durationMs"),
        tools: number("tools"),
        tools_by_type,
        added: number("added"),
        removed: number("removed"),
        has_loc: flag("hasLoc"),
        errors: number("errors"),
        websites: number("websites"),
        spend_usd: number("spendUsd"),
        has_spend: flag("hasSpend"),
        command: text("command"),
    })
}

/// The records of a run log. A malformed or foreign line is skipped, never fatal.
pub fn parse_run_log(content: &str) -> Vec<LoopRunRecord> {
    content
        .split('\n')
        .map(js::trim)
        .filter(|l| !l.is_empty())
        .filter_map(parse_record)
        .collect()
}

/// A recurring reason runs did not succeed. `Debug` leaves out the reason.
#[derive(Clone, PartialEq, Eq)]
pub struct Blocker {
    /// The first full reason seen with this signature.
    pub reason: String,
    /// Runs that ended this way.
    pub count: usize,
}

impl fmt::Debug for Blocker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Blocker")
            .field("count", &self.count)
            .finish_non_exhaustive()
    }
}

/// The evaluation numbers over a run history.
#[derive(Clone, Debug, PartialEq)]
pub struct RunStats {
    /// Runs.
    pub runs: usize,
    /// Runs that met their condition.
    pub succeeded: usize,
    /// `succeeded / runs`, 0 without runs.
    pub success_rate: f64,
    /// Mean iterations of the successful runs.
    pub avg_iters_to_succeed: f64,
    /// Mean wall time.
    pub avg_duration_ms: f64,
    /// Sum of tool calls.
    pub total_tools: f64,
    /// Tool calls by type, in first-seen order.
    pub tools_by_type: Vec<(String, f64)>,
    /// Sum of lines added.
    pub total_added: f64,
    /// Sum of lines removed.
    pub total_removed: f64,
    /// Sum of errors.
    pub total_errors: f64,
    /// Spend over the runs that reported it.
    pub total_spend_usd: f64,
    /// Unsuccessful runs by reason, most common first.
    pub top_blockers: Vec<Blocker>,
}

/// Aggregate a history. Reasons that differ only in digits and punctuation count as one blocker.
pub fn aggregate_runs(records: &[LoopRunRecord]) -> RunStats {
    let met = |r: &&LoopRunRecord| r.outcome == LoopOutcome::Met.as_str();
    let succeeded = records.iter().filter(met).count();
    let sum = |f: fn(&LoopRunRecord) -> f64| records.iter().fold(0.0, |a, r| a + f(r));

    let mut tools_by_type: Vec<(String, f64)> = Vec::new();
    let mut type_at: HashMap<&str, usize> = HashMap::new();
    let mut blockers: Vec<Blocker> = Vec::new();
    let mut blocker_at: HashMap<String, usize> = HashMap::new();
    for r in records {
        for (kind, n) in &r.tools_by_type {
            let i = *type_at.entry(kind).or_insert_with(|| {
                tools_by_type.push((kind.clone(), 0.0));
                tools_by_type.len() - 1
            });
            tools_by_type[i].1 += if n.is_nan() { 0.0 } else { *n };
        }
        if met(&r) {
            continue;
        }
        let or_unspecified = |s: String| {
            if s.is_empty() {
                "(unspecified)".to_owned()
            } else {
                s
            }
        };
        let i = *blocker_at
            .entry(or_unspecified(stall_signature(&r.outcome_reason)))
            .or_insert_with(|| {
                blockers.push(Blocker {
                    reason: or_unspecified(r.outcome_reason.clone()),
                    count: 0,
                });
                blockers.len() - 1
            });
        blockers[i].count += 1;
    }
    blockers.sort_by_key(|b| std::cmp::Reverse(b.count));

    let ratio = |total: f64, n: usize| if n == 0 { 0.0 } else { total / count(n) };
    RunStats {
        runs: records.len(),
        succeeded,
        success_rate: ratio(count(succeeded), records.len()),
        avg_iters_to_succeed: ratio(
            records
                .iter()
                .filter(met)
                .fold(0.0, |a, r| a + r.iterations),
            succeeded,
        ),
        avg_duration_ms: ratio(sum(|r| r.duration_ms), records.len()),
        total_tools: sum(|r| r.tools),
        tools_by_type,
        total_added: sum(|r| r.added),
        total_removed: sum(|r| r.removed),
        total_errors: sum(|r| r.errors),
        total_spend_usd: sum(|r| if r.has_spend { r.spend_usd } else { 0.0 }),
        top_blockers: blockers,
    }
}

/// `12 runs · 75% met · ~3.2 iters to win`.
pub fn summarize_run_stats(s: &RunStats) -> String {
    if s.runs == 0 {
        return "no loop runs yet".to_owned();
    }
    let iters = if s.avg_iters_to_succeed == 0.0 || s.avg_iters_to_succeed.is_nan() {
        String::new()
    } else {
        format!(
            " · ~{} iters to win",
            js::to_fixed(s.avg_iters_to_succeed, 1)
        )
    };
    format!(
        "{} run{} · {}% met{iters}",
        s.runs,
        if s.runs == 1 { "" } else { "s" },
        js::number_to_string(js::round(s.success_rate * 100.0))
    )
}
