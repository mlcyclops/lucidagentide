//! Tests ported from the TS `session_owner` suite.
use lucid_session::session_owner::*;

fn lane(id: &str, sid: Option<&str>, status: &str) -> OwnerLane {
    OwnerLane {
        id: id.into(),
        name: format!("n-{id}"),
        session_id: sid.map(Into::into),
        status: status.into(),
    }
}
fn idle() -> MainState {
    MainState {
        session_id: Some("M".into()),
        busy: false,
    }
}

#[test]
fn ts_session_owner_a_live_spoke_outranks_main_for_the_same_id() {
    assert_eq!(
        session_live("M", &idle(), &[lane("L1", Some("M"), "working")]),
        Some(SessionLive::Spoke {
            lane_id: "L1".into(),
            name: "n-L1".into(),
            status: "working".into()
        })
    );
}

#[test]
fn ts_session_owner_a_stopped_or_crashed_spoke_no_longer_holds_its_session() {
    for status in ["stopped", "error"] {
        assert_eq!(
            session_live("X", &idle(), &[lane("L1", Some("X"), status)]),
            None
        );
        let busy = MainState {
            session_id: Some("M".into()),
            busy: true,
        };
        assert_eq!(
            session_live("M", &busy, &[lane("L1", Some("M"), status)]),
            Some(SessionLive::Main { busy: true })
        );
    }
}

#[test]
fn ts_session_owner_a_lane_with_no_session_yet_holds_nothing() {
    assert_eq!(
        session_live("X", &idle(), &[lane("L1", None, "starting")]),
        None
    );
}

#[test]
fn ts_session_owner_with_live_state_stamps_only_live_rows() {
    let rows = vec![("M", "a"), ("S", "b"), ("Z", "c")];
    let main = MainState {
        session_id: Some("M".into()),
        busy: true,
    };
    let out = with_live_state(
        rows,
        |r| r.0,
        &main,
        &[lane("L1", Some("S"), "needs-approval")],
    );
    assert_eq!(out[0], (("M", "a"), Some(SessionLive::Main { busy: true })));
    assert_eq!(
        out[1].1,
        Some(SessionLive::Spoke {
            lane_id: "L1".into(),
            name: "n-L1".into(),
            status: "needs-approval".into()
        })
    );
    assert_eq!(out[2], (("Z", "c"), None));
}

#[test]
fn every_non_terminal_status_holds_the_session() {
    for s in [
        "starting",
        "working",
        "needs-approval",
        "awaiting-input",
        "done",
        "",
    ] {
        assert!(lane_holds_session(s), "{s}");
    }
    assert!(!lane_holds_session("stopped") && !lane_holds_session("error"));
}

#[test]
fn first_live_lane_wins_and_a_dead_one_before_it_is_skipped() {
    let lanes = [
        lane("A", Some("X"), "stopped"),
        lane("B", Some("X"), "working"),
        lane("C", Some("X"), "working"),
    ];
    match session_live("X", &idle(), &lanes) {
        Some(SessionLive::Spoke { lane_id, .. }) => assert_eq!(lane_id, "B"),
        o => panic!("{o:?}"),
    }
}
