// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Restart agent, Stop command and Check-in.

mod chat_fake;
mod chat_flow_fake;
mod lockdown_off;

use chat_flow_fake::*;
use egui::Key;
use egui::Vec2;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::SnapshotOptions;
use egui_kittest::kittest::Queryable;
use lucid_ui::shell::Shell;
use lucid_ui_kit::audit::audit_harness;

#[test]
fn a_dead_agent_offers_restart_and_says_how_it_went() {
    let engine = running(&[&liveness("dead", false)])
        .on(
            "/api/recovery/recover",
            Ok(r#"{"ok":true,"data":{"ok":false,"reason":"still down"}}"#),
        )
        .on(
            "/api/recovery/recover",
            Ok(r#"{"ok":true,"data":{"ok":true,"reason":"Back up."}}"#),
        );
    let mut h = chat(&engine);
    send(&mut h, "go");
    assert!(has(
        &h,
        "The agent process exited. Restart it here; the conversation is kept."
    ));
    assert!(h.query_by_label("Stop command").is_none());
    click(&mut h, "Restart agent");
    assert_eq!(toasts(&h), toast("The agent did not restart", "still down"));
    click(&mut h, "Restart agent");
    assert_eq!(toasts(&h), toast("Agent restarted", "Back up."));
    assert_eq!(engine.bodies("/api/recovery/recover"), ["{}", "{}"]);
}

#[test]
fn a_stuck_call_can_be_stopped_and_an_unanswered_stop_is_not_success() {
    let engine = running(&[&liveness("stuck", true)]);
    let mut h = chat(&engine);
    send(&mut h, "go");
    assert!(has(
        &h,
        "The running tool call is quiet for 5 m. It may be waiting on something that will never answer."
    ));
    click(&mut h, "Stop command");
    assert_eq!(
        engine.bodies("/api/liveness/stop-call"),
        [r#"{"target":"master"}"#]
    );
    assert!(has(&h, "Stopping\u{2026}"), "waits for the engine");
    assert_eq!(toasts(&h), []);
    // Past the 90 s the renderer waits.
    for _ in 0..400 {
        h.step();
    }
    h.run();
    assert_eq!(
        toasts(&h),
        toast("Nothing was stopped", "The engine did not answer.")
    );
    assert!(has(&h, "Stop command"), "offered again");
}

#[test]
fn a_stopped_call_loses_its_stop_button() {
    let engine = running(&[&liveness("stuck", true)]).on(
        "/api/liveness/stop-call",
        Ok(r#"{"ok":true,"data":{"ok":true,"reason":"Ended 1 process."}}"#),
    );
    let mut h = chat(&engine);
    send(&mut h, "go");
    click(&mut h, "Stop command");
    assert_eq!(toasts(&h), toast("Command stopped", "Ended 1 process."));
    assert!(h.query_by_label("Stop command").is_none());
    assert!(h.query_by_label("Restart agent").is_some());
}

#[test]
fn an_agent_that_never_started_gets_the_engine_card() {
    let engine = Fake::default()
        .on(
            "/api/chat",
            Ok(concat!(
                r#"{"type":"no-response","model":"claude","reason":"acp: initialize timed out after 60s"}"#,
                "\n",
                r#"{"type":"done"}"#
            )),
        )
        .on("/api/recovery/recover", Err("boom"))
        .on(
            "/api/recovery/recover",
            Ok(r#"{"ok":true,"data":{"ok":true,"reason":"r"}}"#),
        );
    let mut h = chat(&engine);
    send(&mut h, "hello");
    assert!(has(&h, "The agent engine did not start"));
    assert!(h.query_by_label_contains("No response from").is_none());
    click(&mut h, "Restart agent");
    assert_eq!(
        toasts(&h),
        toast("The agent did not restart", "The engine did not answer.")
    );
    click(&mut h, "Restart agent");
    assert_eq!(
        toasts(&h),
        toast(
            "Agent restarted",
            "Send your message again when you are ready."
        )
    );
}

#[test]
fn check_in_closes_on_a_click_elsewhere() {
    let engine = running(&[]);
    let mut h = chat(&engine);
    send(&mut h, "go");
    click(&mut h, "Check in");
    assert!(has(&h, "Staged prompts: 0"), "the opening click keeps it");
    h.get_by_label("Staged prompts: 0").click();
    h.run();
    assert!(has(&h, "Staged prompts: 0"), "a click inside keeps it");
    h.get_by_label("go").click();
    h.run();
    assert!(!has(&h, "Staged prompts: 0"));
}

/// A stuck turn in the whole window: the quiet line with Stop command and Restart agent.
fn scene(theme: &str, size: Vec2, tag: &str) {
    let engine = running(&[
        r#"{"type":"token","text":"Cleaning the build folder first."}"#,
        &liveness("stuck", true),
    ]);
    let mut shell = Shell::new(Box::new(engine));
    shell.set_theme(theme);
    let mut h = Harness::builder()
        .with_size(size)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    h.run();
    h.get_by_role(Role::MultilineTextInput).focus();
    h.run();
    h.get_by_role(Role::MultilineTextInput)
        .type_text("clean up");
    h.run();
    h.key_press(Key::Enter);
    h.run();
    let name = format!("APPA-339-after-{tag}");
    let report = audit_harness(&h);
    assert!(report.is_clean(), "{name}: {report:?}");
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(&name, &SnapshotOptions::new().output_path(out));
}

#[test]
fn flow_lucid_dark_wide() {
    scene("lucid-dark", WIDE, "lucid-dark-wide");
}

#[test]
fn flow_lucid_dark_narrow() {
    scene("lucid-dark", NARROW, "lucid-dark-narrow");
}

#[test]
fn flow_lucid_light_wide() {
    scene("lucid-light", WIDE, "lucid-light-wide");
}

#[test]
fn flow_lucid_light_narrow() {
    scene("lucid-light", NARROW, "lucid-light-narrow");
}
