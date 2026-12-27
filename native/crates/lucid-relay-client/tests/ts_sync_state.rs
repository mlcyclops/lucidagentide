// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/collab/sync_state.test.ts`, one test per TS `it`.

use lucid_relay_client::sync_state::{
    SYNC_AUTO_WINDOW_MS, SyncPlan, TargetProgress, TargetUnseen, plan_sync,
};

fn target<'a>(id: &'a str, label: &'a str, total: f64, seen: f64) -> TargetProgress<'a> {
    TargetProgress {
        target: id,
        label,
        total,
        seen,
    }
}

fn caught_up_master() -> TargetProgress<'static> {
    target("master", "main session", 40.0, 40.0)
}

/// `planSync` with the default window.
fn plan<'a>(targets: &[TargetProgress<'a>], focus: &str, away_ms: f64) -> SyncPlan<'a> {
    plan_sync(targets, focus, away_ms, SYNC_AUTO_WINDOW_MS)
}

fn ids<'a>(plan: &SyncPlan<'a>) -> Vec<&'a str> {
    plan.unseen.iter().map(|u| u.target).collect()
}

fn labels<'a>(plan: &SyncPlan<'a>) -> Vec<&'a str> {
    plan.unseen.iter().map(|u| u.label).collect()
}

fn counts(plan: &SyncPlan<'_>) -> Vec<u64> {
    plan.unseen.iter().map(|u| u.count).collect()
}

fn auto(away_ms: f64, window_ms: f64) -> bool {
    plan_sync(&[], "master", away_ms, window_ms).auto
}

#[test]
fn ts_sync_state_puts_the_focused_target_first_even_when_another_missed_more() {
    let p = plan(
        &[
            target("master", "main session", 10.0, 8.0),
            target("stella", "Stella", 30.0, 20.0),
        ],
        "master",
        0.0,
    );
    assert_eq!(ids(&p), ["master", "stella"]);
    assert_eq!(counts(&p), [2, 10]);
}

#[test]
fn ts_sync_state_puts_a_focused_lane_over_the_busier_master() {
    let p = plan(
        &[
            target("master", "main session", 100.0, 1.0),
            target("stella", "Stella", 5.0, 4.0),
        ],
        "stella",
        0.0,
    );
    assert_eq!(ids(&p), ["stella", "master"]);
}

#[test]
fn ts_sync_state_falls_back_to_descending_count_when_the_focus_is_caught_up() {
    let p = plan(
        &[
            target("ada", "Ada", 8.0, 5.0),
            caught_up_master(),
            target("bo", "Bo", 11.0, 4.0),
        ],
        "master",
        0.0,
    );
    assert_eq!(ids(&p), ["bo", "ada"]);
    assert_eq!(counts(&p), [7, 3]);
}

#[test]
fn ts_sync_state_falls_back_to_descending_count_when_the_focus_is_not_listed() {
    let p = plan(
        &[target("ada", "Ada", 4.0, 3.0), target("bo", "Bo", 9.0, 3.0)],
        "gone",
        0.0,
    );
    assert_eq!(ids(&p), ["bo", "ada"]);
}

#[test]
fn ts_sync_state_breaks_equal_counts_by_label() {
    let p = plan(
        &[
            target("z", "Zed", 14.0, 10.0),
            target("a", "Ada", 4.0, 0.0),
            target("m", "Mila", 9.0, 5.0),
        ],
        "master",
        0.0,
    );
    assert_eq!(labels(&p), ["Ada", "Mila", "Zed"]);
    assert_eq!(counts(&p), [4, 4, 4]);
}

#[test]
fn ts_sync_state_applies_focus_then_count_then_label() {
    let p = plan(
        &[
            target("zed", "Zed", 6.0, 4.0),
            target("ada", "Ada", 6.0, 4.0),
            target("loud", "Loud", 50.0, 10.0),
            target("focused", "Quiet", 2.0, 1.0),
        ],
        "focused",
        0.0,
    );
    assert_eq!(labels(&p), ["Quiet", "Loud", "Ada", "Zed"]);
}

#[test]
fn ts_sync_state_reports_first_unseen_at_the_seen_boundary() {
    let p = plan(&[target("stella", "Stella", 31.0, 24.0)], "stella", 0.0);
    assert_eq!((p.unseen[0].first_unseen, p.unseen[0].count), (24, 7));
    assert_eq!(p.total_unseen, 7);
}

#[test]
fn ts_sync_state_reports_first_unseen_zero_when_nothing_was_seen() {
    let p = plan(&[target("stella", "Stella", 3.0, 0.0)], "stella", 0.0);
    assert_eq!((p.unseen[0].first_unseen, p.unseen[0].count), (0, 3));
}

#[test]
fn ts_sync_state_omits_a_target_that_shrank_below_what_was_seen() {
    let p = plan(&[target("stella", "Stella", 5.0, 12.0)], "stella", 0.0);
    assert_eq!(ids(&p), [""; 0]);
    assert_eq!(p.total_unseen, 0);
    assert_eq!(p.summary, "");
}

#[test]
fn ts_sync_state_a_shrunken_target_does_not_subtract_from_a_real_backlog() {
    let p = plan(
        &[
            target("stella", "Stella", 5.0, 12.0),
            target("bo", "Bo", 10.0, 6.0),
        ],
        "stella",
        0.0,
    );
    assert_eq!(ids(&p), ["bo"]);
    assert_eq!(p.total_unseen, 4);
}

#[test]
fn ts_sync_state_omits_a_caught_up_target() {
    let p = plan(&[caught_up_master()], "master", 0.0);
    assert_eq!(ids(&p), [""; 0]);
    assert_eq!(p.total_unseen, 0);
}

#[test]
fn ts_sync_state_treats_a_non_finite_length_as_read_in_full() {
    let p = plan(
        &[
            target("a", "A", f64::NAN, 0.0),
            target("b", "B", 9.0, f64::NAN),
            target("c", "C", f64::INFINITY, 2.0),
            target("d", "D", 6.0, f64::INFINITY),
        ],
        "a",
        0.0,
    );
    assert_eq!(ids(&p), [""; 0]);
    assert_eq!(p.total_unseen, 0);
}

#[test]
fn ts_sync_state_clamps_a_negative_seen_to_the_start() {
    let p = plan(&[target("stella", "Stella", 4.0, -2.0)], "stella", 0.0);
    assert_eq!((p.unseen[0].count, p.unseen[0].first_unseen), (4, 0));
}

#[test]
fn ts_sync_state_carries_the_label_through_unchanged() {
    let p = plan(&[target("master", "main session", 2.0, 1.0)], "master", 0.0);
    assert_eq!(
        p.unseen[0],
        TargetUnseen {
            target: "master",
            label: "main session",
            count: 1,
            first_unseen: 1
        }
    );
}

#[test]
fn ts_sync_state_defaults_to_a_60_second_window() {
    assert!((SYNC_AUTO_WINDOW_MS - 60_000.0).abs() < f64::EPSILON);
    assert!(plan(&[], "master", SYNC_AUTO_WINDOW_MS).auto);
    assert!(!plan(&[], "master", SYNC_AUTO_WINDOW_MS + 1.0).auto);
}

#[test]
fn ts_sync_state_is_inclusive_at_the_boundary() {
    assert!(auto(59_999.0, 60_000.0));
    assert!(auto(60_000.0, 60_000.0));
    assert!(!auto(60_001.0, 60_000.0));
}

#[test]
fn ts_sync_state_treats_a_backwards_clock_as_no_absence() {
    assert!(plan(&[], "master", -1.0).auto);
    assert!(plan(&[], "master", -900_000.0).auto);
}

#[test]
fn ts_sync_state_treats_an_unsampled_absence_as_no_absence() {
    for away in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(plan(&[], "master", away).auto, "{away}");
    }
}

#[test]
fn ts_sync_state_honors_a_caller_supplied_window() {
    assert!(auto(1_000.0, 1_000.0));
    assert!(!auto(1_001.0, 1_000.0));
    assert!(auto(120_000.0, 600_000.0));
}

#[test]
fn ts_sync_state_auto_and_backlog_are_independent() {
    let long = plan(&[target("stella", "Stella", 9.0, 2.0)], "stella", 300_000.0);
    assert!(!long.auto);
    assert_eq!(long.total_unseen, 7);
    let glance = plan(&[caught_up_master()], "master", 900.0);
    assert!(glance.auto);
    assert_eq!(ids(&glance), [""; 0]);
}

#[test]
fn ts_sync_state_reports_auto_false_after_a_long_absence_with_nothing_unseen() {
    let p = plan(&[caught_up_master()], "master", 600_000.0);
    assert_eq!(
        p,
        SyncPlan {
            unseen: Vec::new(),
            total_unseen: 0,
            auto: false,
            summary: String::new()
        }
    );
}

fn summary(targets: &[TargetProgress<'_>], focus: &str) -> String {
    plan(targets, focus, 0.0).summary
}

#[test]
fn ts_sync_state_names_the_one_conversation_singular() {
    assert_eq!(
        summary(&[target("stella", "Stella", 8.0, 7.0)], "stella"),
        "1 update in Stella"
    );
}

#[test]
fn ts_sync_state_names_the_one_conversation_plural() {
    assert_eq!(
        summary(&[target("stella", "Stella", 20.0, 8.0)], "stella"),
        "12 updates in Stella"
    );
}

#[test]
fn ts_sync_state_names_the_one_conversation_when_others_are_caught_up() {
    assert_eq!(
        summary(
            &[caught_up_master(), target("stella", "Stella", 4.0, 1.0)],
            "master"
        ),
        "3 updates in Stella"
    );
}

#[test]
fn ts_sync_state_counts_conversations_from_two() {
    let two = [
        target("master", "main session", 12.0, 7.0),
        target("stella", "Stella", 30.0, 23.0),
    ];
    assert_eq!(summary(&two, "master"), "12 updates in 2 conversations");
    let three = [
        target("a", "Ada", 6.0, 4.0),
        target("b", "Bo", 9.0, 8.0),
        target("c", "Cyd", 5.0, 2.0),
    ];
    assert_eq!(summary(&three, "a"), "6 updates in 3 conversations");
}

#[test]
fn ts_sync_state_stays_plural_for_the_smallest_multi_backlog() {
    assert_eq!(
        summary(
            &[target("a", "Ada", 1.0, 0.0), target("b", "Bo", 1.0, 0.0)],
            "a"
        ),
        "2 updates in 2 conversations"
    );
}

#[test]
fn ts_sync_state_is_empty_when_everything_was_seen() {
    assert_eq!(
        summary(
            &[caught_up_master(), target("stella", "Stella", 3.0, 3.0)],
            "master"
        ),
        ""
    );
    assert_eq!(summary(&[], "master"), "");
}

#[test]
fn ts_sync_state_carries_no_em_or_en_dash() {
    let s = summary(
        &[
            target("master", "main session", 12.0, 7.0),
            target("stella", "Stella", 30.0, 23.0),
        ],
        "master",
    );
    assert!(!s.contains(['\u{2013}', '\u{2014}']));
}

/// Not in the TS file: fractional lengths, a non-finite window and the label collation.
#[test]
fn floors_lengths_and_orders_labels_like_locale_compare() {
    let p = plan(&[target("a", "A", 5.9, 2.9)], "a", 0.0);
    assert_eq!((p.total_unseen, p.unseen[0].first_unseen), (3, 2));
    assert!(auto(60_000.0, f64::NAN));
    assert!(!auto(60_001.0, f64::INFINITY));
    let names = ["b", "B", "a", "A", "a b", "ab", "a1", "_x", "2", "\u{e9}"];
    let targets: Vec<TargetProgress<'_>> = names.iter().map(|n| target(n, n, 1.0, 0.0)).collect();
    assert_eq!(
        labels(&plan(&targets, "", 0.0)),
        ["_x", "2", "a", "A", "a b", "a1", "ab", "b", "B", "\u{e9}"]
    );
}
