// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! After a key is saved or a sign-in finishes, the model list and the title bar badge follow by
//! themselves.

use std::sync::{Arc, Mutex};

use egui::Vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use lucid_ui::areas::{
    Area, AreaCtx, AreaId, Engine, EngineCall, EngineError, EngineReply, Method, Requests,
    ShellEvent,
};
use lucid_ui::shell::{Nav, Shell};
use serde_json::{Value, json};

#[expect(clippy::struct_excessive_bools, reason = "switches of the fake")]
#[derive(Default)]
struct World {
    connected: bool,
    refreshed: bool,
    hold_refresh: bool,
    refuse_refresh: bool,
    held: Vec<EngineReply>,
    refreshes: usize,
    /// Reads of `/api/config`, the first ones included.
    reads: usize,
    /// A chat turn runs in the engine.
    turn: bool,
    /// The model picked in the window.
    picked: Option<String>,
}

#[derive(Default, Clone)]
struct Fake(Arc<Mutex<World>>);

impl std::fmt::Debug for Fake {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Fake")
    }
}

#[expect(clippy::unnecessary_wraps, reason = "the shape of an engine reply")]
fn ok(data: &Value) -> Result<String, EngineError> {
    Ok(json!({ "ok": true, "data": data }).to_string())
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "whether a provider is connected"
)]
fn config(full: bool) -> Value {
    if full {
        json!([{ "id": "model", "currentValue": "openai/gpt-6-sol",
            "options": [{ "value": "openai/gpt-6-sol", "name": "Fresh Sol" }] }])
    } else {
        json!([{ "id": "model", "currentValue": "", "options": [] }])
    }
}

impl Engine for Fake {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        let mut w = self.0.lock().expect("lock");
        let post = call.method == Method::Post;
        let r = match call.path.trim_end_matches("?fresh=1") {
            "/api/auth/key" => {
                w.connected = true;
                w.refreshed = true; // the engine restarts the agent for it
                ok(&Value::Null)
            }
            "/api/config/refresh" => {
                w.refreshes += 1;
                if w.hold_refresh {
                    w.held.push(reply);
                    return;
                }
                if w.refuse_refresh {
                    Err(EngineError::Failed("HTTP 500".into()))
                } else {
                    w.refreshed = true;
                    ok(&config(w.connected))
                }
            }
            "/api/model/chosen" => ok(&Value::Null),
            "/api/setConfig" => {
                let body: Value = serde_json::from_str(call.body.as_deref().unwrap_or_default())
                    .expect("a JSON body");
                w.picked = body["value"].as_str().map(str::to_owned);
                ok(&two_models(w.picked.as_deref()))
            }
            "/api/config" if w.picked.is_some() => ok(&two_models(w.picked.as_deref())),
            "/api/config" => {
                w.reads += 1;
                if w.hold_refresh && w.connected {
                    w.held.push(reply);
                    return;
                }
                if w.refuse_refresh && w.connected {
                    Err(EngineError::Failed("HTTP 500".into()))
                } else {
                    ok(&config(w.refreshed))
                }
            }
            "/api/chat/status" => Ok(json!({ "data": { "running": w.turn } }).to_string()),
            "/api/auth" => ok(&json!({ "gateway": [], "others": [], "majors": [
                { "id": "openai", "name": "OpenAI \u{b7} ChatGPT", "env": "OPENAI_API_KEY",
                  "oauthId": "openai-codex", "canOauth": true, "oauthActive": w.connected && !post,
                  "keySet": w.connected }] })),
            "/api/auth/oauth" => {
                w.connected = true;
                ok(&json!({ "started": true, "url": "https://example.com/sign-in" }))
            }
            "/api/asksage" => ok(&json!({ "configured": false, "only": false })),
            "/api/managed" => ok(&json!({ "asksageOnly": false })),
            _ => Err(EngineError::NotStarted),
        };
        drop(w);
        reply(r);
    }

    fn is_running(&self) -> bool {
        true
    }
}

fn two_models(current: Option<&str>) -> Value {
    json!([{ "id": "model", "currentValue": current, "options": [
        { "value": "openai/gpt-6-sol", "name": "Fresh Sol" },
        { "value": "openai/gpt-6-terra", "name": "Fresh Terra" }] }])
}

fn providers(fake: &Fake) -> Harness<'static, Shell> {
    let mut shell = Shell::new(Box::new(fake.clone()));
    shell.set_nav(Nav::default().open(AreaId::Providers));
    let mut h = Harness::builder()
        .with_size(Vec2::new(1320.0, 860.0))
        .build_ui_state(|ui, s: &mut Shell| s.ui(ui), shell);
    h.run_steps(4);
    h
}

fn has(h: &Harness<'_, Shell>, label: &str) -> bool {
    h.query_all_by_label_contains(label).next().is_some()
}

fn press(h: &mut Harness<'_, Shell>, label: &str) {
    h.get_by_label(label).scroll_to_me();
    h.run_steps(30);
    h.get_by_label(label).click();
    h.run_steps(4);
}

fn save_key(h: &mut Harness<'static, Shell>) {
    press(h, "OpenAI \u{b7} ChatGPT");
    h.query_all_by_label("OPENAI_API_KEY")
        .last()
        .expect("key field")
        .scroll_to_me();
    h.run_steps(30);
    h.query_all_by_label("OPENAI_API_KEY")
        .last()
        .expect("key field")
        .click();
    h.run_steps(2);
    h.query_all_by_label("OPENAI_API_KEY")
        .last()
        .expect("key field")
        .type_text("sk-fixture");
    h.run_steps(2);
    press(h, "Save");
}

#[test]
fn providers_saved_key_rereads_the_models_and_the_badge_without_a_press() {
    let fake = Fake::default();
    fake.0.lock().expect("lock").hold_refresh = true;
    let mut h = providers(&fake);
    let before = fake.0.lock().expect("lock").reads;
    save_key(&mut h);
    assert_eq!(
        fake.0.lock().expect("lock").refreshes,
        0,
        "no second restart"
    );
    assert!(fake.0.lock().expect("lock").reads > before);
    assert!(has(&h, "Updating models"), "it says so while it waits");
    press(&mut h, "Models");
    assert!(!has(&h, "No models yet"));
    assert!(has(&h, "updating"));
    let held = std::mem::take(&mut fake.0.lock().expect("lock").held);
    {
        let mut w = fake.0.lock().expect("lock");
        w.refreshed = true;
        // The engine is through with it: what is asked from here on is answered.
        w.hold_refresh = false;
    }
    for reply in held {
        reply(ok(&config(true)));
    }
    h.run_steps(6);
    assert!(has(&h, "Fresh Sol"), "the list filled itself");
    assert!(has(&h, "Model: Fresh Sol"), "and the badge follows");
}

#[test]
fn providers_a_picked_model_is_on_the_badge_at_once() {
    let fake = Fake::default();
    {
        let mut w = fake.0.lock().expect("lock");
        w.connected = true;
        w.picked = Some("openai/gpt-6-sol".to_owned());
    }
    let mut h = providers(&fake);
    assert!(has(&h, "Model: Fresh Sol"));
    press(&mut h, "Models");
    let row = h
        .query_all_by_label_contains("Fresh Terra")
        .next()
        .expect("the other model");
    row.scroll_to_me();
    h.run_steps(30);
    h.query_all_by_label_contains("Fresh Terra")
        .next()
        .expect("the other model")
        .click();
    h.run_steps(4);
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    // The toast says the new name too; only the badge could still say the old one.
    assert!(has(&h, "Model: Fresh Terra"));
    assert!(!has(&h, "Model: Fresh Sol"));
}

#[test]
fn providers_finished_sign_in_rereads_the_models() {
    let fake = Fake::default();
    let mut h = providers(&fake);
    press(&mut h, "OpenAI \u{b7} ChatGPT");
    press(&mut h, "Connect via OAuth");
    // The hub checks every few seconds; the user need not stay on it.
    for t in 1..6_u8 {
        h.input_mut().time = Some(f64::from(t) * 20.0);
        h.run_steps(3);
    }
    assert_eq!(fake.0.lock().expect("lock").refreshes, 1);
    assert!(has(&h, "Model: Fresh Sol"));
}

/// Signs in while a turn runs: the agent restarts once, after that turn.
#[test]
fn providers_first_sign_in_waits_for_the_turn() {
    let fake = Fake::default();
    fake.0.lock().expect("lock").turn = true;
    let mut area = lucid_ui::areas::providers::ProvidersArea::new();
    let requests = Requests::default();
    let mut h = Harness::builder()
        .with_size(Vec2::new(1320.0, 860.0))
        .build_ui_state(
            |ui, (area, fake, requests, ended): &mut (_, Fake, Requests, usize)| {
                let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), requests, fake);
                let area: &mut lucid_ui::areas::providers::ProvidersArea = area;
                for e in requests.take_events() {
                    area.on_event(&e, &ctx);
                }
                for _ in 0..std::mem::take(ended) {
                    area.on_event(&ShellEvent::TurnEnded, &ctx);
                }
                area.background(&ctx);
                area.ui(ui, &ctx);
            },
            (std::mem::take(&mut area), fake.clone(), requests, 0),
        );
    h.run_steps(4);
    for label in ["OpenAI \u{b7} ChatGPT", "Connect via OAuth"] {
        h.get_by_label(label).scroll_to_me();
        h.run_steps(30);
        h.get_by_label(label).click();
        h.run_steps(4);
    }
    for t in 1..6_u8 {
        h.input_mut().time = Some(f64::from(t) * 20.0);
        h.run_steps(3);
    }
    let refreshes = |f: &Fake| f.0.lock().expect("lock").refreshes;
    assert_eq!(refreshes(&fake), 0, "a turn runs");
    assert!(fake.0.lock().expect("lock").reads > 0, "the list is read");

    // The next turn began before the answer: it is not ended either.
    h.state_mut().3 = 1;
    h.run_steps(4);
    assert_eq!(refreshes(&fake), 0);
    fake.0.lock().expect("lock").turn = false;
    h.state_mut().3 = 1;
    h.run_steps(4);
    assert_eq!(refreshes(&fake), 1);
    h.state_mut().3 = 1;
    h.run_steps(4);
    assert_eq!(refreshes(&fake), 1, "once");
}

#[test]
fn providers_refused_reread_says_so_and_keeps_the_list_honest() {
    let fake = Fake::default();
    fake.0.lock().expect("lock").refuse_refresh = true;
    let mut h = providers(&fake);
    save_key(&mut h);
    assert!(has(&h, "Couldn't update the model list"));
    assert!(!has(&h, "Updating models"));
    assert!(!has(&h, "Fresh Sol"));
}
