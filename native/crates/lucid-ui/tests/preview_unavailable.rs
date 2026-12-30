// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The curtain in front of the agent's files, and "Preview unavailable".

mod preview_fake;

use egui_kittest::Harness;
use lucid_ui::areas::preview::Offer;
use lucid_ui::areas::{Area, AreaCtx, AreaId, ShellEvent};
use preview_fake::{State, agent, click, harness, has, offer, opened_area};

fn ask_for(h: &mut Harness<'static, State>, path: &str) {
    offer(
        h,
        Offer::Agent {
            path: path.to_owned(),
            requested: true,
        },
    );
    // Long enough for every retry (five, 0.7 s apart).
    h.run_steps(40);
}

fn probes(h: &Harness<'static, State>) -> usize {
    let calls = h.state().engine.calls.lock().expect("calls");
    calls.iter().filter(|p| p.contains("/probe?")).count()
}

fn said<'h>(h: &'h Harness<'static, State>) -> Vec<(&'h str, &'h str)> {
    let toasts = &h.state().toasts;
    toasts
        .iter()
        .map(|t| (t.title.as_str(), t.desc.as_str()))
        .collect()
}

#[test]
fn a_requested_blank_file_says_it_rendered_nothing_after_the_retries() {
    let mut h = harness();
    ask_for(&mut h, "/tmp/blank.md");
    assert_eq!(probes(&h), 6);
    assert_eq!(
        said(&h),
        [(
            "Preview unavailable",
            "It rendered nothing: the file is empty."
        )]
    );
    assert_eq!(opened_area(&h), None);
}

#[test]
fn an_unrequested_failure_stays_quiet_and_leaves_no_badge() {
    let mut h = harness();
    for path in ["/tmp/blank.md", "/tmp/gone.md", "/tmp/page.html"] {
        agent(&mut h, path);
        h.run_steps(40);
    }
    assert_eq!(said(&h), []);
    assert!(!has(&h, "new update"));
    assert_eq!(opened_area(&h), None);
    click(&mut h, "Agent");
    assert!(has(&h, "Open a local file to preview it here"));
}

#[test]
fn a_write_still_landing_comes_through() {
    let mut h = harness();
    agent(&mut h, "/tmp/late.md");
    assert!(!has(&h, "new update"));
    h.run_steps(40);
    assert_eq!(probes(&h), 3);
    assert!(has(&h, "new update"));
    click(&mut h, "Agent");
    assert!(has(&h, "It landed after all."));
}

#[test]
fn a_policy_refusal_is_final_at_once() {
    let mut h = harness();
    ask_for(&mut h, "/tmp/tool.ts");
    assert_eq!(probes(&h), 1);
    assert_eq!(
        said(&h),
        [(
            "Preview unavailable",
            "It could not be shown: not a previewable file type."
        )]
    );
}

#[test]
fn what_needs_the_web_view_is_turned_away_with_that_reason() {
    for path in [
        "/tmp/page.html",
        "/tmp/logo.svg",
        "/tmp/report.pdf",
        "http://localhost:5173/",
    ] {
        let mut h = harness();
        ask_for(&mut h, path);
        assert_eq!(
            said(&h),
            [(
                "Preview unavailable",
                "It could not be shown: it needs the web view, which is not in this build yet."
            )],
            "{path}"
        );
        assert_eq!(opened_area(&h), None, "{path}");
    }
}

#[test]
fn a_requested_file_that_renders_opens_the_panel() {
    let mut h = harness();
    ask_for(&mut h, "/tmp/agent.md");
    assert_eq!(opened_area(&h), Some(AreaId::Preview));
    assert!(has(&h, "Written by the agent."));
    assert_eq!(said(&h), []);
}

#[test]
fn a_newer_write_and_a_new_conversation_drop_what_is_behind_the_curtain() {
    let mut h = harness();
    ask_for_no_wait(&mut h, "/tmp/blank.md");
    agent(&mut h, "/tmp/agent.md");
    h.run_steps(40);
    assert_eq!(said(&h), []);
    click(&mut h, "Agent");
    assert!(has(&h, "Written by the agent."));

    ask_for_no_wait(&mut h, "/tmp/blank.md");
    let s = h.state_mut();
    let ctx = AreaCtx::new(s.palette, &s.requests, &s.engine);
    s.area.on_event(&ShellEvent::SessionReset, &ctx);
    h.run_steps(40);
    assert_eq!(said(&h), []);
}

/// A requested file still behind the curtain.
fn ask_for_no_wait(h: &mut Harness<'static, State>, path: &str) {
    offer(
        h,
        Offer::Agent {
            path: path.to_owned(),
            requested: true,
        },
    );
}
