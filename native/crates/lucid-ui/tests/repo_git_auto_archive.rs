// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The auto-archive rule (`desktop/renderer/app.ts` `openArchiveRule`), driven through the
//! sessions screen and the toast stack against a fake engine (WORKSPACE-548..556).

mod repo_git_history;

use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use lucid_ui_kit::audit::audit_harness;
use repo_git_history::{Fake, NOW, Screen, click, harness, has, lock};

const BUTTON: &str = "Auto-archive";
const POLICY: &str = "/api/sessions/archive-policy";
const RUN: &str = "/api/sessions/archive-now";
const DAYS: &str = "Sessions untouched for";
const SPOKE_DAYS: &str = "Agent and empty sessions after";

fn state(would: u32, last: &str) -> String {
    format!(
        r#"{{"policy":{{"auto":false,"days":30,"spokeDays":7}},"wouldArchive":{would},"lastRun":{last}}}"#
    )
}

fn engine(would: u32) -> Fake {
    let engine = Fake::default();
    engine.set(POLICY, &state(would, "null"));
    engine
}

fn open(engine: Fake) -> Screen {
    let mut h = harness(engine);
    // The toolbar button, not the popover's title.
    h.get_by_role_and_label(Role::Button, BUTTON).click();
    h.run_steps(8);
    h
}

fn value(h: &Screen, label: &str) -> f64 {
    h.get_by_role_and_label(Role::SpinButton, label)
        .accesskit_node()
        .numeric_value()
        .expect("a number")
}

fn enter(h: &mut Screen, label: &str, text: &str) {
    h.get_by_role_and_label(Role::SpinButton, label).click();
    h.run_steps(3);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.to_owned()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
}

#[test]
fn the_rule_opens_with_the_saved_policy_and_what_it_matches() {
    let h = open(engine(4));
    assert!(has(
        &h,
        "Archive automatically (at start, then every 6 hours)"
    ));
    assert!((value(&h, DAYS) - 30.0).abs() < f64::EPSILON);
    assert!((value(&h, SPOKE_DAYS) - 7.0).abs() < f64::EPSILON);
    assert!(has(
        &h,
        "4 sessions match the saved rule now. No pass has run since LUCID started."
    ));
    assert!(has(
        &h,
        "Covers every workspace. Sessions open in Main or any agent are never moved, and nothing is deleted."
    ));
    let report = audit_harness(&h);
    assert!(report.violations.is_empty(), "{report:?}");
}

#[test]
fn the_last_pass_is_reported_and_the_button_closes_the_rule_again() {
    let engine = Fake::default();
    let at = NOW - 7_200_000.0;
    engine.set(
        POLICY,
        &state(
            1,
            &format!(r#"{{"candidates":5,"archived":3,"skipped":2,"at":{at}}}"#),
        ),
    );
    let mut h = open(engine);
    assert!(has(
        &h,
        "1 session match the saved rule now. Last pass 2h ago: 3 archived, 2 in use and skipped."
    ));
    h.get_by_role_and_label(Role::Button, BUTTON).click();
    h.run_steps(8);
    assert!(!has(&h, "Save and archive now"));
}

#[test]
fn a_silent_engine_toasts_instead_of_opening() {
    let h = open(Fake::default());
    assert!(has(&h, "The engine did not answer."));
    assert!(!has(&h, "Save and archive now"));
}

#[test]
fn save_sends_the_fields_clamped_and_notes_what_matches() {
    let mut h = open(engine(4));
    enter(&mut h, DAYS, "99999");
    assert!((value(&h, DAYS) - 3650.0).abs() < f64::EPSILON);
    enter(&mut h, SPOKE_DAYS, "0");
    assert!((value(&h, SPOKE_DAYS) - 1.0).abs() < f64::EPSILON);
    click(
        &mut h,
        "Archive automatically (at start, then every 6 hours)",
    );
    h.state().engine.set(POLICY, &state(1, "null"));
    click(&mut h, "Save");
    let sent = h.state().engine.sent(POLICY);
    assert_eq!(
        sent.last().map(String::as_str),
        Some(r#"{"auto":true,"days":3650,"spokeDays":1}"#)
    );
    assert!(has(&h, "Saved. 1 session match the rule now."));
    assert_eq!(h.state().engine.sent(RUN).len(), 0);
}

#[test]
fn a_save_the_engine_drops_is_not_reported_as_saved() {
    let mut h = open(engine(4));
    lock(&h.state().engine.0).data.remove(POLICY);
    click(&mut h, "Save");
    assert!(has(&h, "Not saved: the engine did not answer."));
}

#[test]
fn save_and_archive_now_asks_first_and_cancel_moves_nothing() {
    let mut h = open(engine(2));
    click(&mut h, "Save and archive now");
    assert!(!has(&h, "Covers every workspace"));
    assert_eq!(h.state().engine.sent(POLICY).len(), 2);
    assert!(has(&h, "Archive 2 sessions?"));
    assert!(has(
        &h,
        "Sessions untouched for 30 days (agent and empty ones after 7) move to the Archived group, in every workspace. Nothing is deleted."
    ));
    // The question has no timeout.
    h.run_steps(400);
    assert!(has(&h, "Archive 2 sessions?"));
    click(&mut h, "Cancel");
    h.run_steps(20);
    assert_eq!(h.state().engine.sent(RUN).len(), 0);
}

#[test]
fn the_question_waits_for_the_save_to_answer() {
    let mut h = open(engine(2));
    lock(&h.state().engine.0).hold = Some(POLICY);
    click(&mut h, "Save and archive now");
    assert!(!has(&h, "Archive 2 sessions?"));
    h.state().engine.release(&state(5, "null"));
    h.run_steps(6);
    // The count is the saved rule's.
    assert!(has(&h, "Archive 5 sessions?"));
}

#[test]
fn confirming_runs_the_pass_reports_it_and_reloads_the_list() {
    let engine = engine(3);
    engine.set(RUN, r#"{"candidates":3,"archived":2,"skipped":1,"at":1}"#);
    let mut h = open(engine);
    click(&mut h, "Save and archive now");
    let lists = h.state().engine.sent("/api/sessions").len();
    click(&mut h, "Archive");
    assert_eq!(h.state().engine.sent(RUN), ["{}"]);
    assert!(has(&h, "Archived 2 sessions"));
    assert!(has(&h, "1 were in use and stay where they are."));
    assert!(h.state().engine.sent("/api/sessions").len() > lists);
}

#[test]
fn a_pass_the_engine_does_not_answer_says_it_did_not_run() {
    let mut h = open(engine(1));
    click(&mut h, "Save and archive now");
    click(&mut h, "Archive");
    assert!(has(&h, "Archive did not run"));
}
