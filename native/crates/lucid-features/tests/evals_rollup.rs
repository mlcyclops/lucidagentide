// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `harness/brief/eval_metrics_report.test.ts`, `harness/memory/eval_metrics_ingest.test.ts`,
//! `latency_ingest.test.ts` and `desktop/eval_metrics_log.test.ts`, ported. The ledgers are read in memory here.

use lucid_features::evals::metrics::{
    Checklist, EvalMetrics, FileChange, RunRecord, TestCounts, Tokens, ToolFailure, compute,
};
use lucid_features::evals::rollup::{
    ApiLatencyCall, EvalLedger, EvalMetricsSample, Hours, IngestStats, LatencyLedger,
    LatencyMetric, Period, Tiers, Turns, Window, aggregate_eval_metrics, record_eval_metrics,
    render_eval_metrics_markdown, rollup_latency, rollup_markdown,
};
use serde_json::json;

// ── the rollup of the rows ───────────────────────────────────────────────────

fn sample(run_id: &str) -> EvalMetricsSample {
    EvalMetricsSample {
        run_id: run_id.to_owned(),
        model: "claude-opus-4-8".to_owned(),
        gross_add: 60.0,
        gross_del: 5.0,
        net_loc: 55.0,
        churn_pct: Some(8.0),
        tokens_per_net_loc: Some(40.0),
        context_efficiency: Some(6.8),
        tool_fail_rate: Some(10.0),
        wasted_tokens_est: Some(300.0),
        tiers: tiers(&[
            ("churnPct", "proxy"),
            ("tokensPerNetLoc", "proxy"),
            ("tokensPerCleanLoc", "needs_signal"),
            ("contextEfficiency", "direct"),
            ("toolFailRate", "direct"),
            ("wastedTokensEst", "proxy"),
            ("testPassRate", "needs_signal"),
            ("specConformance", "needs_signal"),
            ("predictedAcceptance", "needs_signal"),
            ("tokensPerQualityFeat", "needs_signal"),
        ]),
        ..EvalMetricsSample::default()
    }
}

fn tiers(list: &[(&str, &str)]) -> Tiers {
    let mut tiers = Tiers::default();
    for (metric, tier) in list {
        tiers.set(metric, tier);
    }
    tiers
}

#[test]
fn aggregates_per_model_mean_total_and_run_count() {
    let rows = [
        EvalMetricsSample {
            tool_fail_rate: Some(10.0),
            net_loc: 50.0,
            ..sample("a")
        },
        EvalMetricsSample {
            tool_fail_rate: Some(20.0),
            net_loc: 30.0,
            ..sample("b")
        },
    ];
    let models = aggregate_eval_metrics(&rows);
    assert_eq!((models[0].runs, models[0].total_net_loc), (2, 80.0));
    let agg = models[0].metric("toolFailRate").expect("a metric");
    assert_eq!(
        (agg.mean, agg.n, agg.tier.as_str()),
        (Some(15.0), 2, "direct")
    );
}

#[test]
fn a_metric_is_averaged_only_over_runs_that_had_it() {
    let mut with_tests = sample("b");
    with_tests.test_pass_rate = Some(100.0);
    with_tests.tiers.set("testPassRate", "direct");
    let rows = [sample("a"), with_tests];
    let models = aggregate_eval_metrics(&rows);
    let agg = models[0].metric("testPassRate").expect("a metric");
    assert_eq!(
        (agg.mean, agg.n, agg.tier.as_str()),
        (Some(100.0), 1, "direct")
    );
}

#[test]
fn a_metric_with_no_coverage_stays_null() {
    let rows = [sample("r")];
    let models = aggregate_eval_metrics(&rows);
    let agg = models[0].metric("specConformance").expect("a metric");
    assert_eq!(
        (agg.mean, agg.n, agg.tier.as_str()),
        (None, 0, "needs_signal")
    );
}

#[test]
fn models_sort_by_run_volume() {
    let rows = [
        EvalMetricsSample {
            model: "haiku-4-5".to_owned(),
            ..sample("h1")
        },
        sample("o1"),
        sample("o2"),
    ];
    let models = aggregate_eval_metrics(&rows);
    let names: Vec<&str> = models.iter().map(|m| m.model.as_str()).collect();
    assert_eq!(names, ["claude-opus-4-8", "haiku-4-5"]);
}

#[test]
fn renders_chart_tables_and_no_signal_in_ascii() {
    let md = render_eval_metrics_markdown(&[sample("r")], Some("2026-07-15"));
    assert!(md.contains("# Model Evaluation Rollup"));
    assert!(md.contains("xychart-beta"));
    assert!(md.contains("Net LOC by model"));
    assert!(md.contains("no signal"));
    assert!(md.contains("| Tool-call failure rate |"));
    assert!(md.is_ascii());
}

#[test]
fn an_empty_ledger_reads_as_a_note() {
    let md = render_eval_metrics_markdown(&[], None);
    assert!(md.contains("No runs recorded yet"));
    assert!(!md.contains("xychart"));
    assert_eq!(rollup_markdown(None, None), md);
}

// ── the metrics ledger ───────────────────────────────────────────────────────

/// 2026-07-07T14:00:00Z, a Tuesday at 10:00 in New York.
const T0: i64 = 1_783_432_800_000;

fn run_no_signals() -> RunRecord {
    RunRecord {
        run_id: "run-a".to_owned(),
        model: "claude-opus-4-8".to_owned(),
        tokens: Tokens {
            ctx: 16_000.0,
            output: 2_400.0,
            total: 18_400.0,
        },
        cost_usd: 0.42,
        tool_calls: 10,
        tool_failures: vec![ToolFailure {
            tool: "bash".to_owned(),
            reason: "exit 1".to_owned(),
            cmd: None,
        }],
        files: vec![FileChange {
            path: "app.ts".to_owned(),
            add: 60.0,
            del: 5.0,
            ..FileChange::default()
        }],
        ..RunRecord::default()
    }
}

fn run_full() -> RunRecord {
    RunRecord {
        run_id: "run-b".to_owned(),
        tests: Some(TestCounts { pass: 40, fail: 0 }),
        ac: Some(Checklist { total: 5, met: 5 }),
        clean_loc: Some(55.0),
        ..run_no_signals()
    }
}

fn line(run: &RunRecord, ts: i64) -> String {
    EvalMetricsSample::new(&compute(run), ts).to_line()
}

fn evals(lines: &[String]) -> (EvalLedger, IngestStats) {
    let mut ledger = EvalLedger::default();
    let stats = ledger.ingest(&format!("{}\n", lines.join("\n")));
    (ledger, stats)
}

#[test]
fn a_sample_keeps_values_and_tiers_and_a_missing_signal_is_null() {
    let s = EvalMetricsSample::new(&compute(&run_no_signals()), T0);
    assert_eq!(s.run_id, "run-a");
    assert_eq!(s.net_loc, 55.0);
    assert_eq!(s.tool_fail_rate, Some(10.0));
    assert_eq!(s.test_pass_rate, None);
    assert_eq!(s.spec_conformance, None);
    assert_eq!(s.tiers.get("toolFailRate"), Some("direct"));
    assert_eq!(s.tiers.get("testPassRate"), Some("needs_signal"));
    assert_eq!(s.tiers.get("specConformance"), Some("needs_signal"));
}

#[test]
fn ingest_is_idempotent_on_run_id() {
    let lines = [line(&run_no_signals(), T0), line(&run_full(), T0 + 1000)];
    let (mut ledger, first) = evals(&lines);
    assert_eq!((first.inserted, first.skipped), (2, 0));
    let again = ledger.ingest(&lines.join("\n"));
    assert_eq!((again.inserted, again.duplicates), (0, 2));
}

#[test]
fn null_survives_the_round_trip_and_tiers_restore() {
    let (ledger, _) = evals(&[line(&run_no_signals(), T0)]);
    let rows = ledger.rows(Window::default());
    assert_eq!(rows.len(), 1);
    let r = rows[0];
    assert_eq!(r.ts, T0);
    assert_eq!((r.test_pass_rate, r.spec_conformance), (None, None));
    assert_eq!(r.net_loc, 55.0);
    assert_eq!(r.tiers.get("testPassRate"), Some("needs_signal"));
    assert_eq!(r.tiers.get("toolFailRate"), Some("direct"));
}

#[test]
fn a_run_with_signals_stores_real_values_and_tiers() {
    let (ledger, _) = evals(&[line(&run_full(), T0)]);
    let r = ledger.rows(Window::default())[0];
    assert_eq!(r.test_pass_rate, Some(100.0));
    assert_eq!(r.tiers.get("testPassRate"), Some("direct"));
    assert_eq!(r.spec_conformance, Some(100.0));
    assert_eq!(r.tiers.get("specConformance"), Some("proxy"));
}

#[test]
fn malformed_and_incomplete_lines_are_counted_as_skipped() {
    let (_, stats) = evals(&[
        "{ not json".to_owned(),
        line(&run_no_signals(), T0),
        r#"{"runId":"x","model":"m"}"#.to_owned(),
    ]);
    assert_eq!((stats.inserted, stats.skipped), (1, 2));
}

#[test]
fn rows_scope_by_model_and_window() {
    let haiku = RunRecord {
        model: "haiku-4-5".to_owned(),
        ..run_full()
    };
    let (ledger, _) = evals(&[line(&run_no_signals(), T0), line(&haiku, T0 + 60_000)]);
    let opus = ledger.rows(Window {
        model: Some("claude-opus-4-8"),
        ..Window::default()
    });
    assert_eq!(opus.len(), 1);
    assert_eq!(opus[0].run_id, "run-a");
    let windowed = ledger.rows(Window {
        since_ms: Some(T0 + 30_000),
        ..Window::default()
    });
    assert_eq!(windowed.len(), 1);
    assert_eq!(windowed[0].model, "haiku-4-5");
}

#[test]
fn rows_of_equal_time_keep_their_ledger_order() {
    let at = |id: &str, model: &str, ts| {
        line(
            &RunRecord {
                run_id: id.to_owned(),
                model: model.to_owned(),
                ..run_no_signals()
            },
            ts,
        )
    };
    let lines = [
        at("z", "late", T0 + 1),
        at("b", "second", T0),
        at("a", "first", T0),
    ];
    let (ledger, _) = evals(&lines);
    let ids: Vec<&str> = ledger
        .rows(Window::default())
        .iter()
        .map(|r| r.run_id.as_str())
        .collect();
    assert_eq!(ids, ["b", "a", "z"]);
}

// ── the latency ledger ───────────────────────────────────────────────────────

fn call(i: i64) -> String {
    json!({
        "id": format!("lat-{i}"), "model": "claude-opus-4-8", "ts": T0 + i * 60_000,
        "ttftMs": 400 + i * 10, "totalMs": 3000 + i * 100, "ok": true,
        "tokensIn": 40_000, "costUsd": 0.5, "sessionId": "s1",
    })
    .to_string()
}

fn failed(i: i64) -> String {
    call(i).replace("\"ok\":true", "\"ok\":false")
}

fn latency(lines: &[String]) -> (LatencyLedger, IngestStats) {
    let mut ledger = LatencyLedger::default();
    let stats = ledger.ingest(&format!("{}\n", lines.join("\n")));
    (ledger, stats)
}

fn read(ledger: &LatencyLedger) -> Vec<&ApiLatencyCall> {
    ledger.calls(Window::default(), Turns::Successful)
}

#[test]
fn a_new_ledger_holds_no_rows() {
    let (calls, stats) = latency(&[]);
    assert_eq!(stats, IngestStats::default());
    assert_eq!(read(&calls).len(), 0);
    assert_eq!(EvalLedger::default().rows(Window::default()).len(), 0);
}

#[test]
fn ingests_calls() {
    let (ledger, stats) = latency(&[call(0), call(1), call(2)]);
    assert_eq!((stats.inserted, stats.skipped), (3, 0));
    let first = read(&ledger)[0];
    assert_eq!(first.model, "claude-opus-4-8");
    assert_eq!(
        (first.ttft_ms, first.total_ms, first.ok),
        (400.0, 3000.0, true)
    );
}

#[test]
fn latency_ingest_is_idempotent_on_id() {
    let lines = [call(0), call(1)];
    let (mut ledger, first) = latency(&lines);
    assert_eq!(first.inserted, 2);
    let again = ledger.ingest(&lines.join("\n"));
    assert_eq!((again.inserted, again.duplicates), (0, 2));
}

#[test]
fn malformed_latency_lines_are_skipped() {
    let (_, stats) = latency(&[
        "{ not json".to_owned(),
        call(0),
        json!({"id": "x", "model": "m", "ts": T0}).to_string(),
        call(1).replace("\"ok\":true", "\"ok\":\"yes\""),
    ]);
    assert_eq!((stats.inserted, stats.skipped), (1, 3));
}

#[test]
fn calls_read_back_with_their_time_and_feed_the_rollup() {
    let (ledger, _) = latency(&[call(0), call(1)]);
    let calls = read(&ledger);
    assert_eq!(calls.len(), 2);
    assert_eq!(
        calls[0],
        &ApiLatencyCall {
            model: "claude-opus-4-8".to_owned(),
            ts: T0,
            ttft_ms: 400.0,
            total_ms: 3000.0,
            ok: true,
        }
    );
    let roll = rollup_latency(calls, Period::Weekly, LatencyMetric::Ttft, Hours::Business);
    assert_eq!(roll.models.len(), 1);
    assert_eq!(roll.models[0].model, "claude-opus-4-8");
    assert_eq!(roll.models[0].calls, 2);
}

#[test]
fn the_rollup_counts_successful_calls_only() {
    let lines = [call(0), call(1), call(2), failed(3)];
    let md = rollup_markdown(None, Some(&lines.join("\n")));
    assert!(md.contains("(3 calls - "), "{md}");
    assert!(md.starts_with("# Model Evaluation Rollup"));
}

#[test]
fn reading_is_successful_calls_unless_all_are_asked_for() {
    let (ledger, _) = latency(&[call(0), failed(1), call(2)]);
    let ok = read(&ledger);
    assert_eq!(ok.len(), 2);
    assert!(ok.iter().all(|c| c.ok));
    assert_eq!(ledger.calls(Window::default(), Turns::All).len(), 3);
}

#[test]
fn a_window_scopes_to_since_and_before_until() {
    let (ledger, _) = latency(&[call(0), call(1), call(2)]);
    let mid = ledger.calls(
        Window {
            since_ms: Some(T0 + 60_000),
            until_ms: Some(T0 + 120_000),
            model: None,
        },
        Turns::Successful,
    );
    assert_eq!(mid.len(), 1);
    assert_eq!(mid[0].ts, T0 + 60_000);
}

// ── recording ────────────────────────────────────────────────────────────────

struct Folder(std::path::PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("lucid-evals-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        Self(path)
    }

    fn ledger(&self) -> std::path::PathBuf {
        self.0.join("new").join("lucid-eval-metrics.jsonl")
    }

    fn lines(&self) -> Vec<String> {
        std::fs::read_to_string(self.ledger())
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn records_a_flattened_sample_with_values_and_tiers() {
    let dir = Folder::new("one");
    let s =
        record_eval_metrics(&compute(&run_no_signals()), 1_000, &dir.ledger()).expect("recorded");
    assert_eq!((s.run_id.as_str(), s.ts, s.net_loc), ("run-a", 1_000, 55.0));
    assert_eq!(s.test_pass_rate, None);
    assert_eq!(s.tiers.get("toolFailRate"), Some("direct"));
    assert_eq!(dir.lines(), [s.to_line()]);
}

#[test]
fn appends_one_line_per_record() {
    let dir = Folder::new("two");
    let metrics = compute(&run_no_signals());
    record_eval_metrics(&metrics, 1_000, &dir.ledger()).expect("recorded");
    let second = EvalMetrics {
        run_id: "run-2".to_owned(),
        ..metrics
    };
    record_eval_metrics(&second, 2_000, &dir.ledger()).expect("recorded");
    let mut ledger = EvalLedger::default();
    assert_eq!(ledger.ingest(&dir.lines().join("\n")).inserted, 2);
    let ids: Vec<&str> = ledger
        .rows(Window::default())
        .iter()
        .map(|r| r.run_id.as_str())
        .collect();
    assert_eq!(ids, ["run-a", "run-2"]);
}

#[test]
fn a_run_without_an_id_writes_nothing() {
    let dir = Folder::new("none");
    let nameless = EvalMetrics {
        run_id: String::new(),
        ..compute(&run_no_signals())
    };
    assert_eq!(record_eval_metrics(&nameless, 1_000, &dir.ledger()), None);
    assert_eq!(dir.lines().len(), 0);
}
