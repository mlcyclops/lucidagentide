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

use egui_kittest::kittest::{NodeT, Queryable};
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
    // Each provider is a collapsible row: its boxes are inside.
    assert!(!has(&h, "OPENAI_API_KEY"), "collapsed by default");
    h.get_by_label("OpenAI \u{b7} ChatGPT").click();
    h.run();
    assert!(has(&h, "OPENAI_API_KEY"));
    assert!(h.query_by_label("Save").is_some());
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
    let posted: Vec<&str> = calls.iter().filter_map(|c| c.body.as_deref()).collect();
    assert_eq!(posted, [r#"{"acknowledge":true}"#]);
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

/// `docs/parity/lean-start.md`: the first answer can be from before omp's start.
#[test]
fn sovereignty_takes_omps_own_list_when_it_comes() {
    for (comes, count) in [(true, 3), (false, 1)] {
        let old = r#"{"ok":true,"asOf":1,"data":[{"id":"model","options":[{"value":"deepseek/deepseek-chat"}]}]}"#;
        let mut e = FakeEngine::default()
            .get("/api/config", old)
            .get("/api/china-ack", &fixture("providers/ack-locked.json"));
        if comes {
            e = e.get("/api/config?fresh=1", &fixture("providers/config.json"));
        }
        let mut h = harness(lucid_dark(), WIDE, e, |a| {
            show_card(a, "models", "sovereignty");
        });
        h.run();
        let text = format!("{count} model(s) from China-based providers");
        assert!(has(&h, &text), "{text}");
        assert_eq!(h.state().engine.calls_to("/api/config?fresh=1").len(), 1);
    }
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

/// The engine's whole provider table (`desktop/auth_status.ts` MAJORS and OTHERS, nothing set).
fn full() -> FakeEngine {
    engine("ack-open").get("/api/auth", &fixture("providers/auth-status-full.json"))
}

/// Every provider card of the Settings "Providers" and "More providers" cards, with the boxes and
/// buttons it shows once opened (SETTINGS-003 to -034).
#[test]
fn every_provider_card_opens_in_settings_with_its_controls() {
    const CARDS: &[(&str, &str, &[&str])] = &[
        (
            "providers",
            "OpenAI \u{b7} ChatGPT",
            &[
                "OPENAI_API_KEY",
                "Connect via OAuth",
                "Connect with a device code",
                "Save",
            ],
        ),
        (
            "providers",
            "Google \u{b7} Gemini",
            &["GEMINI_API_KEY", "Save"],
        ),
        (
            "providers",
            "Google \u{b7} Antigravity (AI Pro / Ultra)",
            &["Sign in with Antigravity CLI"],
        ),
        (
            "providers",
            "Google \u{b7} AI Ultra plan (pilot)",
            &["Sign in with Google (AI Ultra)"],
        ),
        (
            "providers",
            "Anthropic \u{b7} Claude",
            &["ANTHROPIC_API_KEY", "Connect via OAuth"],
        ),
        ("providers", "GitHub \u{b7} Copilot", &["Connect via OAuth"]),
        (
            "providers",
            "Azure \u{b7} OpenAI",
            &[
                "AZURE_OPENAI_API_KEY",
                "AZURE_OPENAI_AUTH_MODE",
                "AZURE_OPENAI_CLIENT_ID",
                "AZURE_OPENAI_RESOURCE_NAME",
                "AZURE_OPENAI_BASE_URL",
                "AZURE_OPENAI_API_VERSION",
                "AZURE_OPENAI_DEPLOYMENT_NAME_MAP",
            ],
        ),
        (
            "providers",
            "Google Cloud \u{b7} Gemini Enterprise",
            &[
                "GOOGLE_CLOUD_API_KEY",
                "GOOGLE_CLOUD_PROJECT",
                "GOOGLE_CLOUD_LOCATION",
                "GOOGLE_APPLICATION_CREDENTIALS",
                "NODE_EXTRA_CA_CERTS",
            ],
        ),
        (
            "providers",
            "Perplexity \u{b7} Sonar",
            &["PERPLEXITY_API_KEY"],
        ),
        (
            "providers",
            "Amazon \u{b7} Bedrock",
            &[
                "AWS_BEARER_TOKEN_BEDROCK",
                "AWS_ACCESS_KEY_ID",
                "AWS_SECRET_ACCESS_KEY",
                "AWS_REGION",
            ],
        ),
        (
            "others",
            "OpenRouter",
            &["OPENROUTER_API_KEY", "Connect via OAuth"],
        ),
        ("others", "DeepSeek", &["DEEPSEEK_API_KEY"]),
        ("others", "Moonshot \u{b7} Kimi", &["MOONSHOT_API_KEY"]),
        (
            "others",
            "Alibaba \u{b7} Qwen",
            &["QWEN_PORTAL_API_KEY", "Connect via OAuth"],
        ),
        ("others", "Z.AI \u{b7} GLM", &["ZAI_API_KEY"]),
        ("others", "MiniMax", &["MINIMAX_API_KEY"]),
        ("others", "Groq", &["GROQ_API_KEY"]),
    ];
    for &(card, name, controls) in CARDS {
        let mut h = harness(lucid_dark(), WIDE, full(), |a| show_card(a, "models", card));
        // The Azure resource placeholder has a U+2192 the current font lacks (tofu until the
        // visual track's fonts land).
        h.ctx
            .set_missing_glyph_policy(egui::epaint::text::MissingGlyphPolicy::Tofu);
        h.run();
        press(&mut h, name);
        for c in controls {
            assert!(h.query_all_by_label(c).next().is_some(), "{name}: {c}");
        }
        assert!(!has(&h, "ElevenLabs"), "voice has its own card");
    }
}

/// The open cards of the Settings lists, for the stills of rows SETTINGS-003 to -034.
fn open_shots(card: &str, tile: &str, name: &str) {
    let mut all = egui_kittest::SnapshotResults::default();
    let themes: [(&'static Palette, &str); 2] = [(lucid_dark(), "dark"), (lucid_light(), "light")];
    for (pal, tn) in themes {
        for (size, wn) in [(WIDE, "wide"), (NARROW, "narrow")] {
            let mut h = harness(pal, size, full(), |a| {
                if wn == "narrow" {
                    panel(a);
                }
                show_card(a, "models", card);
            });
            h.run();
            h.get_by_label(tile).click();
            h.run();
            evidence(&mut h, &format!("{name}-lucid-{tn}-{wn}-after"));
            all.extend(h.take_snapshot_results());
        }
    }
}

#[test]
fn evidence_provider_card_open() {
    open_shots(
        "providers",
        "OpenAI \u{b7} ChatGPT",
        "SETTINGS-003-openai-card",
    );
}

#[test]
fn evidence_other_card_open() {
    open_shots("others", "OpenRouter", "SETTINGS-028-openrouter-card");
}

type H = egui_kittest::Harness<'static, support::St>;

fn close(h: &mut H) {
    h.state_mut().closed = true;
    h.run();
}

fn reopen(h: &mut H) {
    h.state_mut().closed = false;
    h.run();
}

fn titles(h: &H) -> Vec<String> {
    h.state()
        .requests
        .take_toasts()
        .into_iter()
        .map(|t| t.title)
        .collect()
}

/// `/api/auth` of the full table with the provider signing in as `oauth_id` connected.
fn connected(oauth_id: &str) -> String {
    let mut v: serde_json::Value =
        serde_json::from_str(&fixture("providers/auth-status-full.json")).unwrap_or_default();
    for list in ["majors", "others"] {
        for p in v["data"][list].as_array_mut().into_iter().flatten() {
            if p["oauthId"] == oauth_id {
                p["oauthActive"] = true.into();
            }
        }
    }
    v.to_string()
}

fn card_of(card: &'static str, row: &str, e: FakeEngine) -> H {
    let mut h = harness(lucid_dark(), WIDE, e, |a| show_card(a, "models", card));
    h.run();
    h.get_by_label(row).click();
    h.run();
    h
}

/// A key the engine refuses after Settings was closed is still reported.
#[test]
fn a_refused_save_is_reported_after_settings_closed() {
    use lucid_ui::areas::Method;
    for (card, row, env) in [
        ("providers", "Google \u{b7} Gemini", "GEMINI_API_KEY"),
        ("others", "DeepSeek", "DEEPSEEK_API_KEY"),
    ] {
        let e = full()
            .post("/api/auth/key", r#"{"ok":false,"error":"vault"}"#)
            .holding(Method::Post, "/api/auth/key");
        let mut h = card_of(card, row, e);
        paste(&mut h, env, "sk-test");
        h.run();
        h.get_by_label("Save").click();
        h.run();
        close(&mut h);
        h.state().engine.release();
        h.run();
        assert_eq!(titles(&h), [format!("{env} not saved")], "{card}");
    }
}

/// The reply is not lost when Settings is opened again before it lands.
#[test]
fn a_save_pending_across_a_reopen_is_reported() {
    use lucid_ui::areas::Method;
    let e = full()
        .post("/api/auth/key", r#"{"ok":false,"error":"vault"}"#)
        .holding(Method::Post, "/api/auth/key");
    let mut h = card_of("providers", "Google \u{b7} Gemini", e);
    paste(&mut h, "GEMINI_API_KEY", "sk-test");
    h.run();
    h.get_by_label("Save").click();
    h.run();
    close(&mut h);
    reopen(&mut h);
    h.state().engine.release();
    h.run();
    assert_eq!(titles(&h), ["GEMINI_API_KEY not saved"]);
}

/// The sign-in poll runs on, and reports, with Settings closed.
#[test]
fn a_login_that_lands_after_settings_closed_is_reported() {
    for (card, row, oauth) in [
        ("providers", "OpenAI \u{b7} ChatGPT", "openai-codex"),
        ("others", "OpenRouter", "openrouter"),
    ] {
        let e = full().post("/api/auth/oauth", r#"{"ok":true,"data":{"started":true}}"#);
        let mut h = card_of(card, row, e);
        h.get_by_label("Connect via OAuth").scroll_to_me();
        h.run();
        h.get_by_label("Connect via OAuth").click();
        h.run();
        close(&mut h);
        let landed = connected(oauth);
        h.state_mut().engine = std::mem::take(&mut h.state_mut().engine).get("/api/auth", &landed);
        titles(&h);
        for _ in 0..40 {
            h.step();
        }
        let t = titles(&h);
        assert!(
            t.iter().any(|t| t == "Connected - models updated"),
            "{card}: {t:?}"
        );
    }
}

#[test]
fn sign_out_and_relock_replies_land_after_settings_closed() {
    use lucid_ui::areas::Method;
    let e = full()
        .post("/api/auth/logout-all", r#"{"ok":true,"data":{}}"#)
        .post("/api/thirdparty-ack", &fixture("providers/ack-locked.json"))
        .holding(Method::Post, "/api/auth/logout-all")
        .holding(Method::Post, "/api/thirdparty-ack");
    let mut h = harness(lucid_dark(), WIDE, e, |a| {
        show_card(a, "models", "providers");
        show_card(a, "models", "others");
    });
    h.run();
    press(&mut h, "Re-lock");
    press(&mut h, "Sign out of all providers");
    press(&mut h, "Sign out of all");
    close(&mut h);
    h.state().engine.release();
    h.run();
    let mut t = titles(&h);
    t.sort();
    assert_eq!(t, ["Re-locked", "Signed out of all providers"]);
}

/// The custody note follows the status the hub reloads after a save.
#[test]
fn the_custody_note_updates_after_a_save() {
    let vault = |state: &str| {
        let mut v: serde_json::Value =
            serde_json::from_str(&fixture("providers/auth-status-full.json")).unwrap_or_default();
        v["data"]["vault"] = serde_json::json!({ "state": state, "custody": "libsecret" });
        v.to_string()
    };
    let e = full()
        .get("/api/auth", &vault("unreadable"))
        .post("/api/auth/key", r#"{"ok":true,"data":{}}"#);
    let mut h = card_of("providers", "Google \u{b7} Gemini", e);
    assert!(has(&h, "could not be read from the OS vault"));
    h.state_mut().engine = std::mem::take(&mut h.state_mut().engine).get("/api/auth", &vault("ok"));
    paste(&mut h, "GEMINI_API_KEY", "sk-test");
    h.run();
    h.get_by_label("Save").click();
    h.run();
    h.run();
    assert!(!has(&h, "could not be read from the OS vault"));
    assert!(has(&h, "Linux Secret Service"));
}

/// Several provider rows stay open, each keeping its own typed values.
#[test]
fn several_provider_rows_stay_open() {
    let mut h = card_of("providers", "Google \u{b7} Gemini", full());
    paste(&mut h, "GEMINI_API_KEY", "g-key");
    h.run();
    press(&mut h, "Anthropic \u{b7} Claude");
    assert!(h.query_all_by_label("GEMINI_API_KEY").next().is_some());
    assert!(h.query_all_by_label("ANTHROPIC_API_KEY").next().is_some());
    assert_eq!(h.query_all_by_label("Save").count(), 2, "one per open card");
}

/// Types into the card's key field named `env` (the last one: the account row above it has a
/// field of the same name).
fn paste(h: &mut H, env: &str, text: &str) {
    let key = |h: &H| {
        h.query_all_by_role_and_label(egui::accesskit::Role::PasswordInput, env)
            .count()
    };
    assert!(key(h) > 0, "{env}");
    h.query_all_by_role_and_label(egui::accesskit::Role::PasswordInput, env)
        .last()
        .into_iter()
        .for_each(|n| n.focus());
    h.run();
    h.query_all_by_role_and_label(egui::accesskit::Role::PasswordInput, env)
        .last()
        .into_iter()
        .for_each(|n| n.type_text(text));
}

/// Scrolls the control named `label` into view, then clicks it.
fn press(h: &mut H, label: &str) {
    h.get_by_label(label).scroll_to_me();
    h.run();
    h.get_by_label(label).click();
    h.run();
}

/// While a Save is under way its field cannot be saved again, and the choice stays in the field.
#[test]
fn a_second_press_on_save_sends_nothing() {
    use egui::accesskit::Role;
    use lucid_ui::areas::Method;
    const MODE: &str = "AZURE_OPENAI_AUTH_MODE";
    let e = full()
        .post("/api/auth/key", r#"{"ok":true,"data":{}}"#)
        .holding(Method::Post, "/api/auth/key")
        .holding(Method::Get, "/api/auth");
    let mut h = harness(lucid_dark(), WIDE, e, |a| {
        show_card(a, "models", "providers");
    });
    h.run();
    h.state().engine.release();
    h.run();
    press(&mut h, "Azure \u{b7} OpenAI");
    h.get_by_role_and_label(Role::ComboBox, MODE).scroll_to_me();
    h.run();
    h.get_by_role_and_label(Role::ComboBox, MODE).click();
    h.run();
    h.get_by_label("Microsoft Entra ID: Azure CLI (az login)")
        .click();
    h.run();
    let save = |h: &H| -> usize {
        let y = h
            .get_by_role_and_label(Role::ComboBox, MODE)
            .rect()
            .center()
            .y;
        h.query_all_by_role_and_label(Role::Button, "Save")
            .position(|b| (b.rect().center().y - y).abs() < 12.0)
            .expect("the Save of the sign-in mode")
    };
    let click = |h: &mut H| {
        let at = save(h);
        h.query_all_by_role_and_label(Role::Button, "Save")
            .nth(at)
            .expect("Save")
            .click();
        h.run();
    };
    click(&mut h);
    click(&mut h);
    let sent = |h: &H| -> Vec<Option<String>> {
        let calls = h.state().engine.calls_to("/api/auth/key");
        calls.into_iter().map(|c| c.body).collect()
    };
    let want = serde_json::json!({ "env": MODE, "key": "azure-cli" }).to_string();
    assert_eq!(sent(&h), [Some(want.clone())]);
    // Saved, but the status that tells so is not back yet.
    h.state().engine.release();
    h.run();
    click(&mut h);
    assert_eq!(sent(&h), [Some(want.clone())]);
    // With it, the field can be saved again, and still holds the choice.
    h.state().engine.release();
    h.run();
    click(&mut h);
    assert_eq!(sent(&h), [Some(want.clone()), Some(want)]);
}

/// The fields of the third-party providers are empty when they are shown again.
#[test]
fn hiding_more_providers_empties_their_fields() {
    let e = full().post("/api/thirdparty-ack", &fixture("providers/ack-locked.json"));
    let mut h = card_of("others", "DeepSeek", e);
    paste(&mut h, "DEEPSEEK_API_KEY", "typed");
    h.run();
    let value = |h: &H| {
        h.query_all_by_role_and_label(egui::accesskit::Role::PasswordInput, "DEEPSEEK_API_KEY")
            .last()
            .and_then(|n| n.accesskit_node().value())
            .unwrap_or_default()
    };
    assert_ne!(value(&h), "");
    press(&mut h, "Re-lock");
    h.run();
    h.state_mut().engine = std::mem::take(&mut h.state_mut().engine)
        .post("/api/thirdparty-ack", &fixture("providers/ack-open.json"));
    type_into(&mut h, "Type ACKNOWLEDGE to reveal", "ACKNOWLEDGE");
    h.run();
    press(&mut h, "Reveal");
    h.run();
    assert_eq!(value(&h), "");
}

/// The box of a sign-in under way is empty when Settings is opened again.
#[test]
fn the_sign_in_box_starts_empty_after_reopening() {
    use egui::accesskit::Role;
    let e = full().post("/api/auth/oauth", r#"{"ok":true,"data":{"started":true}}"#);
    let mut h = card_of("providers", "xAI \u{b7} Grok", e);
    h.get_by_label("Connect via OAuth").scroll_to_me();
    h.run();
    h.get_by_label("Connect via OAuth").click();
    for _ in 0..6 {
        h.step();
    }
    let value = |h: &H| -> Option<String> {
        h.query_all_by_role(Role::PasswordInput)
            .find(|n| {
                let name = n.accesskit_node().label().unwrap_or_default();
                name.starts_with("Paste")
            })
            .map(|n| n.accesskit_node().value().unwrap_or_default())
    };
    assert_eq!(value(&h).as_deref(), Some(""));
    let at = |n: &egui_kittest::Node<'_>| {
        let name = n.accesskit_node().label().unwrap_or_default();
        name.starts_with("Paste")
    };
    h.query_all_by_role(Role::PasswordInput)
        .find(|n| at(n))
        .expect("the box")
        .focus();
    h.step();
    h.query_all_by_role(Role::PasswordInput)
        .find(|n| at(n))
        .expect("the box")
        .type_text("typed");
    for _ in 0..3 {
        h.step();
    }
    assert_ne!(value(&h).as_deref(), Some(""));
    close(&mut h);
    h.state_mut().closed = false;
    for _ in 0..6 {
        h.step();
    }
    assert_eq!(value(&h).unwrap_or_default(), "");
}
