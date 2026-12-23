// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Stills of the auto-archive rule (WORKSPACE-548..556).

mod repo_git_history;
#[path = "repo_git_history/stills.rs"]
mod stills;

use egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use repo_git_history::{Fake, NOW, Screen, click};
use stills::stills;

const BUTTON: &str = "Auto-archive";
const POLICY: &str = "/api/sessions/archive-policy";

fn engine() -> Fake {
    let engine = Fake::default();
    let at = NOW - 7_200_000.0;
    engine.set(
        POLICY,
        &format!(
            r#"{{"policy":{{"auto":false,"days":30,"spokeDays":7}},"wouldArchive":4,"lastRun":{{"candidates":5,"archived":3,"skipped":2,"at":{at}}}}}"#
        ),
    );
    engine.set(
        "/api/sessions/archive-now",
        r#"{"candidates":4,"archived":3,"skipped":1,"at":1}"#,
    );
    engine
}

fn open(h: &mut Screen) {
    h.get_by_role_and_label(Role::Button, BUTTON).click();
    h.run_steps(8);
}

#[test]
fn stills_of_the_button() {
    stills("548", &[], engine, |h| {
        h.get_by_role_and_label(Role::Button, BUTTON).hover();
        h.run_steps(20);
    });
}

#[test]
fn stills_of_the_rule() {
    stills("549", &[], engine, open);
}

#[test]
fn stills_of_a_saved_rule() {
    stills("554", &[], engine, |h| {
        open(h);
        click(h, "Save");
    });
}

#[test]
fn stills_of_the_question() {
    stills(
        "555",
        &["Dismiss notification", "Cancel", "Archive"],
        engine,
        |h| {
            open(h);
            click(h, "Save and archive now");
        },
    );
}

#[test]
fn stills_of_the_result() {
    stills("556", &["Dismiss notification"], engine, |h| {
        open(h);
        click(h, "Save and archive now");
        click(h, "Archive");
        // Where Archive was is a session row: off it, so its buttons do not show.
        h.remove_cursor();
        h.run_steps(3);
    });
}
