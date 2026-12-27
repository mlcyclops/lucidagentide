// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `desktop/loop_preflight.test.ts`, one Rust test per TS test, then `char_` tests for the branches
//! it does not reach.

use lucid_jobs::loop_preflight::{
    MaturedFields, PreflightSpec, PriorHistory, ReadinessLevel, assess_readiness,
    matured_goal_from, merge_matured, parse_preflight_json, preflight_user_prompt,
    relevant_prior_runs, render_loop_design, render_prior_runs, success_criteria,
    summarize_prior_runs,
};
use lucid_jobs::loop_runlog::LoopRunRecord;

fn run() -> LoopRunRecord {
    LoopRunRecord {
        ts: 1000.0,
        id: "r".to_owned(),
        goal: "make auth tests pass".to_owned(),
        outcome: "stopped".to_owned(),
        outcome_reason: "3 lint errors remain".to_owned(),
        iterations: 5.0,
        max_iters: 6.0,
        duration_ms: 1000.0,
        tools: 9.0,
        tools_by_type: Vec::new(),
        added: 0.0,
        removed: 0.0,
        has_loc: false,
        errors: 0.0,
        websites: 0.0,
        spend_usd: 0.4,
        has_spend: true,
        command: None,
    }
}

fn spec() -> PreflightSpec {
    PreflightSpec {
        goal: "Make all auth tests pass and fix lint".to_owned(),
        ..PreflightSpec::default()
    }
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "every use fills an optional field"
)]
fn some(s: &str) -> Option<String> {
    Some(s.to_owned())
}

fn done(definition: &str) -> PreflightSpec {
    PreflightSpec {
        done_definition: some(definition),
        ..spec()
    }
}

#[test]
fn ts_loop_preflight_assess_bare_objective_is_l0() {
    let short = PreflightSpec {
        goal: "speed things up".to_owned(),
        ..spec()
    };
    assert_eq!(assess_readiness(&short).level, ReadinessLevel::L0);
    assert_eq!(
        assess_readiness(&PreflightSpec::default()).level,
        ReadinessLevel::L0
    );
}

#[test]
fn ts_loop_preflight_assess_objective_and_done_is_l1() {
    let r = assess_readiness(&done("all 42 auth tests green"));
    assert_eq!(r.level, ReadinessLevel::L1);
}

#[test]
fn ts_loop_preflight_assess_objective_done_and_verification_is_l2() {
    let s = PreflightSpec {
        command: some("npm test"),
        ..done("all 42 auth tests green")
    };
    assert_eq!(assess_readiness(&s).level, ReadinessLevel::L2);
}

#[test]
fn ts_loop_preflight_assess_the_safety_bearing_four_lift_it_to_l3() {
    let r = assess_readiness(&PreflightSpec {
        command: some("npm test && npm run lint"),
        budget_usd: Some(2.0),
        scope: some("branch: feat/auth"),
        checker_is_cheap: true,
        ..done("all 42 auth tests green")
    });
    assert_eq!(r.level, ReadinessLevel::L3);
    assert!(r.score >= 90, "{}", r.score);
}

#[test]
fn ts_loop_preflight_assess_a_long_goal_cannot_buy_l3_without_verification() {
    let r = assess_readiness(&PreflightSpec {
        budget_usd: Some(5.0),
        scope: some("branch: x"),
        checker_is_cheap: true,
        ..done(&"x".repeat(40))
    });
    assert_ne!(r.level, ReadinessLevel::L3);
    assert!(
        !r.checks
            .iter()
            .find(|c| c.key == "verify")
            .expect("verify")
            .ok
    );
}

#[test]
fn ts_loop_preflight_assess_each_failed_check_carries_a_nudge() {
    let r = assess_readiness(&spec());
    let verify = r.checks.iter().find(|c| c.key == "verify").expect("verify");
    assert!(!verify.ok);
    assert!(verify.nudge.expect("nudge").contains("Verifier Theater"));
}

#[test]
fn ts_loop_preflight_matured_goal_distills_a_self_contained_goal() {
    let g = matured_goal_from(&PreflightSpec {
        command: some("npm test"),
        non_goals: some("touch payments"),
        ..done("all auth tests green")
    });
    for want in [
        "Make all auth tests pass",
        "Done when: all auth tests green",
        "`npm test`",
        "Do NOT: touch payments",
    ] {
        assert!(g.contains(want), "missing {want}\n{g}");
    }
    assert!(g.ends_with('.'), "{g}");
}

#[test]
fn ts_loop_preflight_design_report_carries_readiness_goal_table_and_gaps() {
    let s = PreflightSpec {
        command: some("npm test"),
        scope: some("branch: feat/auth"),
        budget_usd: Some(2.0),
        max_iters: Some(6.0),
        checker_is_cheap: true,
        non_goals: some("do not touch payments or auth secrets"),
        ..done("tests green")
    };
    let r = assess_readiness(&s);
    let md = render_loop_design(&s, &r, &matured_goal_from(&s), None);
    for want in [
        "# Loop Design - Make all auth tests pass",
        "**Readiness: L3",
        "## Matured goal",
        "| Verification | `npm test` |",
        "- [x] Verification command",
        "_Nothing outstanding",
    ] {
        assert!(md.contains(want), "missing {want}\n{md}");
    }
}

#[test]
fn ts_loop_preflight_design_an_incomplete_loop_lists_its_gaps() {
    let s = spec();
    let md = render_loop_design(&s, &assess_readiness(&s), &matured_goal_from(&s), None);
    for want in [
        "## Before you run",
        "**Verification command (exit 0 = done)**",
        "_none - checker judges self-report_",
    ] {
        assert!(md.contains(want), "missing {want}\n{md}");
    }
}

#[test]
fn ts_loop_preflight_design_escapes_backslash_then_pipe_and_flattens_newlines() {
    let s = PreflightSpec {
        goal: "a | b\nc".to_owned(),
        risks: some("C:\\tmp | bad"),
        ..spec()
    };
    let md = render_loop_design(&s, &assess_readiness(&s), "g", None);
    assert!(md.contains("a \\| b c"), "{md}");
    assert!(md.contains("C:\\\\tmp \\| bad"), "{md}");
}

#[test]
fn ts_loop_preflight_maturation_parses_fields_and_fails_soft_on_junk() {
    let ok = parse_preflight_json(
        "noise {\"maturedGoal\":\"do X\",\"suggestedCommand\":\"make test\"} trailing",
    );
    assert_eq!(ok.matured_goal.as_deref(), Some("do X"));
    assert_eq!(ok.suggested_command.as_deref(), Some("make test"));
    assert_eq!(
        parse_preflight_json("not json at all"),
        MaturedFields::default()
    );
}

#[test]
fn ts_loop_preflight_maturation_merge_fills_gaps_and_never_overrides_the_user() {
    let merged = merge_matured(
        &PreflightSpec {
            command: some("npm test"),
            ..spec()
        },
        &MaturedFields {
            suggested_command: some("make"),
            definition_of_done: some("green"),
            risks: some("infra"),
            ..MaturedFields::default()
        },
    );
    assert_eq!(merged.command.as_deref(), Some("npm test"));
    assert_eq!(merged.done_definition.as_deref(), Some("green"));
    assert_eq!(merged.risks.as_deref(), Some("infra"));
}

#[test]
fn ts_loop_preflight_maturation_user_prompt_includes_answers_and_omits_blanks() {
    let p = preflight_user_prompt(
        &PreflightSpec {
            command: some("npm test"),
            scope: some("branch: x"),
            ..spec()
        },
        "",
    );
    assert!(p.contains("Verification command (user): npm test"), "{p}");
    assert!(p.contains("Scope: branch: x"), "{p}");
    assert!(!p.contains("Non-goals (user):"), "{p}");
}

#[test]
fn ts_loop_preflight_maturation_user_prompt_folds_in_feedback_and_digest() {
    let p = preflight_user_prompt(
        &PreflightSpec {
            feedback: some("PO wants zero flaky tests"),
            ..spec()
        },
        "Prior runs of similar loops:\n- ...",
    );
    assert!(p.contains("product-owner feedback to honor: PO wants zero flaky tests"));
    assert!(p.contains("don't repeat what already failed"));
}

#[test]
fn ts_loop_preflight_history_relevant_runs_rank_by_shared_tokens() {
    let record = |id: &str, goal: &str, ts: f64| LoopRunRecord {
        id: id.to_owned(),
        goal: goal.to_owned(),
        ts,
        ..run()
    };
    let records = [
        record("a", "make auth tests pass", 1.0),
        record("b", "update the changelog", 2.0),
        record("c", "fix auth tests and lint", 3.0),
    ];
    let ids: Vec<&str> = relevant_prior_runs(&records, "make all auth tests pass", 3)
        .iter()
        .map(|r| r.id.as_str())
        .collect();
    assert_eq!(ids, ["a", "c"]);
}

#[test]
fn ts_loop_preflight_history_feedback_flows_into_the_matured_goal() {
    let g = matured_goal_from(&PreflightSpec {
        feedback: some("ship by Friday"),
        ..spec()
    });
    assert!(g.contains("Per product-owner feedback: ship by Friday"));
}

#[test]
fn ts_loop_preflight_history_summary_and_section_state_whether_history_exists() {
    assert!(render_prior_runs(0, &[]).contains("No prior loop runs on record"));
    let prior = LoopRunRecord {
        goal: "fix auth tests".to_owned(),
        outcome_reason: "lint errors".to_owned(),
        iterations: 6.0,
        ..run()
    };
    let rel = [&prior];
    let md = render_prior_runs(4, &rel);
    for want in [
        "4 prior loop runs on record",
        ".omp/loops/",
        "⏹️ stopped in 6 iter",
    ] {
        assert!(md.contains(want), "missing {want}\n{md}");
    }
    assert!(summarize_prior_runs(&rel).contains("fix auth tests"));
}

#[test]
fn ts_loop_preflight_history_design_surfaces_a_prior_runs_section() {
    let s = spec();
    let prior = LoopRunRecord {
        goal: "auth tests".to_owned(),
        ..run()
    };
    let relevant = [&prior];
    let history = PriorHistory {
        total: 2,
        relevant: &relevant,
    };
    let md = render_loop_design(&s, &assess_readiness(&s), "g", Some(history));
    for want in [
        "## Prior runs",
        "2 prior loop runs on record",
        "| User / PO feedback |",
    ] {
        assert!(md.contains(want), "missing {want}\n{md}");
    }
}

#[test]
fn ts_loop_preflight_criteria_distills_the_checker_rubric() {
    let c = success_criteria(&PreflightSpec {
        command: some("npm test"),
        non_goals: some("edit payments"),
        feedback: some("no flaky tests"),
        engineer_notes: some("use the existing fixture loader"),
        ..done("42 tests pass")
    });
    for want in [
        "Done when: 42 tests pass",
        "Proven by: `npm test` exits 0",
        "Must NOT: edit payments",
        "Honor (product-owner): no flaky tests",
        "Honor (engineer): use the existing fixture loader",
    ] {
        assert!(c.contains(want), "missing {want}\n{c}");
    }
}

#[test]
fn ts_loop_preflight_criteria_empty_when_nothing_beyond_the_goal() {
    assert_eq!(success_criteria(&spec()), "");
}

#[test]
fn ts_loop_preflight_criteria_engineer_notes_flow_into_goal_and_report() {
    let s = PreflightSpec {
        engineer_notes: some("keep diffs small"),
        ..spec()
    };
    assert!(matured_goal_from(&s).contains("Per engineering guidance: keep diffs small"));
    let md = render_loop_design(&s, &assess_readiness(&s), "g", None);
    assert!(md.contains("| Engineer notes | keep diffs small |"), "{md}");
}

#[test]
fn char_loop_preflight_debug_leaves_out_free_text() {
    let s = PreflightSpec {
        goal: "SECRET-goal".to_owned(),
        command: some("SECRET-command"),
        risks: some("SECRET-risk"),
        engineer_notes: some("SECRET-notes"),
        ..spec()
    };
    let fields = parse_preflight_json("{\"suggestedCommand\":\"SECRET-suggested\"}");
    let shown = format!("{s:?} {fields:?}");
    assert!(!shown.contains("SECRET"), "{shown}");
}

#[test]
fn char_loop_preflight_model_reply_with_a_lone_surrogate_still_parses() {
    let fields = parse_preflight_json("{\"maturedGoal\":\"cut \\ud83d\",\"risks\":7}");
    assert_eq!(fields.matured_goal.as_deref(), Some("cut \u{fffd}"));
    assert_eq!(fields.risks, None);
}
