// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Preview panel's Yours, Agent and Ask Lucid tabs, driven through the UI.

mod preview_fake;

use egui_kittest::kittest::Queryable;
use lucid_ui::areas::preview::Offer;
use lucid_ui::areas::{Area, AreaCtx, AreaId, ShellEvent};
use preview_fake::{agent, click, harness, has, offer, open, opened_area, path_field};

fn ask(path: &str) -> Offer {
    Offer::AskLucid {
        path: path.to_owned(),
    }
}

fn event(h: &mut egui_kittest::Harness<'static, preview_fake::State>, event: &ShellEvent) {
    let s = h.state_mut();
    let ctx = AreaCtx::new(s.palette, &s.requests, &s.engine);
    s.area.on_event(event, &ctx);
    h.run_steps(3);
}

#[test]
fn an_agent_load_badges_its_tab_and_keeps_your_view() {
    let mut h = harness();
    open(&mut h, "/tmp/mine.md");
    assert!(!has(&h, "new update"));
    agent(&mut h, "/tmp/agent.md");
    assert!(has(&h, "Kept on the Yours tab."));
    assert!(!has(&h, "Written by the agent."));
    assert!(has(&h, "new update"));
    assert_eq!(path_field(&h), "/tmp/mine.md");
    assert_eq!(opened_area(&h), None);

    click(&mut h, "Agent");
    assert!(has(&h, "Written by the agent."));
    assert!(!has(&h, "Kept on the Yours tab."));
    assert!(!has(&h, "new update"));
    assert_eq!(path_field(&h), "/tmp/agent.md");

    click(&mut h, "Yours");
    assert!(has(&h, "Kept on the Yours tab."));
    assert_eq!(path_field(&h), "/tmp/mine.md");
}

#[test]
fn a_load_into_the_shown_agent_tab_follows_in_the_path_field_without_a_badge() {
    let mut h = harness();
    click(&mut h, "Agent");
    agent(&mut h, "\"/tmp/agent.md\"");
    assert!(has(&h, "Written by the agent."));
    assert!(!has(&h, "new update"));
    assert_eq!(path_field(&h), "/tmp/agent.md");
}

#[test]
fn a_blank_agent_path_is_ignored() {
    let mut h = harness();
    agent(&mut h, "  \"\"  ");
    assert!(!has(&h, "new update"));
    assert!(h.state().engine.calls.lock().expect("calls").is_empty());
}

#[test]
fn open_on_the_agent_tab_lands_on_yours() {
    let mut h = harness();
    agent(&mut h, "/tmp/agent.md");
    click(&mut h, "Agent");
    open(&mut h, "/tmp/mine.md");
    assert!(has(&h, "Kept on the Yours tab."));
    click(&mut h, "Agent");
    assert!(has(&h, "Written by the agent."));
}

#[test]
fn a_requested_agent_file_opens_the_panel_on_the_agent_tab() {
    let mut h = harness();
    offer(
        &mut h,
        Offer::Agent {
            path: "/tmp/agent.md".to_owned(),
            requested: true,
        },
    );
    assert_eq!(opened_area(&h), Some(AreaId::Preview));
    assert!(has(&h, "Written by the agent."));
}

#[test]
fn an_ask_lucid_image_gets_its_own_tab_and_closing_it_falls_back_to_yours() {
    let mut h = harness();
    assert!(h.query_by_label("Ask Lucid").is_none());
    open(&mut h, "/tmp/mine.md");
    offer(&mut h, ask("/tmp/chart.png"));
    assert_eq!(opened_area(&h), Some(AreaId::Preview));
    assert_eq!(path_field(&h), "/tmp/chart.png");
    assert!(!has(&h, "Kept on the Yours tab."));

    // A newer edit replaces the tab's image; there is still one tab.
    offer(&mut h, ask("/tmp/edit2/chart.png"));
    assert_eq!(h.query_all_by_label("Ask Lucid").count(), 1);
    assert_eq!(path_field(&h), "/tmp/edit2/chart.png");

    click(&mut h, "Close this tab");
    assert!(h.query_by_label("Ask Lucid").is_none());
    assert!(has(&h, "Kept on the Yours tab."));
}

#[test]
fn closing_the_ask_lucid_tab_falls_back_to_the_agent_when_yours_is_empty() {
    let mut h = harness();
    agent(&mut h, "/tmp/agent.md");
    offer(&mut h, ask("/tmp/chart.png"));
    click(&mut h, "Close this tab");
    assert!(has(&h, "Written by the agent."));
}

#[test]
fn copy_path_is_on_the_ask_lucid_tabs_menu() {
    let mut h = harness();
    offer(&mut h, ask("/tmp/chart.png"));
    h.get_by_label("Ask Lucid").click_secondary();
    h.run_steps(3);
    h.get_by_role_and_label(egui::accesskit::Role::MenuItem, "Copy path")
        .click();
    h.run_steps(3);
    let toast = h.state().toasts.last().expect("a toast");
    assert_eq!(
        (toast.title.as_str(), toast.desc.as_str()),
        ("Path copied", "/tmp/chart.png")
    );
}

#[test]
fn a_new_conversation_drops_the_agent_tab_and_keeps_yours() {
    let mut h = harness();
    open(&mut h, "/tmp/mine.md");
    agent(&mut h, "/tmp/agent.md");
    event(&mut h, &ShellEvent::SessionReset);
    assert!(!has(&h, "new update"));
    assert!(has(&h, "Kept on the Yours tab."));
    click(&mut h, "Agent");
    assert!(!has(&h, "Written by the agent."));
    assert!(has(&h, "Open a local file to preview it here"));

    // Shown when it is dropped: the view goes back to yours.
    agent(&mut h, "/tmp/agent.md");
    event(&mut h, &ShellEvent::SessionReset);
    assert!(has(&h, "Kept on the Yours tab."));
}

#[test]
fn reopening_shows_yours_with_a_file_else_the_agents() {
    let mut h = harness();
    h.state_mut().drawn = false;
    h.run_steps(3);
    agent(&mut h, "/tmp/agent.md");
    h.state_mut().drawn = true;
    h.run_steps(3);
    assert!(has(&h, "Written by the agent."));

    open(&mut h, "/tmp/mine.md");
    click(&mut h, "Agent");
    h.state_mut().drawn = false;
    h.run_steps(3);
    h.state_mut().drawn = true;
    h.run_steps(3);
    assert!(has(&h, "Kept on the Yours tab."));
}
