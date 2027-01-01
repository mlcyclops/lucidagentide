// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/renderer/session_switch.test.ts`.

use lucid_ui::session_switch::{
    BadgeTone, LiveBadge, SessionLive, SwitchAnswer, SwitchGeneration, SwitchLane, SwitchOutcome,
    SwitchPlan, SwitchState, lane_holds_session, live_badge, plan_session_switch, promote_refusal,
    spoke_name_for, switch_outcome, switch_sheet_copy,
};

fn lane(id: &str, session: &str, status: &str) -> SwitchLane {
    SwitchLane {
        id: id.into(),
        session_id: Some(session.into()),
        status: status.into(),
    }
}

fn plan(busy: Option<&str>, target: &str, lanes: Vec<SwitchLane>) -> SwitchPlan {
    plan_session_switch(&SwitchState {
        busy: busy.map(Into::into),
        main_session_id: Some("A".into()),
        target_id: target.into(),
        lanes,
    })
}

#[test]
fn idle_main_loads() {
    assert_eq!(plan(None, "B", vec![]), SwitchPlan::Load);
    assert_eq!(plan(Some(""), "B", vec![]), SwitchPlan::Load);
}

#[test]
fn busy_main_asks() {
    assert_eq!(
        plan(Some("a turn is running"), "B", vec![]),
        SwitchPlan::Ask {
            reason: "a turn is running".into()
        }
    );
}

#[test]
fn mains_own_session_never_asks() {
    assert_eq!(
        plan(Some("a turn is running"), "A", vec![]),
        SwitchPlan::Load
    );
}

#[test]
fn live_spoke_is_promoted_busy_or_not() {
    let lanes = vec![lane("L1", "X", "done"), lane("L2", "B", "working")];
    let promote = SwitchPlan::Promote {
        lane_id: "L2".into(),
    };
    assert_eq!(plan(None, "B", lanes.clone()), promote);
    assert_eq!(plan(Some("a turn is running"), "B", lanes), promote);
}

#[test]
fn spoke_that_cannot_attach_refuses() {
    let got = plan(None, "B", vec![lane("L2", "B", "needs-approval")]);
    assert_eq!(got, SwitchPlan::Refuse { reason: "This agent is waiting on a permission decision. Answer it on its card, then open it.".into() });
}

#[test]
fn gone_spoke_owns_nothing() {
    for status in ["stopped", "error"] {
        assert!(!lane_holds_session(status));
        assert_eq!(
            plan(None, "B", vec![lane("L2", "B", status)]),
            SwitchPlan::Load
        );
        assert!(matches!(
            plan(Some("busy"), "B", vec![lane("L2", "B", status)]),
            SwitchPlan::Ask { .. }
        ));
    }
}

#[test]
fn promote_refusal_per_status() {
    for status in ["working", "awaiting-input", "done", " Working "] {
        assert_eq!(promote_refusal(status), None, "{status}");
    }
    for status in [
        "starting",
        "needs-approval",
        "stopped",
        "error",
        "",
        "bogus",
    ] {
        assert!(promote_refusal(status).is_some(), "{status}");
    }
    assert_eq!(
        promote_refusal("Bogus").as_deref(),
        Some(
            "This agent reports an unrecognized status \"bogus\", so opening it is refused. Refresh the fleet and try again."
        )
    );
    let long = promote_refusal(&"x".repeat(41)).expect("refused");
    assert!(
        long.contains(&format!("\"{}\u{2026}\"", "x".repeat(39))),
        "{long}"
    );
}

fn spoke(name: &str, status: &str) -> SessionLive {
    SessionLive::Spoke {
        lane_id: "L".into(),
        name: name.into(),
        status: status.into(),
    }
}

#[test]
fn badge_names_the_spoke_and_its_state() {
    let cases = [
        ("working", "working", BadgeTone::Work),
        ("needs-approval", "needs your approval", BadgeTone::Ask),
        ("awaiting-input", "ready", BadgeTone::Ready),
        ("done", "done", BadgeTone::Done),
        ("starting", "starting", BadgeTone::Dim),
    ];
    for (status, words, tone) in cases {
        let text = format!("agent \"Refactor tests\" \u{b7} {words}");
        assert_eq!(
            live_badge(Some(&spoke("Refactor tests", status))),
            Some(LiveBadge { text, tone })
        );
    }
}

#[test]
fn badge_for_main_only_while_busy() {
    let busy = SessionLive::Main { busy: true };
    assert_eq!(
        live_badge(Some(&busy)),
        Some(LiveBadge {
            text: "working in Main".into(),
            tone: BadgeTone::Work
        })
    );
    assert_eq!(live_badge(Some(&SessionLive::Main { busy: false })), None);
    assert_eq!(live_badge(None), None);
}

#[test]
fn sheet_copy_names_both_and_bounds_titles() {
    let long = "x".repeat(200);
    let c = switch_sheet_copy(Some("Fix login flow"), Some(&long), "a turn is running");
    assert_eq!(c.title, "\"Fix login flow\" is still working");
    assert!(c.body.contains("(a turn is running)"));
    assert!(c.body.contains(&format!("\"{}\u{2026}\"", "x".repeat(47))));
    assert!(!c.body.contains(&"x".repeat(48)));
    assert_eq!(c.spoke, "Open as an agent");
    assert_eq!(c.stop, "Stop it and switch");
    assert_eq!(c.stay, "Stay here");
}

#[test]
fn sheet_copy_for_new_session() {
    let c = switch_sheet_copy(None, None, "a goal loop is running");
    assert_eq!(c.title, "The main session is still working");
    assert_eq!(
        c.body,
        "Opening a new session here would stop it (a goal loop is running). Choose how to open it."
    );
    assert_eq!(c.spoke, "Start it as an agent");
    assert_eq!(
        c.spoke_hint,
        "The main session keeps running in Main. A new session opens in its own agent, and this composer drives it."
    );
    assert_eq!(c.stop, "Stop it and start new");
}

#[test]
fn spoke_name_is_one_bounded_line() {
    assert_eq!(spoke_name_for(Some("  a \n  b ")), "a b");
    assert_eq!(spoke_name_for(Some("   ")), "Session");
    assert_eq!(spoke_name_for(None), "Session");
    assert_eq!(spoke_name_for(Some(&"y".repeat(60))).chars().count(), 48);
}

fn answer(busy: Option<&str>, session: Option<&str>) -> SwitchAnswer {
    SwitchAnswer {
        busy: busy.map(Into::into),
        session_id: session.map(Into::into),
        ..SwitchAnswer::default()
    }
}

#[test]
fn held_by_attaches() {
    let a = SwitchAnswer {
        held_by: Some("L2".into()),
        ..SwitchAnswer::default()
    };
    assert_eq!(
        switch_outcome(&a, Some("B")),
        SwitchOutcome::Attach {
            lane_id: "L2".into()
        }
    );
}

#[test]
fn busy_naming_another_session_shows_the_holder() {
    let a = answer(Some("a goal loop is running"), Some("A"));
    let want = SwitchOutcome::ShowHolder {
        holder_id: "A".into(),
        reason: "a goal loop is running".into(),
    };
    assert_eq!(switch_outcome(&a, Some("B")), want);
    assert_eq!(switch_outcome(&a, None), want);
}

#[test]
fn busy_on_target_or_unnamed_rechecks() {
    let want = SwitchOutcome::Recheck {
        reason: "a turn is running".into(),
    };
    assert_eq!(
        switch_outcome(&answer(Some("a turn is running"), Some("B")), Some("B")),
        want
    );
    assert_eq!(
        switch_outcome(&answer(Some("a turn is running"), None), Some("B")),
        want
    );
}

#[test]
fn no_answer_is_unconfirmed_and_ok_is_done() {
    assert_eq!(
        switch_outcome(&answer(None, None), Some("B")),
        SwitchOutcome::Unconfirmed
    );
    assert_eq!(
        switch_outcome(
            &SwitchAnswer {
                ok: true,
                ..SwitchAnswer::default()
            },
            Some("B")
        ),
        SwitchOutcome::Done
    );
}

#[test]
fn late_preflight_is_discarded() {
    let mut g = SwitchGeneration::default();
    let only = g.begin();
    assert_eq!(g.current(only, "one"), Some("one"));
    let a = g.begin();
    let b = g.begin();
    assert_eq!(g.current(b, "B"), Some("B"));
    assert_eq!(g.current(a, "A"), None);
}
