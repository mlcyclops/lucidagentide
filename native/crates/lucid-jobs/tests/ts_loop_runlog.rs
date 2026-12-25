// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `desktop/loop_runlog.test.ts`, one Rust test per TS test, then `char_` tests for the coercions
//! and branches it does not reach.

use lucid_jobs::loop_report::{LocStat, LoopError, LoopMetrics, LoopOutcome};
use lucid_jobs::loop_runlog::{
    LoopRunRecord, aggregate_runs, parse_run_log, run_record_line, summarize_run_stats,
    to_run_record,
};

fn metrics() -> LoopMetrics {
    LoopMetrics {
        goal: "make tests pass".to_owned(),
        condition: "npm test exits 0".to_owned(),
        command: Some("npm test".to_owned()),
        outcome: LoopOutcome::Met,
        outcome_reason: "all pass".to_owned(),
        iterations: 3,
        max_iters: 6,
        duration_ms: 120_000.0,
        tool_calls: vec![("shell".to_owned(), 5), ("edit".to_owned(), 3)],
        loc: Some(LocStat {
            added: 40,
            removed: 9,
            files: 2,
        }),
        errors: vec![LoopError {
            iter: 1,
            detail: "x".to_owned(),
        }],
        blocks: Vec::new(),
        dial: None,
        websites: vec!["https://a.io".to_owned()],
        per_iteration: Vec::new(),
        spend_usd: None,
        peak_context_tokens: None,
        budget_usd: None,
    }
}

fn tallies(list: &[(&str, f64)]) -> Vec<(String, f64)> {
    list.iter().map(|&(k, v)| (k.to_owned(), v)).collect()
}

fn rec() -> LoopRunRecord {
    LoopRunRecord {
        ts: 1000.0,
        id: "r".to_owned(),
        goal: "g".to_owned(),
        outcome: "met".to_owned(),
        outcome_reason: "ok".to_owned(),
        iterations: 2.0,
        max_iters: 6.0,
        duration_ms: 1000.0,
        tools: 4.0,
        tools_by_type: tallies(&[("shell", 4.0)]),
        added: 0.0,
        removed: 0.0,
        has_loc: false,
        errors: 0.0,
        websites: 0.0,
        spend_usd: 0.0,
        has_spend: false,
        command: None,
    }
}

fn ended(outcome: &str, reason: &str) -> LoopRunRecord {
    LoopRunRecord {
        outcome: outcome.to_owned(),
        outcome_reason: reason.to_owned(),
        ..rec()
    }
}

#[test]
fn ts_loop_runlog_to_run_record_projects_loop_metrics_into_a_compact_record() {
    let r = to_run_record(&metrics(), "abc", 42.0);
    assert_eq!(
        r,
        LoopRunRecord {
            ts: 42.0,
            id: "abc".to_owned(),
            goal: "make tests pass".to_owned(),
            outcome: "met".to_owned(),
            outcome_reason: "all pass".to_owned(),
            iterations: 3.0,
            max_iters: 6.0,
            duration_ms: 120_000.0,
            tools: 8.0,
            tools_by_type: tallies(&[("shell", 5.0), ("edit", 3.0)]),
            added: 40.0,
            removed: 9.0,
            has_loc: true,
            errors: 1.0,
            websites: 1.0,
            spend_usd: 0.0,
            has_spend: false,
            command: Some("npm test".to_owned()),
        }
    );
}

#[test]
fn ts_loop_runlog_to_run_record_no_git_means_unknown_loc() {
    let r = to_run_record(
        &LoopMetrics {
            loc: None,
            ..metrics()
        },
        "x",
        1.0,
    );
    assert!(!r.has_loc);
    assert_eq!(r.added.to_bits(), 0f64.to_bits());
}

#[test]
fn ts_loop_runlog_to_run_record_carries_spend_or_marks_it_unknown() {
    let spent = to_run_record(
        &LoopMetrics {
            spend_usd: Some(0.42),
            ..metrics()
        },
        "a",
        1.0,
    );
    assert!(spent.has_spend);
    assert_eq!(spent.spend_usd.to_bits(), 0.42f64.to_bits());
    let unknown = to_run_record(&metrics(), "b", 1.0);
    assert!(!unknown.has_spend);
    assert_eq!(unknown.spend_usd.to_bits(), 0f64.to_bits());
}

#[test]
fn ts_loop_runlog_round_trip_a_written_line_parses_back_to_an_equal_record() {
    let r = to_run_record(&metrics(), "abc", 42.0);
    let parsed = parse_run_log(&format!("{}\n", run_record_line(&r)));
    assert_eq!(parsed, [r]);
}

#[test]
fn ts_loop_runlog_round_trip_skips_blank_and_malformed_lines() {
    let line = |id: &str| {
        run_record_line(&LoopRunRecord {
            id: id.to_owned(),
            ..rec()
        })
    };
    let log = format!(
        "\n{}\nnot json\n{{\"partial\": true}}\n{}\n",
        line("ok"),
        line("ok2")
    );
    let ids: Vec<String> = parse_run_log(&log).into_iter().map(|r| r.id).collect();
    assert_eq!(ids, ["ok", "ok2"]);
}

#[test]
fn ts_loop_runlog_round_trip_empty_content_means_no_records() {
    assert_eq!(parse_run_log(""), []);
}

#[test]
fn ts_loop_runlog_aggregate_success_rate_and_iterations_over_succeeded_runs_only() {
    let run = |outcome: &str, iterations: f64| LoopRunRecord {
        iterations,
        ..ended(outcome, "r")
    };
    let s = aggregate_runs(&[
        run("met", 2.0),
        run("met", 4.0),
        run("stopped", 6.0),
        run("error", 1.0),
    ]);
    assert_eq!((s.runs, s.succeeded), (4, 2));
    assert_eq!(s.success_rate.to_bits(), 0.5f64.to_bits());
    assert_eq!(s.avg_iters_to_succeed.to_bits(), 3f64.to_bits());
}

#[test]
fn ts_loop_runlog_aggregate_sums_and_merges_tool_type_tallies() {
    let run =
        |tools: f64, by: &[(&str, f64)], added: f64, removed: f64, errors: f64| LoopRunRecord {
            tools,
            tools_by_type: tallies(by),
            added,
            removed,
            errors,
            ..rec()
        };
    let s = aggregate_runs(&[
        run(4.0, &[("shell", 4.0)], 10.0, 2.0, 1.0),
        run(3.0, &[("shell", 1.0), ("edit", 2.0)], 5.0, 0.0, 2.0),
    ]);
    assert_eq!(s.tools_by_type, tallies(&[("shell", 5.0), ("edit", 2.0)]));
    assert_eq!(
        [
            s.total_tools,
            s.total_added,
            s.total_removed,
            s.total_errors
        ],
        [7.0, 15.0, 2.0, 3.0]
    );
}

#[test]
fn ts_loop_runlog_aggregate_sums_spend_only_over_runs_that_reported_it() {
    let run = |spend_usd: f64, has_spend: bool| LoopRunRecord {
        spend_usd,
        has_spend,
        ..rec()
    };
    let s = aggregate_runs(&[run(0.10, true), run(0.25, true), run(9.0, false)]);
    assert!((s.total_spend_usd - 0.35).abs() < 1e-10);
}

#[test]
fn ts_loop_runlog_aggregate_groups_recurring_blockers_most_common_first() {
    let s = aggregate_runs(&[
        ended("error", "loop error: timeout"),
        ended("stopped", "stopped: 3 of 5 tests fail"),
        ended("stopped", "stopped: 1 of 5 tests fail"),
        ended("met", "all pass"),
    ]);
    assert_eq!(s.top_blockers.len(), 2);
    assert_eq!(s.top_blockers[0].count, 2);
    assert_eq!(s.top_blockers[0].reason, "stopped: 3 of 5 tests fail");
}

#[test]
fn ts_loop_runlog_aggregate_empty_history_is_all_zero() {
    let s = aggregate_runs(&[]);
    assert_eq!((s.runs, s.succeeded), (0, 0));
    assert_eq!(
        [s.success_rate, s.avg_iters_to_succeed, s.avg_duration_ms],
        [0.0; 3]
    );
    assert_eq!(s.top_blockers, Vec::new());
}

#[test]
fn ts_loop_runlog_summarize_compact_chip_text() {
    let s = aggregate_runs(&[
        LoopRunRecord {
            iterations: 3.0,
            ..rec()
        },
        ended("stopped", "cap"),
    ]);
    assert_eq!(
        summarize_run_stats(&s),
        "2 runs · 50% met · ~3.0 iters to win"
    );
}

#[test]
fn ts_loop_runlog_summarize_no_runs() {
    assert_eq!(
        summarize_run_stats(&aggregate_runs(&[])),
        "no loop runs yet"
    );
}

#[test]
fn char_loop_runlog_a_lone_surrogate_does_not_drop_the_record() {
    // JSON.stringify writes a cut emoji as a lone surrogate escape.
    let line = r#"{"id":"a","goal":"g","outcome":"stopped","outcomeReason":"cut \ud83d"}"#;
    let parsed = parse_run_log(line);
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].outcome_reason, "cut \u{fffd}");
}

#[test]
fn char_loop_runlog_debug_leaves_out_free_text() {
    let r = LoopRunRecord {
        goal: "SECRET-goal".to_owned(),
        outcome_reason: "SECRET-reason".to_owned(),
        command: Some("SECRET-command".to_owned()),
        ..rec()
    };
    let shown = format!(
        "{r:?} {:?}",
        aggregate_runs(&[ended("error", "SECRET-blocker")])
    );
    assert!(!shown.contains("SECRET"), "{shown}");
}
