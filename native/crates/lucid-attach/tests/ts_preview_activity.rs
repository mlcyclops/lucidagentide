// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/preview_activity.test.ts` (P-PREVIEW.6a, ADR-0153).

use lucid_attach::preview_activity::{
    PreviewActivityKind, is_preview_activity, preview_activity_label, preview_activity_label_for,
};

const ALL: [PreviewActivityKind; 4] = [
    PreviewActivityKind::Open,
    PreviewActivityKind::Screenshot,
    PreviewActivityKind::Inspect,
    PreviewActivityKind::Act,
];

#[test]
fn ts_preview_activity_maps_each_preview_tool_title_to_a_user_facing_label() {
    assert_eq!(
        preview_activity_label("preview_screenshot"),
        Some("Reviewing the preview")
    );
    assert_eq!(
        preview_activity_label("preview_open: /tmp/app.html"),
        Some("Opening the preview")
    );
    assert_eq!(
        preview_activity_label("preview_inspect"),
        Some("Inspecting the preview")
    );
    assert_eq!(
        preview_activity_label("preview_click"),
        Some("Testing the preview")
    );
    assert_eq!(
        preview_activity_label("preview_type"),
        Some("Testing the preview")
    );
}

#[test]
fn ts_preview_activity_also_matches_human_summarized_titles_omp_may_render() {
    assert_eq!(
        preview_activity_label("Taking a screenshot of the current preview"),
        Some("Reviewing the preview")
    );
    assert_eq!(
        preview_activity_label("Inspecting the DOM of the preview"),
        Some("Inspecting the preview")
    );
}

#[test]
fn ts_preview_activity_returns_null_for_non_preview_tools_is_preview_activity_mirrors_it() {
    assert_eq!(preview_activity_label("edit"), None);
    assert_eq!(preview_activity_label("bash: ls"), None);
    assert_eq!(preview_activity_label(""), None);
    assert!(is_preview_activity("preview_screenshot"));
    assert!(!is_preview_activity("write"));
}

#[test]
fn ts_preview_activity_every_kind_has_a_non_empty_label() {
    for k in ALL {
        assert!(!preview_activity_label_for(k).is_empty(), "{k:?}");
    }
    let mut labels: Vec<&str> = ALL.iter().map(|k| preview_activity_label_for(*k)).collect();
    labels.sort_unstable();
    labels.dedup();
    assert_eq!(labels.len(), 4, "four kinds, four distinct labels");
}

#[test]
fn ts_preview_activity_drift_guard_the_by_kind_label_equals_what_the_title_path_produces_for_the_same_tool()
 {
    let cases = [
        ("preview_screenshot", PreviewActivityKind::Screenshot),
        ("preview_inspect", PreviewActivityKind::Inspect),
        ("preview_click", PreviewActivityKind::Act),
        ("preview_type", PreviewActivityKind::Act),
        ("preview_open: /tmp/app.html", PreviewActivityKind::Open),
    ];
    for (title, kind) in cases {
        assert_eq!(
            preview_activity_label(title),
            Some(preview_activity_label_for(kind)),
            "{title}"
        );
    }
}

#[test]
fn ts_preview_activity_an_intent_shadowed_title_still_yields_nothing_which_is_why_the_by_kind_path_exists()
 {
    assert_eq!(preview_activity_label("Checking the rendered layout"), None);
    assert_eq!(preview_activity_label("Looking at the deck"), None);
    assert_eq!(preview_activity_label("Clicking the submit button"), None);
}
