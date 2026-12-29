// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Differential check against the TypeScript with its real `DuckDB` module: every input recorded by
//! `native/fixtures/lucid-features/evals.ts` must give the same text here, byte for byte.

use std::sync::LazyLock;

use lucid_features::evals::metrics::{
    Checklist, FileChange, RunRecord, TestCounts, Tokens, ToolFailure, ToolRecord, compute,
};
use lucid_features::evals::report::{Meta, ObservedTurn, render_markdown, render_turn_eval_report};
use lucid_features::evals::rollup::{
    ApiLatencyCall, EvalLedger, EvalMetricsSample, Hours, IngestStats, LatencyLedger,
    LatencyMetric, Period, Turns, Window, hour_et, render_latency_markdown, rollup_latency,
    rollup_markdown,
};
use serde_json::Value;

static FIXTURE: LazyLock<Value> = LazyLock::new(|| {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/lucid-features/evals.json"
    );
    let text =
        std::fs::read_to_string(path).expect("run: bun native/fixtures/lucid-features/evals.ts");
    serde_json::from_str(&text).expect("the fixture is JSON")
});

fn cases(name: &str) -> &'static [Value] {
    let cases = FIXTURE[name].as_array().expect(name);
    assert!(!cases.is_empty(), "no case of {name}");
    cases
}

fn text(v: &Value) -> &str {
    v.as_str().expect("a string")
}

fn number(v: &Value) -> f64 {
    v.as_f64().expect("a number")
}

fn counted(v: &Value) -> u32 {
    u32::try_from(v.as_u64().expect("a count")).expect("a small count")
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn optional<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    v.get(key).filter(|x| !x.is_null())
}

#[test]
fn reports_of_request_bodies_are_the_same() {
    let now = FIXTURE["now"].as_i64().expect("a time");
    for case in cases("requests") {
        let body = text(&case["body"]);
        let turn = ObservedTurn::from_request(body, now).expect(body);
        let report = render_turn_eval_report(&turn);
        assert_eq!(report.title, text(&case["title"]), "{body}");
        assert_eq!(report.markdown, text(&case["markdown"]), "{body}");
        assert_eq!(
            EvalMetricsSample::new(&report.metrics, now).to_line(),
            text(&case["line"]),
            "{body}"
        );
    }
}

fn run_record(v: &Value) -> RunRecord {
    let string = |v: &Value, key: &str| optional(v, key).map(|s| text(s).to_owned());
    let checklist = |key: &str| {
        optional(v, key).map(|c| Checklist {
            total: counted(&c["total"]),
            met: counted(&c["met"]),
        })
    };
    RunRecord {
        run_id: text(&v["runId"]).to_owned(),
        model: text(&v["model"]).to_owned(),
        tokens: Tokens {
            ctx: number(&v["tokens"]["ctx"]),
            output: number(&v["tokens"]["output"]),
            total: number(&v["tokens"]["total"]),
        },
        cost_usd: number(&v["costUsd"]),
        tool_calls: counted(&v["toolCalls"]),
        tool_failures: list(&v["toolFailures"])
            .iter()
            .map(|f| ToolFailure {
                tool: text(&f["tool"]).to_owned(),
                reason: text(&f["reason"]).to_owned(),
                cmd: string(f, "cmd"),
            })
            .collect(),
        re_edits: optional(v, "reEdits").map(counted),
        files: list(&v["files"])
            .iter()
            .map(|f| FileChange {
                path: text(&f["path"]).to_owned(),
                add: number(&f["add"]),
                del: number(&f["del"]),
                ai_add: optional(f, "aiAdd").map(number),
                ai_del: optional(f, "aiDel").map(number),
            })
            .collect(),
        tests: optional(v, "tests").map(|t| TestCounts {
            pass: counted(&t["pass"]),
            fail: counted(&t["fail"]),
        }),
        ac: checklist("ac"),
        clean_loc: optional(v, "cleanLoc").map(number),
        dod: checklist("dod"),
        tools: list(&v["tools"])
            .iter()
            .map(|t| ToolRecord {
                name: string(t, "name"),
                kind: string(t, "kind"),
                detail: string(t, "detail"),
                ok: optional(t, "ok").and_then(Value::as_bool),
                duration_ms: optional(t, "durationMs").map(number),
            })
            .collect(),
    }
}

#[test]
fn reports_of_full_runs_are_the_same() {
    let now = FIXTURE["now"].as_i64().expect("a time");
    for case in cases("runs") {
        let run = run_record(&case["run"]);
        let metrics = compute(&run);
        let dated = text(&case["markdown"])
            .lines()
            .nth(2)
            .is_some_and(|l| l.contains(" - 2026-07-07 - "));
        let meta = Meta {
            cost_usd: run.cost_usd,
            total_tokens: run.tokens.total,
            when: dated.then_some("2026-07-07"),
        };
        assert_eq!(
            render_markdown(&metrics, meta),
            text(&case["markdown"]),
            "{}",
            case["run"]
        );
        assert_eq!(
            EvalMetricsSample::new(&metrics, now).to_line(),
            text(&case["line"]),
            "{}",
            case["run"]
        );
    }
}

/// `None` in the fixture is a ledger that does not exist.
fn assert_stats(expected: &Value, got: Option<IngestStats>) {
    let expected = (!expected.is_null()).then(|| {
        let field =
            |key: &str| usize::try_from(expected[key].as_u64().expect(key)).expect("a small count");
        IngestStats {
            processed: field("processed"),
            inserted: field("inserted"),
            duplicates: field("duplicates"),
            skipped: field("skipped"),
        }
    });
    assert_eq!(got, expected, "ingest stats");
}

#[test]
fn ledgers_load_and_roll_up_as_in_duckdb() {
    for case in cases("ledgers") {
        let (metrics, latency) = (case["metrics"].as_str(), case["latency"].as_str());

        let mut evals = EvalLedger::default();
        let stats = metrics.map(|t| evals.ingest(t));
        let rows: Vec<String> = evals
            .rows(Window::default())
            .iter()
            .map(|r| r.to_line())
            .collect();
        let expected: Vec<&str> = list(&case["rows"]).iter().map(text).collect();
        assert_eq!(rows, expected, "{metrics:?}");
        assert_stats(&case["metricStats"], stats);

        let mut calls = LatencyLedger::default();
        let stats = latency.map(|t| calls.ingest(t));
        let expected: Vec<ApiLatencyCall> = list(&case["calls"]).iter().map(api_call).collect();
        let got: Vec<ApiLatencyCall> = calls
            .calls(Window::default(), Turns::All)
            .into_iter()
            .cloned()
            .collect();
        assert_eq!(got, expected, "{latency:?}");
        assert_stats(&case["latencyStats"], stats);

        assert_eq!(
            rollup_markdown(metrics, latency),
            text(&case["markdown"]),
            "{metrics:?}\n{latency:?}"
        );
    }
}

fn api_call(v: &Value) -> ApiLatencyCall {
    ApiLatencyCall {
        model: text(&v["model"]).to_owned(),
        ts: v["ts"].as_i64().expect("a time"),
        ttft_ms: number(&v["ttftMs"]),
        total_ms: number(&v["totalMs"]),
        ok: v["ok"].as_bool().expect("a flag"),
    }
}

#[test]
fn eastern_hours_are_the_same() {
    for case in cases("hours") {
        let ts = case[0].as_i64().expect("a time");
        assert_eq!(
            u64::from(hour_et(ts).0),
            case[1].as_u64().expect("an hour"),
            "{ts}"
        );
    }
}

#[test]
fn latency_comparisons_are_the_same() {
    for case in cases("comparisons") {
        let period = match text(&case["period"]) {
            "weekly" => Period::Weekly,
            _ => Period::Monthly,
        };
        let metric = match text(&case["metric"]) {
            "ttft" => LatencyMetric::Ttft,
            _ => LatencyMetric::Total,
        };
        let hours = if case["businessOnly"].as_bool() == Some(true) {
            Hours::Business
        } else {
            Hours::All
        };
        let roll = |v: &Value| {
            let calls: Vec<ApiLatencyCall> = list(v).iter().map(api_call).collect();
            rollup_latency(&calls, period, metric, hours)
        };
        let now = roll(&case["now"]);
        let before = optional(case, "before").map(roll);
        assert_eq!(
            render_latency_markdown(&now, before.as_ref()),
            text(&case["markdown"]),
            "{case}"
        );
    }
}
