// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Reopening Settings re-reads the engine (`renderSettings` + `hydrateSettings` on every open), so
//! a card never keeps the state of an earlier visit.

#[path = "settings_support.rs"]
mod support;

use support::{FakeEngine, WIDE, harness};

#[test]
fn reopening_settings_fetches_again() {
    let engine =
        FakeEngine::default().get("/api/dev", r#"{"ok":true,"data":{"developerMode":false}}"#);
    let mut h = harness(lucid_ui_kit::theme::lucid_dark(), WIDE, engine, |a| {
        a.show_category("developer");
        a.toggle("developer");
    });
    h.run();
    let first = h.state().engine.calls_to("/api/dev").len();
    assert!(first >= 1, "the open card read its route");
    h.run();
    assert_eq!(
        h.state().engine.calls_to("/api/dev").len(),
        first,
        "no refetch while open"
    );
    // Frames without the area are how the shell closes the overlay.
    h.state_mut().closed = true;
    h.run();
    h.state_mut().closed = false;
    h.run();
    assert!(
        h.state().engine.calls_to("/api/dev").len() > first,
        "reopening fetched again"
    );
}
