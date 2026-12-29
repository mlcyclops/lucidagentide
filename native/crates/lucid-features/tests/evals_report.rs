// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `harness/brief/eval_report.test.ts`, ported, and the reading of the route's body.

use lucid_features::evals::metrics::{MetricKey, MetricTier, ToolFailure, ToolRecord};
use lucid_features::evals::report::{
    ObservedTool, ObservedTurn, build_run_record, render_turn_eval_report,
};

fn base(tools: Vec<ObservedTool>) -> ObservedTurn {
    ObservedTurn {
        run_id: "run-1".to_owned(),
        model: "claude-opus-4-8".to_owned(),
        ctx_tokens: 200_000.0,
        output_tokens: 8_000.0,
        total_tokens: 210_000.0,
        cost_usd: 0.42,
        tools,
        ..ObservedTurn::default()
    }
}

fn tool(name: &str) -> ObservedTool {
    ObservedTool {
        name: name.to_owned(),
        ..ObservedTool::default()
    }
}

fn write(name: &str, path: &str, add: f64, del: f64) -> ObservedTool {
    ObservedTool {
        path: Some(path.to_owned()),
        add: Some(add),
        del: Some(del),
        ..tool(name)
    }
}

/// A call that succeeded.
fn rich(name: &str, kind: &str, detail: &str, ms: f64) -> ObservedTool {
    ObservedTool {
        kind: Some(kind.to_owned()),
        detail: Some(detail.to_owned()),
        ok: Some(true),
        duration_ms: Some(ms),
        ..tool(name)
    }
}

fn record(name: &str, kind: &str, detail: &str, ms: f64) -> ToolRecord {
    ToolRecord {
        name: Some(name.to_owned()),
        kind: Some(kind.to_owned()),
        detail: Some(detail.to_owned()),
        ok: Some(true),
        duration_ms: Some(ms),
    }
}

#[test]
fn only_tools_with_a_path_and_a_diffstat_become_files() {
    let r = build_run_record(&base(vec![
        tool("search"),
        ObservedTool {
            path: Some("app.ts".to_owned()),
            ..tool("read")
        },
        write("edit", "app.ts", 63.0, 4.0),
        write("write", "trivia_seed.ts", 140.0, 0.0),
        ObservedTool {
            add: Some(0.0),
            ..tool("bash")
        },
    ]));
    let mut paths: Vec<&str> = r.files.iter().map(|f| f.path.as_str()).collect();
    paths.sort_unstable();
    assert_eq!(paths, ["app.ts", "trivia_seed.ts"]);
    assert_eq!(r.tool_calls, 5);
    let app = r.files.iter().find(|f| f.path == "app.ts").expect("app.ts");
    assert_eq!(
        (app.add, app.del, app.ai_add, app.ai_del),
        (63.0, 4.0, Some(63.0), Some(4.0))
    );
}

#[test]
fn repeated_writes_to_a_file_merge_and_the_surplus_is_re_edits() {
    let r = build_run_record(&base(vec![
        write("edit", "app.ts", 63.0, 4.0),
        write("write", "trivia_seed.ts", 140.0, 0.0),
        write("edit", "app.ts", 10.0, 2.0),
    ]));
    assert_eq!(r.files.len(), 2);
    let app = r.files.iter().find(|f| f.path == "app.ts").expect("app.ts");
    assert_eq!(
        (app.add, app.del, app.ai_add, app.ai_del),
        (73.0, 6.0, Some(73.0), Some(6.0))
    );
    assert_eq!(r.re_edits, Some(1));
}

#[test]
fn failures_pass_through_and_hostile_numbers_read_as_zero() {
    let failed = ToolFailure {
        tool: "bash".to_owned(),
        reason: "exit 1".to_owned(),
        cmd: Some("bun test".to_owned()),
    };
    let r = build_run_record(&ObservedTurn {
        ctx_tokens: -5.0,
        output_tokens: f64::NAN,
        cost_usd: -1.0,
        failures: vec![failed.clone()],
        ..base(vec![write("write", "x.ts", -10.0, 3.0)])
    });
    assert_eq!(
        (r.tokens.ctx, r.tokens.output, r.tokens.total),
        (0.0, 0.0, 210_000.0)
    );
    assert_eq!(r.cost_usd, 0.0);
    assert_eq!(r.tool_failures, [failed]);
    assert_eq!(
        (r.files[0].path.as_str(), r.files[0].add, r.files[0].del),
        ("x.ts", 0.0, 3.0)
    );
}

#[test]
fn the_turn_report_is_titled_charted_and_labels_provenance() {
    let report = render_turn_eval_report(&ObservedTurn {
        when: Some("2026-07-07".to_owned()),
        ..base(vec![
            write("edit", "app.ts", 63.0, 4.0),
            write("write", "trivia_seed.ts", 140.0, 0.0),
        ])
    });
    let md = &report.markdown;
    assert_eq!(report.title, "Model Evaluation - claude-opus-4-8");
    assert!(md.starts_with("# Model Evaluation - claude-opus-4-8"));
    assert!(md.contains("## Efficiency"));
    assert!(md.contains("Context efficiency | 25x | direct"));
    assert!(md.contains("```mermaid"));
    let m = render_turn_eval_report(&base(vec![write("edit", "app.ts", 63.0, 4.0)])).metrics;
    assert_eq!(m.spec_conformance.value, None);
    assert_eq!(m.spec_conformance.tier, MetricTier::NeedsSignal);
    assert_eq!(m.predicted_acceptance.value, None);
    assert!(md.contains("| Spec conformance | 75% | proxy | derived |"));
    assert!(md.contains("| Predicted acceptance | 75/100 | proxy | derived |"));
    assert!(
        md.contains("| Test pass rate | not measured this run | needs_signal | not measured |")
    );
    assert!(md.is_ascii());
}

#[test]
fn richer_telemetry_drives_the_real_name_breakdown() {
    let edit = ObservedTool {
        path: Some("app.ts".to_owned()),
        add: Some(63.0),
        del: Some(4.0),
        detail: None,
        ..rich("edit", "edit", "", 40.0)
    };
    let turn = ObservedTurn {
        failures: vec![ToolFailure {
            tool: "bash".to_owned(),
            reason: "1 test failed".to_owned(),
            cmd: Some("bun test harness/brief/".to_owned()),
        }],
        ..base(vec![
            rich("read", "read", "app.ts", 12.0),
            rich("read", "read", "bridge.ts", 18.0),
            edit,
            ObservedTool {
                ok: Some(false),
                ..rich("bash", "other", "bun test harness/brief/", 3000.0)
            },
        ])
    };
    let r = build_run_record(&turn);
    assert_eq!(r.tools.len(), 4);
    assert_eq!(r.tools[0], record("read", "read", "app.ts", 12.0));
    // No detail for the edit: its path is what a reader wants.
    assert_eq!(r.tools[2], record("edit", "edit", "app.ts", 40.0));

    let report = render_turn_eval_report(&turn);
    let md = &report.markdown;
    assert!(md.contains("_read x2, bash x1 (1 failed), edit x1_"));
    assert!(md.contains("| read | read | 2 | 0 | 15ms | app.ts |"));
    assert!(md.contains("| bash | other | 1 | 1 | 3s | bun test harness/brief/ |"));
    assert!(md.contains("| Total | - | 4 | 1 | - | - |"));
    assert!(!md.contains("| unattributed |"));
    let extras = report.metrics.extras.expect("computed");
    assert_eq!(
        extras.derived[&MetricKey::TestPassRate].display,
        "0% of 1 test run"
    );
}

#[test]
fn an_older_payload_still_produces_a_full_report() {
    let turn = base(vec![write("edit", "app.ts", 10.0, 2.0), tool("search")]);
    let r = build_run_record(&turn);
    let named = |name: &str| ToolRecord {
        name: Some(name.to_owned()),
        ..ToolRecord::default()
    };
    assert_eq!(
        r.tools,
        [
            ToolRecord {
                detail: Some("app.ts".to_owned()),
                ..named("edit")
            },
            named("search")
        ]
    );
    let md = render_turn_eval_report(&turn).markdown;
    assert!(md.contains("_edit x1, search x1_"));
    assert!(md.contains("| edit | - | 1 | 0 | - | app.ts |"));
    assert!(md.contains("## Files touched"));
    assert!(!md.contains("NaN"));
}

#[test]
fn a_hostile_richer_payload_cannot_poison_a_duration_or_the_ascii_guarantee() {
    let r = build_run_record(&base(vec![ObservedTool {
        kind: Some("  ".to_owned()),
        detail: Some("   ".to_owned()),
        duration_ms: Some(f64::NAN),
        path: Some("x.ts".to_owned()),
        add: Some(3.0),
        del: Some(0.0),
        ..tool(" edit ")
    }]));
    assert_eq!(
        r.tools[0],
        ToolRecord {
            name: Some("edit".to_owned()),
            detail: Some("x.ts".to_owned()),
            ..ToolRecord::default()
        }
    );
    let md = render_turn_eval_report(&base(vec![ObservedTool {
        kind: Some("edit".to_owned()),
        duration_ms: Some(-5.0),
        ..write("ed\u{2014}it", "s\u{d7}rc/a.ts", 1.0, 0.0)
    }]))
    .markdown;
    assert!(md.is_ascii());
    assert!(md.contains("| ed?it | edit | 1 | 0 | - |"));
}

#[test]
fn a_turn_without_tools_renders_without_a_chart() {
    let md = render_turn_eval_report(&ObservedTurn {
        output_tokens: 0.0,
        ..base(Vec::new())
    })
    .markdown;
    assert!(md.contains("## Efficiency"));
    assert!(!md.contains("net lines kept"));
}

#[test]
fn the_body_is_coerced_as_the_route_does() {
    let body = r#"{"model":"","ctxTokens":"12","outputTokens":{},"costUsd":true,
        "tools":[null,7,{"name":3},{"name":"edit","path":5,"add":"4","del":null,"ok":false,"kind":"k"}],
        "failures":[{"reason":"x"},{"tool":"bash","cmd":null},{"tool":"t","reason":[1,null],"cmd":2.5}],
        "when":7}"#;
    let turn = ObservedTurn::from_request(body, 42).expect("an object");
    let failure = |tool: &str, reason: &str, cmd: Option<&str>| ToolFailure {
        tool: tool.to_owned(),
        reason: reason.to_owned(),
        cmd: cmd.map(str::to_owned),
    };
    assert_eq!(
        turn,
        ObservedTurn {
            run_id: "42".to_owned(),
            model: "model".to_owned(),
            ctx_tokens: 12.0,
            cost_usd: 1.0,
            tools: vec![ObservedTool {
                path: Some("5".to_owned()),
                add: Some(4.0),
                ..tool("edit")
            }],
            failures: vec![failure("bash", "", None), failure("t", "1,", Some("2.5"))],
            ..ObservedTurn::default()
        }
    );
    assert_eq!(ObservedTurn::from_request("null", 1), None);
    assert_eq!(ObservedTurn::from_request("{", 1), None);
    let empty = ObservedTurn::from_request("[1]", 1).expect("not null");
    assert_eq!((empty.run_id.as_str(), empty.tools.len()), ("1", 0));
}
