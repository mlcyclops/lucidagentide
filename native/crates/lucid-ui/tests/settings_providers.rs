// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Providers, More providers and Restricted-origin models cards, driven with real input.
//! Fixture replies follow the route handlers:
//! - `/api/auth`: `desktop/dev.ts:6210` (`authWithOauthErrors`, shape `desktop/auth_status.ts:402-429`).
//! - `/api/auth/logout-all`: `desktop/dev.ts:6274`.
//! - `/api/thirdparty-ack`: `desktop/dev.ts:6095`; `/api/china-ack`: `desktop/dev.ts:6090`.
//! - `/api/config`: `desktop/dev.ts:6420` (`ConfigOption[]`, `desktop/renderer/bridge.ts:310`).

#[path = "settings_support.rs"]
mod support;

use egui_kittest::kittest::Queryable;
use lucid_ui::areas::AreaId;
use lucid_ui_kit::theme::{Palette, lucid_dark, lucid_light};
use support::{FakeEngine, NARROW, WIDE, evidence, fixture, harness, panel, show_card};

fn engine(ack: &str) -> FakeEngine {
    FakeEngine::default()
        .get("/api/auth", &fixture("providers/auth-status.json"))
        .get(
            "/api/thirdparty-ack",
            &fixture(&format!("providers/{ack}.json")),
        )
        .get("/api/china-ack", &fixture("providers/ack-locked.json"))
        .get("/api/config", &fixture("providers/config.json"))
}

fn has(h: &egui_kittest::Harness<'_, support::St>, label: &str) -> bool {
    h.query_all_by_label_contains(label).next().is_some()
}

/// Exactly this label (a provider name, not prose that mentions it).
fn is(h: &egui_kittest::Harness<'_, support::St>, label: &str) -> bool {
    h.query_all_by_label(label).next().is_some()
}

/// Focuses the field named `label`, then types `text` into it.
fn type_into(h: &mut egui_kittest::Harness<'_, support::St>, label: &str, text: &str) {
    field(h, label).focus();
    h.run();
    field(h, label).type_text(text);
}

/// The text field named `label` (the visible prompt line above it shares the name).
fn field<'a>(
    h: &'a egui_kittest::Harness<'_, support::St>,
    label: &'a str,
) -> egui_kittest::Node<'a> {
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, label)
}

#[test]
fn providers_lists_majors_with_status_and_custody() {
    let mut h = harness(lucid_dark(), WIDE, engine("ack-locked"), |a| {
        show_card(a, "models", "providers");
    });
    h.run();
    for t in [
        "OpenAI \u{b7} ChatGPT",
        "key \u{2022}\u{2022}9xQz",
        "OAuth active",
        "configured",
        "not set",
        "Keys are encrypted by the OS vault (Linux Secret Service).",
    ] {
        assert!(has(&h, t), "{t}");
    }
    h.get_by_label("Open the Provider Hub").click();
    h.run();
    assert_eq!(h.state().requests.take_open(), Some(AreaId::Providers));
}

#[test]
fn providers_empty_auth_says_so() {
    let e = FakeEngine::default().get("/api/auth", r#"{"ok":true,"data":{"majors":[]}}"#);
    let mut h = harness(lucid_dark(), WIDE, e, |a| {
        show_card(a, "models", "providers");
    });
    h.run();
    assert!(has(&h, "couldn't read auth - is the server up to date?"));
}

#[test]
fn sign_out_all_confirms_first() {
    let e = engine("ack-locked").post(
        "/api/auth/logout-all",
        &fixture("providers/auth-status.json"),
    );
    let mut h = harness(lucid_dark(), WIDE, e, |a| {
        show_card(a, "models", "providers");
    });
    h.run();
    h.get_by_label("Sign out of all providers").click();
    h.run();
    assert_eq!(h.state().engine.calls_to("/api/auth/logout-all").len(), 0);
    h.get_by_label("Cancel").click();
    h.run();
    h.get_by_label("Sign out of all providers").click();
    h.run();
    h.get_by_label("Sign out of all").click();
    h.run();
    h.run();
    let calls = h.state().engine.calls_to("/api/auth/logout-all");
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].body.as_deref(), Some("{}"));
    let t = h.state().requests.take_toasts();
    assert!(t.iter().any(|t| t.title == "Signed out of all providers"));
}

#[test]
fn more_providers_reveal_needs_the_exact_word() {
    let e = engine("ack-locked").post("/api/thirdparty-ack", &fixture("providers/ack-open.json"));
    let mut h = harness(lucid_dark(), WIDE, e, |a| {
        show_card(a, "models", "others");
    });
    h.run();
    assert!(!is(&h, "OpenRouter"), "hidden until acknowledged");
    type_into(&mut h, "Type ACKNOWLEDGE to reveal", "acknowledge");
    h.run();
    h.get_by_label("Reveal").click();
    h.run();
    assert!(
        h.state().engine.calls_to("/api/thirdparty-ack").len() == 1,
        "only the GET"
    );
    let e = engine("ack-locked").post("/api/thirdparty-ack", &fixture("providers/ack-open.json"));
    let mut h = harness(lucid_dark(), WIDE, e, |a| {
        show_card(a, "models", "others");
    });
    h.run();
    type_into(&mut h, "Type ACKNOWLEDGE to reveal", "ACKNOWLEDGE");
    h.run();
    h.get_by_label("Reveal").click();
    h.run();
    h.run();
    let calls = h.state().engine.calls_to("/api/thirdparty-ack");
    assert_eq!(
        calls.last().and_then(|c| c.body.as_deref()),
        Some(r#"{"acknowledge":true}"#)
    );
    assert!(is(&h, "OpenRouter"));
    assert!(is(&h, "DeepSeek"));
    assert!(!has(&h, "ElevenLabs"), "voice has its own card");
    assert!(!has(&h, "TypeSafe"), "judgment has its own card");
    let t = h.state().requests.take_toasts();
    assert!(t.iter().any(|t| t.title == "More providers revealed"));
}

#[test]
fn more_providers_relock() {
    let e = engine("ack-open").post("/api/thirdparty-ack", &fixture("providers/ack-locked.json"));
    let mut h = harness(lucid_dark(), WIDE, e, |a| {
        show_card(a, "models", "others");
    });
    h.run();
    assert!(is(&h, "OpenRouter"));
    h.get_by_label("Re-lock").click();
    h.run();
    h.run();
    assert!(!is(&h, "OpenRouter"));
    assert!(has(&h, "Type ACKNOWLEDGE to reveal"));
    assert!(
        h.state()
            .requests
            .take_toasts()
            .iter()
            .any(|t| t.title == "Re-locked")
    );
}

#[test]
fn sovereignty_counts_and_unlocks() {
    let e = engine("ack-locked").post("/api/china-ack", &fixture("providers/ack-open.json"));
    let mut h = harness(lucid_dark(), WIDE, e, |a| {
        show_card(a, "models", "sovereignty");
    });
    h.run();
    assert!(has(&h, "3 model(s) from China-based providers"));
    type_into(&mut h, "Type ACKNOWLEDGE to unlock", " ACKNOWLEDGE ");
    h.run();
    h.get_by_label("Unlock").click();
    h.run();
    h.run();
    let calls = h.state().engine.calls_to("/api/china-ack");
    assert_eq!(
        calls.last().and_then(|c| c.body.as_deref()),
        Some(r#"{"acknowledge":true}"#)
    );
    assert!(has(&h, "3 China-origin model(s) are unlocked"));
    assert_eq!(
        h.state().engine.calls_to("/api/config").len(),
        2,
        "config reloaded"
    );
}

#[test]
fn sovereignty_hidden_without_china_models() {
    let e = FakeEngine::default()
        .get("/api/config", &fixture("providers/config-us.json"))
        .get("/api/china-ack", &fixture("providers/ack-locked.json"));
    let mut h = harness(lucid_dark(), WIDE, e, |a| {
        show_card(a, "models", "sovereignty");
    });
    h.run();
    assert!(!has(&h, "Restricted-origin models"));
}

fn shots(card: &str, row: &str, ack: &str) {
    let mut all = egui_kittest::SnapshotResults::default();
    let themes: [(&'static Palette, &str); 2] = [(lucid_dark(), "dark"), (lucid_light(), "light")];
    for (pal, tn) in themes {
        for (size, wn) in [(WIDE, "wide"), (NARROW, "narrow")] {
            let mut h = harness(pal, size, engine(ack), |a| {
                if wn == "narrow" {
                    panel(a);
                }
                show_card(a, "models", card);
            });
            h.run();
            evidence(&mut h, &format!("{row}-{card}-lucid-{tn}-{wn}-after"));
            all.extend(h.take_snapshot_results());
        }
    }
}

#[test]
fn evidence_providers() {
    shots("providers", "SETTINGS-002", "ack-locked");
}

#[test]
fn evidence_others() {
    shots("others", "SETTINGS-027", "ack-open");
}

#[test]
fn evidence_sovereignty() {
    shots("sovereignty", "SETTINGS-270", "ack-locked");
}

#[test]
fn a_failed_relock_does_not_say_relocked() {
    let e = engine("ack-locked")
        .get("/api/china-ack", &fixture("providers/ack-open.json"))
        .fail(lucid_ui::areas::Method::Post, "/api/china-ack", "boom");
    let mut h = harness(lucid_dark(), WIDE, e, |a| {
        show_card(a, "models", "sovereignty");
    });
    h.run();
    h.get_by_label("Re-lock").click();
    h.run();
    h.run();
    let titles: Vec<String> = h
        .state()
        .requests
        .take_toasts()
        .into_iter()
        .map(|t| t.title)
        .collect();
    assert_eq!(titles, ["Restricted-origin models not changed"]);
    assert!(has(&h, "3 China-origin model(s) are unlocked"));
}

#[test]
fn providers_card_shows_the_subscription_notice() {
    // APPA-557: app.ts secProviders puts providerQuotaNotice above the provider cards.
    let mut h = harness(lucid_dark(), WIDE, engine("ack-locked"), |a| {
        show_card(a, "models", "providers");
    });
    h.run();
    assert!(has(&h, "Subscriptions are not unlimited agent time."));
}
