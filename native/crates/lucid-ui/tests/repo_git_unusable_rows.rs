// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Rows for a session file that cannot be opened (`whyClosed` of `session_consent.ts`): a damaged one keeps its
//! Delete, one that cannot be read right now has no button, and neither loads.

mod repo_git_history;

use egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use lucid_ui_kit::audit::audit_harness;
use repo_git_history::{Fake, Screen, WIDE, click, harness_at, has, lock, row};

const DAMAGED: &str = "Session: Damaged session file";
const UNREADABLE: &str = "Session: Fix the flaky login test";

fn engine() -> Fake {
    let engine = Fake::default();
    lock(&engine.0).chats = vec![
        row("a.jsonl", "Damaged session file", r#","damaged":true"#),
        row("b", "Fix the flaky login test", r#","unreadable":true"#),
    ];
    engine
}

fn screens() -> impl Iterator<Item = Screen> {
    [WIDE, egui::vec2(940.0, 600.0)]
        .into_iter()
        .map(|size| harness_at(engine(), "lucid-dark", size))
}

#[test]
fn a_press_says_why_and_loads_nothing() {
    for mut h in screens() {
        for (name, why) in [
            (DAMAGED, "Holds no readable chat"),
            (UNREADABLE, "Can't be read right now"),
        ] {
            assert!(has(&h, why), "the row says {why}");
            let before = lock(&h.state().engine.0).calls.len();
            h.get_by_role_and_label(Role::Button, name).click();
            h.run_steps(6);
            assert!(has(&h, "This session can't be opened"), "{name}");
            assert_eq!(lock(&h.state().engine.0).calls.len(), before, "{name}");
            click(&mut h, "Dismiss notification");
        }
        let report = audit_harness(&h);
        assert!(report.violations.is_empty(), "{report:?}");
    }
}

#[test]
fn only_the_damaged_file_can_be_removed() {
    for mut h in screens() {
        // Delete asks the engine first whether a turn runs.
        h.state()
            .engine
            .set("/api/session/busy", r#"{"sessionId":null,"busy":null}"#);
        h.get_by_role_and_label(Role::Button, UNREADABLE).hover();
        h.run_steps(6);
        assert!(!has(&h, "Delete session") && !has(&h, "Archive session"));

        h.get_by_role_and_label(Role::Button, DAMAGED).hover();
        h.run_steps(6);
        click(&mut h, "Delete session");
        // Asked first, as for every session.
        assert!(has(&h, "Delete session?"));
        assert_eq!(
            h.state().engine.sent("/api/session/delete"),
            Vec::<String>::new()
        );
    }
}
