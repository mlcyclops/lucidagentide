// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Which model the picker and the title bar name while picks and reads overlap, are refused or come late.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};

use egui::accesskit::Toggled;
use egui::{Key, Vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use lucid_ui::areas::{AreaId, Engine, EngineCall, EngineError, EngineReply, Method};
use lucid_ui::shell::{Nav, Shell};
use serde_json::{Value, json};

const GROK: &str = "Grok 4.7";
const SOL: &str = "GPT 6 Sol";
const HAIKU: &str = "Claude Haiku 5.5";
const CONFIG: &str = "/api/config";
const PICK: &str = "/api/setConfig";
const CLOSE: &str = "Close Providers and models";

type Reply = Result<String, EngineError>;

#[derive(Default)]
struct World {
    answers: HashMap<String, Reply>,
    hold: HashSet<String>,
    held: Vec<(String, Reply, EngineReply)>,
    posts: Vec<(String, Value)>,
}

#[derive(Default, Clone)]
struct Fake(Arc<Mutex<World>>);

impl std::fmt::Debug for Fake {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Fake")
    }
}

fn refused() -> Reply {
    Err(EngineError::Failed("timed out".into()))
}

/// `/api/config` with `current` selected.
fn config(current: &str) -> Value {
    let id = match current {
        GROK => "xai/grok-4.7",
        SOL => "openai/gpt-6-sol",
        _ => "anthropic/claude-haiku-5-5",
    };
    json!([{"id": "model", "currentValue": id, "options": [
        {"value": "xai/grok-4.7", "name": GROK},
        {"value": "openai/gpt-6-sol", "name": SOL},
        {"value": "anthropic/claude-haiku-5-5", "name": HAIKU}]}])
}

impl Fake {
    fn new() -> Self {
        let f = Self::default();
        f.set(CONFIG, &config(GROK));
        f.set("/api/asksage", &json!({"configured": false, "only": false}));
        f.set(
            "/api/managed",
            &json!({"managed": false, "asksageOnly": false}),
        );
        f.set("/api/local-providers", &json!({"providers": []}));
        f.set("/api/china-ack", &json!({"acknowledged": false}));
        f.set("/api/build-info", &json!({"platform": "linux"}));
        f.set("/api/sessions", &json!([]));
        let major = |id: &str| {
            json!({"id": id, "name": id, "env": "K", "oauthId": id, "canOauth": true,
                "oauthActive": true, "keySet": true})
        };
        f.set(
            "/api/auth",
            &json!({"gateway": [], "others": [],
                "majors": [major("xai"), major("openai"), major("anthropic")]}),
        );
        f
    }

    fn world(&self) -> MutexGuard<'_, World> {
        self.0.lock().expect("lock")
    }

    fn set(&self, path: &str, data: &Value) {
        let body = json!({"ok": true, "data": data}).to_string();
        self.answer(path, Ok(body));
    }

    fn answer(&self, path: &str, reply: Reply) {
        self.world().answers.insert(path.to_owned(), reply);
    }

    fn hold(&self, path: &str) {
        self.world().hold.insert(path.to_owned());
    }

    /// Answers the held calls of `path` with what was set when they were asked.
    fn release(&self, path: &str) {
        self.world().hold.remove(path);
        let held = std::mem::take(&mut self.world().held);
        for (p, was, reply) in held {
            if p == path {
                reply(was);
            }
        }
    }

    fn posts(&self, path: &str) -> Vec<Value> {
        let world = self.world();
        let of = world.posts.iter().filter(|(p, _)| p == path);
        of.map(|(_, body)| body["value"].clone()).collect()
    }
}

impl Engine for Fake {
    fn call(&self, c: EngineCall, reply: EngineReply) {
        let path = c.path.split('?').next().unwrap_or_default().to_owned();
        let mut world = self.world();
        if c.method == Method::Post {
            let body = c.body.and_then(|b| serde_json::from_str(&b).ok());
            world.posts.push((path.clone(), body.unwrap_or_default()));
        }
        // The badge says nothing of a mode that is not full auto.
        let mode = (path == "/api/modes").then(|| Ok(r#"{"ok":true,"data":{"ui":"plan"}}"#.into()));
        let answer = world
            .answers
            .get(&path)
            .cloned()
            .or(mode)
            .unwrap_or_else(refused);
        if world.hold.contains(&path) {
            world.held.push((path, answer, reply));
            return;
        }
        drop(world);
        reply(answer);
    }

    fn is_running(&self) -> bool {
        true
    }
}

type H = Harness<'static, Shell>;

/// The window with the model picker open.
fn picker(f: &Fake) -> H {
    let mut shell = Shell::new(Box::new(f.clone()));
    shell.set_nav(Nav::default().open(AreaId::Providers));
    let mut h = Harness::builder()
        .with_size(Vec2::new(1320.0, 860.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, s: &mut Shell| s.ui(ui), shell);
    h.run_steps(8);
    h.get_by_label("Models").click();
    h.run_steps(8);
    h
}

/// The model the title bar names.
fn chip(h: &H) -> String {
    let node = h.query_all_by_label_contains("Model: ").next();
    let label = node.expect("the chip").accesskit_node().label();
    label.unwrap_or_default().replace("Model: ", "")
}

/// The models the picker marks.
fn marked(h: &H) -> Vec<&'static str> {
    [GROK, SOL, HAIKU]
        .into_iter()
        .filter(|m| {
            h.query_all_by_label(m).any(|n| {
                let n = n.accesskit_node();
                n.toggled() == Some(Toggled::True) || n.is_selected() == Some(true)
            })
        })
        .collect()
}

fn pick(h: &mut H, model: &str) {
    h.query_all_by_label(model).last().expect("a row").click();
    h.run_steps(4);
}

#[test]
fn the_title_bar_follows_a_pick_at_once() {
    let f = Fake::new();
    let mut h = picker(&f);
    assert_eq!((chip(&h).as_str(), marked(&h)), (GROK, vec![GROK]));
    f.set(CONFIG, &config(SOL));
    f.set(PICK, &config(SOL));
    pick(&mut h, SOL);
    assert_eq!((chip(&h).as_str(), marked(&h)), (SOL, vec![SOL]));
    assert_eq!(f.posts("/api/model/chosen"), ["openai/gpt-6-sol"]);
}

#[test]
fn a_failed_read_keeps_the_model_in_the_title_bar() {
    let f = Fake::new();
    let mut h = picker(&f);
    f.answer(CONFIG, refused());
    h.run_steps(400);
    assert_eq!(chip(&h), GROK);
}

#[test]
fn the_last_of_two_picks_decides() {
    // The first one is refused after the second one was taken.
    let f = Fake::new();
    let mut h = picker(&f);
    f.hold(PICK);
    f.answer(PICK, refused());
    pick(&mut h, SOL);
    f.set(PICK, &config(HAIKU));
    pick(&mut h, HAIKU);
    pick(&mut h, HAIKU);
    assert_eq!(
        f.posts(PICK).len(),
        2,
        "the second press of Haiku asks nothing"
    );
    let second = f.world().held.remove(1);
    (second.2)(second.1);
    h.run_steps(4);
    f.release(PICK);
    h.run_steps(4);
    assert_eq!(marked(&h), [HAIKU]);

    // The first one is taken, the second one refused: the first one stays.
    let f = Fake::new();
    let mut h = picker(&f);
    f.hold(PICK);
    f.set(PICK, &config(SOL));
    pick(&mut h, SOL);
    f.answer(PICK, refused());
    pick(&mut h, HAIKU);
    f.release(PICK);
    h.run_steps(4);
    assert_eq!(marked(&h), [SOL]);
}

#[test]
fn a_pick_is_kept_for_the_next_start_when_the_list_closes_first() {
    let f = Fake::new();
    let mut h = picker(&f);
    f.hold(PICK);
    f.set(PICK, &config(SOL));
    pick(&mut h, SOL);
    h.key_press(egui::Key::Escape);
    h.run_steps(8);
    assert!(marked(&h).is_empty(), "the list is closed");
    f.release(PICK);
    h.run_steps(8);
    assert_eq!(f.posts("/api/model/chosen"), ["openai/gpt-6-sol"]);
}

#[test]
fn a_refused_pick_is_not_kept_for_the_next_start() {
    let f = Fake::new();
    let mut h = picker(&f);
    // The engine answers with the model it had.
    f.set(PICK, &config(GROK));
    pick(&mut h, SOL);
    assert_eq!(marked(&h), [GROK]);
    assert_eq!(f.posts("/api/model/chosen"), Vec::<Value>::new());
}

#[test]
fn a_list_asked_for_before_the_pick_does_not_move_it() {
    let f = Fake::new();
    let mut h = picker(&f);
    h.get_by_label(CLOSE).click();
    h.run_steps(40);
    f.hold(CONFIG);
    h.query_all_by_label_contains("Model: ")
        .next()
        .expect("the chip")
        .click();
    h.run_steps(20);
    f.set(PICK, &config(SOL));
    pick(&mut h, SOL);
    f.release(CONFIG);
    h.run_steps(4);
    assert_eq!(marked(&h), [SOL]);
}

#[test]
fn a_local_provider_added_in_its_tab_shows_under_models() {
    let f = Fake::new();
    let mut h = picker(&f);
    h.get_by_label("Local providers").click();
    h.run_steps(8);
    f.set(
        "/api/local-providers",
        &json!({"providers": [{"id": "l", "ompProvider": "ollama", "enabled": true,
            "models": [{"id": "qwen4"}]}]}),
    );
    let mut with_local = config(GROK);
    with_local[0]["options"]
        .as_array_mut()
        .expect("options")
        .push(json!({"value": "ollama/qwen4", "name": "Qwen 4"}));
    f.set(CONFIG, &with_local);
    h.get_by_label("Models").click();
    h.run_steps(8);
    assert!(h.query_all_by_label("Qwen 4").next().is_some());
}

#[test]
fn escape_clears_the_search_before_it_closes_the_window() {
    let f = Fake::new();
    let mut h = picker(&f);
    h.get_by_label("Search models").focus();
    h.run_steps(2);
    h.get_by_label("Search models").type_text("haiku");
    h.run_steps(4);
    h.key_press(Key::Escape);
    h.run_steps(4);
    let search = h.get_by_label("Search models");
    assert_eq!(search.accesskit_node().value().unwrap_or_default(), "");
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert!(h.query_by_label("Search models").is_none(), "closed");
}
