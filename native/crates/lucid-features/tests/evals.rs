// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `harness/brief/evals.test.ts`, ported.

use lucid_features::evals::metrics::{
    Checklist, EvalMetrics, FileChange, MetricKey, MetricSource, MetricTier, RunRecord, TestCounts,
    Tokens, ToolFailure, ToolRecord, ToolStat, compute, files_touched, tool_breakdown,
    tool_summary_line,
};
use lucid_features::evals::report::{Meta, render_markdown};
use lucid_features::evals::rollup::{
    ApiLatencyCall, Hours, LatencyMetric, Period, compare_rollup, hour_et, percentile,
    render_latency_markdown, rollup_latency,
};

fn value(m: &lucid_features::evals::metrics::Metric) -> f64 {
    m.value.expect("a value")
}

fn file(path: &str, add: f64, del: f64) -> FileChange {
    FileChange {
        path: path.to_owned(),
        add,
        del,
        ..FileChange::default()
    }
}

fn failure(tool: &str, reason: &str, cmd: Option<&str>) -> ToolFailure {
    ToolFailure {
        tool: tool.to_owned(),
        reason: reason.to_owned(),
        cmd: cmd.map(str::to_owned),
    }
}

fn call(name: Option<&str>, kind: Option<&str>, detail: Option<&str>) -> ToolRecord {
    ToolRecord {
        name: name.map(str::to_owned),
        kind: kind.map(str::to_owned),
        detail: detail.map(str::to_owned),
        ..ToolRecord::default()
    }
}

fn base_run() -> RunRecord {
    RunRecord {
        run_id: "01JZ".to_owned(),
        model: "claude-opus-4-8".to_owned(),
        tokens: Tokens {
            ctx: 16_300.0,
            output: 2_400.0,
            total: 18_700.0,
        },
        cost_usd: 0.42,
        tool_calls: 12,
        tool_failures: vec![
            failure("bash", "not found", None),
            failure("search", "no matches", None),
        ],
        files: vec![
            file("desktop/renderer/app.ts", 63.0, 4.0),
            file("desktop/trivia_seed.ts", 140.0, 0.0),
        ],
        tests: Some(TestCounts { pass: 42, fail: 0 }),
        ac: Some(Checklist { total: 6, met: 6 }),
        ..RunRecord::default()
    }
}

/// Only the fields an older client posts.
fn old_shape_run() -> RunRecord {
    RunRecord {
        run_id: "old-1".to_owned(),
        model: "claude-opus-5".to_owned(),
        tokens: Tokens {
            ctx: 16_300.0,
            output: 2_400.0,
            total: 18_700.0,
        },
        cost_usd: 0.42,
        tool_calls: 12,
        tool_failures: vec![failure("bash", "not found", None)],
        files: vec![file("desktop/renderer/app.ts", 63.0, 4.0)],
        ..RunRecord::default()
    }
}

fn rich_run() -> RunRecord {
    let timed = |name: &str, kind: &str, detail: &str, ok: bool, ms: f64| ToolRecord {
        ok: Some(ok),
        duration_ms: Some(ms),
        ..call(Some(name), Some(kind), Some(detail))
    };
    let mut tools = vec![timed("read", "read", "harness/brief/evals.ts", true, 20.0); 14];
    tools.extend(vec![
        timed(
            "edit",
            "edit",
            "harness/brief/evals.ts",
            true,
            80.0
        );
        6
    ]);
    tools.push(timed(
        "bash",
        "other",
        "bun test harness/brief/",
        false,
        4000.0,
    ));
    tools.push(timed(
        "bash",
        "other",
        "bun test harness/brief/",
        true,
        3800.0,
    ));
    tools.push(timed("bash", "other", "bun run typecheck", true, 9000.0));
    RunRecord {
        run_id: "rich-1".to_owned(),
        model: "claude-opus-5".to_owned(),
        tokens: Tokens {
            ctx: 200_000.0,
            output: 9_000.0,
            total: 209_000.0,
        },
        cost_usd: 1.5,
        tool_calls: 23,
        tool_failures: vec![failure(
            "bash",
            "1 test failed",
            Some("bun test harness/brief/"),
        )],
        files: vec![
            file("harness/brief/evals.ts", 250.0, 40.0),
            file("harness/brief/evals.test.ts", 120.0, 0.0),
        ],
        tools,
        ..RunRecord::default()
    }
}

fn render_metrics(m: &EvalMetrics, cost_usd: f64, total_tokens: f64, when: Option<&str>) -> String {
    render_markdown(
        m,
        Meta {
            cost_usd,
            total_tokens,
            when,
        },
    )
}

fn render(run: &RunRecord) -> String {
    render_metrics(&compute(run), run.cost_usd, run.tokens.total, None)
}

fn row_for<'a>(md: &'a str, label: &str) -> &'a str {
    md.lines()
        .find(|l| l.starts_with(&format!("| {label} |")))
        .expect(label)
}

fn summary(stats: &[ToolStat]) -> Vec<(&str, u32, u32)> {
    stats
        .iter()
        .map(|s| (s.label.as_str(), s.calls, s.failures))
        .collect()
}

#[test]
fn percentile_is_deterministic_nearest_rank() {
    let same = |a: f64, b: f64| assert!((a - b).abs() < f64::EPSILON, "{a} != {b}");
    same(percentile(&[], 50.0), 0.0);
    same(percentile(&[5.0], 95.0), 5.0);
    same(percentile(&[10.0, 20.0, 30.0, 40.0], 50.0), 20.0);
    same(percentile(&[10.0, 20.0, 30.0, 40.0], 95.0), 40.0);
    same(percentile(&[30.0, 10.0, 20.0], 50.0), 20.0);
}

/// 2026-01-15T00:00:00Z and 2026-07-15T00:00:00Z.
const JANUARY: i64 = 1_768_435_200_000;
const JULY: i64 = 1_784_073_600_000;

fn jul(hour: i64) -> i64 {
    JULY + hour * 3_600_000
}

#[test]
fn hour_et_buckets_eastern_time_and_handles_dst() {
    assert_eq!(hour_et(JANUARY + 12 * 3_600_000), (7, false));
    assert_eq!(hour_et(jul(12)), (8, true));
    assert!(!hour_et(jul(23)).1);
}

#[test]
fn compute_formulas_and_tiers_on_a_full_run() {
    let m = compute(&base_run());
    assert_eq!(
        [m.gross_add, m.gross_del, m.net_loc],
        [203.0, 4.0, 199.0],
        "lines"
    );
    assert_eq!(value(&m.churn_pct), 2.0);
    assert_eq!(value(&m.tokens_per_net_loc), 12.1);
    assert_eq!(m.tokens_per_net_loc.tier, MetricTier::Proxy);
    assert_eq!(value(&m.context_efficiency), 6.8);
    assert_eq!(value(&m.tool_fail_rate), 16.7);
    assert_eq!(m.tool_fail_rate.tier, MetricTier::Direct);
    assert_eq!(value(&m.wasted_tokens_est), 3164.0);
    assert_eq!(value(&m.test_pass_rate), 100.0);
    assert_eq!(value(&m.spec_conformance), 100.0);
    assert_eq!(value(&m.predicted_acceptance), 98.0);
    assert_eq!(value(&m.tokens_per_quality_feature), 3117.0);
    let kept: Vec<f64> = m.provenance.iter().map(|p| p.net_kept).collect();
    assert_eq!(kept, [59.0, 140.0]);
}

#[test]
fn missing_signals_are_null_and_needs_signal_never_zero() {
    let no_ac = compute(&RunRecord {
        ac: None,
        ..base_run()
    });
    assert_eq!(no_ac.spec_conformance.value, None);
    assert_eq!(no_ac.spec_conformance.tier, MetricTier::NeedsSignal);
    assert_eq!(no_ac.predicted_acceptance.value, None);
    assert_eq!(no_ac.predicted_acceptance.tier, MetricTier::NeedsSignal);
    assert_eq!(
        no_ac.tokens_per_quality_feature.tier,
        MetricTier::NeedsSignal
    );

    let no_clean = compute(&base_run());
    assert_eq!(no_clean.tokens_per_clean_loc.tier, MetricTier::NeedsSignal);
    let with_clean = compute(&RunRecord {
        clean_loc: Some(150.0),
        ..base_run()
    });
    assert_eq!(with_clean.tokens_per_clean_loc.tier, MetricTier::Direct);
    assert_eq!(value(&with_clean.tokens_per_clean_loc), 16.0);

    let no_tests = compute(&RunRecord {
        tests: None,
        ..base_run()
    });
    assert_eq!(no_tests.test_pass_rate.tier, MetricTier::NeedsSignal);
}

fn calls() -> Vec<ApiLatencyCall> {
    let call = |model: &str, ts, ttft_ms, total_ms| ApiLatencyCall {
        model: model.to_owned(),
        ts,
        ttft_ms,
        total_ms,
        ok: true,
    };
    vec![
        call("A", jul(13), 100.0, 900.0),
        call("A", jul(13), 200.0, 1200.0),
        call("A", jul(13), 300.0, 1500.0),
        // 22:00 ET the day before.
        call("A", jul(2), 9999.0, 9999.0),
        call("B", jul(14), 50.0, 400.0),
        call("B", jul(14), 150.0, 600.0),
    ]
}

fn weekly(calls: &[ApiLatencyCall]) -> lucid_features::evals::rollup::LatencyRollup {
    rollup_latency(calls, Period::Weekly, LatencyMetric::Ttft, Hours::Business)
}

#[test]
fn rollup_is_business_hours_per_model_and_hour_sorted_by_volume() {
    let r = weekly(&calls());
    assert_eq!(r.metric, LatencyMetric::Ttft);
    let models: Vec<&str> = r.models.iter().map(|m| m.model.as_str()).collect();
    assert_eq!(models, ["A", "B"]);
    let a = &r.models[0];
    assert_eq!(a.calls, 3);
    assert_eq!(a.by_hour.len(), 1);
    assert_eq!(a.by_hour[0].hour_et, 9);
    assert_eq!(
        (a.by_hour[0].p50, a.by_hour[0].p95, a.p50),
        (200.0, 300.0, 200.0)
    );
    let b = &r.models[1];
    assert_eq!(b.by_hour[0].hour_et, 10);
    assert_eq!((b.by_hour[0].p50, b.by_hour[0].p95), (50.0, 150.0));
}

#[test]
fn rollup_total_metric_and_all_hours_include_everything() {
    let calls = calls();
    let total = rollup_latency(
        &calls,
        Period::Weekly,
        LatencyMetric::Total,
        Hours::Business,
    );
    assert_eq!(total.metric, LatencyMetric::Total);
    assert_eq!(total.models[0].by_hour[0].p50, 1200.0);
    let all = rollup_latency(&calls, Period::Weekly, LatencyMetric::Ttft, Hours::All);
    assert_eq!(all.models[0].calls, 4);
}

#[test]
fn compare_gives_deltas_per_model_and_none_for_a_new_one() {
    let current = weekly(&calls());
    let before = vec![calls()[0].clone(), calls()[0].clone()];
    let previous = weekly(&before);
    let deltas = compare_rollup(&current, Some(&previous));
    let a = deltas.iter().find(|d| d.model == "A").expect("A");
    assert_eq!(a.prev_p50, Some(100.0));
    assert_eq!(a.delta_p50_pct, Some(100.0));
    let b = deltas.iter().find(|d| d.model == "B").expect("B");
    assert_eq!((b.prev_p50, b.delta_p50_pct), (None, None));
}

#[test]
fn markdown_has_charts_and_is_ascii() {
    let current = weekly(&calls());
    let md = render_latency_markdown(&current, Some(&current));
    assert!(md.contains("xychart-beta"));
    assert!(md.contains("Week-over-week comparison"));
    assert!(md.contains("America/New_York"));
    assert!(md.is_ascii());

    let em = render_metrics(&compute(&base_run()), 0.42, 18_700.0, Some("2026-07-07"));
    assert!(em.contains("# Model Evaluation"));
    assert!(em.contains("xychart-beta"));
    assert!(em.contains("| Tokens per clean line | 12.3 gen/line | proxy | derived |"));
    assert!(em.contains("| Test pass rate | 100% | direct | measured |"));
    assert!(em.is_ascii());
}

#[test]
fn an_old_shape_run_renders_a_full_report_with_the_dead_metrics_derived() {
    let m = compute(&old_shape_run());
    let extras = m.extras.as_ref().expect("computed");
    for key in [
        MetricKey::TokensPerCleanLoc,
        MetricKey::SpecConformance,
        MetricKey::DodCompletion,
        MetricKey::PredictedAcceptance,
    ] {
        assert_eq!(extras.sources.get(&key), Some(&MetricSource::Derived));
        let derived = &extras.derived[&key];
        assert!(value(derived) > 0.0);
        assert_eq!(derived.tier, MetricTier::Proxy);
    }
    let md = render(&old_shape_run());
    assert!(md.contains("## Efficiency"));
    assert!(md.contains("## Specification conformance and acceptance"));
    assert!(md.contains("| Spec conformance | 55% | proxy | derived |"));
    assert!(md.contains("| Definition of done | 27% | proxy | derived |"));
    assert!(md.contains("| Tokens per clean line | 43.6 gen/line | proxy | derived |"));
    for label in [
        "Spec conformance",
        "Definition of done",
        "Predicted acceptance",
        "Tokens per clean line",
    ] {
        assert!(!row_for(&md, label).contains("needs_signal"));
        assert!(!row_for(&md, label).contains("needs AC"));
    }
}

#[test]
fn derived_proxies_never_leak_into_the_measured_values() {
    let m = compute(&old_shape_run());
    let extras = m.extras.as_ref().expect("computed");
    for key in [
        MetricKey::SpecConformance,
        MetricKey::PredictedAcceptance,
        MetricKey::TokensPerQualityFeature,
    ] {
        assert!(extras.derived.contains_key(&key));
        let measured = m.measured(key).expect("measured");
        assert_eq!(measured.value, None);
        assert_eq!(measured.tier, MetricTier::NeedsSignal);
    }
    assert!(extras.derived.contains_key(&MetricKey::DodCompletion));
    assert_eq!(extras.dod_completion.value, None);
    assert_eq!(value(&m.tokens_per_clean_loc), 40.7);
    assert_eq!(m.tokens_per_clean_loc.tier, MetricTier::NeedsSignal);
}

#[test]
fn rich_telemetry_renders_a_breakdown_by_real_tool_name() {
    let stats = tool_breakdown(&rich_run());
    assert_eq!(
        summary(&stats),
        [("read", 14, 0), ("edit", 6, 0), ("bash", 3, 1)]
    );
    assert_eq!(
        tool_summary_line(&stats),
        "read x14, edit x6, bash x3 (1 failed)"
    );
    let md = render(&rich_run());
    assert!(md.contains("## Tool activity"));
    assert!(md.contains("_read x14, edit x6, bash x3 (1 failed)_"));
    assert!(md.contains("| bash | other | 3 | 1 | 5.6s | bun test harness/brief/ |"));
    assert!(md.contains("| Total | - | 23 | 1 | - | - |"));
    assert!(!md.contains("| unattributed |"));
}

#[test]
fn unnamed_calls_are_unattributed_and_failures_attribute_without_status() {
    let stats = tool_breakdown(&old_shape_run());
    assert_eq!(summary(&stats), [("bash", 1, 1), ("unattributed", 11, 0)]);
    let no_status = tool_breakdown(&RunRecord {
        tool_calls: 3,
        tools: vec![
            call(Some("bash"), None, None),
            call(Some("bash"), None, None),
            call(Some("read"), None, None),
        ],
        ..old_shape_run()
    });
    assert_eq!(summary(&no_status), [("bash", 2, 1), ("read", 1, 0)]);
    let by_kind = tool_breakdown(&RunRecord {
        tool_calls: 2,
        tool_failures: Vec::new(),
        tools: vec![call(None, Some("read"), None); 2],
        ..old_shape_run()
    });
    assert_eq!(summary(&by_kind)[0], ("read", 2, 0));
}

#[test]
fn the_files_table_shows_added_removed_net_and_its_total() {
    let md = render(&rich_run());
    assert!(md.contains("## Files touched"));
    assert!(md.contains("| harness/brief/evals.ts | 250 | 40 | +210 |"));
    assert!(md.contains("| harness/brief/evals.test.ts | 120 | 0 | +120 |"));
    assert!(md.contains("| Total | 370 | 40 | +330 |"));
    let net: Vec<f64> = files_touched(&rich_run()).iter().map(|f| f.net).collect();
    assert_eq!(net, [210.0, 120.0]);
    let deletion = render(&RunRecord {
        files: vec![file("dead.ts", 2.0, 40.0)],
        ..rich_run()
    });
    assert!(deletion.contains("| dead.ts | 2 | 40 | -38 |"));
}

#[test]
fn test_pass_rate_derives_from_runner_invocations_and_says_when_none_ran() {
    let source =
        |m: &EvalMetrics| m.extras.as_ref().expect("computed").sources[&MetricKey::TestPassRate];
    let derived = |m: &EvalMetrics| {
        m.extras
            .as_ref()
            .expect("computed")
            .derived
            .get(&MetricKey::TestPassRate)
            .map(|d| d.display.clone())
    };
    let m = compute(&rich_run());
    assert_eq!(source(&m), MetricSource::Derived);
    assert_eq!(derived(&m).as_deref(), Some("50% of 2 test runs"));
    assert_eq!(m.test_pass_rate.value, None);

    let measured = compute(&RunRecord {
        tests: Some(TestCounts { pass: 41, fail: 1 }),
        ..rich_run()
    });
    assert_eq!(source(&measured), MetricSource::Measured);
    assert_eq!(value(&measured.test_pass_rate), 97.6);
    assert_eq!(derived(&measured), None);

    assert_eq!(source(&compute(&old_shape_run())), MetricSource::Absent);
    let md = render(&old_shape_run());
    assert!(
        md.contains("| Test pass rate | not measured this run | needs_signal | not measured |")
    );
    assert!(md.contains("## Not measured this run"));
    assert!(md.contains(
        "- Test pass rate: not measured this run, no test-runner invocation was observed"
    ));
    let edited = compute(&RunRecord {
        tools: vec![call(
            Some("edit"),
            None,
            Some("harness/brief/evals.test.ts"),
        )],
        ..old_shape_run()
    });
    assert_eq!(source(&edited), MetricSource::Absent);
    let listed = compute(&RunRecord {
        tool_failures: vec![failure("bash", "exit 1", Some("bun test"))],
        ..old_shape_run()
    });
    assert_eq!(derived(&listed).as_deref(), Some("0% of 1 test run"));
}

#[test]
fn a_measured_signal_renders_as_measured_and_a_full_run_has_no_gaps() {
    let full = RunRecord {
        tests: Some(TestCounts { pass: 42, fail: 0 }),
        ac: Some(Checklist { total: 6, met: 6 }),
        clean_loc: Some(300.0),
        dod: Some(Checklist { total: 4, met: 3 }),
        ..rich_run()
    };
    let md = render(&full);
    assert!(md.contains("| Tokens per clean line | 30 gen/line | direct | measured |"));
    assert!(md.contains("| Spec conformance | 100% | proxy | measured |"));
    assert!(md.contains("| Definition of done | 75% | direct | measured |"));
    assert!(md.contains("| Code churn (deleted / added) | 10.8% | proxy | measured |"));
    assert!(!md.contains("## Not measured this run"));
    assert!(!md.contains("needs_signal"));
    assert!(compute(&full).extras.expect("computed").derived.is_empty());
}

#[test]
fn a_run_with_no_tools_and_no_files_invents_nothing_and_names_every_gap() {
    let idle = RunRecord {
        run_id: "e".to_owned(),
        model: "claude-opus-5".to_owned(),
        ..RunRecord::default()
    };
    assert!(compute(&idle).extras.expect("computed").derived.is_empty());
    let md = render(&idle);
    assert!(md.contains("## Not measured this run"));
    for label in [
        "Tokens per net line",
        "Tokens per clean line",
        "Context efficiency",
        "Test pass rate",
        "Spec conformance",
        "Definition of done",
        "Predicted acceptance",
        "Tokens per quality feature",
    ] {
        assert!(row_for(&md, label).contains("| not measured this run |"));
        assert!(row_for(&md, label).ends_with("| not measured |"));
        assert!(md.contains(&format!("- {label}: not measured this run,")));
    }
    assert!(!md.contains("## Tool activity"));
    assert!(!md.contains("## Files touched"));
    assert!(!md.contains("net lines kept"));
}

#[test]
fn hostile_telemetry_cannot_break_the_table_or_the_ascii_guarantee() {
    let md = render(&RunRecord {
        files: vec![file("src/\u{d7}\u{2014}weird.ts", 1.0, 0.0)],
        tools: vec![call(
            Some("ba|sh"),
            Some("other"),
            Some(&format!("x\u{d7}y\nnext {}", "z".repeat(200))),
        )],
        ..rich_run()
    });
    assert!(md.is_ascii());
    assert!(md.contains("| ba/sh |"));
    assert!(md.lines().all(|l| !l.starts_with('|') || l.ends_with('|')));
    assert!(md.lines().all(|l| l.len() < 200));
}

#[test]
fn render_tolerates_metrics_without_the_extras() {
    let legacy = EvalMetrics {
        extras: None,
        ..compute(&old_shape_run())
    };
    let md = render_metrics(&legacy, 0.42, 18_700.0, None);
    assert!(md.contains("| Tokens per net line | 40.7 gen/line | proxy | measured |"));
    assert!(
        md.contains("| Spec conformance | not measured this run | needs_signal | not measured |")
    );
    assert!(
        md.contains("| Definition of done | not measured this run | needs_signal | not measured |")
    );
    assert!(!md.contains("## Tool activity"));
    assert!(md.is_ascii());
}
