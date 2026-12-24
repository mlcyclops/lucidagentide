// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Appearance cards: Theme, Chat background, Chat scrolling, Working status.
//! Fixture replies follow the real routes: `/api/settings` (`desktop/dev.ts:6049`, `settingsData`
//! at `desktop/dev.ts:252`) and `/api/chat-bg` (`desktop/dev.ts:4144`, shape from
//! `desktop/chat_bg.ts` `ChatBg`).

#[path = "settings_support.rs"]
mod support;

use egui::Vec2;
use egui::accesskit::Role;
use egui::accesskit::Toggled;
use egui_kittest::kittest::{NodeT, Queryable};
use lucid_ui::areas::Method;
use lucid_ui_kit::theme::{Palette, lucid_dark, lucid_light};
use support::{FakeEngine, NARROW, WIDE, evidence_card, fixture, harness, panel, show_card};

/// 2026-12-21 (Christmas is live), as a day number; the Theme card reads it as today.
const DEC_21_2026: i64 = 20_808;

fn set_today(h: &mut egui_kittest::Harness<'_, support::St>, day: i64) {
    h.ctx
        .data_mut(|d| d.insert_temp(egui::Id::unique("lucid.settings.today"), day));
    h.run();
}

fn engine() -> FakeEngine {
    FakeEngine::default()
        .get("/api/settings", &fixture("appear1/settings.json"))
        .post("/api/settings", &fixture("appear1/settings.json"))
        .get("/api/chat-bg", &fixture("appear1/chat-bg.json"))
        .post("/api/chat-bg", &fixture("appear1/chat-bg-empty.json"))
        // desktop/dev.ts:7065 (/api/ui/prefs): GET and POST both answer {prefs}.
        .get("/api/ui/prefs", &fixture("appear1/ui-prefs-empty.json"))
        .post("/api/ui/prefs", &fixture("appear1/ui-prefs-empty.json"))
}

fn open(
    p: &'static Palette,
    size: Vec2,
    sec: &'static str,
    e: FakeEngine,
) -> egui_kittest::Harness<'static, support::St> {
    let mut h = harness(p, size, e, |a| {
        if size == NARROW {
            panel(a);
        }
        show_card(a, "appearance", sec);
    });
    set_today(&mut h, DEC_21_2026);
    h
}

fn body(h: &egui_kittest::Harness<'_, support::St>, path: &str) -> Vec<String> {
    h.state()
        .engine
        .calls_to(path)
        .into_iter()
        .filter(|c| c.method == Method::Post)
        .filter_map(|c| c.body)
        .collect()
}

#[test]
fn theme_tiles_show_registry_and_pick_saves() {
    let mut h = open(lucid_dark(), WIDE, "theme", engine());
    assert!(h.query_by_label("Match system").is_some());
    for t in lucid_ui_kit::theme::THEMES.iter().filter(|t| !t.special) {
        assert!(h.query_by_label(t.label).is_some(), "{} tile", t.label);
    }
    h.get_by_label("Lucid Light").click();
    h.run();
    assert_eq!(body(&h, "/api/settings"), [r#"{"theme":"lucid-light"}"#]);
    // The pick switches the window, not only the tile.
    assert_eq!(
        h.state().requests.take_theme().as_deref(),
        Some("lucid-light")
    );
    assert_eq!(
        h.get_by_label("Lucid Light").accesskit_node().toggled(),
        Some(Toggled::True)
    );
    h.get_by_label("Match system").click();
    h.run();
    assert_eq!(
        body(&h, "/api/settings").last().map(String::as_str),
        Some(r#"{"theme":"system"}"#)
    );
}

#[test]
fn theme_load_failure_is_shown() {
    let e = FakeEngine::default().fail(Method::Get, "/api/settings", "boom");
    let h = open(lucid_dark(), WIDE, "theme", e);
    assert!(
        h.query_by_label_contains("Could not load this card.")
            .is_some()
    );
}

#[test]
fn chat_bg_mode_and_remove_post_patches() {
    let mut h = open(lucid_dark(), WIDE, "appearance", engine());
    assert!(h.query_by_label("image set").is_some());
    h.get_by_role_and_label(Role::ComboBox, "Display").click();
    h.run();
    h.get_by_label("Flashlight - reveal on hover").click();
    h.run();
    assert_eq!(body(&h, "/api/chat-bg"), [r#"{"mode":"flashlight"}"#]);
    // The reply (no image, mode off) is what the card shows next.
    assert!(h.query_by_label("no image").is_some());
    assert!(h.query_by_label("Remove").is_none());
}

#[test]
fn chat_bg_remove_and_refused_save_toasts() {
    let e = engine().post("/api/chat-bg", &fixture("appear1/chat-bg-refused.json"));
    let mut h = open(lucid_dark(), WIDE, "appearance", e);
    h.get_by_label("Remove").click();
    h.run();
    assert_eq!(body(&h, "/api/chat-bg"), [r#"{"image":"","mode":"off"}"#]);
    let toasts = h.state().requests.take_toasts();
    assert_eq!(toasts.len(), 1);
    assert_eq!(toasts[0].title, "Couldn't update background");
    // Refused: the old value stays.
    assert!(h.query_by_label("image set").is_some());
}

#[test]
fn chat_bg_refused_mode_change_goes_back_to_the_saved_mode() {
    let e = engine().post("/api/chat-bg", &fixture("appear1/chat-bg-refused.json"));
    let mut h = open(lucid_dark(), WIDE, "appearance", e);
    h.get_by_role_and_label(Role::ComboBox, "Display").click();
    h.run();
    h.get_by_label("Flashlight - reveal on hover").click();
    h.run();
    assert_eq!(body(&h, "/api/chat-bg"), [r#"{"mode":"flashlight"}"#]);
    assert_eq!(h.state().requests.take_toasts().len(), 1);
    // The engine kept ambient, so the select shows ambient again.
    assert_eq!(
        h.get_by_role_and_label(Role::ComboBox, "Display")
            .accesskit_node()
            .value()
            .as_deref(),
        Some("Ambient - faint 25% wash")
    );
}

#[test]
fn chat_bg_empty_has_no_remove() {
    let e = FakeEngine::default().get("/api/chat-bg", &fixture("appear1/chat-bg-empty.json"));
    let h = open(lucid_dark(), WIDE, "appearance", e);
    assert!(h.query_by_label("no image").is_some());
    assert!(h.query_by_label("Remove").is_none());
    assert!(h.query_by_label("Choose image…").is_some());
}

#[test]
fn chat_scroll_select_switches() {
    let mut h = open(lucid_dark(), WIDE, "chatScroll", engine());
    h.get_by_role_and_label(Role::ComboBox, "Switching agents")
        .click();
    h.run();
    h.get_by_label("Return to where I left off").click();
    h.run();
    assert_eq!(
        h.get_by_role_and_label(Role::ComboBox, "Switching agents")
            .value()
            .as_deref(),
        Some("Return to where I left off")
    );
}

#[test]
fn working_status_defaults_and_toggles() {
    let mut h = open(lucid_dark(), WIDE, "workingStatus", engine());
    let eta = "Show a time estimate (experimental)";
    let ring = "Show a progress ring";
    assert_eq!(
        h.get_by_label(eta).accesskit_node().toggled(),
        Some(Toggled::False)
    );
    assert_eq!(
        h.get_by_label(ring).accesskit_node().toggled(),
        Some(Toggled::True)
    );
    h.get_by_label(eta).click();
    h.get_by_label(ring).click();
    h.run();
    assert_eq!(
        h.get_by_label(eta).accesskit_node().toggled(),
        Some(Toggled::True)
    );
    assert_eq!(
        h.get_by_label(ring).accesskit_node().toggled(),
        Some(Toggled::False)
    );
    h.get_by_role_and_label(Role::ComboBox, "While the agent works")
        .click();
    h.run();
    h.get_by_label("Full detail: progress, liveness, folder queue")
        .click();
    h.run();
    assert_eq!(
        h.get_by_role_and_label(Role::ComboBox, "While the agent works")
            .value()
            .as_deref(),
        Some("Full detail: progress, liveness, folder queue")
    );
}

#[test]
fn special_themes_status_pin_and_theme_pick_turns_off() {
    let mut h = open(lucid_dark(), WIDE, "theme", engine());
    let today = "Today: Christmas (Dec 1 - 26). Turn this on to switch to it.";
    assert!(h.query_by_label(today).is_some());
    let auto = "Change with U.S. holidays and events";
    h.get_by_label(auto).scroll_to_me();
    h.run();
    h.get_by_label(auto).click();
    h.run();
    assert!(h.query_by_label("Today: Christmas (Dec 1 - 26)").is_some());
    h.get_by_label("Choose a special theme").click();
    h.run();
    h.get_by_label("Halloween").scroll_to_me();
    h.run();
    h.get_by_label("Halloween").click();
    h.run();
    assert!(
        h.query_by_label("Thanksgiving").is_none(),
        "menu folds after a pick"
    );
    h.get_by_label("Lucid Light").scroll_to_me();
    h.run();
    h.get_by_label("Lucid Light").click();
    h.run();
    let toasts = h.state().requests.take_toasts();
    assert_eq!(toasts.len(), 1);
    assert_eq!(toasts[0].title, "Halloween theme turned off");
    // Christmas is live, so the calendar switch went off too (seasonPrefsAfterThemePick).
    assert!(h.query_by_label(today).is_some());
    assert_eq!(
        body(&h, "/api/ui/prefs"),
        [
            r#"{"key":"lucid.season.auto","value":"1"}"#,
            r#"{"key":"lucid.season.pick","value":"halloween"}"#,
            r#"{"key":"lucid.season.auto","value":null}"#,
            r#"{"key":"lucid.season.pick","value":null}"#,
        ]
    );
}

#[test]
fn special_themes_listbox_keys_and_backdrop_selects() {
    let mut h = open(lucid_dark(), WIDE, "theme", engine());
    h.get_by_label("Choose a special theme").scroll_to_me();
    h.run();
    h.get_by_label("Choose a special theme").click();
    h.run();
    assert!(h.get_by_label("None").is_focused());
    assert!(h.query_by_label("Christmas").is_some());
    h.key_press(egui::Key::ArrowDown);
    h.run();
    assert!(h.get_by_label("New Year's").is_focused());
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(h.query_by_label("Christmas").is_none());
    h.get_by_role_and_label(Role::ComboBox, "Backdrop")
        .scroll_to_me();
    h.run();
    h.get_by_role_and_label(Role::ComboBox, "Backdrop").click();
    h.run();
    h.get_by_label("Snowy night").scroll_to_me();
    h.run();
    h.get_by_label("Snowy night").click();
    h.run();
    assert_eq!(
        h.get_by_role_and_label(Role::ComboBox, "Backdrop")
            .value()
            .as_deref(),
        Some("Snowy night")
    );
    h.get_by_role_and_label(Role::ComboBox, "Show it").click();
    h.run();
    h.get_by_label("Behind every chat").click();
    h.run();
    assert_eq!(
        h.get_by_role_and_label(Role::ComboBox, "Show it")
            .value()
            .as_deref(),
        Some("Behind every chat")
    );
    assert_eq!(
        body(&h, "/api/ui/prefs"),
        [
            r#"{"key":"lucid.season.scene","value":"snow"}"#,
            r#"{"key":"lucid.season.where","value":"everywhere"}"#,
        ]
    );
}

#[test]
fn special_themes_read_engine_kept_prefs() {
    let e = engine().get("/api/ui/prefs", &fixture("appear1/ui-prefs-season.json"));
    let mut h = open(lucid_dark(), WIDE, "theme", e);
    let auto = "Change with U.S. holidays and events";
    h.get_by_label(auto).scroll_to_me();
    h.run();
    assert_eq!(
        h.get_by_label(auto).accesskit_node().toggled(),
        Some(Toggled::True)
    );
    assert!(h.query_by_label("Today: Christmas (Dec 1 - 26)").is_some());
    assert_eq!(
        h.get_by_role_and_label(Role::ComboBox, "Backdrop")
            .value()
            .as_deref(),
        Some("Snowy night")
    );
    assert_eq!(
        h.get_by_role_and_label(Role::ComboBox, "Show it")
            .value()
            .as_deref(),
        Some("Behind every chat")
    );
    // Back to the default place is a removal.
    h.get_by_role_and_label(Role::ComboBox, "Show it").click();
    h.run();
    h.get_by_label("On the LUCID Agent stage").click();
    h.run();
    assert_eq!(
        body(&h, "/api/ui/prefs"),
        [r#"{"key":"lucid.season.where","value":null}"#]
    );
}

fn snap(row: &str, sec: &'static str, name: &str, p: &'static Palette, size: Vec2) {
    let pn = if p.dark { "dark" } else { "light" };
    let sn = if size == WIDE { "wide" } else { "narrow" };
    let title = match sec {
        "theme" => "Theme",
        "appearance" => "Chat background",
        "chatScroll" => "Chat scrolling",
        _ => "Working status",
    };
    let mut h = open(p, size, sec, engine());
    evidence_card(
        &mut h,
        title,
        &format!("{row}-{name}-lucid-{pn}-{sn}-after"),
    );
}

macro_rules! snaps {
    ($($t:ident: $row:literal, $sec:literal, $name:literal, $p:ident, $size:ident;)*) => {
        $(#[test] fn $t() { snap($row, $sec, $name, $p(), $size); })*
    };
}

snaps! {
    snap_theme_dark_wide: "SETTINGS-358", "theme", "theme", lucid_dark, WIDE;
    snap_theme_light_wide: "SETTINGS-358", "theme", "theme", lucid_light, WIDE;
    snap_theme_dark_narrow: "SETTINGS-358", "theme", "theme", lucid_dark, NARROW;
    snap_theme_light_narrow: "SETTINGS-358", "theme", "theme", lucid_light, NARROW;
    snap_bg_dark_wide: "SETTINGS-364", "appearance", "chat-background", lucid_dark, WIDE;
    snap_bg_light_wide: "SETTINGS-364", "appearance", "chat-background", lucid_light, WIDE;
    snap_bg_dark_narrow: "SETTINGS-364", "appearance", "chat-background", lucid_dark, NARROW;
    snap_bg_light_narrow: "SETTINGS-364", "appearance", "chat-background", lucid_light, NARROW;
    snap_scroll_dark_wide: "SETTINGS-366", "chatScroll", "chat-scroll", lucid_dark, WIDE;
    snap_scroll_light_wide: "SETTINGS-366", "chatScroll", "chat-scroll", lucid_light, WIDE;
    snap_scroll_dark_narrow: "SETTINGS-366", "chatScroll", "chat-scroll", lucid_dark, NARROW;
    snap_scroll_light_narrow: "SETTINGS-366", "chatScroll", "chat-scroll", lucid_light, NARROW;
    snap_status_dark_wide: "SETTINGS-367", "workingStatus", "working-status", lucid_dark, WIDE;
    snap_status_light_wide: "SETTINGS-367", "workingStatus", "working-status", lucid_light, WIDE;
    snap_status_dark_narrow: "SETTINGS-367", "workingStatus", "working-status", lucid_dark, NARROW;
    snap_status_light_narrow: "SETTINGS-367", "workingStatus", "working-status", lucid_light, NARROW;
}

/// The Special themes block scrolled into view with its listbox open.
fn snap_seasons(p: &'static Palette, size: Vec2) {
    let pn = if p.dark { "dark" } else { "light" };
    let sn = if size == WIDE { "wide" } else { "narrow" };
    let mut h = open(p, size, "theme", engine());
    h.get_by_label("Choose a special theme").scroll_to_me();
    h.run();
    h.get_by_label("Choose a special theme").click();
    h.run();
    h.get_by_label("Christmas").scroll_to_me();
    h.run();
    evidence_card(
        &mut h,
        "Theme",
        &format!("SETTINGS-360-special-themes-lucid-{pn}-{sn}-after"),
    );
}

#[test]
fn snap_seasons_dark_wide() {
    snap_seasons(lucid_dark(), WIDE);
}

#[test]
fn snap_seasons_light_narrow() {
    snap_seasons(lucid_light(), NARROW);
}
