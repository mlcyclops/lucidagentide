// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Semantic search and Voice cards against fixture engine replies, driven with real input.
//! Reply shapes follow the route handlers: `/api/embeddings-config`, `/api/embeddings/test`,
//! `/api/embeddings/reindex` (desktop/dev.ts:6117, :6164, :6177); `/api/voice-settings`
//! (desktop/dev.ts:4221), `/api/voices` (:4288), `/api/voice/endpoints` and `/activate` (:4316,
//! :4331), `/api/whisper/status` and `/remove` (:4366, :4386); `/api/auth` and `/api/auth/key`
//! (:6210, :6211). All wrap their value as `{ ok, data }`.

#[path = "settings_support.rs"]
mod support;

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use lucid_ui::areas::chat::voice::{VoiceFlagsSet, VoiceSettingsSaved};
use lucid_ui::areas::{Method, ShellEvent};
use lucid_ui_kit::theme::{Palette, lucid_dark, lucid_light};
use lucid_ui_kit::widgets::ToastTone;
use serde_json::Value;
use support::{FakeEngine, NARROW, St, WIDE, evidence, fixture, harness, panel, saying, show_card};

fn kv(name: &str) -> String {
    fixture(&format!("knowvoice/{name}"))
}

fn emb_engine(cfg: &str) -> FakeEngine {
    FakeEngine::default().get("/api/embeddings-config", &kv(cfg))
}

fn voice_engine() -> FakeEngine {
    FakeEngine::default()
        .get("/api/auth", &kv("auth-status.json"))
        .get("/api/voice-settings", &kv("voice-settings.json"))
        .get("/api/voices", &kv("voices.json"))
        .get("/api/whisper/status", &kv("whisper-status.json"))
        .get("/api/voice/endpoints", &kv("voice-endpoints.json"))
}

fn open(
    p: &'static Palette,
    size: egui::Vec2,
    e: FakeEngine,
    cat: &'static str,
    sec: &'static str,
) -> Harness<'static, St> {
    // The narrow size is the side panel's.
    let mut h = harness(p, size, e, |a| {
        if size == NARROW {
            panel(a);
        }
        show_card(a, cat, sec);
    });
    h.run();
    h
}

fn body(h: &Harness<'_, St>, path: &str) -> Value {
    let calls = posts(h, path);
    let c = calls.last().unwrap_or_else(|| panic!("no call to {path}"));
    serde_json::from_str(c.body.as_deref().unwrap_or("null")).unwrap_or(Value::Null)
}

fn posts(h: &Harness<'_, St>, path: &str) -> Vec<lucid_ui::areas::EngineCall> {
    h.state()
        .engine
        .calls_to(path)
        .into_iter()
        .filter(|c| c.method == Method::Post)
        .collect()
}

fn toasts(h: &Harness<'_, St>) -> Vec<(String, String, ToastTone)> {
    h.state()
        .requests
        .take_toasts()
        .into_iter()
        .map(|t| (t.title, t.desc, t.tone))
        .collect()
}

#[test]
fn evidence_embeddings_dark_wide() {
    let mut h = open(
        lucid_dark(),
        WIDE,
        emb_engine("embeddings-config.json"),
        "knowledge",
        "embeddings",
    );
    evidence(&mut h, "SETTINGS-124-embeddings-lucid-dark-wide-after");
}

#[test]
fn evidence_embeddings_dark_narrow() {
    let mut h = open(
        lucid_dark(),
        NARROW,
        emb_engine("embeddings-config.json"),
        "knowledge",
        "embeddings",
    );
    evidence(&mut h, "SETTINGS-124-embeddings-lucid-dark-narrow-after");
}

#[test]
fn evidence_embeddings_light_wide() {
    let mut h = open(
        lucid_light(),
        WIDE,
        emb_engine("embeddings-config.json"),
        "knowledge",
        "embeddings",
    );
    evidence(&mut h, "SETTINGS-124-embeddings-lucid-light-wide-after");
}

#[test]
fn evidence_embeddings_light_narrow() {
    let mut h = open(
        lucid_light(),
        NARROW,
        emb_engine("embeddings-config.json"),
        "knowledge",
        "embeddings",
    );
    evidence(&mut h, "SETTINGS-124-embeddings-lucid-light-narrow-after");
}

#[test]
fn evidence_voice_dark_wide() {
    let mut h = open(lucid_dark(), WIDE, voice_engine(), "voice", "voice");
    evidence(&mut h, "SETTINGS-035-voice-lucid-dark-wide-after");
}

#[test]
fn evidence_voice_dark_narrow() {
    let mut h = open(lucid_dark(), NARROW, voice_engine(), "voice", "voice");
    evidence(&mut h, "SETTINGS-035-voice-lucid-dark-narrow-after");
}

#[test]
fn evidence_voice_light_wide() {
    let mut h = open(lucid_light(), WIDE, voice_engine(), "voice", "voice");
    evidence(&mut h, "SETTINGS-035-voice-lucid-light-wide-after");
}

#[test]
fn evidence_voice_light_narrow() {
    let mut h = open(lucid_light(), NARROW, voice_engine(), "voice", "voice");
    evidence(&mut h, "SETTINGS-035-voice-lucid-light-narrow-after");
}

#[test]
fn embeddings_pill_and_reindex_follow_the_engine() {
    let h = open(
        lucid_dark(),
        WIDE,
        emb_engine("embeddings-config.json"),
        "knowledge",
        "embeddings",
    );
    assert!(h.query_by_label("active").is_some());
    assert!(h.query_by_label("Re-index knowledge graphs").is_some());
    let h = open(
        lucid_dark(),
        WIDE,
        emb_engine("embeddings-needs-key.json"),
        "knowledge",
        "embeddings",
    );
    assert!(h.query_by_label("needs a key / relaunch").is_some());
    assert!(
        h.query_by_label("Re-index knowledge graphs").is_none(),
        "only when active"
    );
    let h = open(
        lucid_dark(),
        WIDE,
        emb_engine("embeddings-off.json"),
        "knowledge",
        "embeddings",
    );
    assert!(h.query_by_label("off").is_some());
}

#[test]
fn embeddings_test_fills_dims_and_toasts() {
    let e = emb_engine("embeddings-config.json")
        .post("/api/embeddings/test", &kv("embeddings-test-ok.json"));
    let mut h = open(lucid_dark(), WIDE, e, "knowledge", "embeddings");
    h.get_by_label("Test").click();
    h.run();
    h.run();
    let b = body(&h, "/api/embeddings/test");
    assert_eq!(b["baseUrl"], "http://localhost:11434/v1");
    assert_eq!(b["model"], "nomic-embed-text");
    assert_eq!(b["authKind"], "none");
    assert!(b.get("secret").is_none(), "no inline key typed");
    assert_eq!(toasts(&h)[0].0, "Endpoint reachable");
    assert_eq!(
        h.get_by_role_and_label(Role::TextInput, "Dims")
            .value()
            .as_deref(),
        Some("1024")
    );
}

#[test]
fn embeddings_test_failure_shows_the_engine_reason() {
    let e = emb_engine("embeddings-config.json")
        .post("/api/embeddings/test", &kv("embeddings-test-fail.json"));
    let mut h = open(lucid_dark(), WIDE, e, "knowledge", "embeddings");
    h.get_by_label("Test").click();
    h.run();
    let t = toasts(&h);
    assert_eq!(
        (t[0].0.as_str(), t[0].1.as_str()),
        (
            "Couldn't reach the endpoint",
            "connect ECONNREFUSED 127.0.0.1:11434"
        )
    );
}

#[test]
fn embeddings_missing_fields_never_call() {
    let mut h = open(
        lucid_dark(),
        WIDE,
        emb_engine("embeddings-off.json"),
        "knowledge",
        "embeddings",
    );
    h.get_by_label("Test").click();
    h.run();
    assert_eq!(toasts(&h)[0].0, "Missing fields");
    h.get_by_label("Enable semantic search").click();
    h.run();
    h.get_by_label("Save").click();
    h.run();
    assert_eq!(
        toasts(&h)[0].1,
        "Base URL, model, and dimension are required to enable semantic search."
    );
    assert_eq!(h.state().engine.calls_to("/api/embeddings/test"), vec![]);
    assert_eq!(posts(&h, "/api/embeddings-config"), vec![]);
}

#[test]
fn embeddings_save_posts_the_form_and_reloads() {
    let e = emb_engine("embeddings-config.json")
        .post("/api/embeddings-config", &kv("embeddings-off.json"));
    let mut h = open(lucid_dark(), WIDE, e, "knowledge", "embeddings");
    h.get_by_label("Enable semantic search").click();
    h.run();
    h.get_by_label("Save").click();
    h.run();
    h.run();
    let b = body(&h, "/api/embeddings-config");
    assert_eq!(b["config"]["enabled"], false);
    assert_eq!(b["config"]["dim"], 768);
    assert_eq!(b["config"]["authKind"], "none");
    assert_eq!(toasts(&h)[0].0, "Semantic search off");
    assert_eq!(
        h.state().engine.calls_to("/api/embeddings-config").len(),
        3,
        "get, post, reload"
    );
}

// `/api/vault/put` (desktop/vault_routes.ts:117) answers the stored entry's metadata.
#[test]
fn embeddings_cloud_key_is_vaulted_then_saved_with_its_ref() {
    let e = emb_engine("embeddings-needs-key.json")
        .post("/api/vault/put", &kv("vault-put.json"))
        .post("/api/embeddings-config", &kv("embeddings-needs-key.json"));
    let mut h = open(lucid_dark(), WIDE, e, "knowledge", "embeddings");
    h.get_by_label("Embeddings API key").click();
    h.get_by_label("Embeddings API key").type_text("sk-test");
    h.run();
    h.get_by_label("Save").click();
    h.run();
    h.run();
    let put = body(&h, "/api/vault/put");
    assert_eq!(
        (put["ref"].as_str(), put["value"].as_str()),
        (Some("embeddings_key"), Some("sk-test"))
    );
    let b = body(&h, "/api/embeddings-config");
    assert_eq!(b["config"]["vaultRef"], "embeddings_key");
    assert_eq!(b["config"]["authKind"], "bearer");
    let t = toasts(&h);
    assert_eq!(
        t[0].1,
        "Cloud key vaulted - relaunch to apply, then re-ingest a KG to build the index."
    );
}

const ASKS: &str = r#"{"ok":true,"data":{"config":null,"active":false,"error":"confirm https://new.example first: why","confirm":{"origin":"https://new.example","vaultRef":"embeddings_key","reasons":["why"]}}}"#;

#[test]
fn embeddings_a_second_save_says_yes_to_the_host() {
    let e = emb_engine("embeddings-needs-key.json").post("/api/embeddings-config", ASKS);
    let mut h = open(lucid_dark(), WIDE, e, "knowledge", "embeddings");
    h.get_by_label("Save").click();
    h.run();
    h.run();
    let t = toasts(&h);
    assert_eq!(t[0].0, "Not saved yet: confirm the host");
    assert!(t[0].1.contains("https://new.example"), "{}", t[0].1);
    assert_eq!(posts(&h, "/api/embeddings-config").len(), 1);
    h.get_by_label("Save").click();
    h.run();
    h.run();
    let sent = posts(&h, "/api/embeddings-config");
    assert_eq!(sent.len(), 2);
    let sent: Vec<serde_json::Value> = sent
        .iter()
        .map(|c| serde_json::from_str(c.body.as_deref().expect("a body")).expect("json"))
        .collect();
    assert!(sent[0].get("confirmOrigin").is_none());
    assert_eq!(sent[1]["confirmOrigin"], "https://new.example");
    assert_eq!(sent[1]["confirmVaultRef"], "embeddings_key");
}

#[test]
fn embeddings_a_key_typed_beside_the_address_says_yes_once() {
    let e = emb_engine("embeddings-needs-key.json")
        .post("/api/vault/put", &kv("vault-put.json"))
        .post("/api/embeddings-config", ASKS);
    let mut h = open(lucid_dark(), WIDE, e, "knowledge", "embeddings");
    h.get_by_label("Embeddings API key").click();
    h.get_by_label("Embeddings API key").type_text("sk-test");
    h.run();
    h.get_by_label("Save").click();
    for _ in 0..5 {
        h.run();
    }
    assert_eq!(posts(&h, "/api/embeddings-config").len(), 2);
    let b = body(&h, "/api/embeddings-config");
    assert_eq!(b["confirmOrigin"], "https://new.example");
}

#[test]
fn embeddings_key_the_vault_refuses_saves_nothing() {
    let e = emb_engine("embeddings-needs-key.json").fail(
        Method::Post,
        "/api/vault/put",
        "the secret was not stored",
    );
    let mut h = open(lucid_dark(), WIDE, e, "knowledge", "embeddings");
    h.get_by_label("Embeddings API key").click();
    h.get_by_label("Embeddings API key").type_text("sk-test");
    h.run();
    h.get_by_label("Save").click();
    h.run();
    let t = toasts(&h);
    assert_eq!(
        (t[0].0.as_str(), t[0].2),
        ("Couldn't save key", ToastTone::Danger)
    );
    assert_eq!(posts(&h, "/api/embeddings-config"), vec![], "nothing saved");
}

#[test]
fn embeddings_reindex_toasts_counts() {
    let e = emb_engine("embeddings-config.json")
        .post("/api/embeddings/reindex", &kv("embeddings-reindex.json"));
    let mut h = open(lucid_dark(), WIDE, e, "knowledge", "embeddings");
    h.get_by_label("Re-index knowledge graphs").click();
    h.run();
    let t = toasts(&h);
    assert_eq!(
        (t[0].0.as_str(), t[0].1.as_str()),
        (
            "Semantic index rebuilt",
            "40 passages across 1 knowledge graph."
        )
    );
}

#[test]
fn voice_shows_key_engines_whisper_and_voices() {
    let h = open(lucid_dark(), WIDE, voice_engine(), "voice", "voice");
    assert!(h.query_by_label("ElevenLabs · Voice").is_some());
    assert!(h.query_by_label("key ••a1b2").is_some());
    assert!(
        h.query_by_role_and_label(Role::TextInput, "Whisper URL")
            .is_some(),
        "STT = whisper shows its URL"
    );
    assert!(
        h.query_by_role_and_label(Role::TextInput, "dots.tts URL")
            .is_none(),
        "only for dots.tts"
    );
    assert!(h.query_by_label("Local Whisper").is_some());
    assert!(h.query_by_label("Installed models").is_some());
    assert!(
        h.query_by_label("not offered").is_some(),
        "medium is remove-only"
    );
    assert!(h.query_by_label("1533 MB").is_some());
    assert!(
        h.query_by_label("78 MB").is_some(),
        "real disk size, rounded"
    );
}

#[test]
fn turning_auto_speak_off_clears_conversation() {
    let e = voice_engine().post("/api/voice-settings", &kv("voice-settings-dots.json"));
    let mut h = open(lucid_dark(), WIDE, e, "voice", "voice");
    h.get_by_label_contains("Read every reply aloud")
        .scroll_to_me();
    h.run();
    h.get_by_label_contains("Read every reply aloud").click();
    h.run();
    let b = body(&h, "/api/voice-settings");
    assert_eq!(b["ttsAutoSpeak"], false);
    assert_eq!(b["ttsReadAloudChosen"], true);
    h.run();
    // The reply (auto-speak off) disables the dependent boxes.
    assert!(
        h.get_by_label_contains("Hands-free turn-taking")
            .accesskit_node()
            .is_disabled()
    );
}

#[test]
fn choosing_dots_tts_shows_its_url_and_endpoints() {
    let e = voice_engine().post("/api/voice-settings", &kv("voice-settings-dots.json"));
    let mut h = open(lucid_dark(), WIDE, e, "voice", "voice");
    h.get_by_role_and_label(Role::ComboBox, "TTS engine")
        .click();
    h.run();
    h.get_by_label("dots.tts - self-hosted DGX, your cloned voices")
        .click();
    h.run();
    h.run();
    assert_eq!(body(&h, "/api/voice-settings")["ttsProvider"], "dots-tts");
    assert!(
        h.query_by_role_and_label(Role::TextInput, "dots.tts URL")
            .is_some()
    );
    assert!(
        h.query_by_label_contains("Skipped: bad.json: carries a credential-like field")
            .is_some()
    );
}

#[test]
fn unready_tts_engine_is_greyed() {
    let mut h = open(lucid_dark(), WIDE, voice_engine(), "voice", "voice");
    h.get_by_role_and_label(Role::ComboBox, "TTS engine")
        .click();
    h.run();
    assert!(
        h.get_by_role_and_label(Role::Button, "ChatGPT / OpenAI - cloud")
            .accesskit_node()
            .is_disabled()
    );
    assert!(
        !h.get_by_role_and_label(Role::Button, "Kokoro - offline, air-gap")
            .accesskit_node()
            .is_disabled()
    );
}

#[test]
fn activating_an_endpoint_toasts_its_url() {
    let e = FakeEngine::default()
        .get("/api/auth", &kv("auth-status.json"))
        .get("/api/voice-settings", &kv("voice-settings-dots.json"))
        .get("/api/voices", &kv("voices-empty.json"))
        .get("/api/whisper/status", &kv("whisper-status.json"))
        .get("/api/voice/endpoints", &kv("voice-endpoints.json"))
        .post(
            "/api/voice/endpoints/activate",
            &kv("voice-endpoint-activate.json"),
        );
    let mut h = open(lucid_dark(), WIDE, e, "voice", "voice");
    assert!(
        h.query_by_label_contains("No dots.tts service answered")
            .is_some(),
        "engine note when no voices"
    );
    h.get_by_role_and_label(Role::ComboBox, "Endpoints").click();
    h.run();
    h.get_by_label("DGX A (http://127.0.0.1:8085)").click();
    h.run();
    assert_eq!(body(&h, "/api/voice/endpoints/activate")["id"], "dgx-a");
    let t = toasts(&h);
    assert_eq!(
        t[0].1,
        "dots.tts now speaks through http://127.0.0.1:8085. Pick a voice below."
    );
    assert!(saved(&h), "the conversation is told");
}

/// Whether the card told the conversation the voice settings changed.
fn saved(h: &Harness<'_, St>) -> bool {
    h.state()
        .requests
        .take_events()
        .contains(&ShellEvent::of(VoiceSettingsSaved))
}

#[test]
fn a_voice_save_that_lands_after_close_tells_the_conversation() {
    let mut e = voice_engine().post("/api/voice-settings", &kv("voice-settings-dots.json"));
    e.hold(Method::Post, "/api/voice-settings");
    let mut h = open(lucid_dark(), WIDE, e, "voice", "voice");
    h.get_by_label_contains("Read every reply aloud")
        .scroll_to_me();
    h.run();
    h.get_by_label_contains("Read every reply aloud").click();
    h.run();
    let _ = saved(&h);
    h.state_mut().closed = true;
    h.run();
    h.state().engine.release();
    h.run();
    assert!(saved(&h));
}

#[test]
fn a_read_aloud_switch_tells_the_conversation_at_the_press() {
    let mut e = voice_engine();
    e.hold(Method::Post, "/api/voice-settings");
    let mut h = open(lucid_dark(), WIDE, e, "voice", "voice");
    h.get_by_label_contains("Read every reply aloud")
        .scroll_to_me();
    h.run();
    h.get_by_label_contains("Read every reply aloud").click();
    h.run();
    let off = VoiceFlagsSet {
        auto: Some(false),
        conversation: None,
    };
    let events = h.state().requests.take_events();
    assert!(events.contains(&ShellEvent::of(off)), "{events:?}");
    assert!(!events.contains(&ShellEvent::of(VoiceSettingsSaved)));
}

#[test]
fn favorite_toggles_the_selected_voice() {
    let e = voice_engine().post("/api/voice-settings", &kv("voice-settings.json"));
    let mut h = open(lucid_dark(), WIDE, e, "voice", "voice");
    h.get_by_label("Favorite").click();
    h.run();
    assert_eq!(
        body(&h, "/api/voice-settings")["ttsVoiceFavorites"],
        serde_json::json!([])
    );
    assert_eq!(toasts(&h)[0].0, "Removed from favorites");
}

#[test]
fn elevenlabs_key_saves_through_the_engine() {
    let e = voice_engine().post("/api/auth/key", &kv("auth-key-saved.json"));
    let mut h = open(lucid_dark(), WIDE, e, "voice", "voice");
    h.get_by_label("ELEVENLABS_API_KEY").click();
    h.get_by_label("ELEVENLABS_API_KEY").type_text("el-key");
    h.run();
    h.get_by_role_and_label(Role::Button, "Save").click();
    h.run();
    let b = body(&h, "/api/auth/key");
    assert_eq!(
        (b["env"].as_str(), b["key"].as_str()),
        (Some("ELEVENLABS_API_KEY"), Some("el-key"))
    );
    assert_eq!(toasts(&h)[0].0, "ELEVENLABS_API_KEY saved");
}

#[test]
fn removing_a_whisper_model_posts_its_tier() {
    let e = voice_engine().post("/api/whisper/remove", &kv("whisper-remove.json"));
    let mut h = open(lucid_dark(), WIDE, e, "voice", "voice");
    let removes = h.get_all(saying("Remove")).count();
    assert_eq!(removes, 2, "tiny and medium are installed, neither in use");
    h.get_all(saying("Remove")).nth(1).unwrap().click();
    h.run();
    assert_eq!(body(&h, "/api/whisper/remove")["tier"], "medium");
    assert_eq!(
        toasts(&h)[0].1,
        "The medium weights were deleted from disk."
    );
}

#[test]
fn a_model_keeps_its_remove_when_the_one_above_it_goes() {
    let removes = |status: &str| {
        let e = FakeEngine::default()
            .get("/api/auth", &kv("auth-status.json"))
            .get("/api/voice-settings", &kv("voice-settings.json"))
            .get("/api/voices", &kv("voices.json"))
            .get("/api/whisper/status", status)
            .get("/api/voice/endpoints", &kv("voice-endpoints.json"));
        let h = open(lucid_dark(), WIDE, e, "voice", "voice");
        let ids: Vec<_> = h
            .get_all(saying("Remove"))
            .map(|n| n.accesskit_node().id())
            .collect();
        ids
    };
    let both = kv("whisper-status.json");
    let tiny = r#""label":"Tiny (75 MB)","runnable":true,"installed":true"#;
    assert!(both.contains(tiny));
    let gone = r#""label":"Tiny (75 MB)","runnable":true,"installed":false"#;
    let medium_only = both.replacen(tiny, gone, 1);
    let all = removes(&both);
    assert_eq!(all.len(), 2);
    // A press that began on a button is taken by the button with its id on release.
    assert_eq!(removes(&medium_only), all[1..], "each model keeps its own");
}

fn dots_engine() -> FakeEngine {
    FakeEngine::default()
        .get("/api/auth", &kv("auth-status.json"))
        .get("/api/voice-settings", &kv("voice-settings-dots.json"))
        .get("/api/voices", &kv("voices-empty.json"))
        .get("/api/whisper/status", &kv("whisper-status.json"))
        .get("/api/voice/endpoints", &kv("voice-endpoints.json"))
}

#[test]
fn pasted_endpoint_imports_or_is_rejected() {
    for (fx, title) in [
        ("voice-endpoint-import.json", "Endpoint imported"),
        ("voice-endpoint-import-rejected.json", "Import rejected"),
    ] {
        let e = dots_engine().post("/api/voice/endpoints/import", &kv(fx));
        let mut h = open(lucid_dark(), WIDE, e, "voice", "voice");
        h.get_by_label("Endpoint JSON").scroll_to_me();
        h.run();
        h.get_by_label("Endpoint JSON").click();
        h.get_by_label("Endpoint JSON")
            .type_text("{\"id\":\"dgx-b\"}");
        h.run();
        h.get_by_role_and_label(Role::Button, "Import").click();
        h.run();
        assert_eq!(
            body(&h, "/api/voice/endpoints/import")["json"],
            "{\"id\":\"dgx-b\"}"
        );
        assert_eq!(toasts(&h)[0].0, title);
    }
}

#[test]
fn second_save_keeps_the_vault_ref_from_the_save_reply() {
    // The GET still answers the old config (no vaultRef); the save reply carries the new one.
    let e = emb_engine("embeddings-config.json")
        .post("/api/embeddings-config", &kv("embeddings-needs-key.json"));
    let mut h = open(lucid_dark(), WIDE, e, "knowledge", "embeddings");
    for _ in 0..2 {
        h.get_by_label("Save").click();
        h.run();
        h.run();
    }
    let saves = posts(&h, "/api/embeddings-config");
    assert_eq!(saves.len(), 2);
    let second: Value =
        serde_json::from_str(saves[1].body.as_deref().unwrap_or("")).unwrap_or(Value::Null);
    assert_eq!(second["config"]["vaultRef"], "embeddings_key");
}

#[test]
fn auth_select_sends_the_api_key_header_kind() {
    let e = emb_engine("embeddings-config.json")
        .post("/api/embeddings-config", &kv("embeddings-config.json"));
    let mut h = open(lucid_dark(), WIDE, e, "knowledge", "embeddings");
    h.get_by_role_and_label(Role::ComboBox, "Embedding auth")
        .click();
    h.run();
    h.get_by_label("API-key header").click();
    h.run();
    h.get_by_label("Save").click();
    h.run();
    assert_eq!(
        body(&h, "/api/embeddings-config")["config"]["authKind"],
        "apikey"
    );
}

#[test]
fn stt_engine_choice_is_posted_and_hides_the_whisper_url() {
    let e = voice_engine().post("/api/voice-settings", &kv("voice-settings-dots.json"));
    let mut h = open(lucid_dark(), WIDE, e, "voice", "voice");
    h.get_by_role_and_label(Role::ComboBox, "STT engine")
        .click();
    h.run();
    h.get_by_label("ElevenLabs Scribe - cloud").click();
    h.run();
    h.run();
    assert_eq!(body(&h, "/api/voice-settings")["sttProvider"], "elevenlabs");
    assert!(
        h.query_by_role_and_label(Role::TextInput, "Whisper URL")
            .is_none()
    );
}

#[test]
fn url_fields_show_the_engine_defaults() {
    let h = open(lucid_dark(), WIDE, voice_engine(), "voice", "voice");
    let v = h
        .get_by_role_and_label(Role::TextInput, "Whisper URL")
        .value();
    assert_eq!(v.as_deref(), Some("http://localhost:9000"));
    let h = open(lucid_dark(), WIDE, dots_engine(), "voice", "voice");
    let v = h
        .get_by_role_and_label(Role::TextInput, "dots.tts URL")
        .value();
    assert_eq!(v.as_deref(), Some("http://127.0.0.1:8084"));
}

#[test]
fn url_edits_compare_to_the_last_saved_value() {
    let e = voice_engine().post("/api/voice-settings", &kv("voice-settings-url.json"));
    let mut h = open(lucid_dark(), WIDE, e, "voice", "voice");
    h.get_by_role_and_label(Role::TextInput, "Whisper URL")
        .click();
    h.get_by_role_and_label(Role::TextInput, "Whisper URL")
        .type_text("x");
    h.run();
    h.key_press(egui::Key::Tab);
    h.run();
    h.run();
    assert_eq!(
        body(&h, "/api/voice-settings")["sttUrl"],
        "http://localhost:9000x"
    );
    // Back to the first-load value: still a change against what the engine now holds.
    h.get_by_role_and_label(Role::TextInput, "Whisper URL")
        .click();
    h.run();
    h.key_press(egui::Key::End);
    h.key_press(egui::Key::Backspace);
    h.run();
    h.key_press(egui::Key::Tab);
    h.run();
    let sent: Vec<_> = posts(&h, "/api/voice-settings")
        .into_iter()
        .map(|c| c.body)
        .collect();
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert_eq!(
        body(&h, "/api/voice-settings")["sttUrl"],
        "http://localhost:9000"
    );
}

#[test]
fn activation_shows_the_endpoint_url() {
    let e = dots_engine().post(
        "/api/voice/endpoints/activate",
        &kv("voice-endpoint-activate.json"),
    );
    let mut h = open(lucid_dark(), WIDE, e, "voice", "voice");
    h.get_by_role_and_label(Role::ComboBox, "Endpoints").click();
    h.run();
    h.get_by_label("DGX A (http://127.0.0.1:8085)").click();
    h.run();
    h.run();
    let v = h
        .get_by_role_and_label(Role::TextInput, "dots.tts URL")
        .value();
    assert_eq!(v.as_deref(), Some("http://127.0.0.1:8085"));
}

#[test]
fn favorites_list_first_and_a_failed_list_says_so() {
    let mut h = open(lucid_dark(), WIDE, voice_engine(), "voice", "voice");
    h.get_by_role_and_label(Role::ComboBox, "Voice").click();
    h.run();
    let y = |h: &Harness<'_, St>, l: &str| h.get_by_label(l).rect().min.y;
    assert!(y(&h, "Favorites") < y(&h, "Adam · cloned"));
    assert!(y(&h, "Adam · cloned") < y(&h, "All voices"));
    assert!(y(&h, "All voices") < y(&h, "Rachel · premade"));
    let e = FakeEngine::default()
        .get("/api/auth", &kv("auth-status.json"))
        .get("/api/voice-settings", &kv("voice-settings.json"))
        .fail(Method::Get, "/api/voices", "engine down");
    let h = open(lucid_dark(), WIDE, e, "voice", "voice");
    assert!(
        h.query_by_label_contains("didn't return a voice list")
            .is_some()
    );
}

#[test]
fn spoken_digest_checkbox_posts_the_flag() {
    let e = voice_engine().post("/api/voice-settings", &kv("voice-settings.json"));
    let mut h = open(lucid_dark(), WIDE, e, "voice", "voice");
    // The row sits below the fold.
    h.get_by_label_contains("Speak the first sentence")
        .scroll_to_me();
    h.run();
    h.get_by_label_contains("Speak the first sentence").click();
    h.run();
    let b = body(&h, "/api/voice-settings");
    assert_eq!(
        (b["ttsDigest"].as_bool(), b["ttsReadAloudChosen"].as_bool()),
        (Some(true), Some(true))
    );
}

/// The key belongs to the address that was on screen when Save was pressed, and the second call
/// happens even when Settings is closed in between.
#[test]
fn embeddings_key_is_saved_with_the_submitted_address_after_close() {
    let e = emb_engine("embeddings-needs-key.json")
        .post("/api/vault/put", &kv("vault-put.json"))
        .post("/api/embeddings-config", &kv("embeddings-needs-key.json"));
    let mut h = open(lucid_dark(), WIDE, e, "knowledge", "embeddings");
    h.get_by_label("Embeddings API key").click();
    h.get_by_label("Embeddings API key").type_text("sk-test");
    h.run();
    h.get_by_label("Save").click();
    h.step();
    assert_eq!(posts(&h, "/api/embeddings-config").len(), 0);
    h.state_mut().closed = true;
    h.run();
    let b = body(&h, "/api/embeddings-config");
    assert_eq!(b["config"]["vaultRef"], "embeddings_key");
}
