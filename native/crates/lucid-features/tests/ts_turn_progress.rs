// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `desktop/turn_progress.test.ts` (P-PROGRESS.1 to .4): the estimate is history or nothing, the percent
//! never finishes a running turn, liveness follows the evidence in strength order, and past the typical
//! length a figure is named only with evidence.

use lucid_base::health_watch::HealthAction;
use lucid_features::turn_progress::{
    DurationHistory, ETA_ESTIMATING, EstimateBasis, EstimateInput, LastHealth, LivenessInput,
    LivenessState, NO_ESTIMATE, OpenStep, PROGRESS_TICK_MS, ProgressInput, QUIET_MS, STREAMING_MS,
    TurnEstimate, aged_progress, estimate_from_samples, estimate_turn, eta_phrase, human_ms,
    liveness_verdict, progress_line, progress_view, whole_eta_phrase, without_estimate,
};
use lucid_session::turn_pending::PendingView;
use serde_json::json;

fn seeded(model: &str, ms: &[f64]) -> DurationHistory {
    let mut h = DurationHistory::default();
    for m in ms {
        h.add_turn(model, *m, "");
    }
    h
}

fn estimate(
    elapsed_ms: f64,
    model: &str,
    scope: Option<&str>,
    history: &DurationHistory,
) -> TurnEstimate {
    estimate_turn(&EstimateInput {
        elapsed_ms,
        model,
        scope,
        history,
    })
}

#[test]
fn no_history_means_no_number() {
    let e = estimate(10_000.0, "m", None, &DurationHistory::default());
    assert_eq!(e, NO_ESTIMATE);
    assert_eq!(
        serde_json::to_string(&e).expect("json"),
        r#"{"etaMs":null,"percent":null,"basis":"none","samples":0,"typicalMs":null,"overrun":false}"#
    );
}

#[test]
fn this_models_history_wins_once_it_has_three_samples() {
    let mut h = seeded("a", &[10_000.0, 20_000.0, 30_000.0, 40_000.0]);
    for ms in [1_000.0, 2_000.0, 3_000.0, 4_000.0, 5_000.0] {
        h.add_turn("b", ms, "");
    }
    let e = estimate(15_000.0, "a", None, &h);
    assert_eq!(e.basis, EstimateBasis::Model);
    assert_eq!(e.typical_ms, Some(30_000.0));
    assert_eq!(e.percent, Some(50.0));
    assert_eq!(e.eta_ms, Some(15_000.0));
    assert!(!e.overrun);
}

#[test]
fn a_model_with_too_few_samples_falls_back_to_every_model() {
    let mut h = seeded("a", &[10_000.0, 20_000.0]);
    assert_eq!(estimate(1.0, "a", None, &h).basis, EstimateBasis::None);
    for ms in [30_000.0, 40_000.0, 50_000.0] {
        h.add_turn("b", ms, "");
    }
    let e = estimate(1_000.0, "a", None, &h);
    assert_eq!(e.basis, EstimateBasis::Any);
    assert_eq!(e.samples, 5);
}

#[test]
fn past_the_typical_length_the_percent_pins_at_95() {
    let h = seeded("a", &[10_000.0; 5]);
    let e = estimate(60_000.0, "a", None, &h);
    assert_eq!(e.percent, Some(95.0));
    assert_eq!(e.eta_ms, Some(0.0));
    assert!(e.overrun);
}

#[test]
fn garbage_elapsed_is_no_estimate() {
    let h = seeded("a", &[10_000.0; 5]);
    assert_eq!(estimate(f64::NAN, "a", None, &h).basis, EstimateBasis::None);
}

/// 50 s .. 69 s, p75 = 64 s.
fn steady() -> DurationHistory {
    let ms: Vec<f64> = (0..20).map(|k| 50_000.0 + f64::from(k) * 1_000.0).collect();
    seeded("a", &ms)
}

#[test]
fn steady_progress_counts_down_never_below_zero_never_100() {
    let h = steady();
    for phase in [0.0, 2_500.0] {
        let mut prev = f64::INFINITY;
        let mut e = phase;
        while e <= 80_000.0 {
            let est = estimate(e, "a", None, &h);
            let eta = est.eta_ms.expect("a figure");
            assert!(eta >= 0.0 && eta <= prev, "{e}: {eta} after {prev}");
            assert!(est.percent.expect("a percent") <= 95.0);
            prev = eta;
            e += PROGRESS_TICK_MS;
        }
    }
    let late = estimate(66_000.0, "a", None, &h);
    assert!(late.overrun);
    assert_eq!(late.eta_ms, Some(0.0));
    assert_eq!(eta_phrase(&late), "longer than usual (typically 1 m 4 s)");
}

#[test]
fn past_the_typical_length_a_figure_needs_five_longer_turns() {
    let mut h = seeded("a", &[60_000.0; 20]);
    for _ in 0..4 {
        h.add_turn("a", 150_000.0, "");
    }
    let before = estimate(90_000.0, "a", None, &h);
    assert_eq!(before.eta_ms, Some(0.0));
    assert_eq!(eta_phrase(&before), "longer than usual (typically 1 m)");
    h.add_turn("a", 150_000.0, "");
    let after = estimate(90_000.0, "a", None, &h);
    assert!(after.overrun);
    assert_eq!(after.percent, Some(95.0));
    assert_eq!(after.eta_ms, Some(60_000.0));
    assert_eq!(
        eta_phrase(&after),
        "longer than usual, about 1 m left (est.)"
    );
    assert_eq!(
        whole_eta_phrase(Some(&after), &[Some(20_000.0)]),
        "about 1 m left (est.)"
    );
}

#[test]
fn the_sessions_history_first_then_the_models_then_every_models() {
    let mut h = DurationHistory::default();
    for _ in 0..10 {
        h.add_turn("a", 300_000.0, "s1");
    }
    for _ in 0..5 {
        h.add_turn("a", 20_000.0, "s2");
    }
    for _ in 0..5 {
        h.add_turn("a", 100_000.0, "s3");
    }
    let left = |h: &DurationHistory, model: &str, scope: Option<&str>| {
        estimate(10_000.0, model, scope, h).eta_ms
    };
    assert_eq!(left(&h, "a", Some("s1")), Some(290_000.0));
    assert_eq!(left(&h, "a", Some("s2")), Some(10_000.0));
    assert_eq!(left(&h, "a", Some("new-session")), Some(90_000.0));
    assert_eq!(left(&h, "a", None), Some(90_000.0));
    for _ in 0..3 {
        h.add_turn("c", 2_000_000.0, "s9");
    }
    // three of its own are not evidence: every model's turns decide
    assert_eq!(left(&h, "c", Some("s9")), Some(90_000.0));
    for _ in 0..2 {
        h.add_turn("c", 2_000_000.0, "s9");
    }
    assert_eq!(left(&h, "c", Some("s9")), Some(1_990_000.0));
}

fn running(history: &DurationHistory, now: f64, started_ago: f64) -> ProgressInput<'_> {
    ProgressInput {
        busy: true,
        started_at: Some(now - started_ago),
        last_activity_at: now - 1_000.0,
        model: "a",
        now,
        ..ProgressInput::new(history)
    }
}

#[test]
fn an_aged_sample_says_longer_than_usual_only_past_the_typical_length() {
    let h = steady();
    let now = 1_000_000.0;
    let p = progress_view(&ProgressInput {
        last_activity_at: now,
        ..running(&h, now, 58_000.0)
    });
    assert!(!p.estimate.overrun);
    // the figure ran out, the typical 64 s not yet
    let soon = aged_progress(&p, p.estimate.eta_ms.expect("a figure") + 1_000.0);
    assert_eq!(soon.estimate.eta_ms, Some(0.0));
    assert!(!soon.estimate.overrun);
    assert!(aged_progress(&p, 7_000.0).estimate.overrun);
}

fn line(model: &str, total: &str, extra: &str) -> String {
    format!(r#"{{"model":"{model}","totalMs":{total}{extra}}}"#)
}

#[test]
fn seeds_from_latency_ledger_lines_skipping_failed_turns_and_bad_lines() {
    let mut h = DurationHistory::default();
    let lines = [
        line("a", "5000", r#","ok":true,"sessionId":"s1""#),
        line("a", "300", r#","ok":false"#),
        "not json".into(),
        "null".into(),
        line("a", r#""7""#, ""),
        line("a", "0", ""),
        String::new(),
    ];
    assert_eq!(h.seed_from_latency_lines(&lines), 1);
    assert_eq!(h.turn_samples("a", ""), [5_000.0]);
    assert_eq!(h.turn_samples("a", "s1"), [5_000.0]);
    assert_eq!(h.turn_samples("a", "s2"), [0.0; 0]);
}

#[test]
fn seeding_a_long_ledger_keeps_only_the_newest_turns() {
    let mut h = DurationHistory::with_cap(3);
    let lines: Vec<String> = ["1000", "2000", "3000", "4000", "5000"]
        .iter()
        .map(|t| line("a", t, r#","ok":true"#))
        .collect();
    h.seed_from_latency_lines(&lines);
    assert_eq!(h.turn_samples("", ""), [3_000.0, 4_000.0, 5_000.0]);
}

#[test]
fn is_bounded_the_oldest_sample_falls_off_first() {
    let mut h = DurationHistory::with_cap(3);
    for ms in [1.0, 2.0, 3.0, 4.0] {
        h.add_turn("a", ms, "");
    }
    assert_eq!(h.turn_samples("", ""), [2.0, 3.0, 4.0]);
    assert_eq!(h.len(), 3);
}

#[test]
fn a_tools_typical_length_needs_two_samples_and_is_the_p75() {
    let mut h = DurationHistory::default();
    h.add_tool("bash", 1_000.0);
    assert_eq!(h.tool_typical("Bash"), None);
    h.add_tool("BASH", 3_000.0);
    h.add_tool("bash", 2_000.0);
    h.add_tool("bash", 4_000.0);
    assert_eq!(h.tool_typical("bash"), Some(3_000.0));
    assert_eq!(
        h.tool_samples(" Bash "),
        [1_000.0, 3_000.0, 2_000.0, 4_000.0]
    );
}

const BASE: LivenessInput<'static> = LivenessInput {
    busy: true,
    compacting: false,
    dead: false,
    last_signal_ms: 0.0,
    steps_open: &[],
    last_health: None,
    pulse: None,
    now: 1_000_000.0,
};

#[test]
fn a_dead_child_outranks_everything() {
    let v = liveness_verdict(&LivenessInput {
        dead: true,
        last_signal_ms: 1.0,
        ..BASE
    });
    assert_eq!(v.state, LivenessState::Dead);
    assert!(v.detail.contains("no app restart"));
}

#[test]
fn not_busy_is_idle_whatever_the_silence() {
    let v = liveness_verdict(&LivenessInput {
        busy: false,
        last_signal_ms: 10.0 * QUIET_MS,
        ..BASE
    });
    assert_eq!(v.state, LivenessState::Idle);
}

#[test]
fn a_fresh_signal_is_streaming() {
    let v = liveness_verdict(&LivenessInput {
        last_signal_ms: STREAMING_MS - 1.0,
        ..BASE
    });
    assert_eq!(v.state, LivenessState::Streaming);
}

#[test]
fn an_open_tool_call_explains_any_silence_and_names_the_longest_one() {
    let steps = [OpenStep {
        label: "bash: bun test".into(),
        elapsed_ms: 400_000.0,
        typical_ms: Some(30_000.0),
    }];
    let v = liveness_verdict(&LivenessInput {
        last_signal_ms: 10.0 * QUIET_MS,
        steps_open: &steps,
        ..BASE
    });
    assert_eq!(v.state, LivenessState::Working);
    assert!(v.label.contains("bash: bun test"));
    assert!(v.detail.contains("usually about 30 s"));
}

#[test]
fn silence_with_nothing_open_is_thinking_then_quiet() {
    let at = |ms| {
        liveness_verdict(&LivenessInput {
            last_signal_ms: ms,
            ..BASE
        })
        .state
    };
    assert_eq!(at(QUIET_MS - 1.0), LivenessState::Thinking);
    assert_eq!(at(QUIET_MS), LivenessState::Quiet);
}

#[test]
fn a_recent_watchdog_action_is_what_the_user_sees() {
    let after = |action, ago| {
        liveness_verdict(&LivenessInput {
            last_health: Some(LastHealth {
                action,
                at: BASE.now - ago,
            }),
            ..BASE
        })
        .state
    };
    assert_eq!(after(HealthAction::Probe, 10_000.0), LivenessState::Probing);
    assert_eq!(
        after(HealthAction::Recover, 10_000.0),
        LivenessState::Recovering
    );
    assert_eq!(
        after(HealthAction::Recover, 120_000.0),
        LivenessState::Streaming
    );
}

fn step(label: &str, elapsed_ms: f64) -> PendingView {
    PendingView {
        label: label.into(),
        elapsed_ms,
    }
}

#[test]
fn assembles_elapsed_last_signal_steps_and_the_estimate_from_one_clock() {
    let mut h = seeded("a", &[10_000.0; 5]);
    h.add_tool("bash", 2_000.0);
    h.add_tool("bash", 4_000.0);
    let steps = [step("execute: bun test", 900.0)];
    let bash = |_: &str| Some("bash".to_owned());
    let p = progress_view(&ProgressInput {
        steps_done: 3.0,
        steps_open: &steps,
        tool_name_of: Some(&bash),
        ..running(&h, 500_000.0, 5_000.0)
    });
    assert_eq!(p.elapsed_ms, 5_000.0);
    assert_eq!(p.last_signal_ms, 1_000.0);
    assert_eq!(p.steps_done, 3);
    assert_eq!(p.steps_open[0].typical_ms, Some(4_000.0));
    assert_eq!(p.estimate.percent, Some(50.0));
    assert_eq!(p.liveness.state, LivenessState::Streaming);
    assert_eq!(
        progress_line(&p, true),
        "5 s \u{b7} step 4 \u{b7} about 5 s left (est.)"
    );
    assert_eq!(progress_line(&p, false), "5 s \u{b7} step 4");
}

#[test]
fn an_idle_worker_has_no_estimate_and_no_steps() {
    let h = DurationHistory::default();
    let p = progress_view(&ProgressInput {
        model: "a",
        now: 10.0,
        ..ProgressInput::new(&h)
    });
    assert_eq!(p.estimate.basis, EstimateBasis::None);
    assert_eq!(p.liveness.state, LivenessState::Idle);
    assert_eq!(progress_line(&p, true), "0 s");
}

#[test]
fn without_history_the_line_carries_no_eta_part() {
    let empty = DurationHistory::default();
    let p = progress_view(&ProgressInput {
        steps_done: 1.0,
        ..running(&empty, 500_000.0, 12_000.0)
    });
    assert_eq!(progress_line(&p, true), "12 s \u{b7} step 1");
    assert!(!progress_line(&p, true).contains(ETA_ESTIMATING));
    let h = seeded("a", &[10_000.0; 5]);
    let dead = progress_view(&ProgressInput {
        dead: true,
        steps_done: 1.0,
        ..running(&h, 500_000.0, 12_000.0)
    });
    assert_eq!(progress_line(&dead, true), "12 s \u{b7} step 1");
}

fn from_samples(elapsed: f64, samples: &[f64]) -> TurnEstimate {
    estimate_from_samples(elapsed, samples, 2, EstimateBasis::Any)
}

#[test]
fn below_the_sample_floor_there_is_no_number() {
    assert_eq!(from_samples(1_000.0, &[60_000.0]).typical_ms, None);
    assert_eq!(
        from_samples(1_000.0, &[60_000.0, -5.0, f64::NAN]).typical_ms,
        None
    );
    let e = from_samples(20_000.0, &[60_000.0, 120_000.0]);
    assert_eq!(e.typical_ms, Some(120_000.0));
    assert_eq!(e.eta_ms, Some(100_000.0));
}

#[test]
fn the_whole_prompt_ends_with_its_slowest_known_part() {
    let turn = from_samples(10_000.0, &[40_000.0, 40_000.0]); // 30 s left
    assert_eq!(whole_eta_phrase(Some(&turn), &[]), eta_phrase(&turn));
    assert_eq!(
        whole_eta_phrase(Some(&turn), &[Some(90_000.0)]),
        "about 1 m 30 s left (est.)"
    );
    assert_eq!(
        whole_eta_phrase(Some(&turn), &[Some(90_000.0), None]),
        "at least 1 m 30 s left (est.)"
    );
    assert_eq!(
        whole_eta_phrase(Some(&from_samples(10_000.0, &[])), &[None]),
        ETA_ESTIMATING
    );
    assert_eq!(
        whole_eta_phrase(None, &[Some(20_000.0)]),
        "about 20 s left (est.)"
    );
    assert_eq!(whole_eta_phrase(None, &[]), "");
}

#[test]
fn a_turn_past_its_typical_length_counts_as_unknown_time_left() {
    let over = from_samples(50_000.0, &[40_000.0, 40_000.0]);
    assert!(over.overrun);
    assert_eq!(
        whole_eta_phrase(Some(&over), &[Some(20_000.0)]),
        "at least 20 s left (est.)"
    );
}

// Not in the TS tests.
#[test]
fn words_durations() {
    for (ms, want) in [
        (-1.0, "?"),
        (f64::NAN, "?"),
        (499.0, "0 s"),
        (500.0, "1 s"),
        (59_499.0, "59 s"),
        (60_000.0, "1 m"),
        (61_000.0, "1 m 1 s"),
        (3_600_000.0, "1 h 0 m"),
        (5_430_000.0, "1 h 30 m"),
    ] {
        assert_eq!(human_ms(ms), want, "{ms}");
    }
}

#[test]
fn serializes_the_view_as_the_engine_sends_it_and_hides_labels_in_debug() {
    let h = DurationHistory::default();
    let steps = [step("bash: deploy --token=hunter2", 900.0)];
    let p = progress_view(&ProgressInput {
        compacting: true,
        steps_done: 2.9,
        steps_open: &steps,
        ..running(&h, 500_000.0, 5_000.0)
    });
    let v = serde_json::to_value(&p).expect("json");
    assert_eq!(
        v,
        json!({
            "elapsedMs": 5000,
            "lastSignalMs": 1000,
            "stepsDone": 2,
            "stepsOpen": [{ "label": "bash: deploy --token=hunter2", "elapsedMs": 900 }],
            "liveness": {
                "state": "working",
                "label": "compacting conversation",
                "detail": "The agent is summarizing earlier messages to make room for more work. This can take several minutes."
            },
            "estimate": { "etaMs": null, "percent": null, "basis": "none", "samples": 0, "typicalMs": null, "overrun": false }
        })
    );
    let stuck = liveness_verdict(&LivenessInput {
        last_signal_ms: 10_000.0,
        steps_open: &p.steps_open,
        ..BASE
    });
    assert!(stuck.label.contains("hunter2"));
    let debug = format!("{p:?} {stuck:?}");
    assert!(!debug.contains("hunter2"), "{debug}");
    assert_eq!(without_estimate(p).estimate, NO_ESTIMATE);
}
