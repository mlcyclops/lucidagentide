// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `desktop/aos.test.ts` (P-AOS.1, ADR-0452; P-AOS.2, ADR-0453) plus the branches it does not name.

use lucid_features::aos::{
    AOS_STALL_AFTER_MS, AosAgentStatus, AosBudget, AosCheckKind, AosControl, AosGoal, AosGoalInput,
    AosGoalStatus, AosHeartbeat, AosHeartbeatStatus, AosLaneInput, AosLiveness, AosMark,
    AosSnapshot, AosTaskStatus, AosTurn, add_task, agent_status, aos_liveness, budget_exceeded,
    cancel_task, charge_lanes, control, goal_progress, human_seconds, new_goal,
    parse_check_verdict, parse_goal, plan_tasks, recover_tasks, set_criterion, set_task_check,
    spent_usd, task_turn_ended, tick, validate_goal_input, validate_task_input, work_prompt,
};
use serde_json::{Value, json};

const T0: f64 = 1_000_000_000.0;

fn hb() -> AosHeartbeat {
    AosHeartbeat {
        seq: 0,
        ts: 0.0,
        interval_s: 10.0,
        status: AosHeartbeatStatus::Running,
        last_tick_ms: 0.0,
        consecutive_errors: 0,
    }
}

fn paused() -> AosHeartbeat {
    AosHeartbeat {
        status: AosHeartbeatStatus::Paused,
        ..hb()
    }
}

/// A lane mid-turn, last heard from at [`T0`].
fn lane(id: &str, cost: f64) -> AosLaneInput {
    AosLaneInput {
        id: id.to_owned(),
        name: id.to_owned(),
        status: "working".to_owned(),
        busy: true,
        last_activity_at: T0,
        cost,
    }
}

fn idle(id: &str) -> AosLaneInput {
    AosLaneInput {
        status: "awaiting-input".to_owned(),
        busy: false,
        ..lane(id, 0.0)
    }
}

fn goal_with(lanes: &[AosLaneInput]) -> AosGoal {
    let input = AosGoalInput {
        title: "ship it".to_owned(),
        criteria: vec!["tests pass".to_owned(), "notes written".to_owned()],
        budget: AosBudget {
            max_usd: 10.0,
            max_wall_clock_s: 3600.0,
        },
    };
    new_goal(input, "goal-1".to_owned(), lanes, T0)
}

fn goal() -> AosGoal {
    goal_with(&[])
}

fn all_met(mut g: AosGoal) -> AosGoal {
    for c in &mut g.criteria {
        c.met = true;
    }
    g
}

fn task_spec() -> Value {
    json!({ "title": "fix the dock", "prompt": "make the timeline dock render rows", "outputContract": "a passing branch", "checks": ["$ bun test", "rows show within 3 s"], "assignee": "a", "dependsOn": [] })
}

/// [`task_spec`] with `over`'s fields.
fn spec(over: &Value) -> Value {
    let mut s = task_spec();
    for (k, v) in over.as_object().expect("fields to override") {
        s[k] = v.clone();
    }
    s
}

fn with_tasks(specs: &[Value]) -> AosGoal {
    let mut g = goal();
    for over in specs {
        let input = validate_task_input(&spec(over), Some(&g), &["a", "b"]).expect("a valid task");
        add_task(&mut g, input, T0);
    }
    g
}

/// A goal whose only task is mid work turn.
fn started() -> AosGoal {
    let mut g = with_tasks(&[json!({})]);
    plan_tasks(&mut g, &[idle("a")], T0);
    g
}

fn end(g: &mut AosGoal, turn: AosTurn, outcome: Result<&str, &str>, at: f64) -> bool {
    let outcome = outcome.map(str::to_owned).map_err(str::to_owned);
    task_turn_ended(g, "t-1", turn, &outcome, at).is_some()
}

#[test]
fn ts_liveness_alive_under_one_and_a_half_late_under_three_dead_beyond() {
    assert_eq!(aos_liveness(14_999.0, 10.0), AosLiveness::Alive);
    assert_eq!(aos_liveness(15_000.0, 10.0), AosLiveness::Late);
    assert_eq!(aos_liveness(29_999.0, 10.0), AosLiveness::Late);
    assert_eq!(aos_liveness(30_000.0, 10.0), AosLiveness::Dead);
}

#[test]
fn ts_liveness_a_future_beat_or_missing_interval_is_no_evidence_of_life() {
    for (age, interval) in [
        (-1.0, 10.0),
        (f64::NAN, 10.0),
        (f64::INFINITY, 10.0),
        (1.0, 0.0),
        (1.0, -1.0),
        (1.0, f64::NAN),
    ] {
        assert_eq!(
            aos_liveness(age, interval),
            AosLiveness::Dead,
            "{age} {interval}"
        );
    }
}

#[test]
fn ts_reap_a_lane_mid_turn_goes_stalled_exactly_at_the_line() {
    let a = lane("a", 0.0);
    assert_eq!(
        agent_status(&a, T0 + AOS_STALL_AFTER_MS - 1.0),
        AosAgentStatus::Running
    );
    assert_eq!(
        agent_status(&a, T0 + AOS_STALL_AFTER_MS),
        AosAgentStatus::Stalled
    );
    let rest = AosLaneInput { busy: false, ..a };
    assert_eq!(
        agent_status(&rest, T0 + 10.0 * AOS_STALL_AFTER_MS),
        AosAgentStatus::Idle
    );
    let broken = AosLaneInput {
        status: "error".to_owned(),
        ..rest
    };
    assert_eq!(agent_status(&broken, T0), AosAgentStatus::Errored);
}

#[test]
fn ts_goal_input_a_missing_cap_criteria_or_title_is_refused() {
    let ok = json!({ "title": "t", "criteria": ["c"], "maxUsd": 5, "maxHours": 1 });
    let with = |k: &str, v: Value| {
        let mut o = ok.clone();
        o[k] = v;
        validate_goal_input(&o)
    };
    let input = validate_goal_input(&ok).unwrap();
    assert_eq!(
        input.budget.max_wall_clock_s.to_bits(),
        3600.0_f64.to_bits()
    );
    for (k, v) in [
        ("maxUsd", json!(0)),
        ("maxHours", Value::Null),
        ("criteria", json!(["  ", ""])),
        ("title", json!(" ")),
        ("title", json!("t".repeat(201))),
        ("title", json!(7)),
        ("criteria", json!("c")),
        ("criteria", json!(vec!["c"; 21])),
        ("criteria", json!(["c".repeat(301)])),
        ("maxUsd", json!(10_001)),
        ("maxUsd", json!("lots")),
        ("maxHours", json!(721)),
        ("maxHours", json!(-1)),
        ("maxHours", json!(0.0001)),
    ] {
        assert!(with(k, v.clone()).is_err(), "{k} {v}");
    }
    let mut no_hours = ok.clone();
    no_hours.as_object_mut().unwrap().remove("maxHours");
    assert!(validate_goal_input(&no_hours).is_err());
    assert!(with("maxUsd", json!("5")).is_ok());
    assert!(with("maxHours", json!(720)).is_ok());
    for bad in [Value::Null, json!("goal"), json!([])] {
        assert_eq!(
            validate_goal_input(&bad),
            Err("The goal needs a title.".to_owned())
        );
    }
    let tidy = validate_goal_input(
        &json!({ "title": " a\n\tb ", "criteria": ["  x  y ", 3, ""], "maxUsd": 1, "maxHours": 1 }),
    )
    .unwrap();
    assert_eq!(tidy.title, "a b");
    assert_eq!(tidy.criteria, ["x y"]);
}

#[test]
fn ts_spend_only_spend_after_the_goal_starts_is_charged() {
    let mut g = goal_with(&[lane("a", 3.0)]);
    let near = |g: &AosGoal, want: f64| assert!((spent_usd(g) - want).abs() < 1e-9, "{want}");
    charge_lanes(&mut g, &[lane("a", 4.0)]);
    near(&g, 1.0);
    charge_lanes(&mut g, &[lane("a", 0.5)]); // respawn: session cost restarted
    near(&g, 1.5);
    charge_lanes(&mut g, &[lane("a", 0.5), lane("b", 2.0)]);
    near(&g, 3.5);
    // A cost that is not a number is zero, and a negative one too.
    charge_lanes(&mut g, &[lane("c", f64::NAN), lane("d", -4.0)]);
    near(&g, 3.5);
}

#[test]
fn ts_spend_an_unchanged_poll_changes_nothing() {
    let mut g = goal_with(&[lane("a", 3.0)]);
    let before = g.clone();
    assert!(!charge_lanes(&mut g, &[lane("a", 3.0)]));
    assert_eq!(g, before);
}

#[test]
fn ts_tick_every_tick_beats_and_the_last_criterion_achieves_the_goal() {
    let mut g = goal();
    let r1 = tick(Some(&mut g), &hb(), &[], T0 + 1000.0);
    assert_eq!(r1.heartbeat.seq, 1);
    assert_eq!(r1.heartbeat.ts.to_bits(), (T0 + 1000.0).to_bits());
    assert_eq!(r1.heartbeat.status, AosHeartbeatStatus::Running);
    let mut met = all_met(g);
    let r2 = tick(Some(&mut met), &r1.heartbeat, &[], T0 + 2000.0);
    assert!(r2.changed);
    assert_eq!(met.status, AosGoalStatus::Achieved);
    assert_eq!(r2.heartbeat.status, AosHeartbeatStatus::Stopped);
    // Terminal: later ticks change nothing but still beat.
    let before = met.clone();
    let r3 = tick(Some(&mut met), &r2.heartbeat, &[], T0 + 3000.0);
    assert_eq!(met, before);
    assert!(!r3.changed);
    assert_eq!(r3.heartbeat.seq, r2.heartbeat.seq + 1);
    assert_eq!(r3.heartbeat.status, AosHeartbeatStatus::Stopped);
    // With no goal the beat keeps a pause.
    assert_eq!(
        tick(None, &paused(), &[], T0).heartbeat.status,
        AosHeartbeatStatus::Paused
    );
    assert_eq!(
        tick(None, &r3.heartbeat, &[], T0).heartbeat.status,
        AosHeartbeatStatus::Running
    );
}

#[test]
fn ts_tick_over_the_spend_cap_or_the_time_cap_blocks_with_the_reason() {
    let mut g = goal_with(&[lane("a", 0.0)]);
    tick(Some(&mut g), &hb(), &[lane("a", 12.0)], T0 + 1000.0);
    assert_eq!(g.status, AosGoalStatus::Blocked);
    assert_eq!(
        g.blocked_reason.as_deref(),
        Some("spend cap reached: $12.00 of $10.00")
    );
    let mut late = goal();
    tick(Some(&mut late), &hb(), &[], T0 + 3_600_000.0);
    assert_eq!(late.status, AosGoalStatus::Blocked);
    assert_eq!(
        late.blocked_reason.as_deref(),
        Some("time cap reached: 1 h of 1 h")
    );
    // The same reason again is no change; a cap raised unblocks.
    assert!(!tick(Some(&mut late), &hb(), &[], T0 + 3_600_000.0).changed);
    late.budget.max_wall_clock_s = 7200.0;
    assert!(tick(Some(&mut late), &hb(), &[], T0 + 3_600_000.0).changed);
    assert_eq!(late.status, AosGoalStatus::Active);
    assert_eq!(late.blocked_reason, None);
    assert_eq!(budget_exceeded(&late, T0 - 1.0), None);
}

#[test]
fn ts_tick_a_blocked_goal_with_every_criterion_met_is_achieved() {
    let mut g = goal_with(&[lane("a", 0.0)]);
    tick(Some(&mut g), &hb(), &[lane("a", 12.0)], T0 + 1000.0);
    let mut met = all_met(g);
    tick(Some(&mut met), &hb(), &[lane("a", 12.0)], T0 + 2000.0);
    assert_eq!(met.status, AosGoalStatus::Achieved);
    assert_eq!(met.blocked_reason, None);
}

#[test]
fn ts_tick_a_paused_heartbeat_beats_but_evaluates_nothing() {
    let mut g = goal_with(&[lane("a", 0.0)]);
    let before = g.clone();
    let r = tick(Some(&mut g), &paused(), &[lane("a", 50.0)], T0 + 1000.0);
    assert_eq!(r.heartbeat.seq, 1);
    assert_eq!(r.heartbeat.status, AosHeartbeatStatus::Paused);
    assert_eq!(g, before);
    assert!(!r.changed);
}

#[test]
fn ts_tick_stalled_lanes_are_reported_as_agents() {
    let fresh = AosLaneInput {
        last_activity_at: T0 + AOS_STALL_AFTER_MS,
        ..lane("fresh", 0.0)
    };
    let r = tick(
        Some(&mut goal()),
        &hb(),
        &[lane("quiet", 0.0), fresh],
        T0 + AOS_STALL_AFTER_MS,
    );
    let seen: Vec<(&str, AosAgentStatus)> = r
        .agents
        .iter()
        .map(|a| (a.lane_id.as_str(), a.status))
        .collect();
    assert_eq!(
        seen,
        [
            ("quiet", AosAgentStatus::Stalled),
            ("fresh", AosAgentStatus::Running)
        ]
    );
}

#[test]
fn ts_control_cancel_is_terminal_and_a_terminal_goal_refuses() {
    let mut g = Some(goal());
    let mut beat = hb();
    assert_eq!(control(&mut g, &mut beat, AosControl::Cancel, T0), Ok(true));
    assert_eq!(g.as_ref().unwrap().status, AosGoalStatus::Cancelled);
    assert_eq!(beat.status, AosHeartbeatStatus::Stopped);
    for action in [AosControl::Pause, AosControl::Resume, AosControl::Cancel] {
        let before = (g.clone(), beat);
        assert_eq!(
            control(&mut g, &mut beat, action, T0),
            Err("The goal is already cancelled.".to_owned())
        );
        assert_eq!((g.clone(), beat), before);
    }
    assert_eq!(
        control(&mut g, &mut beat, AosControl::Dismiss, T0),
        Ok(true)
    );
    assert_eq!(g, None);
    assert_eq!(beat.status, AosHeartbeatStatus::Running);
    assert_eq!(
        control(&mut g, &mut beat, AosControl::Pause, T0),
        Err("There is no fleet goal.".to_owned())
    );
}

#[test]
fn ts_control_an_open_goal_cannot_be_dismissed() {
    let mut g = Some(goal());
    let mut beat = hb();
    assert_eq!(
        control(&mut g, &mut beat, AosControl::Dismiss, T0),
        Err("Cancel the goal before dismissing it.".to_owned())
    );
    // Pause and resume move the heartbeat and leave the goal alone.
    assert_eq!(control(&mut g, &mut beat, AosControl::Pause, T0), Ok(false));
    assert_eq!(beat.status, AosHeartbeatStatus::Paused);
    assert_eq!(
        control(&mut g, &mut beat, AosControl::Resume, T0),
        Ok(false)
    );
    assert_eq!(beat.status, AosHeartbeatStatus::Running);
    assert_eq!(g, Some(goal()));
}

#[test]
fn a_person_ticks_criteria() {
    let mut g = goal();
    let none = set_criterion(None, "c1", AosMark::Yes, T0);
    assert_eq!(none, Err("There is no fleet goal.".to_owned()));
    let missing = set_criterion(Some(&mut g), "c9", AosMark::Yes, T0);
    assert_eq!(missing, Err("No such criterion.".to_owned()));
    assert_eq!(
        set_criterion(Some(&mut g), "c1", AosMark::No, T0 + 1.0),
        Ok(false)
    );
    assert_eq!(g, goal());
    assert_eq!(
        set_criterion(Some(&mut g), "c1", AosMark::Yes, T0 + 1.0),
        Ok(true)
    );
    assert!(g.criteria[0].met && !g.criteria[1].met);
    assert_eq!(g.updated_at.to_bits(), (T0 + 1.0).to_bits());
    g.status = AosGoalStatus::Achieved;
    assert_eq!(
        set_criterion(Some(&mut g), "c2", AosMark::Yes, T0),
        Err("The goal is already achieved.".to_owned())
    );
}

#[test]
fn ts_task_input_no_deliverable_checks_spoke_or_known_dependency_is_refused() {
    let g = goal();
    let refused = |over: Value| validate_task_input(&spec(&over), Some(&g), &["a"]).is_err();
    for over in [
        json!({ "outputContract": " " }),
        json!({ "checks": ["", " "] }),
        json!({ "assignee": "zz" }),
        json!({ "dependsOn": ["t-9"] }),
        json!({ "title": "" }),
        json!({ "title": "t".repeat(201) }),
        json!({ "prompt": "  " }),
        json!({ "prompt": "p".repeat(8001) }),
        json!({ "outputContract": "c".repeat(1001) }),
        json!({ "checks": "bun test" }),
        json!({ "checks": vec!["c"; 11] }),
        json!({ "checks": ["c".repeat(301)] }),
        json!({ "assignee": 1 }),
    ] {
        assert!(refused(over.clone()), "{over}");
    }
    assert!(validate_task_input(&task_spec(), None, &["a"]).is_err());
    let mut done = goal();
    done.status = AosGoalStatus::Cancelled;
    assert!(validate_task_input(&task_spec(), Some(&done), &["a"]).is_err());
    let full = with_tasks(&vec![json!({}); 50]);
    assert_eq!(
        validate_task_input(&task_spec(), Some(&full), &["a"]),
        Err("At most 50 tasks per goal.".to_owned())
    );
}

#[test]
fn ts_task_input_a_dollar_line_is_a_command_any_other_a_persons_check() {
    let v = validate_task_input(
        &spec(&json!({ "checks": [" $ bun test ", "rows  show\twithin 3 s", 4] })),
        Some(&goal()),
        &["a"],
    )
    .unwrap();
    let checks: Vec<(AosCheckKind, &str)> =
        v.checks.iter().map(|c| (c.kind, c.text.as_str())).collect();
    assert_eq!(
        checks,
        [
            (AosCheckKind::Command, "bun test"),
            (AosCheckKind::Human, "rows show within 3 s")
        ]
    );
    let one = with_tasks(&[json!({})]);
    let dup = spec(&json!({ "dependsOn": ["t-1", "t-1", 7] }));
    let v = validate_task_input(&dup, Some(&one), &["a"]).unwrap();
    assert_eq!(v.depends_on, ["t-1"]);
}

#[test]
fn ts_plan_a_task_waits_for_its_dependency_and_a_failed_one_cancels_it() {
    let mut g = with_tasks(&[json!({}), json!({ "dependsOn": ["t-1"], "assignee": "b" })]);
    let lanes = [idle("a"), idle("b")];
    let (changed, dispatch) = plan_tasks(&mut g, &lanes, T0);
    assert!(changed);
    assert_eq!(dispatch.len(), 1);
    assert_eq!(dispatch[0].task_id, "t-1");
    assert_eq!(g.tasks[1].status, AosTaskStatus::Pending);
    g.tasks[0].status = AosTaskStatus::Failed;
    plan_tasks(&mut g, &lanes, T0);
    assert_eq!(g.tasks[1].status, AosTaskStatus::Cancelled);
    assert_eq!(
        g.tasks[1].last_failure.as_deref(),
        Some("dependency t-1 did not complete")
    );
    // A dependency that is not there at all (only a hand-edited file) cancels too.
    let mut g = with_tasks(&[json!({})]);
    g.tasks[0].depends_on = vec!["t-7".to_owned()];
    plan_tasks(&mut g, &lanes, T0);
    assert_eq!(g.tasks[0].status, AosTaskStatus::Cancelled);
}

#[test]
fn ts_plan_one_running_task_per_spoke_and_a_busy_spoke_gets_nothing() {
    let g = with_tasks(&[json!({}), json!({})]);
    let mut first = g.clone();
    assert_eq!(plan_tasks(&mut first, &[idle("a")], T0).1.len(), 1);
    assert_eq!(plan_tasks(&mut first, &[idle("a")], T0).1.len(), 0);
    for lane in [
        lane("a", 0.0),
        AosLaneInput {
            status: "stopped".to_owned(),
            ..idle("a")
        },
    ] {
        assert_eq!(plan_tasks(&mut g.clone(), &[lane], T0).1.len(), 0);
    }
    let mut gone = g;
    plan_tasks(&mut gone, &[idle("b")], T0);
    assert_eq!(gone.tasks[0].status, AosTaskStatus::Failed);
    assert_eq!(
        gone.tasks[0].last_failure.as_deref(),
        Some("its agent is gone")
    );
}

#[test]
fn ts_plan_a_blocked_goal_dispatches_nothing() {
    let mut g = with_tasks(&[json!({})]);
    charge_lanes(&mut g, &[idle("a")]);
    let spendy = AosLaneInput {
        cost: 50.0,
        ..idle("a")
    };
    let r = tick(Some(&mut g), &hb(), &[spendy], T0 + 1000.0);
    assert_eq!(g.status, AosGoalStatus::Blocked);
    assert_eq!(r.dispatch.len(), 0);
}

#[test]
fn ts_turn_work_then_verification_then_the_persons_check() {
    let mut g = started();
    let w = task_turn_ended(
        &mut g,
        "t-1",
        AosTurn::Work,
        &Ok("Fixed the scan.".to_owned()),
        T0 + 1.0,
    )
    .unwrap();
    assert_eq!(w.len(), 1);
    assert_eq!(w[0].turn, AosTurn::Verify);
    end(
        &mut g,
        AosTurn::Verify,
        Ok(r#"Ran it. {"checks":[{"id":"k1","pass":true,"detail":"exit 0"}]}"#),
        T0 + 2.0,
    );
    assert_eq!(g.tasks[0].status, AosTaskStatus::NeedsReview);
    assert_eq!(g.tasks[0].result.as_deref(), Some("Fixed the scan."));
    set_task_check(Some(&mut g), "t-1", "k2", AosMark::Yes, T0 + 3.0).unwrap();
    assert_eq!(g.tasks[0].status, AosTaskStatus::Done);
}

#[test]
fn ts_turn_no_verdict_fails_the_check_and_the_last_attempt_fails_the_task() {
    let mut g = started();
    end(&mut g, AosTurn::Work, Ok("done"), T0 + 1.0);
    end(&mut g, AosTurn::Verify, Ok("All good, trust me."), T0 + 2.0);
    assert_eq!(g.tasks[0].status, AosTaskStatus::Ready);
    assert_eq!(g.tasks[0].attempts, 1);
    assert!(
        g.tasks[0]
            .last_failure
            .as_ref()
            .unwrap()
            .contains("no verdict")
    );
    let (_, again) = plan_tasks(&mut g, &[idle("a")], T0 + 3.0);
    assert!(again[0].text.contains("The previous attempt did not pass"));
    end(&mut g, AosTurn::Work, Err("lane is stopped"), T0 + 4.0);
    assert_eq!(g.tasks[0].status, AosTaskStatus::Failed);
    assert_eq!(g.tasks[0].attempts, 2);
    assert_eq!(
        g.tasks[0].last_failure.as_deref(),
        Some("the agent's turn failed: lane is stopped")
    );
}

#[test]
fn ts_turn_a_rejection_is_a_failed_attempt_and_a_command_cannot_be_ticked() {
    let mut g = started();
    end(&mut g, AosTurn::Work, Ok("done"), T0 + 1.0);
    let pass = r#"{"checks":[{"id":"k1","pass":true}]}"#;
    end(&mut g, AosTurn::Verify, Ok(pass), T0 + 2.0);
    let by_hand = set_task_check(Some(&mut g), "t-1", "k1", AosMark::Yes, T0 + 3.0);
    assert!(by_hand.unwrap_err().starts_with("Only a person's check"));
    set_task_check(Some(&mut g), "t-1", "k2", AosMark::No, T0 + 3.0).unwrap();
    assert_eq!(g.tasks[0].status, AosTaskStatus::Ready);
    assert_eq!(
        g.tasks[0].last_failure.as_deref(),
        Some("a reviewer rejected: rows show within 3 s")
    );
    // The retry starts clean; a command check keeps its last detail.
    assert!(g.tasks[0].acceptance.iter().all(|c| c.passed.is_none()));
    assert_eq!(g.tasks[0].acceptance[0].detail.as_deref(), Some("passed"));
    assert_eq!(g.tasks[0].acceptance[1].detail, None);
    let again = set_task_check(Some(&mut g), "t-1", "k2", AosMark::Yes, T0 + 4.0);
    assert_eq!(
        again,
        Err("This task is not waiting for review.".to_owned())
    );
    assert_eq!(
        set_task_check(Some(&mut g), "t-9", "k2", AosMark::Yes, T0),
        Err("No such task.".to_owned())
    );
}

#[test]
fn ts_turn_an_outcome_for_a_task_no_longer_running_changes_nothing() {
    let mut g = started();
    g.tasks[0].status = AosTaskStatus::Cancelled;
    let before = g.clone();
    assert!(!end(&mut g, AosTurn::Work, Ok("x"), T0 + 1.0));
    assert_eq!(g, before);
    // Nor does an outcome for the other turn.
    let mut g = started();
    assert!(!end(&mut g, AosTurn::Verify, Ok("x"), T0 + 1.0));
}

#[test]
fn a_task_without_commands_goes_to_review_and_one_without_checks_is_done() {
    let mut g = with_tasks(&[json!({ "checks": ["looks right"] })]);
    plan_tasks(&mut g, &[idle("a")], T0);
    let long = format!("  {}🦀  ", "x".repeat(2500));
    let out = task_turn_ended(&mut g, "t-1", AosTurn::Work, &Ok(long), T0 + 1.0).unwrap();
    assert_eq!(out.len(), 0);
    assert_eq!(g.tasks[0].status, AosTaskStatus::NeedsReview);
    let result = g.tasks[0].result.as_ref().unwrap();
    assert_eq!(result.encode_utf16().count(), 2000);
    assert!(result.ends_with('🦀'));
    let mut g = started();
    g.tasks[0].acceptance.clear();
    end(&mut g, AosTurn::Work, Ok("   "), T0 + 1.0);
    assert_eq!(g.tasks[0].status, AosTaskStatus::Done);
    assert_eq!(g.tasks[0].result, None);
}

#[test]
fn ts_verdict_finds_the_json_in_prose_and_fails_what_is_not_passing() {
    let v = parse_check_verdict(
        r#"Output: {"checks":[{"id":"k1","pass":true,"detail":"printed {ok}"},{"id":"k2","pass":"yes"}]} end"#,
        &["k1", "k2", "k3"],
    );
    let get = |id: &str| &v.iter().find(|(k, _)| k == id).unwrap().1;
    assert!(get("k1").passed);
    assert_eq!(get("k1").detail, "printed {ok}");
    assert!(!get("k2").passed);
    assert_eq!(get("k2").detail, "failed");
    assert!(!get("k3").passed);
}

#[test]
fn verdict_scanning_skips_what_is_not_json_and_is_bounded() {
    let passed = |text: &str| parse_check_verdict(text, &["k1"])[0].1.passed;
    let pass = r#"{"checks":[{"id":"k1","pass":true}]}"#;
    assert!(passed(&format!("{{ not json }} {{\"other\":1}} {pass}")));
    assert!(passed(&format!("{{\"wrap\":{pass}}} {{ unbalanced")));
    assert!(passed(&format!("say \"{{\" then {pass}")));
    assert!(passed(
        r#"{"checks":[null,3,{"id":"k1","pass":true,"detail":"cut \ud83d"}]}"#
    ));
    assert!(!passed("{\"checks\":{}}"));
    assert!(!passed("}{"));
    // The first answer for an id counts, even a failing one.
    assert!(!passed(
        r#"{"checks":[{"id":"k1"},{"id":"k1","pass":true}]}"#
    ));
    // Opening braces that never close cannot make the scan quadratic: past its budget, it fails closed.
    let flood = format!("{}{pass}", "{".repeat(200_000));
    assert!(!passed(&flood));
    let v = parse_check_verdict(
        &json!({ "checks": [{ "id": "k1", "pass": false, "detail": "d".repeat(300) }] })
            .to_string(),
        &["k1"],
    );
    assert_eq!(v[0].1.detail.len(), 240);
}

#[test]
fn ts_lifecycle_cancel_reaches_tasks_and_a_restart_sends_a_turn_back() {
    let mut g = with_tasks(&[json!({}), json!({ "assignee": "b" })]);
    plan_tasks(&mut g, &[idle("a"), lane("b", 0.0)], T0); // b is busy: its task stays ready
    let mut open = Some(g.clone());
    let mut beat = hb();
    control(&mut open, &mut beat, AosControl::Cancel, T0 + 1.0).unwrap();
    let tasks = open.unwrap().tasks;
    assert!(tasks.iter().all(|t| t.status == AosTaskStatus::Cancelled));
    assert_eq!(
        tasks[0].last_failure.as_deref(),
        Some("the goal was canceled")
    );
    assert!(recover_tasks(&mut g, T0 + 2.0));
    assert_eq!(g.tasks[0].status, AosTaskStatus::Ready);
    assert_eq!(g.tasks[0].attempts, 1);
    assert_eq!(
        g.tasks[0].last_failure.as_deref(),
        Some("the engine restarted during this task's turn")
    );
    assert!(!recover_tasks(&mut g, T0 + 3.0));
}

#[test]
fn a_person_cancels_a_task_once() {
    let mut g = started();
    assert_eq!(
        cancel_task(None, "t-1", T0),
        Err("There is no fleet goal.".to_owned())
    );
    assert_eq!(
        cancel_task(Some(&mut g), "t-9", T0),
        Err("No such task.".to_owned())
    );
    cancel_task(Some(&mut g), "t-1", T0 + 1.0).unwrap();
    assert_eq!(g.tasks[0].status, AosTaskStatus::Cancelled);
    assert_eq!(g.tasks[0].turn, None);
    assert_eq!(
        cancel_task(Some(&mut g), "t-1", T0),
        Err("The task is already cancelled.".to_owned())
    );
}

#[test]
fn a_persisted_goal_reads_back_and_anything_malformed_is_no_goal() {
    let mut g = started();
    g.spend.set("a", 1.5, 0.25);
    let text = serde_json::to_string_pretty(&g).unwrap();
    assert!(text.contains("\"createdAt\": 1000000000,"), "{text}");
    assert_eq!(parse_goal(&text), Some(g.clone()));
    let value: Value = serde_json::from_str(&text).unwrap();
    let broken = |path: &str, v: Value| {
        let mut o = value.clone();
        *o.pointer_mut(path).unwrap() = v;
        parse_goal(&o.to_string())
    };
    for (path, v) in [
        ("/id", json!(1)),
        ("/title", Value::Null),
        ("/status", json!("draft")),
        ("/criteria", json!({})),
        ("/criteria/0/met", json!("yes")),
        ("/budget", Value::Null),
        ("/budget/maxUsd", json!(0)),
        ("/budget/maxWallClockS", json!("60")),
        ("/createdAt", json!("now")),
        ("/updatedAt", Value::Null),
    ] {
        assert_eq!(broken(path, v.clone()), None, "{path} {v}");
    }
    // A task that is not one is left out; the goal stands.
    for (path, v) in [
        ("/tasks/0/status", json!("paused")),
        ("/tasks/0/acceptance/0/kind", json!("robot")),
        ("/tasks/0/dependsOn", json!("t-1")),
    ] {
        assert_eq!(
            broken(path, v.clone()).unwrap().tasks.len(),
            0,
            "{path} {v}"
        );
    }
    // Spend entries without two numbers are left out.
    let kept = broken(
        "/spend",
        json!({ "x": { "last": 1 }, "y": 2, "a": { "last": 2, "total": 1 } }),
    );
    assert!((spent_usd(&kept.unwrap()) - 1.0).abs() < 1e-9);
    // A task whose attempt counts are unreadable gets no further retry.
    let mut o = value.clone();
    o["tasks"][0].as_object_mut().unwrap().remove("attempts");
    let mut g = parse_goal(&o.to_string()).unwrap();
    end(&mut g, AosTurn::Work, Err("x"), T0);
    assert_eq!(g.tasks[0].status, AosTaskStatus::Failed);
    for text in ["", "not json", "3", "null", "[]"] {
        assert_eq!(parse_goal(text), None, "{text}");
    }
}

#[test]
fn progress_and_durations_are_worded_for_the_orbit() {
    for (s, want) in [
        (-5.0, "0 s"),
        (45.9, "45 s"),
        (60.0, "1 m"),
        (3599.0, "59 m"),
        (3600.0, "1 h"),
        (11_100.0, "3 h 5 m"),
        (86_400.0, "1 d"),
        (187_200.0, "2 d 4 h"),
    ] {
        assert_eq!(human_seconds(s), want, "{s}");
    }
    let mut g = goal();
    g.criteria[0].met = true;
    let snapshot = |goal| AosSnapshot {
        goal,
        heartbeat: hb(),
        agents: vec![],
        spent_usd: 1.005,
        elapsed_s: 90.0,
    };
    let p = goal_progress(&snapshot(Some(g)));
    assert_eq!((p.met, p.total, p.pct), (1, 2, 50.0));
    assert_eq!(p.spend, "$1.00 of $10.00");
    assert_eq!(p.time, "1 m of 1 h");
    let none = goal_progress(&snapshot(None));
    assert_eq!((none.pct, none.spend.as_str()), (0.0, ""));
}

#[test]
fn debug_output_does_not_print_prompts_commands_or_results() {
    let mut g = with_tasks(&[
        json!({ "prompt": "PROMPT-SECRET", "outputContract": "OUTPUT-SECRET", "checks": ["$ curl -H TOKEN-SECRET"] }),
    ]);
    let input = validate_task_input(
        &spec(&json!({ "checks": ["$ TOKEN-SECRET"] })),
        Some(&g),
        &["a"],
    );
    assert!(!format!("{input:?}").contains("SECRET"));
    let (_, dispatch) = plan_tasks(&mut g, &[idle("a")], T0);
    assert!(work_prompt(&g, &g.tasks[0]).contains("PROMPT-SECRET"));
    end(&mut g, AosTurn::Work, Ok("RESULT-SECRET"), T0 + 1.0);
    let shown = format!("{g:?} {dispatch:?}");
    assert!(!shown.contains("SECRET"), "{shown}");
}

#[test]
fn a_verdict_that_is_json_but_cannot_be_held_fails_every_check() {
    let pass = r#"{"checks":[{"id":"k1","pass":true},{"id":"k2","pass":true}]}"#;
    let inner = format!(r#"{{"checks":[{{"id":"k1","pass":false,"detail":{pass},"n":1e999}}]}}"#);
    let deep = format!("{}{}", "[".repeat(200), "]".repeat(200));
    let deep = inner.replace("1e999", &deep);
    let first = format!(r#"{{"checks":[{{"id":"k1","pass":false,"n":1e999}}]}} then {pass}"#);
    let surrogate = first.replace(r#""n":1e999"#, r#""n":1e999,"detail":"\ud83d""#);
    for reply in [first, inner, deep, surrogate] {
        for (id, verdict) in parse_check_verdict(&reply, &["k1", "k2"]) {
            assert!(!verdict.passed, "{id}: {reply}");
        }
    }
}

#[test]
fn debug_output_does_not_print_goal_text() {
    let input = validate_goal_input(&json!({
        "title": "SECRET", "criteria": ["SECRET"], "maxUsd": 20, "maxHours": 8
    }))
    .unwrap();
    let shown = format!("{input:?}");
    let mut goal = new_goal(input, "goal-1".to_owned(), &[], T0);
    goal.blocked_reason = Some("SECRET".to_owned());
    let shown = format!("{shown} {goal:?} {:?}", goal.criteria);
    assert!(!shown.contains("SECRET"), "{shown}");
}
