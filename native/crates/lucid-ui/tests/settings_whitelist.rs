// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Network Whitelist card. Fixture replies follow the route handlers in `desktop/dev.ts`:
//! `GET/POST /api/whitelist` at `desktop/dev.ts:3428` (`{ ok, data: entries }`, POST `data` is the
//! saved entry or `null` when `upsertEntry` rejected it), `POST /api/whitelist/remove` at
//! `desktop/dev.ts:3440` and `GET/POST /api/whitelist/posture` at `desktop/dev.ts:3443`
//! (`{ allowAll, allowWebSearch, managedLocked }`).

#[path = "settings_support.rs"]
mod support;

use egui::Vec2;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use lucid_ui::areas::Method;
use lucid_ui_kit::theme::{Palette, lucid_dark, lucid_light};
use serde_json::{Value, json};
use support::{
    FakeEngine, NARROW, SIZES, St, WIDE, audit, esc_returns_to_the_rail, evidence, fixture,
    harness, panel, real_click, saying, scroll_and_click, shell_settings, shot, show_card,
    uncovered,
};

fn engine(list: &str, posture: &str) -> FakeEngine {
    FakeEngine::default()
        .get(
            "/api/whitelist",
            &fixture(&format!("whitelist/{list}.json")),
        )
        .get(
            "/api/whitelist/posture",
            &fixture(&format!("whitelist/{posture}.json")),
        )
}

fn open(palette: &'static Palette, size: Vec2, engine: FakeEngine) -> Harness<'static, St> {
    let mut h = harness(palette, size, engine, |a| {
        if size == NARROW {
            panel(a);
        }
        show_card(a, "security", "whitelist");
    });
    h.run();
    h
}

fn body(h: &Harness<'_, St>, path: &str) -> Vec<Value> {
    h.state()
        .engine
        .calls_to(path)
        .iter()
        .filter_map(|c| c.body.as_deref())
        .map(|b| serde_json::from_str(b).expect("json body"))
        .collect()
}

fn toasts(h: &Harness<'_, St>) -> Vec<String> {
    h.state()
        .requests
        .take_toasts()
        .into_iter()
        .map(|t| format!("{}: {}", t.title, t.desc))
        .collect()
}

fn snap(pal: &'static Palette, theme: &str, size: Vec2) {
    let w = if size == NARROW { "narrow" } else { "wide" };
    let mut h = open(pal, size, engine("list", "posture-enforced"));
    evidence(
        &mut h,
        &format!("SETTINGS-109-whitelist-lucid-{theme}-{w}-after"),
    );
}

#[test]
fn evidence_dark_wide() {
    snap(lucid_dark(), "dark", WIDE);
}

#[test]
fn evidence_dark_narrow() {
    snap(lucid_dark(), "dark", NARROW);
}

#[test]
fn evidence_light_wide() {
    snap(lucid_light(), "light", WIDE);
}

#[test]
fn evidence_light_narrow() {
    snap(lucid_light(), "light", NARROW);
}

#[test]
fn entries_show_their_badges() {
    let h = open(lucid_dark(), WIDE, engine("list", "posture-enforced"));
    for text in [
        "*.example.com",
        "10.0.0.0/8",
        "Project",
        "This loop",
        "25/loop",
        "basic · svc-bot",
        "127.0.0.1",
    ] {
        h.get_by_label(text);
    }
    assert_eq!(h.get_all(saying("Remove")).count(), 4);
    assert_eq!(h.get_all_by_label("internal").count(), 2);
    assert_eq!(h.get_all_by_label("IP").count(), 2);
    assert!(
        h.query_by_label_contains("No whitelisted sites yet")
            .is_none()
    );
}

#[test]
fn empty_list_says_so() {
    let h = open(lucid_dark(), WIDE, engine("empty", "posture-enforced"));
    h.get_by_label_contains("No whitelisted sites yet. Add a domain or IP range below");
}

#[test]
fn web_search_toggle_posts_and_toasts() {
    let e = engine("empty", "posture-enforced").post(
        "/api/whitelist/posture",
        &fixture("whitelist/posture-search-off.json"),
    );
    let mut h = open(lucid_dark(), WIDE, e);
    h.get_by_label("Allow web search").click();
    h.run();
    assert_eq!(
        body(&h, "/api/whitelist/posture"),
        [json!({ "allowWebSearch": false })]
    );
    assert_eq!(
        toasts(&h),
        ["Web search off: The agent will ask before each web search."]
    );
    let cb = h.get_by_label("Allow web search");
    assert_eq!(
        cb.accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::False)
    );
}

#[test]
fn allow_all_toggle_posts_and_toasts() {
    let e = engine("empty", "posture-enforced").post(
        "/api/whitelist/posture",
        &fixture("whitelist/posture-default.json"),
    );
    let mut h = open(lucid_dark(), WIDE, e);
    h.get_by_label("Allow all websites + local LAN").click();
    h.run();
    assert_eq!(
        body(&h, "/api/whitelist/posture"),
        [json!({ "allowAll": true })]
    );
    assert_eq!(toasts(&h)[0].split(':').next(), Some("Allow all on"));
}

#[test]
fn a_second_click_waits_for_the_first_answer() {
    let e = engine("empty", "posture-enforced").silent(Method::Post, "/api/whitelist/posture");
    let mut h = open(lucid_dark(), WIDE, e);
    for _ in 0..2 {
        h.get_by_label("Allow all websites + local LAN").click();
        h.run();
    }
    assert_eq!(
        body(&h, "/api/whitelist/posture"),
        [json!({ "allowAll": true })]
    );
    for name in ["Allow web search", "Allow all websites + local LAN"] {
        assert!(
            h.get_by_label(name).accesskit_node().is_disabled(),
            "{name}"
        );
    }
}

#[test]
fn managed_policy_locks_toggles() {
    let h = open(lucid_dark(), WIDE, engine("empty", "posture-managed"));
    for name in ["Allow web search", "Allow all websites + local LAN"] {
        assert!(
            h.get_by_label(name).accesskit_node().is_disabled(),
            "{name}"
        );
    }
    h.get_by_label_contains("Managed by your organization - the curated whitelist is enforced.");
    assert_eq!(h.query_all_by_role(Role::CheckBox).count(), 2);
}

#[test]
fn add_requires_a_pattern() {
    let mut h = open(lucid_dark(), WIDE, engine("empty", "posture-enforced"));
    h.get_by_label("Add").click();
    h.run();
    assert_eq!(body(&h, "/api/whitelist"), Vec::<Value>::new());
    assert_eq!(toasts(&h)[0].split(':').next(), Some("Pattern required"));
}

#[test]
fn add_posts_the_entry_and_toasts() {
    let e = engine("empty", "posture-enforced")
        .post("/api/whitelist", &fixture("whitelist/added.json"));
    let mut h = open(lucid_dark(), WIDE, e);
    {
        h.get_by_label("Pattern").click();
        h.run();
    }
    h.get_by_label("Pattern").type_text("  api.github.com ");
    {
        h.get_by_label("Call budget").click();
        h.run();
    }
    h.get_by_label("Call budget").type_text("5.7");
    h.run();
    h.get_all_by_role(Role::ComboBox)
        .nth(2)
        .expect("scope")
        .click();
    h.run();
    h.get_by_label("Project").click();
    h.run();
    h.get_by_label("Add").click();
    h.run();
    assert_eq!(
        body(&h, "/api/whitelist"),
        [
            json!({ "kind": "domain", "pattern": "api.github.com", "zone": "external", "scope": "project", "callBudget": 5.0 })
        ]
    );
    assert_eq!(
        toasts(&h),
        ["Added to whitelist: api.github.com will auto-allow (project scope)."]
    );
    // The list reloads after the add.
    assert_eq!(
        h.state()
            .engine
            .calls_to("/api/whitelist")
            .iter()
            .filter(|c| c.body.is_none())
            .count(),
        2
    );
}

#[test]
fn rejected_entry_toasts_not_added() {
    let e = engine("empty", "posture-enforced")
        .post("/api/whitelist", &fixture("whitelist/rejected.json"));
    let mut h = open(lucid_dark(), WIDE, e);
    {
        h.get_by_label("Pattern").click();
        h.run();
    }
    h.get_by_label("Pattern").type_text("not a host");
    h.run();
    h.get_by_label("Add").click();
    h.run();
    assert_eq!(
        toasts(&h),
        ["Not added: That entry was rejected - check the pattern."]
    );
}

#[test]
fn remove_posts_the_id_and_toasts() {
    let e = engine("list", "posture-enforced")
        .post("/api/whitelist/remove", &fixture("whitelist/ok.json"));
    let mut h = open(lucid_dark(), WIDE, e);
    h.get_all(saying("Remove"))
        .nth(1)
        .expect("second row")
        .click();
    h.run();
    assert_eq!(
        body(&h, "/api/whitelist/remove"),
        [json!({ "id": "wl_b2" })]
    );
    assert_eq!(toasts(&h), ["Removed: The whitelist entry was removed."]);
}

#[test]
fn load_failure_is_shown() {
    let e = FakeEngine::default()
        .get(
            "/api/whitelist/posture",
            &fixture("whitelist/posture-enforced.json"),
        )
        .fail(lucid_ui::areas::Method::Get, "/api/whitelist", "boom");
    let h = open(lucid_dark(), WIDE, e);
    h.get_by_label_contains("Could not load this card.");
}

/// SETTINGS-337: with "Allow all" on and no managed lock the list and form draw at 0.55 opacity
/// (`.wl-standby`) and stay usable; the snapshot pins the dimming.
#[test]
fn allow_all_dims_list_and_form() {
    let mut h = open(lucid_dark(), WIDE, engine("list", "posture-default"));
    h.get_by_label_contains("enforced only when \"Allow all\" is off");
    assert!(!h.get_by_label("Add").accesskit_node().is_disabled());
    assert!(!h.get_by_label("Pattern").accesskit_node().is_disabled());
    evidence(
        &mut h,
        "SETTINGS-109-whitelist-standby-lucid-dark-wide-after",
    );
}

/// SETTINGS-344: the footnote under the form.
#[test]
fn footnote_is_shown() {
    let h = open(lucid_dark(), WIDE, engine("empty", "posture-enforced"));
    h.get_by_label("A whitelist match auto-allows the agent's network calls to that site (no prompt), always under your organization's managed policy ceiling - a managed-denied host is never granted (fail-closed). Anything not whitelisted still goes through the normal per-site approval.");
}

/// The engine reads `callBudget: null` as no limit, so a typo must not be sent.
#[test]
fn a_call_budget_that_is_not_a_number_adds_nothing() {
    let mut h = open(lucid_dark(), WIDE, engine("list", "posture-enforced"));
    for (label, text) in [("Pattern", "api.example.com"), ("Call budget", "5x")] {
        h.get_by_role_and_label(Role::TextInput, label).focus();
        h.run();
        h.get_by_role_and_label(Role::TextInput, label)
            .type_text(text);
        h.run();
    }
    h.get_by_role_and_label(Role::Button, "Add").scroll_to_me();
    h.run();
    h.get_by_role_and_label(Role::Button, "Add").click();
    h.run();
    assert_eq!(body(&h, "/api/whitelist"), Vec::<Value>::new());
    assert!(toasts(&h)[0].starts_with("Call budget is not a number"));
}

/// The enforced posture with `unreadable` set to `value`.
fn unread_posture(value: &Value) -> String {
    let mut p: Value =
        serde_json::from_str(&fixture("whitelist/posture-enforced.json")).expect("json");
    p["data"]["unreadable"] = value.clone();
    p.to_string()
}

const UNREAD: &str = "Your saved network list could not be read, so every site asks first.";
const NONE_YET: &str = "No whitelisted sites yet";

#[test]
fn an_unreadable_store_names_its_files_and_is_not_an_empty_list() {
    let files = json!(["/home/u/.omp/lucid-whitelist.json", "/w/lucid.json"]);
    let e =
        engine("empty", "posture-enforced").get("/api/whitelist/posture", &unread_posture(&files));
    let mut h = open(lucid_dark(), NARROW, e);
    h.get_by_label_contains(UNREAD);
    h.get_by_label_contains("Files: ");
    h.get_by_label_contains("lucid-whitelist.json");
    assert!(h.query_by_label_contains(NONE_YET).is_none());
    shot(&mut h, "whitelist-unreadable-dark-after");
    let e =
        engine("empty", "posture-enforced").get("/api/whitelist/posture", &unread_posture(&files));
    shot(
        &mut open(lucid_light(), NARROW, e),
        "whitelist-unreadable-light-after",
    );
    shot(
        &mut open(lucid_dark(), NARROW, engine("empty", "posture-enforced")),
        "whitelist-unreadable-dark-before",
    );
    shot(
        &mut open(lucid_light(), NARROW, engine("empty", "posture-enforced")),
        "whitelist-unreadable-light-before",
    );
}

#[test]
fn a_damaged_unreadable_field_or_list_never_reads_as_empty() {
    let e = engine("empty", "posture-enforced")
        .get("/api/whitelist/posture", &unread_posture(&json!("yes")));
    let h = open(lucid_dark(), WIDE, e);
    h.get_by_label_contains(UNREAD);
    assert!(h.query_by_label_contains(NONE_YET).is_none());

    let e = engine("empty", "posture-enforced").get("/api/whitelist", r#"{"ok":true,"data":null}"#);
    let h = open(lucid_dark(), WIDE, e);
    h.get_by_label_contains("Your saved network list could not be read.");
    assert!(h.query_by_label_contains(NONE_YET).is_none());

    let h = open(lucid_dark(), WIDE, engine("empty", "posture-enforced"));
    assert!(h.query_by_label_contains("could not be read").is_none());
}

fn unread_engine() -> FakeEngine {
    let files = json!(["/home/u/.omp/lucid-whitelist.json"]);
    engine("empty", "posture-enforced").get("/api/whitelist/posture", &unread_posture(&files))
}

/// The warning in the real window: visible and uncovered, the switch under it takes a real
/// press, and Esc closes Settings back to its opener, window and side panel.
#[test]
fn ux_unreadable_warning_takes_real_input_and_esc_returns() {
    for theme in ["lucid-dark", "lucid-light"] {
        for size in SIZES {
            for side in [false, true] {
                let mut h = shell_settings(unread_engine(), theme, size);
                if side {
                    let to_side = h.get_by_label("Show settings as a side panel").rect();
                    real_click(&mut h, to_side.center());
                }
                let middle = h.ctx.content_rect().center();
                scroll_and_click(&mut h, middle, "Security & secrets");
                let over = h.ctx.content_rect().right_bottom() - egui::vec2(200.0, 150.0);
                scroll_and_click(&mut h, over, "Network Whitelist");
                h.run_steps(8);
                scroll_and_click(&mut h, over, "Allow web search");
                uncovered(&h, UNREAD);
                // No route takes the change: the refusal proves the press reached the switch.
                assert!(
                    h.query_by_label("Not changed").is_some(),
                    "{theme} {size:?} side panel {side}"
                );
                esc_returns_to_the_rail(&mut h);
            }
        }
    }
}

#[test]
fn ux_unreadable_warning_passes_the_layout_audit() {
    for (theme, palette) in [("dark", lucid_dark()), ("light", lucid_light())] {
        for size in SIZES.into_iter().chain([NARROW]) {
            for side in [false, true] {
                let mut h = harness(palette, size, unread_engine(), |a| {
                    if side {
                        panel(a);
                    }
                    show_card(a, "security", "whitelist");
                });
                h.run();
                h.get_by_label_contains(UNREAD);
                audit(&h, &format!("whitelist {theme} {size:?} side panel {side}"));
            }
        }
    }
}

#[test]
fn ux_a_slow_or_failing_list_is_never_called_empty() {
    let slow = engine("empty", "posture-enforced").silent(Method::Get, "/api/whitelist");
    let mut h = harness(lucid_dark(), WIDE, slow, |a| {
        show_card(a, "security", "whitelist");
    });
    h.run_steps(8);
    assert!(h.query_by_label_contains(NONE_YET).is_none());
    let failed = engine("empty", "posture-enforced").fail(Method::Get, "/api/whitelist", "down");
    let h = open(lucid_dark(), WIDE, failed);
    h.get_by_label_contains("Could not load this card.");
    assert!(h.query_by_label_contains(NONE_YET).is_none());
}
