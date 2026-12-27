// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Notifications, Mini Lucid, Floating Agents, Trivia Wire and Developer cards, driven with
//! real input against fixture replies. Fixture shapes: `/api/ui/prefs` from `desktop/dev.ts:7065`,
//! `/api/dev` from `desktop/dev.ts:3456`, `/api/build-info` from `desktop/dev.ts:4934`,
//! `/api/settings` from `desktop/dev.ts:6049` (`settingsData`, `desktop/dev.ts:252`),
//! `/api/model/chosen` and `/api/model/last` from `desktop/dev.ts:6423,6434`, `/api/trivia/reseed`
//! from `desktop/dev.ts:6446` (`seedTrivia`, `desktop/trivia_seed.ts:151`).

#[path = "settings_support.rs"]
mod support;

use egui::Vec2;
use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use lucid_ui::areas::settings::SettingsArea;
use lucid_ui::areas::{Method, Requests};
use lucid_ui_kit::theme::{Palette, lucid_dark, lucid_light};
use serde_json::Value;
use support::{FakeEngine, NARROW, St, WIDE, evidence_card, fixture, harness, panel, show_card};

fn engine() -> FakeEngine {
    FakeEngine::default()
        .get("/api/ui/prefs", &fixture("appear2/ui-prefs.json"))
        .post("/api/ui/prefs", &fixture("appear2/ui-prefs.json"))
        .get("/api/dev", &fixture("appear2/dev-off.json"))
        .get("/api/build-info", &fixture("appear2/build-info.json"))
        .get("/api/settings", &fixture("appear2/settings.json"))
        .get("/api/model/chosen", &fixture("appear2/model-empty.json"))
        .get("/api/model/last", &fixture("appear2/model-empty.json"))
        .get("/api/config", &fixture("appear2/config.json"))
}

fn open(cat: &'static str, sec: &'static str) -> impl FnOnce(&mut SettingsArea) {
    move |a| show_card(a, cat, sec)
}

fn checked(h: &Harness<'_, St>, label: &str) -> bool {
    h.get_by_role_and_label(Role::CheckBox, label)
        .accesskit_node()
        .toggled()
        == Some(Toggled::True)
}

fn body(h: &Harness<'_, St>, path: &str, i: usize) -> Value {
    let calls: Vec<_> = h
        .state()
        .engine
        .calls_to(path)
        .into_iter()
        .filter(|c| c.method == Method::Post)
        .collect();
    let c = calls
        .get(i)
        .unwrap_or_else(|| panic!("no call {i} to {path}"));
    serde_json::from_str(c.body.as_deref().unwrap_or("")).expect("json body")
}

fn toasts(r: &Requests) -> Vec<String> {
    r.take_toasts().into_iter().map(|t| t.title).collect()
}

/// Four evidence shots, deep-linked to the card (`openSettingsTo`) and audited on that card: dark and light, wide window and narrow side panel.
fn shots(first: &str, card: &str, title: &str, sec: &'static str, act: fn(&mut Harness<'_, St>)) {
    let cases: [(&'static Palette, &str, Vec2, &str, bool); 4] = [
        (lucid_dark(), "dark", WIDE, "wide", false),
        (lucid_light(), "light", WIDE, "wide", false),
        (lucid_dark(), "dark", NARROW, "narrow", true),
        (lucid_light(), "light", NARROW, "narrow", true),
    ];
    let mut all = egui_kittest::SnapshotResults::new();
    for (pal, theme, size, width, side) in cases {
        let mut h = harness(pal, size, engine(), |a| {
            if side {
                panel(a);
            }
            a.open_to(sec);
        });
        h.run();
        act(&mut h);
        h.state_mut().area.open_to(sec); // a click can move the card; land on it again
        h.run();
        evidence_card(
            &mut h,
            title,
            &format!("{first}-{card}-lucid-{theme}-{width}-after"),
        );
        all.extend_harness(&mut h);
    }
    all.unwrap();
}

#[test]
fn evidence_notifications() {
    shots(
        "APPB-145",
        "notifications",
        "Notifications",
        "notifications",
        |_| {},
    );
}

#[test]
fn evidence_mini_lucid() {
    shots("APPB-146", "mini-lucid", "Mini Lucid", "miniLucid", |_| {});
}

#[test]
fn evidence_floating_agents() {
    shots(
        "SETTINGS-379",
        "floating-agents",
        "Floating Agents",
        "floatingAgents",
        |_| {},
    );
}

#[test]
fn evidence_trivia() {
    shots("SETTINGS-381", "trivia", "Trivia Wire", "trivia", |h| {
        h.get_by_role_and_label(Role::CheckBox, "Show the Trivia Wire")
            .click();
    });
}

#[test]
fn evidence_developer() {
    shots(
        "SETTINGS-386",
        "developer",
        "Developer",
        "developer",
        |_| {},
    );
}

#[test]
fn notifications_read_the_engine_pref_and_save_each_flip() {
    let mut h = harness(
        lucid_dark(),
        WIDE,
        engine(),
        open("appearance", "notifications"),
    );
    assert!(checked(&h, "Show system notifications"));
    assert!(
        !checked(&h, "Likely stuck"),
        "stored kinds win over defaults"
    );
    assert!(checked(&h, "Finished"));
    h.get_by_role_and_label(Role::CheckBox, "Play a sound")
        .click();
    h.run();
    let b = body(&h, "/api/ui/prefs", 0);
    assert_eq!(b["key"], "lucid.attention.v1");
    let v: Value = serde_json::from_str(b["value"].as_str().expect("string value")).expect("json");
    assert_eq!(v["sound"], true);
    assert_eq!(v["kinds"]["stuck"], false);
    assert_eq!(v["kinds"]["needs-approval"], true);

    // Off disables the per-kind switches (the original's `disabled`).
    h.get_by_role_and_label(Role::CheckBox, "Show system notifications")
        .click();
    h.run();
    let v: Value = serde_json::from_str(body(&h, "/api/ui/prefs", 1)["value"].as_str().expect("s"))
        .expect("json");
    assert_eq!(v["enabled"], false);
    assert!(
        h.get_by_role_and_label(Role::CheckBox, "Finished")
            .accesskit_node()
            .is_disabled()
    );
}

#[test]
fn notifications_default_when_nothing_is_stored() {
    let e = engine().get("/api/ui/prefs", &fixture("appear2/ui-prefs-empty.json"));
    let h = harness(lucid_dark(), WIDE, e, open("appearance", "notifications"));
    assert!(checked(&h, "Show system notifications"));
    assert!(!checked(&h, "Play a sound"));
    assert!(checked(&h, "Likely stuck"));
}

#[test]
fn notifications_show_a_failed_read() {
    let e = engine().fail(Method::Get, "/api/ui/prefs", "boom");
    let h = harness(lucid_dark(), WIDE, e, open("appearance", "notifications"));
    assert!(
        h.query_by_label_contains("Could not load this card.")
            .is_some()
    );
    assert!(h.query_by_label("Show system notifications").is_none());
}

#[test]
fn mini_lucid_presence_size_and_engine_kept_suggestions() {
    let mut h = harness(
        lucid_dark(),
        WIDE,
        engine(),
        open("appearance", "miniLucid"),
    );
    let radio = |h: &Harness<'_, St>, l: &str| {
        h.get_by_role_and_label(Role::RadioButton, l)
            .accesskit_node()
            .toggled()
            == Some(Toggled::True)
    };
    assert!(radio(&h, "Off"), "untouched install is off");
    assert!(radio(&h, "Small"));
    h.get_by_role_and_label(Role::RadioButton, "Always").click();
    h.run();
    h.get_by_role_and_label(Role::RadioButton, "Large (classic)")
        .scroll_to_me();
    h.run();
    h.get_by_role_and_label(Role::RadioButton, "Large (classic)")
        .click();
    h.run();
    assert!(radio(&h, "Always") && !radio(&h, "Off"));
    assert!(radio(&h, "Large (classic)"));

    // Stored "0" reads as off; turning it on removes the key (value null).
    assert!(!checked(&h, "Lucid may suggest things"));
    h.get_by_role_and_label(Role::CheckBox, "Lucid may suggest things")
        .scroll_to_me();
    h.run();
    h.get_by_role_and_label(Role::CheckBox, "Lucid may suggest things")
        .click();
    h.run();
    let b = body(&h, "/api/ui/prefs", 0);
    assert_eq!(b["key"], "lucid.suggest.enabled");
    assert_eq!(b["value"], Value::Null);
    h.get_by_role_and_label(Role::CheckBox, "Lucid may suggest things")
        .click();
    h.run();
    assert_eq!(body(&h, "/api/ui/prefs", 1)["value"], "0");
}

#[test]
fn floating_agents_default_on_and_flip() {
    let mut h = harness(
        lucid_dark(),
        WIDE,
        engine(),
        open("appearance", "floatingAgents"),
    );
    assert!(checked(&h, "Show floating Agents"));
    assert!(checked(&h, "Suggest ideas after each turn"));
    h.get_by_role_and_label(Role::CheckBox, "Suggest ideas after each turn")
        .click();
    h.run();
    assert!(!checked(&h, "Suggest ideas after each turn"));
    assert!(checked(&h, "Show floating Agents"));
}

#[test]
fn trivia_toggle_toasts_and_shows_sources_and_role_pack() {
    // No model anywhere: no session model option, no sticky pick, no last model.
    let e = engine().get("/api/config", r#"{"ok":true,"data":[]}"#);
    let mut h = harness(lucid_dark(), WIDE, e, open("appearance", "trivia"));
    assert!(!checked(&h, "Show the Trivia Wire"), "default off");
    assert!(
        h.query_by_label_contains("the ticker stays hidden")
            .is_some()
    );
    assert!(h.query_by_label("Knowledge Graph").is_none());

    h.get_by_role_and_label(Role::CheckBox, "Show the Trivia Wire")
        .click();
    h.run();
    assert_eq!(toasts(&h.state().requests), ["Trivia Wire on"]);
    assert!(
        h.query_by_label_contains("Using the built-in security pack")
            .is_some()
    );
    let recycle = h.get_by_role_and_label(Role::Button, "Recycle trivia");
    assert!(recycle.accesskit_node().is_disabled(), "no model selected");
    h.get_by_role_and_label(Role::CheckBox, "Knowledge Graph")
        .click();
    h.run();
    assert!(checked(&h, "Knowledge Graph"));
    assert!(!checked(&h, "Code graph"));

    h.get_by_role_and_label(Role::CheckBox, "Show the Trivia Wire")
        .click();
    h.run();
    assert_eq!(toasts(&h.state().requests), ["Trivia Wire off"]);
    assert_eq!(
        h.state().engine.calls_to("/api/trivia/reseed"),
        [],
        "no model: no re-seed"
    );
}

#[test]
fn developer_mode_posts_rereads_and_toasts() {
    let mut h = harness(lucid_dark(), WIDE, engine(), open("developer", "developer"));
    assert!(!checked(&h, "Developer mode"));
    assert!(
        h.query_by_label_contains("/home/user/.config/LUCID/Crashpad")
            .is_some()
    );

    h.state_mut().engine.routes.push((
        Method::Get,
        "/api/dev".to_owned(),
        Ok(fixture("appear2/dev-on.json")),
    ));
    h.state_mut().engine.routes.push((
        Method::Post,
        "/api/dev".to_owned(),
        Ok(fixture("appear2/dev-post.json")),
    ));
    h.get_by_role_and_label(Role::CheckBox, "Developer mode")
        .click();
    h.run();
    assert_eq!(body(&h, "/api/dev", 0)["enabled"], true);
    assert_eq!(toasts(&h.state().requests), ["Developer mode on"]);
    assert!(checked(&h, "Developer mode"), "re-read from the engine");
}

#[test]
fn developer_post_failure_warns_and_keeps_state() {
    let e = engine().fail(Method::Post, "/api/dev", "engine down");
    let mut h = harness(lucid_dark(), WIDE, e, open("developer", "developer"));
    h.get_by_role_and_label(Role::CheckBox, "Developer mode")
        .click();
    h.run();
    assert_eq!(
        toasts(&h.state().requests),
        ["Could not change developer mode"]
    );
    assert!(!checked(&h, "Developer mode"));
}

#[test]
fn developer_without_a_dump_dir_has_no_crash_note() {
    let e = engine().get(
        "/api/build-info",
        r#"{"ok":true,"data":{"creatorBuild":false,"features":{},"crashDumpDir":""}}"#,
    );
    let h = harness(lucid_dark(), WIDE, e, open("developer", "developer"));
    assert!(h.query_by_label_contains("Crash dumps are kept").is_none());
}

/// Trivia on, with the last-used model standing in for the picker's.
fn trivia_on(e: FakeEngine) -> Harness<'static, St> {
    let e = e.get("/api/model/last", &fixture("appear2/model-chosen.json"));
    let mut h = harness(lucid_dark(), WIDE, e, open("appearance", "trivia"));
    h.get_by_role_and_label(Role::CheckBox, "Show the Trivia Wire")
        .click();
    h.run();
    toasts(&h.state().requests);
    h
}

fn recycle(h: &mut Harness<'_, St>) {
    let b = h.get_by_role_and_label(Role::Button, "Recycle trivia");
    assert!(!b.accesskit_node().is_disabled(), "a model is known");
    b.scroll_to_me();
    h.run();
    h.get_by_role_and_label(Role::Button, "Recycle trivia")
        .click();
    h.run();
}

#[test]
fn trivia_recycle_adopts_a_valid_pack_and_use_built_in_clears_it() {
    let e = engine().post("/api/trivia/reseed", &fixture("appear2/reseed-ok.json"));
    let mut h = trivia_on(e);
    h.get_by_role_and_label(Role::CheckBox, "Knowledge Graph")
        .click();
    h.run();
    recycle(&mut h);
    let b = body(&h, "/api/trivia/reseed", 0);
    // The model in use now (config `currentValue`), not the sticky pick `claude-sonnet`.
    assert_eq!(b["model"], "asksage-openai/gpt-6");
    assert_eq!(b["role"], "security");
    assert_eq!(b["sources"]["kg"], true);
    assert_eq!(b["sources"]["sessions"], false);
    let t = h.state().requests.take_toasts();
    assert_eq!(t.len(), 1);
    assert_eq!(t[0].title, "Fresh trivia ready");
    assert_eq!(
        t[0].desc,
        "8 questions generated for your security role from kg."
    );
    assert!(
        h.query_by_label_contains("Using a generated security pack (8 questions)")
            .is_some()
    );
    h.get_by_role_and_label(Role::Button, "Use built-in")
        .click();
    h.run();
    assert_eq!(toasts(&h.state().requests), ["Back to the built-in pack"]);
    assert!(
        h.query_by_label_contains("Using the built-in security pack")
            .is_some()
    );
}

#[test]
fn trivia_recycle_keeps_the_pack_when_blocked_or_short() {
    let e = engine().post(
        "/api/trivia/reseed",
        &fixture("appear2/reseed-blocked.json"),
    );
    let mut h = trivia_on(e);
    recycle(&mut h);
    assert_eq!(toasts(&h.state().requests), ["Re-seed blocked"]);

    h.state_mut().engine.routes.push((
        Method::Post,
        "/api/trivia/reseed".to_owned(),
        Ok(fixture("appear2/reseed-few.json")),
    ));
    recycle(&mut h);
    let t = h.state().requests.take_toasts();
    assert_eq!(t[0].title, "Kept the current pack");
    assert_eq!(
        t[0].desc,
        "generation produced too few valid questions - keeping your current pack."
    );
    assert!(
        h.query_by_label_contains("Using the built-in security pack")
            .is_some()
    );

    let failing = engine().fail(Method::Post, "/api/trivia/reseed", "down");
    let mut h = trivia_on(failing);
    recycle(&mut h);
    let t = h.state().requests.take_toasts();
    assert_eq!(t[0].title, "Kept the current pack");
    assert_eq!(
        t[0].desc,
        "The model didn't return enough usable questions - keeping your current pack."
    );
}

#[test]
fn trivia_chosen_model_wins_over_last() {
    // Before the session's model option is known, the sticky pick wins over the last model.
    let e = engine().get("/api/config", r#"{"ok":true,"data":[]}"#);
    let e = e.get("/api/model/chosen", r#"{"ok":true,"data":"gpt-picked"}"#);
    let e = e.post("/api/trivia/reseed", &fixture("appear2/reseed-few.json"));
    let mut h = trivia_on(e);
    recycle(&mut h);
    assert_eq!(body(&h, "/api/trivia/reseed", 0)["model"], "gpt-picked");
}

#[test]
fn developer_mode_shows_the_post_reply_before_the_re_read() {
    // The re-read still says off (dev-off.json); the POST reply's developerMode wins.
    let e = engine().post("/api/dev", &fixture("appear2/dev-post.json"));
    let mut h = harness(lucid_dark(), WIDE, e, open("developer", "developer"));
    h.get_by_role_and_label(Role::CheckBox, "Developer mode")
        .click();
    h.run();
    assert!(checked(&h, "Developer mode"));
}
