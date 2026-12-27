// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The choices the original keeps in localStorage are there after the app starts again.

#[path = "settings_support.rs"]
mod support;

use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use lucid_ui::areas::settings::SettingsArea;
use lucid_ui::areas::settings::nav::SettingsLayout;
use lucid_ui::areas::{MemPrefs, UiPrefs};
use lucid_ui_kit::theme::lucid_dark;
use support::{FakeEngine, St, WIDE, fixture, harness_kept, show_card};

type H = Harness<'static, St>;

fn engine() -> FakeEngine {
    let f = |n: &str| fixture(n);
    FakeEngine::default()
        .get("/api/ui/prefs", &f("appear2/ui-prefs.json"))
        .get("/api/settings", &f("appear2/settings.json"))
        .get("/api/model/chosen", &f("appear2/model-empty.json"))
        .get("/api/model/last", &f("appear2/model-chosen.json"))
        .get("/api/config", &f("appear2/config.json"))
        .post("/api/trivia/reseed", &f("appear2/reseed-ok.json"))
}

/// A run of the app over the preferences `prefs`, with `setup` done before the first frame.
fn run(prefs: MemPrefs, setup: impl FnOnce(&mut SettingsArea)) -> H {
    let size = egui::vec2(WIDE.x, 1600.0);
    let mut h = harness_kept(lucid_dark(), size, engine(), 0.25, prefs, setup);
    h.run_steps(4);
    h
}

/// The same app started again: only the preferences are left.
fn again(h: &H, setup: impl FnOnce(&mut SettingsArea)) -> H {
    run(MemPrefs::from_entries(h.state().prefs.entries()), setup)
}

fn press(h: &mut H, role: Role, label: &str) {
    h.get_by_role_and_label(role, label).scroll_to_me();
    h.run_steps(4);
    h.get_by_role_and_label(role, label).click();
    h.run_steps(4);
}

fn pick(h: &mut H, combo: &str, option: &str) {
    press(h, Role::ComboBox, combo);
    h.get_by_label(option).click();
    h.run_steps(4);
}

fn value(h: &H, combo: &str) -> String {
    let node = h.get_by_role_and_label(Role::ComboBox, combo);
    node.value().unwrap_or_default()
}

fn on(h: &H, role: Role, label: &str) -> bool {
    let node = h.get_by_role_and_label(role, label);
    node.accesskit_node().toggled() == Some(Toggled::True)
}

fn card(sec: &'static str) -> impl Fn(&mut SettingsArea) {
    move |a| show_card(a, "appearance", sec)
}

const SCROLL: &str = "Switching agents";
const DETAIL: &str = "While the agent works";
const ETA: &str = "Show a time estimate (experimental)";
const RING: &str = "Show a progress ring";
const SHOW: &str = "Show floating Agents";
const AUTO: &str = "Suggest ideas after each turn";
const MASCOT: &str = "Show the Lucid mascot";
const TRIVIA: &str = "Show the Trivia Wire";

#[test]
fn chat_scrolling_and_working_status_are_kept() {
    let mut h = run(MemPrefs::default(), card("chatScroll"));
    pick(&mut h, SCROLL, "Return to where I left off");
    let h = again(&h, card("chatScroll"));
    assert_eq!(value(&h, SCROLL), "Return to where I left off");

    let mut h = run(MemPrefs::default(), card("workingStatus"));
    pick(
        &mut h,
        DETAIL,
        "Full detail: progress, liveness, folder queue",
    );
    press(&mut h, Role::CheckBox, ETA);
    press(&mut h, Role::CheckBox, RING);
    let h = again(&h, card("workingStatus"));
    assert_eq!(
        value(&h, DETAIL),
        "Full detail: progress, liveness, folder queue"
    );
    assert!(on(&h, Role::CheckBox, ETA) && !on(&h, Role::CheckBox, RING));
}

#[test]
fn floating_agents_and_the_mascot_are_kept() {
    let mut h = run(MemPrefs::default(), card("floatingAgents"));
    press(&mut h, Role::CheckBox, SHOW);
    let h = again(&h, card("floatingAgents"));
    assert!(!on(&h, Role::CheckBox, SHOW) && on(&h, Role::CheckBox, AUTO));

    let mut h = run(MemPrefs::default(), card("miniLucid"));
    press(&mut h, Role::CheckBox, MASCOT);
    press(&mut h, Role::RadioButton, "Always");
    press(&mut h, Role::RadioButton, "Large (classic)");
    let h = again(&h, card("miniLucid"));
    assert!(!on(&h, Role::CheckBox, MASCOT));
    assert!(on(&h, Role::RadioButton, "Always"));
    assert!(on(&h, Role::RadioButton, "Large (classic)"));
}

#[test]
fn the_trivia_switch_sources_and_pack_are_kept() {
    let mut h = run(MemPrefs::default(), card("trivia"));
    press(&mut h, Role::CheckBox, TRIVIA);
    press(&mut h, Role::CheckBox, "Knowledge Graph");
    press(&mut h, Role::Button, "Recycle trivia");
    let pack = "Using a generated security pack (8 questions)";
    assert!(h.query_by_label_contains(pack).is_some());
    let mut h = again(&h, card("trivia"));
    assert!(on(&h, Role::CheckBox, TRIVIA));
    assert!(on(&h, Role::CheckBox, "Knowledge Graph"));
    assert!(!on(&h, Role::CheckBox, "Code graph"));
    assert!(h.query_by_label_contains(pack).is_some());
    press(&mut h, Role::Button, "Use built-in");
    let h = again(&h, card("trivia"));
    assert!(h.query_by_label_contains(pack).is_none());
}

#[test]
fn the_settings_layout_and_the_last_category_are_kept() {
    let mut h = run(MemPrefs::default(), |_| {});
    assert_eq!(h.state().prefs.entries().len(), 0, "nothing was chosen");
    press(&mut h, Role::Button, "Show settings as a side panel");
    h.query_all_by_label("Security & secrets")
        .next()
        .expect("the category")
        .click();
    h.run_steps(4);
    let h = again(&h, |_| {});
    assert_eq!(h.state().area.layout(), SettingsLayout::Panel);
    assert_eq!(h.state().area.category(), "security");
    // A deep link picks its own category over the kept one.
    let prefs = MemPrefs::from_entries(h.state().prefs.entries());
    let h = run(prefs, |_| {});
    assert_eq!(h.state().area.category(), "security");
    let kept = h.state().prefs.get("lucid.settings.category");
    assert_eq!(kept.as_deref(), Some("security"));
}
