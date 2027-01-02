// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `desktop/attention.test.ts` (P-ATTN.1, ADR-0781): the "Needs you" rules. Each test walks one lane
//! through the looks the engine takes and pins what the user hears.

use lucid_features::attention::{
    AttentionEvent, AttentionKind, AttentionLane, AttentionPrefs, AttentionSnapshot, NOTIFY_KINDS,
    UserView, attention_age, attention_text, attention_transitions, parse_attention_prefs,
    serialize_attention_prefs, wants_os_notification,
};
use serde_json::{Value, json};

const T0: f64 = 1_000_000.0;

fn lane(status: &str) -> AttentionLane {
    AttentionLane {
        id: "lane-0000000a".into(),
        name: "Intake API".into(),
        status: status.into(),
        created_at: Some(T0),
        ..AttentionLane::default()
    }
}

fn turns(status: &str, turns: u64) -> AttentionLane {
    AttentionLane {
        turns,
        ..lane(status)
    }
}

fn created(status: &str, at: f64) -> AttentionLane {
    AttentionLane {
        created_at: Some(at),
        ..lane(status)
    }
}

fn stuck() -> AttentionLane {
    AttentionLane {
        liveness_state: Some("stuck".into()),
        ..lane("working")
    }
}

/// Walk one lane through `looks`; the events of each look, as `kind:notify` strings.
fn walk(looks: &[AttentionLane]) -> Vec<Vec<String>> {
    let mut snap = AttentionSnapshot::default();
    let mut at = T0;
    looks
        .iter()
        .map(|l| {
            let r = attention_transitions(&snap, std::slice::from_ref(l), at, None);
            at += 1000.0;
            snap = r.next;
            r.events
                .iter()
                .map(|e| format!("{}:{}", e.kind.as_str(), e.notify))
                .collect()
        })
        .collect()
}

fn said(looks: &[&[&str]]) -> Vec<Vec<String>> {
    looks
        .iter()
        .map(|l| l.iter().map(|s| (*s).to_owned()).collect())
        .collect()
}

#[test]
fn a_lane_nobody_prompted_is_not_waiting_on_the_user() {
    assert_eq!(
        walk(&[lane("starting"), lane("awaiting-input")]),
        said(&[&[], &[]])
    );
    assert_eq!(walk(&[lane("awaiting-input")]), said(&[&[]]));
    assert_eq!(
        walk(&[lane("stopped"), lane("awaiting-input")]),
        said(&[&[], &[]])
    );
}

#[test]
fn a_lane_that_comes_up_and_waits_for_a_prompt_notifies_needs_input_once() {
    assert_eq!(
        walk(&[
            lane("starting"),
            turns("awaiting-input", 1),
            turns("awaiting-input", 1)
        ]),
        said(&[&[], &["needs-input:true"], &[]])
    );
    // first seen already waiting (spawned between two looks): read as coming from starting
    assert_eq!(
        walk(&[turns("awaiting-input", 1)]),
        said(&[&["needs-input:true"]])
    );
}

#[test]
fn an_approval_ask_notifies_once_and_answering_it_says_nothing() {
    let looks = [
        "working",
        "needs-approval",
        "needs-approval",
        "working",
        "needs-approval",
        "awaiting-input",
    ]
    .map(lane);
    assert_eq!(
        walk(&looks),
        said(&[
            &[],
            &["needs-approval:true"],
            &[],
            &[],
            &["needs-approval:true"],
            &[]
        ])
    );
}

#[test]
fn a_finished_turn_notifies_done_again_only_when_another_turn_finishes() {
    assert_eq!(
        walk(&[
            lane("working"),
            turns("done", 1),
            turns("done", 1),
            turns("done", 2)
        ]),
        said(&[&[], &["done:true"], &[], &["done:true"]])
    );
}

#[test]
fn a_failed_turn_is_an_unread_mark_only() {
    assert_eq!(
        walk(&[lane("working"), lane("error"), lane("error")]),
        said(&[&[], &["failed:false"], &[]])
    );
}

#[test]
fn a_canceled_turn_lands_in_awaiting_input_as_an_unread_mark_only() {
    assert_eq!(
        walk(&[lane("working"), lane("awaiting-input")]),
        said(&[&[], &["needs-input:false"]])
    );
    assert_eq!(
        walk(&[stuck(), lane("awaiting-input")]),
        said(&[&["stuck:true"], &["needs-input:false"]])
    );
    // the whole turn ran and was canceled between two looks: done, then awaiting-input
    assert_eq!(
        walk(&[turns("done", 1), turns("awaiting-input", 1)]),
        said(&[&["done:true"], &["needs-input:false"]])
    );
}

#[test]
fn a_lane_that_comes_back_from_an_error_or_a_respawn_and_waits_notifies() {
    assert_eq!(
        walk(&[lane("error"), lane("starting"), turns("awaiting-input", 1)]),
        said(&[&["failed:false"], &[], &["needs-input:true"]])
    );
    assert_eq!(
        walk(&[lane("stopped"), turns("awaiting-input", 1)]),
        said(&[&[], &["needs-input:true"]])
    );
}

#[test]
fn likely_stuck_notifies_once_per_stall_and_a_new_stall_counts_again() {
    assert_eq!(
        walk(&[
            lane("working"),
            stuck(),
            stuck(),
            lane("working"),
            stuck(),
            turns("done", 1)
        ]),
        said(&[
            &[],
            &["stuck:true"],
            &[],
            &[],
            &["stuck:true"],
            &["done:true"]
        ])
    );
    let guest = AttentionLane {
        stuck: true,
        ..lane("working")
    };
    assert_eq!(
        walk(&[lane("working"), guest]),
        said(&[&[], &["stuck:true"]])
    );
}

#[test]
fn a_stop_and_plain_work_say_nothing() {
    assert_eq!(
        walk(&[lane("starting"), lane("working"), lane("stopped")]),
        said(&[&[], &[], &[]])
    );
}

#[test]
fn a_lane_created_before_the_baseline_is_recorded_silently_then_followed() {
    let mut snap = AttentionSnapshot::default();
    let kinds: Vec<Vec<AttentionKind>> = ["awaiting-input", "working", "needs-approval"]
        .iter()
        .map(|s| {
            let r = attention_transitions(&snap, &[created(s, T0 - 5.0)], T0, Some(T0));
            snap = r.next;
            r.events.iter().map(|e| e.kind).collect()
        })
        .collect();
    assert_eq!(kinds, [vec![], vec![], vec![AttentionKind::NeedsApproval]]);
    // a lane born after the baseline is news
    let born = attention_transitions(
        &AttentionSnapshot::default(),
        &[AttentionLane {
            turns: 1,
            ..created("awaiting-input", T0 + 1.0)
        }],
        T0 + 2.0,
        Some(T0),
    );
    assert_eq!(born.events.len(), 1);
}

#[test]
fn carries_the_lanes_id_name_and_the_looks_time_and_drops_a_removed_lane() {
    let a = lane("needs-approval");
    let b = AttentionLane {
        id: "lane-0000000b".into(),
        name: "Checkout".into(),
        ..turns("done", 1)
    };
    let r = attention_transitions(
        &AttentionSnapshot::default(),
        &[a.clone(), b.clone()],
        42.0,
        None,
    );
    let event = |lane_id: &str, lane_name: &str, kind| AttentionEvent {
        lane_id: lane_id.into(),
        lane_name: lane_name.into(),
        kind,
        at: 42.0,
        notify: true,
    };
    assert_eq!(
        r.events,
        [
            event("lane-0000000a", "Intake API", AttentionKind::NeedsApproval),
            event("lane-0000000b", "Checkout", AttentionKind::Done),
        ]
    );
    let after = attention_transitions(&r.next, &[b], 43.0, None).next;
    assert_eq!(after.lanes.keys().collect::<Vec<_>>(), ["lane-0000000b"]);
    // the removed lane coming back counts as new
    let back = attention_transitions(&after, &[a], 44.0, None);
    assert_eq!(
        back.events.iter().map(|e| e.kind).collect::<Vec<_>>(),
        [AttentionKind::NeedsApproval]
    );
}

#[expect(clippy::fn_params_excessive_bools, reason = "the TS helper")]
fn ev(kind: AttentionKind, notify: bool) -> AttentionEvent {
    AttentionEvent {
        lane_id: "lane-0000000a".into(),
        lane_name: "Intake API".into(),
        kind,
        at: T0,
        notify,
    }
}

const AWAY: UserView<'_> = UserView {
    focused: false,
    viewing_lane_id: None,
};

#[test]
fn follows_the_master_switch_and_the_per_kind_switches() {
    let defaults = AttentionPrefs::default();
    assert!(wants_os_notification(
        &ev(AttentionKind::Done, true),
        &defaults,
        AWAY
    ));
    let off = AttentionPrefs {
        enabled: false,
        ..defaults
    };
    assert!(!wants_os_notification(
        &ev(AttentionKind::Done, true),
        &off,
        AWAY
    ));
    let no_done = parse_attention_prefs(&json!({ "kinds": { "done": false } }));
    assert!(!wants_os_notification(
        &ev(AttentionKind::Done, true),
        &no_done,
        AWAY
    ));
    assert!(wants_os_notification(
        &ev(AttentionKind::Stuck, true),
        &no_done,
        AWAY
    ));
}

#[test]
fn never_notifies_an_unread_only_event() {
    let defaults = AttentionPrefs::default();
    for kind in [AttentionKind::Failed, AttentionKind::NeedsInput] {
        assert!(!wants_os_notification(&ev(kind, false), &defaults, AWAY));
    }
    // failed never notifies, whatever the event says
    assert!(!wants_os_notification(
        &ev(AttentionKind::Failed, true),
        &defaults,
        AWAY
    ));
}

#[test]
fn skips_the_lane_the_user_is_looking_at_only_while_the_window_is_focused() {
    let ask = ev(AttentionKind::NeedsApproval, true);
    let wants = |focused, viewing_lane_id| {
        wants_os_notification(
            &ask,
            &AttentionPrefs::default(),
            UserView {
                focused,
                viewing_lane_id,
            },
        )
    };
    assert!(!wants(true, Some("lane-0000000a")));
    assert!(wants(false, Some("lane-0000000a")));
    assert!(wants(true, Some("lane-0000000b")));
}

#[test]
fn prefs_default_anything_missing_or_malformed_and_round_trip() {
    let defaults = AttentionPrefs::default();
    for bad in [Value::Null, json!("{not json"), json!("[]")] {
        assert_eq!(parse_attention_prefs(&bad), defaults, "{bad}");
    }
    let p = parse_attention_prefs(&json!(
        r#"{"enabled":false,"sound":"yes","kinds":{"done":false,"stuck":1}}"#
    ));
    assert_eq!(
        serialize_attention_prefs(&p),
        r#"{"enabled":false,"sound":false,"kinds":{"needs-approval":true,"needs-input":true,"stuck":true,"done":false}}"#
    );
    assert_eq!(
        parse_attention_prefs(&json!(serialize_attention_prefs(&p))),
        p
    );
    assert_eq!(
        parse_attention_prefs(&json!({ "sound": true })),
        AttentionPrefs {
            sound: true,
            ..defaults
        }
    );
}

// Not in the TS tests: the wording and the age.
#[test]
fn words_an_event_and_its_age() {
    let (title, body) = attention_text(&ev(AttentionKind::NeedsApproval, true));
    assert_eq!(title, "Agent \"Intake API\" needs your approval");
    assert_eq!(body, "Open it to allow or deny the request.");
    let hidden = AttentionEvent {
        lane_name: "An agent".into(),
        ..ev(AttentionKind::Done, true)
    };
    assert_eq!(attention_text(&hidden).0, "An agent finished its turn");
    assert_eq!(
        NOTIFY_KINDS.map(AttentionKind::label),
        [
            "Needs approval",
            "Waiting on you",
            "Likely stuck",
            "Finished"
        ]
    );
    assert_eq!(AttentionKind::Failed.label(), "Failed");
    for (ago_s, want) in [
        (-9.0, "now"),
        (44.4, "now"),
        (44.5, "1m"),
        (3569.0, "59m"),
        (3570.0, "1h"),
        (84_569.0, "23h"),
        (84_570.0, "1d"),
    ] {
        assert_eq!(attention_age(T0 - ago_s * 1000.0, T0), want, "{ago_s}");
    }
    let debug = format!("{:?} {:?}", ev(AttentionKind::Done, true), lane("done"));
    assert!(!debug.contains("Intake"), "{debug}");
}
