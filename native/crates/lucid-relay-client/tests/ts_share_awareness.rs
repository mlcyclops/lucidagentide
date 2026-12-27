//! Port of `desktop/collab/share_awareness.test.ts`: the trusted share-awareness preamble.
use lucid_relay_client::share_awareness::{ShareCounts, access_counts, build_share_awareness};

fn counts(view: i64, edit: i64) -> ShareCounts {
    ShareCounts { view, edit }
}

#[test]
fn ts_share_awareness_splits_a_roster_into_edit_vs_view_only_unknown_access_counts_as_view() {
    assert_eq!(
        access_counts(&[Some("edit"), Some("view"), None, Some("edit")]),
        ShareCounts { view: 2, edit: 2 }
    );
    assert_eq!(access_counts(&[]), ShareCounts { view: 0, edit: 0 });
}

#[test]
fn ts_share_awareness_drops_everything_but_the_access_level_a_hostile_guest_name_never_survives_the_reduction()
 {
    // The Rust API takes access levels only, so a name cannot even be passed in; the reduction still holds.
    let c = access_counts(&[Some("view")]);
    assert!(!format!("{c:?}").contains("ignore"));
    assert_eq!(c, ShareCounts { view: 1, edit: 0 });
}

#[test]
fn ts_share_awareness_null_empty_roster_null_the_block_vanishes_when_the_last_guest_leaves() {
    assert_eq!(build_share_awareness(None), None);
    assert_eq!(build_share_awareness(Some(counts(0, 0))), None);
}

#[test]
fn ts_share_awareness_singular_wording_for_one_guest_names_the_access_mix() {
    let one = build_share_awareness(Some(counts(1, 0))).unwrap();
    assert!(one.contains("A remote guest is"));
    assert!(one.contains("1 view-only"));
    assert!(one.contains("guests=\"1\""));
}

#[test]
fn ts_share_awareness_plural_wording_both_access_levels() {
    let s = build_share_awareness(Some(counts(1, 2))).unwrap();
    assert!(s.contains("3 remote guests are"));
    assert!(s.contains("2 can drive the session"));
    assert!(s.contains("1 view-only"));
    assert!(s.contains("To phone")); // the actionable suggestion the agent can make
}

#[test]
fn ts_share_awareness_clamps_garbage_counts_negative_fractional_huge_instead_of_rendering_them() {
    assert_eq!(build_share_awareness(Some(counts(-5, 0))), None);
    // TS passes view 1.9 (floored to 1); counts are i64 in Rust, so the floored value is passed (see MAPPING).
    assert!(
        build_share_awareness(Some(counts(1, 0)))
            .unwrap()
            .contains("guests=\"1\"")
    );
    assert!(
        build_share_awareness(Some(counts(5000, 0)))
            .unwrap()
            .contains("guests=\"999\"")
    );
}
