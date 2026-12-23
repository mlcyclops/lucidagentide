// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Models cards: the gov gateway, the monthly-tokens strip, Local Providers mount,
//! Subagents, Judgment and Token compression. Fixture replies follow the route handlers'
//! `{ ok, data }` shapes: `/api/asksage` `desktop/dev.ts:6365`, `/api/asksage/tokens` `:6388`,
//! `/api/asksage/datasets` and `/personas` `:6389`, `/api/auth` `:6210`, `/api/auth/key` `:6211`
//! (`ok: false` when the vault refuses), `/api/headroom` `:7129`, `/api/judgment` `:4233`,
//! `/api/judgment/bans/reset` `:4259`, `/api/per-call-model` `:4248`, `/api/managed` `:6077`,
//! `/api/local-providers` `:3737`.

#[path = "settings_support.rs"]
mod support;

use egui::Vec2;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use lucid_ui::areas::Method;
use lucid_ui_kit::theme::{Palette, lucid_dark, lucid_light};
use lucid_ui_kit::widgets::ToastOpts;
use support::{FakeEngine, NARROW, St, WIDE, fixture, harness, panel, show_card};

fn f(name: &str) -> String {
    fixture(&format!("models/{name}.json"))
}

/// Every route the Models cards read, answered from the default fixtures.
fn engine() -> FakeEngine {
    FakeEngine::default()
        .get("/api/asksage", &f("asksage"))
        .get("/api/asksage/tokens", &f("tokens"))
        .get("/api/asksage/datasets", &f("datasets"))
        .get("/api/asksage/personas", &f("personas"))
        .get("/api/auth", &f("provider-auth"))
        .get("/api/headroom", &f("headroom"))
        .get("/api/judgment", &f("judgment"))
        .get("/api/per-call-model", &f("per-call-model"))
        .get("/api/managed", &f("managed"))
        .get("/api/local-providers", &f("local-providers"))
        .post("/api/asksage", &f("asksage"))
        .post("/api/auth/key", &f("provider-auth"))
        .post("/api/headroom", &f("headroom-off"))
        .post("/api/judgment", &f("judgment-llm"))
        .post("/api/judgment/bans/reset", &f("judgment-llm"))
        .post("/api/per-call-model", &f("per-call-model-on"))
}

fn open(sec: &'static str, e: FakeEngine, size: Vec2) -> Harness<'static, St> {
    let mut h = harness(lucid_dark(), size, e, |a| show_card(a, "models", sec));
    h.run();
    h
}

fn toasts(h: &Harness<'_, St>) -> Vec<ToastOpts> {
    h.state().requests.take_toasts()
}

fn bodies(h: &Harness<'_, St>, path: &str) -> Vec<serde_json::Value> {
    h.state()
        .engine
        .calls_to(path)
        .into_iter()
        .filter(|c| c.method == Method::Post)
        .map(|c| serde_json::from_str(c.body.as_deref().unwrap_or("null")).expect("json body"))
        .collect()
}

fn shot(name: &str, sec: &'static str, title: &str, p: &'static Palette, size: Vec2) {
    let mut h = harness(p, size, engine(), |a| {
        if size == NARROW {
            panel(a);
        }
        a.open_to(sec);
    });
    h.run();
    h.run();
    support::evidence_card(&mut h, title, &format!("{name}-after"));
}

macro_rules! evidence {
    ($($test:ident: $name:literal, $sec:literal, $title:literal, $p:expr, $size:expr;)*) => {$(
        #[test]
        fn $test() {
            shot($name, $sec, $title, $p, $size);
        }
    )*};
}

evidence! {
    evidence_asksage_dark_wide: "SETTINGS-001-asksage-lucid-dark-wide", "asksage", "AskSage gov gateway", lucid_dark(), WIDE;
    evidence_asksage_dark_narrow: "SETTINGS-001-asksage-lucid-dark-narrow", "asksage", "AskSage gov gateway", lucid_dark(), NARROW;
    evidence_asksage_light_wide: "SETTINGS-001-asksage-lucid-light-wide", "asksage", "AskSage gov gateway", lucid_light(), WIDE;
    evidence_asksage_light_narrow: "SETTINGS-001-asksage-lucid-light-narrow", "asksage", "AskSage gov gateway", lucid_light(), NARROW;
    evidence_local_providers_dark_wide: "SETTINGS-268-local-providers-lucid-dark-wide", "localProviders", "Local Providers", lucid_dark(), WIDE;
    evidence_local_providers_dark_narrow: "SETTINGS-268-local-providers-lucid-dark-narrow", "localProviders", "Local Providers", lucid_dark(), NARROW;
    evidence_local_providers_light_wide: "SETTINGS-268-local-providers-lucid-light-wide", "localProviders", "Local Providers", lucid_light(), WIDE;
    evidence_local_providers_light_narrow: "SETTINGS-268-local-providers-lucid-light-narrow", "localProviders", "Local Providers", lucid_light(), NARROW;
    evidence_compression_dark_wide: "SETTINGS-273-compression-lucid-dark-wide", "compression", "Token compression", lucid_dark(), WIDE;
    evidence_compression_dark_narrow: "SETTINGS-273-compression-lucid-dark-narrow", "compression", "Token compression", lucid_dark(), NARROW;
    evidence_compression_light_wide: "SETTINGS-273-compression-lucid-light-wide", "compression", "Token compression", lucid_light(), WIDE;
    evidence_compression_light_narrow: "SETTINGS-273-compression-lucid-light-narrow", "compression", "Token compression", lucid_light(), NARROW;
    evidence_judgment_dark_wide: "SETTINGS-036-judgment-lucid-dark-wide", "judgment", "Judgment", lucid_dark(), WIDE;
    evidence_judgment_dark_narrow: "SETTINGS-036-judgment-lucid-dark-narrow", "judgment", "Judgment", lucid_dark(), NARROW;
    evidence_judgment_light_wide: "SETTINGS-036-judgment-lucid-light-wide", "judgment", "Judgment", lucid_light(), WIDE;
    evidence_judgment_light_narrow: "SETTINGS-036-judgment-lucid-light-narrow", "judgment", "Judgment", lucid_light(), NARROW;
    evidence_subagents_dark_wide: "SETTINGS-206-subagents-lucid-dark-wide", "subagents", "Subagents", lucid_dark(), WIDE;
    evidence_subagents_dark_narrow: "SETTINGS-206-subagents-lucid-dark-narrow", "subagents", "Subagents", lucid_dark(), NARROW;
    evidence_subagents_light_wide: "SETTINGS-206-subagents-lucid-light-wide", "subagents", "Subagents", lucid_light(), WIDE;
    evidence_subagents_light_narrow: "SETTINGS-206-subagents-lucid-light-narrow", "subagents", "Subagents", lucid_light(), NARROW;
}

#[test]
fn asksage_key_row_saves_and_refuses() {
    let mut h = open("asksage", engine(), WIDE);
    assert!(h.query_by_label("AskSage · Gov gateway").is_some());
    assert_eq!(
        h.get_by_label("ASKSAGE_API_KEY")
            .accesskit_node()
            .placeholder(),
        Some("saved ••a1b2 - type to replace")
    );
    // Empty: no call, a warning.
    h.get_all_by_role_and_label(Role::Button, "Save")
        .next()
        .expect("Save")
        .click();
    h.run();
    assert_eq!(bodies(&h, "/api/auth/key"), Vec::<serde_json::Value>::new());
    assert_eq!(toasts(&h)[0].title, "Nothing to save");
    h.get_by_label("ASKSAGE_API_KEY").click();
    h.run();
    h.get_by_label("ASKSAGE_API_KEY").type_text(" sk-gov-1 ");
    h.run();
    h.get_all_by_role_and_label(Role::Button, "Save")
        .next()
        .expect("Save")
        .click();
    h.run();
    h.run();
    assert_eq!(
        bodies(&h, "/api/auth/key"),
        vec![serde_json::json!({ "env": "ASKSAGE_API_KEY", "key": "sk-gov-1" })]
    );
    assert_eq!(toasts(&h)[0].title, "ASKSAGE_API_KEY saved");

    let e = engine().post("/api/auth/key", &f("key-refused"));
    let mut h = open("asksage", e, WIDE);
    h.get_by_label("ASKSAGE_API_KEY").click();
    h.run();
    h.get_by_label("ASKSAGE_API_KEY").type_text("x");
    h.run();
    h.get_all_by_role_and_label(Role::Button, "Save")
        .next()
        .expect("Save")
        .click();
    h.run();
    h.run();
    assert_eq!(toasts(&h)[0].title, "ASKSAGE_API_KEY not saved");
    // Clear posts an empty key, no toast.
    h.get_by_role_and_label(Role::Button, "Clear").click();
    h.run();
    h.run();
    assert_eq!(
        bodies(&h, "/api/auth/key").last(),
        Some(&serde_json::json!({ "env": "ASKSAGE_API_KEY", "key": "" }))
    );
    assert_eq!(toasts(&h), Vec::new());
}

#[test]
fn asksage_base_url_saves_with_toast() {
    let mut h = open("asksage", engine(), WIDE);
    h.get_by_label("AskSage base URL").click();
    h.run();
    h.key_press(egui::Key::End);
    h.get_by_label("AskSage base URL").type_text("/v2");
    h.run();
    h.get_by_role_and_label(Role::Button, "Save URL").click();
    h.run();
    h.run();
    assert_eq!(
        bodies(&h, "/api/asksage"),
        vec![serde_json::json!({ "baseUrl": "https://api.civ.asksage.ai/server/v2" })]
    );
    let t = toasts(&h);
    assert_eq!(t[0].title, "AskSage base URL saved");
    assert_eq!(t[0].desc, "https://api.civ.asksage.ai/server/v2");
}

#[test]
fn asksage_status_note_and_quota_strip_follow_configured() {
    let h = open("asksage", engine(), WIDE);
    assert!(
        h.query_by_label_contains("Gov gateway active - AskSage models appear")
            .is_some()
    );
    assert!(
        h.query_by_role_and_label(Role::Label, "AskSage Monthly Token Usage")
            .is_some()
    );
    assert!(h.query_by_label("120.0k / 200.0k").is_some());
    assert!(h.query_by_label("60% used · 80.0k left").is_some());

    let e = engine().get("/api/asksage", &f("asksage-off"));
    let h = open("asksage", e, WIDE);
    assert!(
        h.query_by_label_contains("Add your ASKSAGE_API_KEY above")
            .is_some()
    );
    assert!(
        h.query_by_role_and_label(Role::Label, "AskSage Monthly Token Usage")
            .is_none()
    );
    assert!(h.query_by_label_contains("Gov datasets").is_none());
}

#[test]
fn quota_spinner_stays_while_the_gateway_answers_null() {
    let e = engine().get("/api/asksage/tokens", &f("tokens-null"));
    let h = open("asksage", e, WIDE);
    assert!(
        h.query_by_label("reading usage from the gov gateway…")
            .is_some()
    );
}

#[test]
fn datasets_toggle_and_rag_persona() {
    let mut h = open("asksage", engine(), WIDE);
    h.get_by_label_contains("Gov datasets & persona").click();
    h.run();
    assert!(h.query_by_label_contains("1/2 selected").is_some());
    h.get_by_label("dod acq policy").click();
    h.run();
    h.run();
    assert_eq!(
        bodies(&h, "/api/asksage"),
        vec![
            serde_json::json!({ "datasets": ["user_custom_12_fed_regs_content", "user_custom_7_dod-acq__policy_content"] })
        ]
    );
    h.get_by_label("fed regs").click();
    h.run();
    h.run();
    assert_eq!(
        bodies(&h, "/api/asksage")[1],
        serde_json::json!({ "datasets": [] })
    );
    h.get_by_role_and_label(Role::ComboBox, "RAG persona")
        .click();
    h.run();
    h.get_by_label("#5 · Contracting officer who cite").click();
    h.run();
    h.run();
    assert_eq!(
        bodies(&h, "/api/asksage")[2],
        serde_json::json!({ "persona": "5" })
    );
    assert_eq!(toasts(&h)[0].title, "RAG persona #5");
}

#[test]
fn compression_toggle_posts_and_toasts() {
    let mut h = open("compression", engine(), WIDE);
    assert!(h.query_by_label("running · :8787").is_some());
    h.get_by_label("Compress context with headroom").click();
    h.run();
    h.run();
    assert_eq!(
        bodies(&h, "/api/headroom"),
        vec![serde_json::json!({ "enabled": false })]
    );
    let t = toasts(&h);
    assert_eq!(
        (t[0].title.as_str(), t[0].desc.as_str()),
        ("Compression off", "headroom proxy stopped.")
    );

    let e = engine().get("/api/headroom", &f("headroom-missing"));
    let h = open("compression", e, WIDE);
    assert!(h.query_by_label("Compress context with headroom").is_none());
    assert!(
        h.query_by_label_contains("pip install \"headroom-ai[proxy]\"")
            .is_some()
    );
}

#[test]
fn judgment_select_reset_and_typesafe_key() {
    let mut h = open("judgment", engine(), WIDE);
    assert!(h.query_by_label("TypeSafe · Jev judgment").is_some());
    assert!(h.query_by_label("TYPESAFE_API_KEY").is_some());
    assert!(
        h.query_by_label_contains(
            "judge chain lucid-lp-dgx/gpt-oss-120b -> anthropic/claude-sonnet-4-6"
        )
        .is_some()
    );
    assert!(h.query_by_label("2 failed").is_some());
    h.get_by_role_and_label(Role::ComboBox, "Judgment backend")
        .scroll_to_me();
    h.run();
    h.get_by_role_and_label(Role::ComboBox, "Judgment backend")
        .click();
    h.run();
    h.get_by_label("Your models - local providers, then the chat model")
        .click();
    h.run();
    h.run();
    assert_eq!(
        bodies(&h, "/api/judgment"),
        vec![serde_json::json!({ "mode": "llm" })]
    );
    let t = toasts(&h);
    assert_eq!(t[0].title, "Judgment backend: llm");
    assert!(
        h.query_by_label_contains("omp is told llm: judge chain")
            .is_some()
    );

    let mut h = open("judgment", engine(), WIDE);
    h.get_by_role_and_label(Role::Button, "Ask them again")
        .scroll_to_me();
    h.run();
    h.get_by_role_and_label(Role::Button, "Ask them again")
        .click();
    h.run();
    h.run();
    assert_eq!(
        h.state().engine.calls_to("/api/judgment/bans/reset").len(),
        1
    );
    assert_eq!(toasts(&h)[0].title, "Local judges reset");
    assert!(h.query_by_label("2 failed").is_none());
}

#[test]
fn judgment_locked_shows_the_clamp_and_disables_the_select() {
    let e = engine().get("/api/judgment", &f("judgment-locked"));
    let h = open("judgment", e, WIDE);
    assert!(
        h.query_by_label_contains("AskSage lockdown is on: judgments are pinned")
            .is_some()
    );
    assert!(
        h.query_by_label_contains("omp is told llm (clamped by lockdown)")
            .is_some()
    );
    let combo = h.get_by_role_and_label(Role::ComboBox, "Judgment backend");
    assert!(combo.accesskit_node().is_disabled());
}

#[test]
fn judgment_failed_save_warns() {
    let e = engine().fail(Method::Post, "/api/judgment", "down");
    let mut h = open("judgment", e, WIDE);
    h.get_by_role_and_label(Role::ComboBox, "Judgment backend")
        .scroll_to_me();
    h.run();
    h.get_by_role_and_label(Role::ComboBox, "Judgment backend")
        .click();
    h.run();
    h.get_by_label("None - no judge model (default)").click();
    h.run();
    h.run();
    assert_eq!(toasts(&h)[0].title, "Couldn't save judgment backend");
}

#[test]
fn subagents_select_and_clamp() {
    let mut h = open("subagents", engine(), WIDE);
    h.get_by_role_and_label(Role::ComboBox, "Subagents may pick their model")
        .click();
    h.run();
    h.get_by_label("On - the agent picks per subagent").click();
    h.run();
    h.run();
    assert_eq!(
        bodies(&h, "/api/per-call-model"),
        vec![serde_json::json!({ "setting": "on" })]
    );
    assert_eq!(toasts(&h)[0].title, "Per-call model choice: on");
    assert!(h.query_by_label("omp is told on.").is_some());

    let e = engine().get("/api/per-call-model", &f("per-call-model-locked"));
    let h = open("subagents", e, WIDE);
    assert!(
        h.query_by_label_contains("Your saved choice (on) is kept and takes effect again")
            .is_some()
    );
    assert!(h.query_by_label("omp is told off (clamped).").is_some());
}

#[test]
fn local_providers_card_lists_and_adds() {
    let mut h = open("localProviders", engine(), WIDE);
    h.run();
    assert!(
        h.query_by_label(lucid_ui::areas::providers::local_ui::INTRO)
            .is_some(),
        "the list is in the card"
    );
    h.get_by_label("Add a local provider").click();
    h.run();
    assert!(h.query_by_label("Add provider").is_some(), "add form open");
}

#[test]
fn lockdown_toggle_refuses_without_a_route() {
    let e = engine().get("/api/asksage", &f("asksage-off"));
    let mut h = open("asksage", e, WIDE);
    h.get_by_label("CUI lockdown").click();
    h.run();
    h.run();
    assert_eq!(h.state().engine.calls_to("/api/local-providers").len(), 1);
    assert_eq!(bodies(&h, "/api/asksage"), Vec::<serde_json::Value>::new());
    assert_eq!(toasts(&h)[0].title, "CUI lockdown needs an allowed route");
}

#[test]
fn lockdown_toggle_turns_on_with_an_enclave_and_off() {
    let e = engine()
        .get("/api/asksage", &f("asksage-off"))
        .get("/api/local-providers", &f("local-providers-enclave"));
    let mut h = open("asksage", e, WIDE);
    h.get_by_label("CUI lockdown").click();
    h.run();
    h.run();
    assert_eq!(
        bodies(&h, "/api/asksage"),
        vec![serde_json::json!({ "only": true })]
    );
    assert_eq!(toasts(&h)[0].title, "CUI lockdown ON");

    let e = engine().post("/api/asksage", &f("asksage-off"));
    let mut h = open("asksage", e, WIDE);
    h.get_by_label("CUI lockdown").click();
    h.run();
    h.run();
    assert_eq!(
        bodies(&h, "/api/asksage"),
        vec![serde_json::json!({ "only": false })]
    );
    assert_eq!(toasts(&h)[0].title, "CUI lockdown off");
}

#[test]
fn lockdown_toggle_is_disabled_under_an_org_lock() {
    let e = engine().get("/api/managed", &f("managed-locked"));
    let h = open("asksage", e, WIDE);
    assert!(
        h.get_by_label("CUI lockdown")
            .accesskit_node()
            .is_disabled()
    );
    assert!(
        h.query_by_label("Managed by Acme Defense - gov-gateway-only routing is enforced.")
            .is_some()
    );
}

#[test]
fn quota_strip_and_datasets_reload_after_the_key_lands() {
    let e = engine().get("/api/asksage", &f("asksage-off"));
    let mut h = open("asksage", e, WIDE);
    assert!(
        h.query_by_role_and_label(Role::Label, "AskSage Monthly Token Usage")
            .is_none()
    );
    h.state_mut()
        .engine
        .routes
        .push((Method::Get, "/api/asksage".to_owned(), Ok(f("asksage"))));
    h.get_by_label("ASKSAGE_API_KEY").click();
    h.run();
    h.get_by_label("ASKSAGE_API_KEY").type_text("sk-gov-1");
    h.run();
    h.get_all_by_role_and_label(Role::Button, "Save")
        .next()
        .expect("Save")
        .click();
    for _ in 0..3 {
        h.run();
    }
    assert!(h.query_by_label("120.0k / 200.0k").is_some());
    assert!(
        h.query_by_label_contains("Gov datasets & persona")
            .is_some()
    );
}

#[test]
fn datasets_post_keeps_the_engine_order() {
    let e = engine().get("/api/asksage", &f("asksage-persona"));
    let mut h = open("asksage", e, WIDE);
    h.get_by_label_contains("Gov datasets & persona").click();
    h.run();
    h.get_by_label("fed regs").click();
    h.run();
    h.run();
    assert_eq!(
        bodies(&h, "/api/asksage"),
        vec![
            serde_json::json!({ "datasets": ["user_custom_7_dod-acq__policy_content", "user_custom_12_fed_regs_content"] })
        ]
    );
}

#[test]
fn datasets_empty_state() {
    // `sel.size` counts saved datasets the account no longer lists (kept): 1/0.
    let e = engine().get("/api/asksage/datasets", &f("datasets-empty"));
    let mut h = open("asksage", e, WIDE);
    h.get_by_label_contains("Gov datasets & persona").click();
    h.run();
    assert!(h.query_by_label_contains("1/0 selected").is_some());
    assert!(h.query_by_label("No datasets on this account.").is_some());
}

#[test]
fn rag_persona_cleared() {
    let e = engine().get("/api/asksage", &f("asksage-persona"));
    let mut h = open("asksage", e, WIDE);
    h.get_by_label_contains("Gov datasets & persona").click();
    h.run();
    h.get_by_role_and_label(Role::ComboBox, "RAG persona")
        .click();
    h.run();
    h.get_by_label("No persona - plain grounded RAG").click();
    h.run();
    h.run();
    assert_eq!(
        bodies(&h, "/api/asksage"),
        vec![serde_json::json!({ "persona": "" })]
    );
    assert_eq!(toasts(&h)[0].title, "RAG persona cleared");
}

#[test]
fn base_url_placeholder_when_blank() {
    let mut h = open("asksage", engine(), WIDE);
    h.get_by_label("AskSage base URL").click();
    h.run();
    h.get_by_label("AskSage base URL")
        .set_text_value_accesskit("");
    h.run();
    h.run();
    let field = h.get_by_label("AskSage base URL");
    assert_eq!(field.value().as_deref(), Some(""));
    assert_eq!(
        field.accesskit_node().placeholder(),
        Some("https://api.civ.asksage.ai/server")
    );
}

#[test]
fn judge_chain_follows_a_typesafe_key_save() {
    let mut h = open("judgment", engine(), WIDE);
    h.state_mut().engine.routes.push((
        Method::Get,
        "/api/judgment".to_owned(),
        Ok(f("judgment-keyed")),
    ));
    h.get_by_label("TYPESAFE_API_KEY").click();
    h.run();
    h.get_by_label("TYPESAFE_API_KEY").type_text("ts-1");
    h.run();
    h.get_by_role_and_label(Role::Button, "Save").click();
    for _ in 0..3 {
        h.run();
    }
    assert_eq!(
        bodies(&h, "/api/auth/key"),
        vec![serde_json::json!({ "env": "TYPESAFE_API_KEY", "key": "ts-1" })]
    );
    assert!(
        h.query_by_label_contains("judge chain typesafe/jev -> lucid-lp-dgx/gpt-oss-120b")
            .is_some()
    );
}

#[test]
fn subagents_org_model_policy_note() {
    let e = engine().get("/api/per-call-model", &f("per-call-model-org"));
    let h = open("subagents", e, WIDE);
    assert!(
        h.query_by_label_contains("Your organization limits which models can be used")
            .is_some()
    );
    assert!(
        h.query_by_label_contains("Your saved choice (eval) is kept.")
            .is_some()
    );
    assert!(h.query_by_label("omp is told off (clamped).").is_some());
}

#[test]
fn not_saved_toast_lasts_and_clear_empties_the_field() {
    let e = engine().post("/api/auth/key", &f("key-refused"));
    let mut h = open("asksage", e, WIDE);
    h.get_by_label("ASKSAGE_API_KEY").click();
    h.run();
    h.get_by_label("ASKSAGE_API_KEY").type_text("x");
    h.run();
    h.get_all_by_role_and_label(Role::Button, "Save")
        .next()
        .expect("Save")
        .click();
    h.run();
    h.run();
    assert_eq!(toasts(&h)[0].timeout_ms, Some(6000.0));
    h.get_by_role_and_label(Role::Button, "Clear").click();
    h.run();
    h.run();
    assert_eq!(
        h.get_by_label("ASKSAGE_API_KEY").value().as_deref(),
        Some("")
    );
}

#[test]
fn lockdown_is_switched_on_even_when_settings_closes_right_after_the_click() {
    let e = engine()
        .get("/api/asksage", &f("asksage-off"))
        .get("/api/local-providers", &f("local-providers-enclave"));
    let mut h = open("asksage", e, WIDE);
    h.get_by_label("CUI lockdown").click();
    h.step();
    assert_eq!(bodies(&h, "/api/asksage"), Vec::<serde_json::Value>::new());
    h.state_mut().closed = true;
    h.run();
    assert_eq!(
        bodies(&h, "/api/asksage"),
        vec![serde_json::json!({ "only": true })]
    );
}

#[test]
fn lockdown_is_not_announced_when_the_save_fails() {
    let e = engine()
        .get("/api/asksage", &f("asksage-off"))
        .get("/api/local-providers", &f("local-providers-enclave"))
        .fail(Method::Post, "/api/asksage", "boom");
    let mut h = open("asksage", e, WIDE);
    h.get_by_label("CUI lockdown").click();
    h.run();
    h.run();
    let titles: Vec<String> = toasts(&h).into_iter().map(|t| t.title).collect();
    assert_eq!(titles, ["CUI lockdown not changed"]);
}

#[test]
fn lockdown_waits_for_the_organizations_policy() {
    let e = engine().fail(Method::Get, "/api/managed", "boom");
    let h = open("asksage", e, WIDE);
    assert!(
        h.get_by_label("CUI lockdown")
            .accesskit_node()
            .is_disabled()
    );
}
