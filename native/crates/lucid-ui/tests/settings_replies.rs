// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the Settings cards do with the engine's answer: the message follows the reply, a switch shows
//! what the engine has, a press is sent once, and an answer that comes after Settings was closed is
//! still told.

#[path = "settings_support.rs"]
mod support;

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use lucid_ui::areas::Method;
use lucid_ui_kit::theme::lucid_dark;
use lucid_ui_kit::widgets::ToastTone;
use serde_json::{Value, json};
use support::{FakeEngine, St, fixture, harness_at, saying, show_card};

type H = Harness<'static, St>;

fn local(boxes: usize) -> String {
    let one = |i: usize| {
        json!({ "id": format!("lp-box-{i}"), "name": format!("Box {i}"), "ompProvider": "box",
            "baseUrl": "http://box.lan:8000/v1", "authKind": "none", "zone": "internal",
            "external": false, "enclave": false, "enabled": true,
            "models": [{ "id": "m1", "name": "m1" }], "createdAt": 1, "updatedAt": 1 })
    };
    let all: Vec<Value> = (1..=boxes).map(one).collect();
    json!({ "ok": true, "data": { "providers": all } }).to_string()
}

fn all() -> FakeEngine {
    let f = |n: &str| fixture(n);
    let none = r#"{"ok":true,"data":null}"#;
    FakeEngine::default()
        .get("/api/asksage", &f("models/asksage.json"))
        .get("/api/asksage/tokens", &f("models/tokens.json"))
        .get("/api/asksage/datasets", &f("models/datasets.json"))
        .get("/api/asksage/personas", &f("models/personas.json"))
        .get("/api/auth", &f("providers/auth-status-full.json"))
        .get("/api/headroom", &f("models/headroom.json"))
        .get("/api/judgment", &f("models/judgment.json"))
        .get("/api/managed", &f("models/managed.json"))
        .get("/api/local-providers", &local(1))
        .get("/api/thirdparty-ack", &f("providers/ack-open.json"))
        .get("/api/config", &f("providers/config.json"))
        .get("/api/accounts", none)
        .get("/api/mcp", &f("connectors/mcp.json"))
        .get("/api/agents", &f("connectors/agents.json"))
        .get("/api/voice-settings", &f("knowvoice/voice-settings.json"))
        .get("/api/voices", &f("knowvoice/voices.json"))
        .get("/api/whisper/status", &f("knowvoice/whisper-status.json"))
        .get("/api/voice/endpoints", &f("knowvoice/voice-endpoints.json"))
        .get("/api/settings", &f("workspace/settings.json"))
        .get("/api/personal", &f("workspace/personal_unlocked.json"))
        .get("/api/kb/list", &f("workspace/kb_list.json"))
        .get("/api/kb/counts", &f("workspace/kb_counts.json"))
        .get("/api/whitelist", &f("whitelist/list.json"))
        .get(
            "/api/whitelist/posture",
            &f("whitelist/posture-enforced.json"),
        )
        .get("/api/ui/prefs", &f("appear2/ui-prefs.json"))
        .get("/api/dev", &f("appear2/dev-off.json"))
        .get("/api/build-info", &f("appear2/build-info.json"))
        .get("/api/result-window", none)
        .get("/api/model-endpoints", none)
        .get("/api/vault/list", none)
}

fn open(cat: &'static str, sec: &'static str, e: FakeEngine) -> H {
    open_at(cat, sec, e, 0.25)
}

fn open_at(cat: &'static str, sec: &'static str, e: FakeEngine, dt: f32) -> H {
    let mut h = harness_at(lucid_dark(), vec2(1100.0, 1600.0), e, dt, |a| {
        show_card(a, cat, sec);
    });
    steps(&mut h, 6);
    h.state().requests.take_toasts();
    h
}

fn steps(h: &mut H, n: usize) {
    for _ in 0..n {
        h.step();
    }
}

fn click(h: &mut H, label: &str) {
    let node = |h: &H| {
        h.query_all_by_label(label)
            .next()
            .unwrap_or_else(|| panic!("no {label}"))
            .rect()
    };
    node(h);
    h.query_all_by_label(label)
        .next()
        .into_iter()
        .for_each(|n| n.scroll_to_me());
    steps(h, 6);
    h.query_all_by_label(label)
        .next()
        .into_iter()
        .for_each(|n| n.click());
    steps(h, 8);
}

fn said(h: &H) -> Vec<(String, ToastTone)> {
    let toasts = h.state().requests.take_toasts();
    toasts.into_iter().map(|t| (t.title, t.tone)).collect()
}

fn posts(h: &H, path: &str) -> Vec<Value> {
    let calls = h.state().engine.calls_to(path);
    calls
        .into_iter()
        .filter(|c| c.method == Method::Post)
        .map(|c| serde_json::from_str(&c.body.unwrap_or_default()).unwrap_or_default())
        .collect()
}

/// A change the engine did not make: its card, the control, the route, and what is said.
const NOT_MADE: &[(&str, &str, &str, &str, &str)] = &[
    (
        "security",
        "whitelist",
        "Allow all websites + local LAN",
        "/api/whitelist/posture",
        "Not changed",
    ),
    (
        "security",
        "whitelist",
        "Allow web search",
        "/api/whitelist/posture",
        "Not changed",
    ),
    (
        "security",
        "whitelist",
        "Remove *.example.com",
        "/api/whitelist/remove",
        "Not removed",
    ),
    (
        "connectors",
        "mcp",
        "Remove Linear",
        "/api/mcp/remove",
        "Connector not removed",
    ),
    (
        "connectors",
        "mcp",
        "Disable Linear",
        "/api/mcp/toggle",
        "Connector not changed",
    ),
    (
        "connectors",
        "agents",
        "Remove Hermes prod",
        "/api/agents/remove",
        "Connection not removed",
    ),
    (
        "connectors",
        "agents",
        "Disable Hermes prod",
        "/api/agents/toggle",
        "Connection not changed",
    ),
    (
        "workspace",
        "personal",
        "Lock",
        "/api/personal/lock",
        "Personalization not changed",
    ),
    (
        "workspace",
        "personal",
        "Learn about me to tailor responses",
        "/api/personal/enable",
        "Personalization not changed",
    ),
    (
        "workspace",
        "personal",
        "Richer graph (uses the model)",
        "/api/personal/ai-extract",
        "Personalization not changed",
    ),
    (
        "workspace",
        "profile",
        "Manager",
        "/api/settings",
        "View not changed",
    ),
    (
        "models",
        "compression",
        "Compress context with headroom",
        "/api/headroom",
        "Compression not changed",
    ),
    (
        "models",
        "localProviders",
        "Enable / disable",
        "/api/local-providers/enable",
        "Provider not changed",
    ),
    (
        "models",
        "localProviders",
        "Remove this provider",
        "/api/local-providers/delete",
        "Provider not removed",
    ),
    (
        "models",
        "others",
        "Re-lock",
        "/api/thirdparty-ack",
        "More providers not changed",
    ),
    (
        "developer",
        "developer",
        "Developer mode",
        "/api/dev",
        "Could not change developer mode",
    ),
    (
        "appearance",
        "notifications",
        "Play a sound",
        "/api/ui/prefs",
        "Could not save the notification settings",
    ),
    (
        "appearance",
        "miniLucid",
        "Lucid may suggest things",
        "/api/ui/prefs",
        "Could not save the suggestion setting",
    ),
    (
        "appearance",
        "theme",
        "Match system",
        "/api/settings",
        "Theme not saved",
    ),
];

/// Both ways an engine says no: the call fails, or the reply says `ok: false`.
#[test]
fn the_message_follows_the_reply() {
    for &(cat, sec, label, route, title) in NOT_MADE {
        for lost in [true, false] {
            let what = format!("{sec}/{label}, lost {lost}");
            let e = if lost {
                all().fail(Method::Post, route, "down")
            } else {
                all().post(route, r#"{"ok":false,"error":"down"}"#)
            };
            let mut h = open(cat, sec, e);
            let state = |h: &H| {
                h.query_all_by_label(label)
                    .next()
                    .map(|n| n.accesskit_node().toggled())
            };
            let before = state(&h);
            assert!(before.is_some(), "{what}: not found");
            click(&mut h, label);
            assert_eq!(posts(&h, route).len(), 1, "{what}");
            let said = said(&h);
            assert_eq!(said.len(), 1, "{what}: {said:?}");
            assert_eq!(said[0].0, title, "{what}");
            assert!(
                matches!(said[0].1, ToastTone::Danger | ToastTone::Warn),
                "{what}: {said:?}"
            );
            if sec != "theme" {
                assert_eq!(
                    state(&h),
                    before,
                    "{what}: the control shows what the engine has"
                );
            }
        }
    }
}

/// The third-party rows stay listed while the engine still has the acknowledgment.
#[test]
fn more_providers_stay_listed_when_the_engine_keeps_them() {
    let e = all().fail(Method::Post, "/api/thirdparty-ack", "down");
    let mut h = open("models", "others", e);
    click(&mut h, "Re-lock");
    assert!(h.query_by_label("OpenRouter").is_some());
}

/// An added connector that the engine did not take keeps what was typed.
#[test]
fn a_connector_that_was_not_added_keeps_its_form() {
    let e = all().fail(Method::Post, "/api/mcp", "down");
    let mut h = open("connectors", "mcp", e);
    let url = |h: &H| {
        h.get_by_role_and_label(Role::TextInput, "Server URL")
            .value()
    };
    h.get_by_role_and_label(Role::TextInput, "Server URL")
        .focus();
    steps(&mut h, 2);
    h.get_by_role_and_label(Role::TextInput, "Server URL")
        .type_text("https://x.example/mcp");
    steps(&mut h, 2);
    let connect = |h: &H| {
        let all = h.query_all_by_role_and_label(Role::Button, "Connect");
        all.count() - 1
    };
    let at = connect(&h);
    h.query_all_by_role_and_label(Role::Button, "Connect")
        .nth(at)
        .expect("Connect")
        .scroll_to_me();
    steps(&mut h, 6);
    h.query_all_by_role_and_label(Role::Button, "Connect")
        .nth(at)
        .expect("Connect")
        .click();
    steps(&mut h, 6);
    assert_eq!(
        said(&h),
        [("MCP connector not added".to_owned(), ToastTone::Danger)]
    );
    assert_eq!(url(&h).as_deref(), Some("https://x.example/mcp"));
}

/// The RAG persona, a voice and a favorite: the message follows the reply here too.
#[test]
fn picks_the_engine_did_not_take_are_told() {
    let e = all()
        .get("/api/auth", &fixture("models/provider-auth.json"))
        .fail(Method::Post, "/api/asksage", "down");
    let mut h = open("models", "asksage", e);
    h.get_by_label_contains("Gov datasets & persona").click();
    steps(&mut h, 12);
    said(&h);
    h.get_by_role_and_label(Role::ComboBox, "RAG persona")
        .click();
    steps(&mut h, 4);
    let last = h
        .query_all_by_label_contains("#")
        .filter_map(|n| n.accesskit_node().label())
        .next_back()
        .expect("a persona");
    h.query_all_by_label(&last)
        .last()
        .expect("a persona")
        .click();
    steps(&mut h, 6);
    assert_eq!(
        said(&h),
        [("RAG persona not changed".to_owned(), ToastTone::Danger)]
    );

    let e = all()
        .get("/api/auth", &fixture("knowvoice/auth-status.json"))
        .fail(Method::Post, "/api/voice-settings", "down");
    let mut h = open("voice", "voice", e);
    let shown = |h: &H| h.get_by_role_and_label(Role::ComboBox, "Voice").value();
    let before = shown(&h);
    h.get_by_role_and_label(Role::ComboBox, "Voice").click();
    steps(&mut h, 4);
    h.get_by_label("Rachel \u{b7} premade").click();
    steps(&mut h, 8);
    assert_eq!(
        said(&h),
        [("Voice setting not saved".to_owned(), ToastTone::Danger)]
    );
    assert_eq!(
        shown(&h),
        before,
        "the picker shows the voice the engine has"
    );
    click(&mut h, "Favorite");
    assert_eq!(
        said(&h),
        [("Favorites not changed".to_owned(), ToastTone::Danger)]
    );
}

/// Two quick presses on Remove, by mouse or by an Enter that is held down, take away one entry: the
/// answer comes between them and the list closes up under the pointer.
#[test]
fn a_second_press_on_remove_leaves_the_next_entry() {
    const LISTS: &[(&str, &str, &str, &str)] = &[
        ("connectors", "mcp", "/api/mcp", "/api/mcp/remove"),
        ("connectors", "agents", "/api/agents", "/api/agents/remove"),
        (
            "security",
            "whitelist",
            "/api/whitelist",
            "/api/whitelist/remove",
        ),
        (
            "models",
            "localProviders",
            "/api/local-providers",
            "/api/local-providers/delete",
        ),
    ];
    for &(cat, sec, list, remove) in LISTS {
        for mouse in [true, false] {
            let what = format!("{sec}, mouse {mouse}");
            let boxes = sec == "localProviders";
            let mut e = all()
                .get("/api/local-providers", &local(2))
                .post(remove, r#"{"ok":true}"#);
            e.hold(Method::Post, remove);
            let mut h = open_at(cat, sec, e, 1.0 / 60.0);
            let mut less: Value = {
                let e = &h.state().engine;
                let body = e.routes.iter().rev().find(|r| r.1 == list);
                let body = body.and_then(|r| r.2.as_ref().ok()).expect("the list");
                serde_json::from_str(body).expect("json")
            };
            let rows = if boxes {
                &mut less["data"]["providers"]
            } else {
                &mut less["data"]
            };
            rows.as_array_mut().expect("rows").remove(0);
            h.state_mut().engine =
                std::mem::take(&mut h.state_mut().engine).get(list, &less.to_string());
            let first = |h: &H| {
                let all = h.query_all(saying("Remove"));
                all.map(|n| n.rect()).next().expect("Remove")
            };
            h.query_all(saying("Remove"))
                .next()
                .expect("Remove")
                .scroll_to_me();
            steps(&mut h, 10);
            let at = first(&h).center();
            if !mouse {
                h.query_all(saying("Remove"))
                    .next()
                    .expect("Remove")
                    .focus();
                steps(&mut h, 2);
            }
            for press in 0..2 {
                if mouse {
                    h.hover_at(at);
                    h.drag_at(at);
                    h.drop_at(at);
                } else if press == 0 {
                    h.key_down(egui::Key::Enter);
                } else {
                    h.event(egui::Event::Key {
                        key: egui::Key::Enter,
                        physical_key: None,
                        pressed: true,
                        repeat: true,
                        modifiers: egui::Modifiers::default(),
                    });
                }
                h.step();
                if press == 0 {
                    assert_eq!(posts(&h, remove).len(), 1, "{what}");
                    h.state().engine.release();
                }
                steps(&mut h, 2);
            }
            steps(&mut h, 4);
            assert_eq!(
                posts(&h, remove).len(),
                1,
                "{what}: {:?}",
                posts(&h, remove)
            );
        }
    }
}

/// A key the engine did not store is told after Settings was closed, and after it was opened again.
#[test]
fn a_key_that_was_not_saved_is_told_after_closing() {
    for (cat, sec, env, auth) in [
        (
            "models",
            "asksage",
            "ASKSAGE_API_KEY",
            "models/provider-auth.json",
        ),
        (
            "models",
            "judgment",
            "TYPESAFE_API_KEY",
            "models/provider-auth.json",
        ),
        (
            "voice",
            "voice",
            "ELEVENLABS_API_KEY",
            "knowvoice/auth-status.json",
        ),
    ] {
        for again in [false, true] {
            let mut e = all()
                .get("/api/auth", &fixture(auth))
                .post("/api/auth/key", r#"{"ok":false,"error":"vault"}"#);
            e.hold(Method::Post, "/api/auth/key");
            let mut h = open(cat, sec, e);
            h.get_by_role_and_label(Role::PasswordInput, env).focus();
            steps(&mut h, 2);
            h.get_by_role_and_label(Role::PasswordInput, env)
                .type_text("typed");
            steps(&mut h, 2);
            h.query_all_by_role_and_label(Role::Button, "Save")
                .next()
                .expect("Save")
                .click();
            steps(&mut h, 3);
            said(&h);
            h.state_mut().closed = true;
            steps(&mut h, 4);
            if again {
                h.state_mut().closed = false;
                steps(&mut h, 4);
            }
            h.state().engine.release();
            steps(&mut h, 4);
            let want = (format!("{env} not saved"), ToastTone::Danger);
            assert_eq!(said(&h), [want], "{sec}, opened again {again}");
        }
    }
}

/// Every field of every provider beside its key: two presses on Save send one value, and the field keeps
/// it until the engine's next status.
#[test]
fn every_provider_field_is_saved_once() {
    let auth: Value =
        serde_json::from_str(&fixture("providers/auth-status-full.json")).expect("json");
    let mut fields = Vec::new();
    for (list, card) in [("majors", "providers"), ("others", "others")] {
        for p in auth["data"][list].as_array().expect("providers") {
            for f in p["fields"].as_array().into_iter().flatten() {
                let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
                let pick = f["options"].as_array().and_then(|o| o.last()).cloned();
                fields.push((
                    card,
                    text(&p["name"]),
                    text(&f["env"]),
                    pick,
                    f["secret"] == true,
                ));
            }
        }
    }
    assert!(fields.len() > 5, "{fields:?}");
    for (card, provider, env, pick, secret) in fields {
        let mut e = all().post("/api/auth/key", r#"{"ok":true,"data":{}}"#);
        e.hold(Method::Post, "/api/auth/key");
        let mut h = open("models", card, e);
        click(&mut h, &provider);
        let role = match (&pick, secret) {
            (Some(_), _) => Role::ComboBox,
            (None, true) => Role::PasswordInput,
            (None, false) => Role::TextInput,
        };
        h.get_by_role_and_label(role, &env).scroll_to_me();
        steps(&mut h, 6);
        let want = if let Some(pick) = &pick {
            h.get_by_role_and_label(role, &env).click();
            steps(&mut h, 4);
            h.get_by_label(pick["label"].as_str().expect("label"))
                .click();
            pick["value"].as_str().expect("value").to_owned()
        } else {
            h.get_by_role_and_label(role, &env).focus();
            steps(&mut h, 2);
            h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
            steps(&mut h, 2);
            h.get_by_role_and_label(role, &env).type_text("typed");
            "typed".to_owned()
        };
        steps(&mut h, 4);
        for _ in 0..2 {
            let y = h.get_by_role_and_label(role, &env).rect().center().y;
            h.query_all_by_role_and_label(Role::Button, "Save")
                .find(|n| (n.rect().center().y - y).abs() < 8.0)
                .expect("Save")
                .click();
            steps(&mut h, 4);
        }
        let sent = posts(&h, "/api/auth/key");
        assert_eq!(sent, [json!({ "env": env, "key": want })], "{env}");
    }
}

/// Discover saves the models it found with the provider as it is when the endpoint answers.
#[test]
fn discover_keeps_what_was_changed_meanwhile() {
    let list = |on: bool| {
        local(1)
            .replace(r#""enabled":true"#, &format!(r#""enabled":{on}"#))
            .replace(r#""enclave":false"#, &format!(r#""enclave":{on}"#))
    };
    let found =
        r#"{"ok":true,"data":{"reachable":true,"status":200,"models":[{"id":"m2","name":"m2"}]}}"#;
    let mut engine = all()
        .get("/api/local-providers", &list(true))
        .post("/api/local-providers/discover", found)
        .post("/api/local-providers/enable", r#"{"ok":true}"#)
        .post(
            "/api/local-providers",
            r#"{"ok":true,"data":{"saved":true}}"#,
        );
    engine.hold(Method::Post, "/api/local-providers/discover");
    let mut h = open("models", "localProviders", engine);
    click(&mut h, "Discover");
    h.state_mut().engine =
        std::mem::take(&mut h.state_mut().engine).get("/api/local-providers", &list(false));
    click(&mut h, "Enable / disable");
    click(&mut h, "DGX enclave host, CUI-authorized");
    h.state().engine.release();
    steps(&mut h, 6);
    let saved = posts(&h, "/api/local-providers").pop().expect("a save");
    let p = &saved["provider"];
    assert_eq!(p["models"][0]["id"], "m2");
    assert_eq!(
        (&p["enabled"], &p["enclave"]),
        (&json!(false), &json!(false))
    );
}

/// Save key binds the provider as it is when the vault answers: what was changed meanwhile stays, also
/// after Settings was opened again, and a provider that was removed is not brought back.
#[test]
fn save_key_keeps_what_was_changed_meanwhile() {
    let list = |on: bool| {
        keyed()
            .replace(r#""enabled":true"#, &format!(r#""enabled":{on}"#))
            .replace(r#""enclave":false"#, &format!(r#""enclave":{on}"#))
    };
    let gone = r#"{"ok":true,"data":{"providers":[]}}"#.to_owned();
    for (meanwhile, after) in [
        ("changed", list(false)),
        ("reopened", list(false)),
        ("removed", gone),
    ] {
        let mut engine = all()
            .get("/api/local-providers", &list(true))
            .post("/api/vault/put", r#"{"ok":true,"data":{}}"#)
            .post("/api/local-providers/enable", r#"{"ok":true}"#)
            .post("/api/local-providers/delete", r#"{"ok":true}"#)
            .post(
                "/api/local-providers",
                r#"{"ok":true,"data":{"saved":true}}"#,
            );
        engine.hold(Method::Post, "/api/vault/put");
        let mut h = open("models", "localProviders", engine);
        click(&mut h, "Key");
        let ph = lucid_ui::areas::providers::local_ui::PH_REKEY;
        h.get_by_label(ph).focus();
        steps(&mut h, 2);
        h.get_by_label(ph).type_text("typed");
        steps(&mut h, 2);
        click(&mut h, "Save key");
        h.state_mut().engine =
            std::mem::take(&mut h.state_mut().engine).get("/api/local-providers", &after);
        match meanwhile {
            "changed" => {
                click(&mut h, "Enable / disable");
                click(&mut h, "DGX enclave host, CUI-authorized");
                h.state().requests.take_toasts();
            }
            "removed" => {
                click(&mut h, "Remove this provider");
                h.state().requests.take_toasts();
            }
            _ => {
                h.state_mut().closed = true;
                steps(&mut h, 4);
                h.state_mut().closed = false;
                steps(&mut h, 4);
            }
        }
        let before = posts(&h, "/api/local-providers").len();
        h.state().engine.release();
        steps(&mut h, 6);
        let saves = posts(&h, "/api/local-providers").split_off(before);
        if meanwhile == "removed" {
            assert_eq!(saves, Vec::<Value>::new(), "{meanwhile}");
            let told = ("Key stored in the vault".to_owned(), ToastTone::Warn);
            assert_eq!(said(&h), [told], "{meanwhile}");
            continue;
        }
        assert_eq!(saves.len(), 1, "{meanwhile}: {saves:?}");
        let p = &saves[0]["provider"];
        assert_eq!(p["vaultRef"], "lpkey_lp-box-1", "{meanwhile}");
        assert_eq!(
            (&p["enabled"], &p["enclave"]),
            (&json!(false), &json!(false)),
            "{meanwhile}"
        );
    }
}

/// Two quick presses on "Add provider" add one.
#[test]
fn a_provider_is_added_once() {
    let mut e = all().post(
        "/api/local-providers",
        r#"{"ok":true,"data":{"saved":true}}"#,
    );
    e.hold(Method::Post, "/api/local-providers");
    let mut h = open("models", "localProviders", e);
    click(&mut h, "Add a local provider");
    for (label, text) in [
        ("Name (e.g. Hybrid/Private Cloud LLM)", "My box"),
        (
            "Base URL (e.g. http://localhost:11434/v1)",
            "http://localhost:1/v1",
        ),
        (
            "Model ids, comma-separated (e.g. llama3.1:8b, gemma3:12b)",
            "m",
        ),
    ] {
        h.get_by_role_and_label(Role::TextInput, label).focus();
        steps(&mut h, 2);
        h.get_by_role_and_label(Role::TextInput, label)
            .type_text(text);
        steps(&mut h, 2);
    }
    click(&mut h, "Add provider");
    click(&mut h, "Add provider");
    assert_eq!(posts(&h, "/api/local-providers").len(), 1);
}

/// Two datasets pressed one after the other are both picked, whenever the first answer comes.
#[test]
fn both_pressed_datasets_are_kept() {
    let picked = r#""datasets":["user_custom_12_fed_regs_content"]"#;
    let cfg = fixture("models/asksage.json");
    assert!(cfg.contains(picked));
    let mut e = all()
        .get("/api/asksage", &cfg.replace(picked, r#""datasets":[]"#))
        .post("/api/asksage", &cfg);
    e.hold(Method::Post, "/api/asksage");
    let mut h = open("models", "asksage", e);
    h.get_by_label_contains("Gov datasets & persona").click();
    steps(&mut h, 12);
    click(&mut h, "fed regs");
    click(&mut h, "dod acq policy");
    h.state().engine.release();
    steps(&mut h, 4);
    let sent = posts(&h, "/api/asksage");
    let last = sent.last().expect("a save")["datasets"].as_array().cloned();
    let last = last.unwrap_or_default();
    assert_eq!(last.len(), 2, "{sent:?}");
    assert_eq!(last[0], "user_custom_12_fed_regs_content");
}

/// Each switch is written over what the engine has at that moment, so a change made elsewhere since the
/// card was opened stays; and it is written when Settings was closed before the read answered.
#[test]
fn a_notification_switch_writes_over_what_is_stored_now() {
    let stored = |sound: bool| {
        let value =
            json!({ "enabled": true, "sound": sound, "kinds": { "done": true } }).to_string();
        json!({ "ok": true, "data": { "prefs": { "lucid.attention.v1": value } } }).to_string()
    };
    for close in [false, true] {
        let e = all()
            .get("/api/ui/prefs", &stored(false))
            .post("/api/ui/prefs", r#"{"ok":true}"#);
        let mut h = open("appearance", "notifications", e);
        h.state_mut().engine =
            std::mem::take(&mut h.state_mut().engine).get("/api/ui/prefs", &stored(true));
        h.state_mut().engine.hold(Method::Get, "/api/ui/prefs");
        click(&mut h, "Finished");
        if close {
            h.state_mut().closed = true;
            steps(&mut h, 4);
        }
        h.state().engine.release();
        steps(&mut h, 4);
        let sent = posts(&h, "/api/ui/prefs");
        assert_eq!(sent.len(), 1, "closed {close}");
        let value: Value =
            serde_json::from_str(sent[0]["value"].as_str().expect("value")).expect("json");
        assert_eq!(value["sound"], true, "closed {close}: {value}");
        assert_eq!(value["kinds"]["done"], false, "closed {close}: {value}");
    }
}

/// A download another opening of the card started is followed until it ends.
#[test]
fn a_download_under_way_is_followed_after_reopening() {
    let status = |active: bool| {
        let mut v: Value =
            serde_json::from_str(&fixture("knowvoice/whisper-status.json")).expect("json");
        v["data"]["install"] = json!({ "active": active, "phase": "downloading", "fraction": 0.2 });
        v.to_string()
    };
    let e = all().get("/api/whisper/status", &status(true));
    let mut h = open("voice", "voice", e);
    let reads = |h: &H| h.state().engine.calls_to("/api/whisper/status").len();
    let before = reads(&h);
    steps(&mut h, 40);
    assert!(
        reads(&h) - before >= 8,
        "{} reads in 10 s",
        reads(&h) - before
    );
    h.state_mut().engine =
        std::mem::take(&mut h.state_mut().engine).get("/api/whisper/status", &status(false));
    steps(&mut h, 8);
    let done = reads(&h);
    steps(&mut h, 40);
    assert_eq!(reads(&h), done, "and no longer once it is over");
}

/// A provider key the engine did not store stays in its field; a stored one leaves it.
#[test]
fn a_refused_provider_key_stays_in_its_field() {
    for (reply, left) in [
        (r#"{"ok":false,"error":"vault"}"#, "typed"),
        (r#"{"ok":true,"data":{}}"#, ""),
    ] {
        let e = all().post("/api/auth/key", reply);
        let mut h = open("models", "providers", e);
        click(&mut h, "Google \u{b7} Gemini");
        let field = |h: &H| {
            let all = h.query_all_by_role_and_label(Role::PasswordInput, "GEMINI_API_KEY");
            let node = all.last().expect("the key field");
            (node.value().unwrap_or_default(), node.rect().center().y)
        };
        h.query_all_by_role_and_label(Role::PasswordInput, "GEMINI_API_KEY")
            .last()
            .expect("the key field")
            .focus();
        steps(&mut h, 2);
        h.query_all_by_role_and_label(Role::PasswordInput, "GEMINI_API_KEY")
            .last()
            .expect("the key field")
            .type_text("typed");
        steps(&mut h, 2);
        let y = field(&h).1;
        h.query_all_by_role_and_label(Role::Button, "Save")
            .find(|n| (n.rect().center().y - y).abs() < 8.0)
            .expect("Save")
            .click();
        steps(&mut h, 8);
        assert_eq!(posts(&h, "/api/auth/key").len(), 1, "{reply}");
        // A password field tells its length only.
        assert_eq!(field(&h).0.chars().count(), left.len(), "{reply}");
    }
}

/// In an open provider the account's key and the provider's own key have different names.
#[test]
fn the_two_key_fields_of_a_provider_have_different_names() {
    let mut h = open("models", "providers", all());
    click(&mut h, "Google \u{b7} Gemini");
    let named = |name: &str| {
        h.query_all_by_role_and_label(Role::PasswordInput, name)
            .count()
    };
    assert_eq!(named("GEMINI_API_KEY"), 1);
    assert_eq!(named("Key for the new account"), 1);
}

/// A screen reader says which entry a row's button is for: no two buttons of a card share a name.
#[test]
fn every_row_button_names_its_entry() {
    let entries = ["Alpha", "Beta"].map(|n| {
        json!({ "ref": format!("key:{n}"), "label": n, "kind": "apikey", "source": "typed",
            "addedAt": 1, "updatedAt": 2, "last4": "WXYZ" })
    });
    let status = json!({ "state": "ok", "custody": "keychain", "entries": 2 });
    let vault = json!({ "ok": true, "data": { "status": status, "entries": entries } });
    for (cat, sec, verbs) in [
        ("connectors", "mcpQuick", &["Connect", "Official docs"][..]),
        ("connectors", "mcp", &["Remove", "Disable", "Enable"]),
        ("connectors", "agents", &["Remove", "Disable", "Enable"]),
        ("security", "whitelist", &["Remove"]),
        ("security", "vault", &["Remove", "Rotate"]),
    ] {
        let e = all().get("/api/vault/list", &vault.to_string());
        let mut h = open(cat, sec, e);
        steps(&mut h, 4);
        for verb in verbs {
            let bare = h.query_all_by_label(verb).count();
            assert_eq!(bare, 0, "{sec}: {bare} buttons named just {verb}");
        }
        let mut names: Vec<String> = h
            .query_all_by_role(Role::Button)
            .chain(h.query_all_by_role(Role::Link))
            .filter_map(|n| n.accesskit_node().label())
            .filter(|l| {
                verbs
                    .iter()
                    .any(|v| l.contains(v) || l.contains(&v.to_lowercase()))
            })
            .collect();
        assert!(!names.is_empty(), "{sec}: no row buttons");
        let all = names.len();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), all, "{sec}: {names:?}");
    }
}

/// Tab walks a row from left to right, also where its buttons stand at the right end.
#[test]
fn tab_walks_a_row_as_it_reads() {
    let accounts = r#"{"ok":true,"data":{"google":[{"id":"oauth:a","name":"Work","kind":"oauth","active":true,"identity":"a@x.com","removable":true},{"id":"oauth:b","name":"Home","kind":"oauth","active":false,"parked":true,"identity":"b@x.com","removable":true}]}}"#;
    let keyed = local(1).replace(r#""authKind":"none""#, r#""authKind":"apikey""#);
    for (sec, open_row, first, want) in [
        (
            "localProviders",
            None,
            "Enable / disable",
            &[
                "DGX enclave host, CUI-authorized",
                "Test",
                "Discover",
                "Key",
                "Remove this provider",
            ][..],
        ),
        (
            "providers",
            Some("Google \u{b7} Gemini"),
            "Rename this account",
            &["Remove this account"][..],
        ),
    ] {
        let e = all()
            .get("/api/local-providers", &keyed)
            .get("/api/accounts", accounts);
        let mut h = open("models", sec, e);
        if let Some(row) = open_row {
            click(&mut h, row);
        }
        let focused = |h: &H| {
            let node = h
                .root()
                .children_recursive()
                .find(|n| n.accesskit_node().is_focused());
            node.map(|n| (n.accesskit_node().label().unwrap_or_default(), n.rect()))
        };
        h.query_all_by_label(first)
            .next()
            .expect("the row's first control")
            .focus();
        steps(&mut h, 2);
        let mut last = focused(&h).expect("focus").1;
        for name in want {
            h.key_press(egui::Key::Tab);
            steps(&mut h, 2);
            let (label, at) = focused(&h).expect("focus");
            assert_eq!(&label, name, "{sec}");
            // Onwards: further right on the same line, or on a line below.
            assert!(
                at.left() > last.left() || at.top() > last.top(),
                "{sec}: {name} at {at:?} after {last:?}"
            );
            last = at;
        }
    }
}

/// Escape that closes an account rename or a local provider's key field is not left for the overlay.
#[test]
fn escape_that_closes_a_field_does_not_close_settings() {
    let accounts = r#"{"ok":true,"data":{"google":[{"id":"oauth:a","name":"Work","kind":"oauth","active":true,"identity":"a@x.com","removable":true}]}}"#;
    let keyed = local(1).replace(r#""authKind":"none""#, r#""authKind":"apikey""#);
    for (sec, row, press, role, field) in [
        (
            "providers",
            Some("Google \u{b7} Gemini"),
            "Rename this account",
            Role::TextInput,
            "Name",
        ),
        (
            "localProviders",
            None,
            "Key",
            Role::PasswordInput,
            lucid_ui::areas::providers::local_ui::PH_REKEY,
        ),
    ] {
        let e = all()
            .get("/api/local-providers", &keyed)
            .get("/api/accounts", accounts);
        let mut h = open("models", sec, e);
        if let Some(row) = row {
            click(&mut h, row);
        }
        click(&mut h, press);
        h.get_by_role_and_label(role, field).focus();
        steps(&mut h, 2);
        h.key_press(egui::Key::Escape);
        steps(&mut h, 2);
        assert!(
            h.query_by_role_and_label(role, field).is_none(),
            "{sec}: the field is closed"
        );
        assert_eq!(h.state().escapes_left, 0, "{sec}");
        // With nothing open, the next one is the overlay's.
        h.key_press(egui::Key::Escape);
        steps(&mut h, 2);
        if sec == "localProviders" {
            assert_eq!(h.state().escapes_left, 1, "{sec}");
        }
    }
}

/// The answer to a git token save is told when Settings was closed and opened again before it came.
#[test]
fn a_git_token_reply_lands_after_reopening() {
    for (reply, title) in [
        (r#"{"ok":true,"data":{}}"#, "Git token saved"),
        (r#"{"ok":false,"error":"locked"}"#, "Couldn't save token"),
    ] {
        let mut e = all()
            .get("/api/workspace", &fixture("workspace/workspace.json"))
            .post("/api/vault/put", reply);
        e.hold(Method::Post, "/api/vault/put");
        let mut h = open("workspace", "workspace", e);
        h.get_by_role_and_label(Role::PasswordInput, "Git access token")
            .focus();
        steps(&mut h, 2);
        h.get_by_role_and_label(Role::PasswordInput, "Git access token")
            .type_text("typed");
        steps(&mut h, 2);
        h.query_all_by_role_and_label(Role::Button, "Save")
            .next()
            .expect("Save")
            .click();
        steps(&mut h, 3);
        said(&h);
        h.state_mut().closed = true;
        steps(&mut h, 4);
        h.state_mut().closed = false;
        steps(&mut h, 4);
        h.state().engine.release();
        steps(&mut h, 4);
        let told: Vec<String> = said(&h).into_iter().map(|t| t.0).collect();
        assert_eq!(told, [title]);
    }
}

/// In the smallest window at 150% the Chat background card is no wider than the cards around it,
/// with and without an image set.
#[test]
fn the_chat_background_card_fits_the_smallest_window() {
    for chat_bg in ["appear1/chat-bg.json", "appear1/chat-bg-empty.json"] {
        let e = all().get("/api/chat-bg", &fixture(chat_bg));
        let mut h = harness_at(lucid_dark(), vec2(561.0, 322.0), e, 0.25, |a| {
            show_card(a, "appearance", "appearance");
        });
        steps(&mut h, 8);
        let cards = lucid_ui::areas::settings::drawn_cards(&h.ctx);
        let right: Vec<(String, f32)> = cards
            .iter()
            .map(|(name, rect, _)| (name.clone(), rect.right()))
            .collect();
        let widest = right.iter().map(|c| c.1).fold(f32::MIN, f32::max);
        let narrowest = right.iter().map(|c| c.1).fold(f32::MAX, f32::min);
        assert!(
            right.len() >= 2 && widest - narrowest < 0.1,
            "{chat_bg}: {right:?}"
        );
    }
}

/// What the focused widget is called.
fn focused(h: &H) -> Option<String> {
    #[expect(
        clippy::redundant_closure_for_method_calls,
        reason = "the method itself is not general enough over the node's lifetime"
    )]
    let node = h.query_all_by(|n| n.is_focused()).next();
    node.and_then(|n| n.accesskit_node().label())
}

/// Enter on the Remove of `left[at]`; the list the engine has afterwards is `left` without it.
fn remove_by_enter(h: &mut H, left: &mut Vec<Value>, at: usize) {
    let name = |row: &Value| format!("Remove {}", row["pattern"].as_str().expect("pattern"));
    let gone = left.remove(at);
    let list = json!({ "ok": true, "data": left }).to_string();
    h.state_mut().engine = std::mem::take(&mut h.state_mut().engine).get("/api/whitelist", &list);
    // The first press of the walk is set by hand; after it the focus is where the list left it.
    if focused(h).as_deref() != Some(name(&gone).as_str()) {
        h.get_by_label(&name(&gone)).focus();
        steps(h, 3);
    }
    h.key_press(egui::Key::Enter);
    steps(h, 8);
    let next = left.get(at).or(left.last());
    let want = next.map_or("Add".to_owned(), name);
    assert_eq!(focused(h), Some(want), "after {}", name(&gone));
}

/// After Enter on a Remove the keyboard stays on the list: on the next row, else on the one before,
/// else on "Add". Each further Enter is a press of its own.
#[test]
fn the_keyboard_stays_on_the_list_after_a_removal() {
    let kept: Value = serde_json::from_str(&fixture("whitelist/list.json")).expect("json");
    let mut left = kept["data"].as_array().expect("rows").clone();
    let rows = left.len();
    assert!(rows >= 3, "{rows}");
    let e = all().post("/api/whitelist/remove", r#"{"ok":true}"#);
    let mut h = open("security", "whitelist", e);
    remove_by_enter(&mut h, &mut left, 0);
    let last = left.len() - 1;
    h.get_by_label(&format!(
        "Remove {}",
        left[last]["pattern"].as_str().expect("pattern")
    ))
    .focus();
    steps(&mut h, 3);
    remove_by_enter(&mut h, &mut left, last);
    while !left.is_empty() {
        let at = left.len() - 1;
        remove_by_enter(&mut h, &mut left, at);
    }
    assert_eq!(posts(&h, "/api/whitelist/remove").len(), rows);
    // Tab goes on from the list, not from the top of Settings.
    h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::Tab);
    steps(&mut h, 3);
    assert_ne!(focused(&h).as_deref(), Some("Search settings"));
}

/// One provider that takes a key.
fn keyed() -> String {
    local(1).replace(r#""authKind":"none""#, r#""authKind":"apikey""#)
}

fn type_row_key(h: &mut H, text: &str) {
    let ph = lucid_ui::areas::providers::local_ui::PH_REKEY;
    h.get_by_label(ph).focus();
    steps(h, 2);
    h.get_by_label(ph).type_text(text);
    steps(h, 2);
}

/// A key the vault refused stays in the row's field, and the next Save key sends it again.
#[test]
fn a_refused_row_key_stays_in_its_field() {
    let e = all().get("/api/local-providers", &keyed()).fail(
        Method::Post,
        "/api/vault/put",
        "vault is locked",
    );
    let mut h = open("models", "localProviders", e);
    click(&mut h, "Key");
    type_row_key(&mut h, "typed");
    click(&mut h, "Save key");
    let refused = ("Couldn't store the key".to_owned(), ToastTone::Danger);
    assert_eq!(said(&h), std::slice::from_ref(&refused));
    click(&mut h, "Save key");
    assert_eq!(said(&h), [refused]);
    let puts = posts(&h, "/api/vault/put");
    assert_eq!(puts.len(), 2, "{puts:?}");
    assert_eq!(puts[1]["value"], "typed");
}

/// While the vault holds a row's key the field and its button are off: one key is written.
#[test]
fn a_second_row_key_waits_for_the_first() {
    let mut e = all()
        .get("/api/local-providers", &keyed())
        .post("/api/vault/put", r#"{"ok":true,"data":{}}"#)
        .post(
            "/api/local-providers",
            r#"{"ok":true,"data":{"saved":true}}"#,
        );
    e.hold(Method::Post, "/api/vault/put");
    let mut h = open("models", "localProviders", e);
    click(&mut h, "Key");
    type_row_key(&mut h, "one");
    click(&mut h, "Save key");
    let ph = lucid_ui::areas::providers::local_ui::PH_REKEY;
    assert!(h.get_by_label(ph).accesskit_node().is_disabled());
    assert!(h.get_by_label("Save key").accesskit_node().is_disabled());
    type_row_key(&mut h, "two");
    click(&mut h, "Save key");
    let puts = posts(&h, "/api/vault/put");
    let values: Vec<_> = puts.iter().map(|p| &p["value"]).collect();
    assert_eq!(values, ["one"]);
    h.state().engine.release();
    steps(&mut h, 10);
    assert_eq!(posts(&h, "/api/local-providers").len(), 1);
    let stored = ("Key stored in the vault".to_owned(), ToastTone::Ok);
    assert_eq!(said(&h), [stored]);
}

/// The list read before a stored key is bound may come without a list: that is not "removed".
#[test]
fn a_list_reply_without_a_list_is_not_a_removed_provider() {
    for after in [r#"{"ok":true,"data":{}}"#, r#"{"ok":true,"data":null}"#] {
        let mut e = all()
            .get("/api/local-providers", &keyed())
            .post("/api/vault/put", r#"{"ok":true,"data":{}}"#)
            .post(
                "/api/local-providers",
                r#"{"ok":true,"data":{"saved":true}}"#,
            );
        e.hold(Method::Post, "/api/vault/put");
        let mut h = open("models", "localProviders", e);
        click(&mut h, "Key");
        type_row_key(&mut h, "typed");
        click(&mut h, "Save key");
        h.state_mut().engine =
            std::mem::take(&mut h.state_mut().engine).get("/api/local-providers", after);
        h.state().engine.release();
        steps(&mut h, 8);
        let toasts = h.state().requests.take_toasts();
        let told: Vec<_> = toasts.iter().map(|t| t.desc.as_str()).collect();
        assert_eq!(told.len(), 1, "{after}: {told:?}");
        assert!(told[0].contains("Try again."), "{after}: {told:?}");
        assert!(!told[0].contains("removed"), "{after}: {told:?}");
        assert_eq!(posts(&h, "/api/local-providers").len(), 0, "{after}");
    }
}

/// How many characters a password field holds (it tells its length only).
fn typed_len(h: &H, label: &str) -> usize {
    let all = h.query_all_by_role_and_label(Role::PasswordInput, label);
    let node = all.last().unwrap_or_else(|| panic!("no {label}"));
    node.value().unwrap_or_default().chars().count()
}

/// The key of a new local provider stays in the form when the vault refuses it.
#[test]
fn a_refused_key_of_a_new_provider_stays_in_the_form() {
    const KEY: &str = "API key / token (stored in the vault)";
    let e = all().fail(Method::Post, "/api/vault/put", "vault is locked");
    let mut h = open("models", "localProviders", e);
    click(&mut h, "Add a local provider");
    for (label, text) in [
        ("Name (e.g. Hybrid/Private Cloud LLM)", "My box"),
        (
            "Base URL (e.g. http://localhost:11434/v1)",
            "http://localhost:1/v1",
        ),
        (
            "Model ids, comma-separated (e.g. llama3.1:8b, gemma3:12b)",
            "m",
        ),
    ] {
        h.get_by_role_and_label(Role::TextInput, label).focus();
        steps(&mut h, 2);
        h.get_by_role_and_label(Role::TextInput, label)
            .type_text(text);
        steps(&mut h, 2);
    }
    click(&mut h, "Auth");
    click(&mut h, "Bearer token");
    h.get_by_label(KEY).focus();
    steps(&mut h, 2);
    h.get_by_label(KEY).type_text("typed");
    steps(&mut h, 2);
    click(&mut h, "Add provider");
    assert_eq!(typed_len(&h, KEY), 5);
    click(&mut h, "Add provider");
    let puts = posts(&h, "/api/vault/put");
    assert_eq!(puts.len(), 2, "{puts:?}");
    assert_eq!(puts[1]["value"], "typed");
}

/// The name and key of a new account stay in their fields when the engine refuses them, and leave
/// when it takes them.
#[test]
fn a_refused_account_stays_in_its_fields() {
    const NAME: &str = "Account name";
    const KEY: &str = "Key for the new account";
    for (taken, left) in [(false, 5), (true, 0)] {
        let e = if taken {
            all().post("/api/accounts/add", r#"{"ok":true,"data":{}}"#)
        } else {
            all().fail(Method::Post, "/api/accounts/add", "refused")
        };
        let mut h = open("models", "providers", e);
        click(&mut h, "Google \u{b7} Gemini");
        for (label, text) in [(NAME, "Work"), (KEY, "typed")] {
            h.get_by_label(label).focus();
            steps(&mut h, 2);
            h.get_by_label(label).type_text(text);
            steps(&mut h, 2);
        }
        click(&mut h, "Add account");
        assert_eq!(posts(&h, "/api/accounts/add").len(), 1, "taken {taken}");
        assert_eq!(typed_len(&h, KEY), left, "taken {taken}");
        let name = h.get_by_label(NAME).value().unwrap_or_default();
        assert_eq!(name.len(), if taken { 0 } else { 4 }, "taken {taken}");
    }
}

/// A stored key is bound to its provider only while the provider has the address the key was typed
/// for: after a change the provider is left as it is and the card says why.
#[test]
fn a_key_is_not_bound_after_the_address_changed() {
    let mut e = all()
        .get("/api/local-providers", &keyed())
        .post("/api/vault/put", r#"{"ok":true,"data":{}}"#)
        .post(
            "/api/local-providers",
            r#"{"ok":true,"data":{"saved":true}}"#,
        );
    e.hold(Method::Post, "/api/vault/put");
    let mut h = open("models", "localProviders", e);
    click(&mut h, "Key");
    type_row_key(&mut h, "typed");
    click(&mut h, "Save key");
    let moved = keyed().replace("http://box.lan:8000/v1", "http://other.lan:8000/v1");
    h.state_mut().engine =
        std::mem::take(&mut h.state_mut().engine).get("/api/local-providers", &moved);
    h.state().engine.release();
    steps(&mut h, 8);
    assert_eq!(posts(&h, "/api/local-providers").len(), 0);
    let toasts = h.state().requests.take_toasts();
    let told: Vec<_> = toasts.iter().map(|t| t.desc.as_str()).collect();
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].contains("address was changed"), "{told:?}");
    // The key is still in its field, and the next Save key sends it again.
    click(&mut h, "Save key");
    let puts = posts(&h, "/api/vault/put");
    assert_eq!(puts.len(), 2, "{puts:?}");
    assert_eq!(puts[1]["value"], "typed");
}

/// A second notification switch flipped while the first is being written waits for it, so it is
/// written over what the first one left.
#[test]
fn a_second_notification_switch_keeps_the_first() {
    let stored = |done: bool| {
        let value =
            json!({ "enabled": true, "sound": false, "kinds": { "done": done } }).to_string();
        json!({ "ok": true, "data": { "prefs": { "lucid.attention.v1": value } } }).to_string()
    };
    let mut e = all()
        .get("/api/ui/prefs", &stored(true))
        .post("/api/ui/prefs", r#"{"ok":true}"#);
    e.hold(Method::Post, "/api/ui/prefs");
    let mut h = open("appearance", "notifications", e);
    click(&mut h, "Finished");
    click(&mut h, "Play a sound");
    // The first write lands: from here the engine has it.
    h.state_mut().engine =
        std::mem::take(&mut h.state_mut().engine).get("/api/ui/prefs", &stored(false));
    h.state().engine.release();
    steps(&mut h, 4);
    // The second write, when it waited for the first.
    if h.state().engine.waiting() > 0 {
        h.state().engine.release();
        steps(&mut h, 4);
    }
    let sent = posts(&h, "/api/ui/prefs");
    let last = sent.last().expect("a write");
    let value: Value = serde_json::from_str(last["value"].as_str().expect("value")).expect("json");
    assert_eq!(value["kinds"]["done"], false, "{value}");
    assert_eq!(value["sound"], true, "{value}");
}

/// Two presses of Enter within the double-click time take one row; a slower one takes the next.
#[test]
fn two_quick_enters_take_one_row() {
    let kept: Value = serde_json::from_str(&fixture("whitelist/list.json")).expect("json");
    let mut left = kept["data"].as_array().expect("rows").clone();
    let e = all().post("/api/whitelist/remove", r#"{"ok":true}"#);
    let mut h = open_at("security", "whitelist", e, 0.05);
    left.remove(0);
    let list = json!({ "ok": true, "data": left }).to_string();
    h.state_mut().engine = std::mem::take(&mut h.state_mut().engine).get("/api/whitelist", &list);
    h.query_all(saying("Remove"))
        .next()
        .expect("Remove")
        .focus();
    steps(&mut h, 3);
    // 0.05 s a step: the second press comes well inside 0.3 s, with the list drawn anew.
    for _ in 0..2 {
        h.key_press(egui::Key::Enter);
        steps(&mut h, 2);
    }
    assert_eq!(posts(&h, "/api/whitelist/remove").len(), 1, "quick");
    steps(&mut h, 10);
    h.key_press(egui::Key::Enter);
    steps(&mut h, 4);
    assert_eq!(posts(&h, "/api/whitelist/remove").len(), 2, "slow");
}

/// A key for a provider that already has its vault entry is written only while the provider has the
/// address the row showed at the press: after a change nothing is written, the card says why, and
/// the key stays in its field.
#[test]
fn a_key_is_not_written_after_the_address_changed() {
    let bound = keyed().replace(
        r#""authKind":"apikey""#,
        r#""authKind":"apikey","vaultRef":"lpkey_lp-box-1""#,
    );
    let e = all()
        .get("/api/local-providers", &bound)
        .post("/api/vault/put", r#"{"ok":true,"data":{}}"#);
    let mut h = open("models", "localProviders", e);
    click(&mut h, "Key");
    type_row_key(&mut h, "typed");
    let moved = bound.replace("http://box.lan:8000/v1", "http://other.lan:8000/v1");
    h.state_mut().engine =
        std::mem::take(&mut h.state_mut().engine).get("/api/local-providers", &moved);
    click(&mut h, "Save key");
    assert_eq!(posts(&h, "/api/vault/put").len(), 0);
    let toasts = h.state().requests.take_toasts();
    let told: Vec<_> = toasts.iter().map(|t| t.desc.as_str()).collect();
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].contains("address was changed"), "{told:?}");
    // The row shows the new address now; the key is still in its field and goes with the next press.
    click(&mut h, "Save key");
    let puts = posts(&h, "/api/vault/put");
    assert_eq!(puts.len(), 1, "{puts:?}");
    assert_eq!(puts[0]["value"], "typed");
    assert_eq!(
        posts(&h, "/api/local-providers").len(),
        0,
        "the entry was the provider's already"
    );
}

#[test]
fn the_old_window_switch_says_why_it_has_no_effect_where_no_web_view_can_start() {
    let mut h = open("developer", "developer", all());
    let note = "This switch has no effect on this machine";
    assert!(h.query_by_label_contains(note).is_none());
    assert!(
        h.query_by_label_contains("Off by default.").is_some(),
        "the card names the default the start uses"
    );
    lucid_ui::old_window::cannot_start(&h.ctx, "Showing web pages needs WebKitGTK 4.1.");
    steps(&mut h, 2);
    assert!(h.query_by_label_contains(note).is_some());
    assert!(h.query_by_label_contains("needs WebKitGTK 4.1").is_some());
}
