//! Port of `desktop/collab/fleet_status.test.ts`.
use std::collections::{BTreeSet, HashSet};

use lucid_relay_client::fleet_status::{
    DisplayLane, LANE_STATUS_ORDER, LaneRollup, LaneStatusCount, RollupLane, StuckLane,
    display_status, lane_rollup, lane_status_word, newly_stuck,
};

fn lane(status: &str, name: &str) -> RollupLane {
    RollupLane {
        status: status.into(),
        name: Some(name.into()),
        id: Some(format!("id-{name}")),
    }
}

fn statuses(r: &LaneRollup) -> Vec<&str> {
    r.counts.iter().map(|c| c.status.as_str()).collect()
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "builds the expected `LaneStatusCount`, whose `attention` field is a bool"
)]
fn count(status: &str, n: usize, names: &[&str], attention: bool) -> LaneStatusCount {
    LaneStatusCount {
        status: status.into(),
        count: n,
        names: names.iter().map(ToString::to_string).collect(),
        attention,
    }
}

#[test]
fn ts_fleet_status_sorts_attention_first_then_running_then_settled_whatever_order_the_host_sent() {
    let roll = lane_rollup(&[
        lane("stopped", "e"),
        lane("done", "d"),
        lane("working", "c"),
        lane("awaiting-input", "b"),
        lane("needs-approval", "a"),
    ]);
    assert_eq!(
        statuses(&roll),
        [
            "needs-approval",
            "awaiting-input",
            "working",
            "done",
            "stopped"
        ]
    );
    assert_eq!(
        roll.summary,
        "1 need approval, 1 waiting on you, 1 working, 1 done, 1 stopped"
    );
}

#[test]
fn ts_fleet_status_counts_lanes_per_state_and_names_them_in_snapshot_order() {
    let roll = lane_rollup(&[
        lane("working", "api"),
        lane("done", "docs"),
        lane("working", "web"),
    ]);
    assert_eq!(
        roll.counts,
        vec![
            count("working", 2, &["api", "web"], false),
            count("done", 1, &["docs"], false)
        ]
    );
    assert_eq!(roll.lines, ["2 working: api, web", "1 done: docs"]);
}

#[test]
fn ts_fleet_status_flags_attention_for_exactly_the_three_states_only_a_human_can_move_and_busy_for_the_three()
 {
    for status in LANE_STATUS_ORDER {
        let roll = lane_rollup(&[lane(status, "x")]);
        assert_eq!(
            roll.attention,
            matches!(status, "needs-approval" | "awaiting-input" | "likely-stuck"),
            "{status}"
        );
        assert_eq!(
            roll.busy,
            matches!(status, "working" | "starting" | "likely-stuck"),
            "{status}"
        );
        assert_eq!(
            roll.counts.first().map(|c| c.attention),
            Some(roll.attention),
            "{status}"
        );
    }
}

#[test]
fn ts_fleet_status_attention_survives_a_snapshot_where_most_lanes_are_calm() {
    let roll = lane_rollup(&[
        lane("done", "a"),
        lane("stopped", "b"),
        lane("needs-approval", "c"),
    ]);
    assert!(roll.attention);
    assert!(!roll.busy);
    assert_eq!(
        roll.counts.first().map(|c| c.status.as_str()),
        Some("needs-approval")
    );
}

#[test]
fn ts_fleet_status_counts_an_unknown_status_instead_of_dropping_it_sorts_it_last_and_never_calls_it_attention()
 {
    let roll = lane_rollup(&[lane("hibernating", "z"), lane("working", "a")]);
    assert_eq!(statuses(&roll), ["working", "hibernating"]);
    assert_eq!(
        roll.counts.iter().find(|c| c.status == "hibernating"),
        Some(&count("hibernating", 1, &["z"], false))
    );
    assert!(!roll.attention);
    assert_eq!(roll.summary, "1 working, 1 hibernating");
}

#[test]
fn ts_fleet_status_falls_back_to_the_id_then_the_status_when_a_lane_has_no_name() {
    let by_id = RollupLane {
        status: "working".into(),
        name: None,
        id: Some("lane-7".into()),
    };
    assert_eq!(lane_rollup(&[by_id]).lines, ["1 working: lane-7"]);
    let bare = RollupLane {
        status: "working".into(),
        ..Default::default()
    };
    assert_eq!(lane_rollup(&[bare]).lines, ["1 working: working"]);
}

#[test]
fn ts_fleet_status_an_empty_snapshot_yields_an_empty_roll_up_with_no_summary_for_the_caller_to_word_itself()
 {
    assert_eq!(
        lane_rollup(&[]),
        LaneRollup {
            counts: vec![],
            attention: false,
            busy: false,
            summary: String::new(),
            lines: vec![]
        }
    );
}

#[test]
fn ts_fleet_status_every_ordered_state_has_wording_so_no_roll_up_can_print_a_raw_enum_at_a_user() {
    for status in LANE_STATUS_ORDER {
        assert!(
            lane_status_word(status).is_some_and(|w| !w.is_empty()),
            "{status}"
        );
    }
}

/// `live(id, status, state?)`: the TS `progress.liveness.state` maps to `liveness_state`.
fn live(id: &str, status: &str, state: Option<&str>) -> StuckLane {
    StuckLane {
        id: id.into(),
        status: status.into(),
        liveness_state: state.map(String::from),
    }
}

fn display(l: &StuckLane) -> String {
    display_status(&DisplayLane {
        status: l.status.clone(),
        stuck: false,
        liveness_state: l.liveness_state.clone(),
    })
}

#[test]
fn ts_fleet_status_a_working_lane_marked_stuck_shows_as_likely_stuck_and_sorts_ahead_of_working_lanes()
 {
    let lanes = [
        live("a", "working", Some("working")),
        live("b", "working", Some("stuck")),
    ];
    assert_eq!(
        lanes.iter().map(display).collect::<Vec<_>>(),
        ["working", "likely-stuck"]
    );
    let rl: Vec<RollupLane> = lanes
        .iter()
        .map(|l| RollupLane {
            status: display(l),
            name: Some(l.id.clone()),
            id: Some(l.id.clone()),
        })
        .collect();
    let roll = lane_rollup(&rl);
    assert_eq!(roll.summary, "1 likely stuck, 1 working");
    assert!(roll.attention);
}

#[test]
fn ts_fleet_status_only_a_working_lane_can_be_likely_stuck_a_stale_stuck_verdict_on_a_finished_or_dead_lane()
 {
    assert_eq!(
        display(&live("a", "awaiting-input", Some("stuck"))),
        "awaiting-input"
    );
    assert_eq!(display(&live("b", "error", Some("stuck"))), "error");
    assert_eq!(display(&live("c", "working", None)), "working");
}

#[test]
fn ts_fleet_status_alerts_once_per_stall_a_lane_still_stuck_is_not_fresh_a_lane_that_recovered_and_stalls_again()
 {
    let ids = |v: &[StuckLane]| v.iter().map(|l| l.id.clone()).collect::<Vec<_>>();
    let to_set = |s: &BTreeSet<String>| s.iter().cloned().collect::<HashSet<String>>();
    let first = newly_stuck(
        &HashSet::new(),
        &[
            live("a", "working", Some("stuck")),
            live("b", "working", Some("working")),
        ],
    );
    assert_eq!(ids(&first.fresh), ["a"]);
    let still = newly_stuck(&to_set(&first.now), &[live("a", "working", Some("stuck"))]);
    assert_eq!(still.fresh, vec![]);
    let moved = newly_stuck(
        &to_set(&still.now),
        &[live("a", "working", Some("working"))],
    );
    assert_eq!(moved.now.len(), 0);
    assert_eq!(
        ids(&newly_stuck(&to_set(&moved.now), &[live("a", "working", Some("stuck"))]).fresh),
        ["a"]
    );
}
