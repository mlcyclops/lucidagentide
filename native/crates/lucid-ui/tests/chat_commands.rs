// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! "/" on the main composer, driven with real keys and clicks against a fake engine: the popup,
//! built-in and saved commands, skills, a command the agent creates, and their failures.

mod chat_fake;
mod lockdown_off;

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex};

use chat_fake::stream_over;
use egui::accesskit::Role;
use egui::{Key, Vec2};
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::chat::ChatArea;
use lucid_ui::areas::{
    Area, AreaCtx, Engine, EngineCall, EngineError, EngineReply, EngineStream, Requests, StreamCall,
};
use lucid_ui::shell::{MIN_SIZE, Shell};
use lucid_ui_kit::audit::audit_harness;
use serde_json::{Value, json};

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(MIN_SIZE[0], MIN_SIZE[1]);
const DONE: &str = "{\"type\":\"done\",\"text\":\"ok\"}\n";

/// Answers each path with its set body; a path with none fails.
#[derive(Default, Clone)]
struct Eng {
    routes: Arc<Mutex<HashMap<String, String>>>,
    calls: Arc<Mutex<Vec<EngineCall>>>,
}

impl fmt::Debug for Eng {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Eng").finish_non_exhaustive()
    }
}

fn ok(data: &Value) -> String {
    json!({ "ok": true, "data": data }).to_string()
}

fn command(name: &str, body: &str, mode: &str) -> Value {
    json!({ "name": name, "description": format!("{name} help"), "body": body, "mode": mode,
        "spec_version": 1, "created_at": 1, "updated_at": 1 })
}

impl Eng {
    fn new() -> Self {
        let e = Self::default();
        e.set("/api/chat", DONE.to_owned());
        e.set(
            "/api/commands",
            ok(&json!([{ "name": "compact", "description": "Shrink" }])),
        );
        e.set(
            "/api/usercommand",
            ok(&json!([
                command("pr-review", "Review PR $1 carefully.", "send"),
                command("terse", "Be terse.", "skill"),
            ])),
        );
        e.set(
            "/api/skills",
            ok(&json!([
                { "name": "good", "description": "A project skill", "root": "project",
                  "trust": "trusted", "invocation": "/skill:good", "enableable": true },
                { "name": "flagged", "description": "Flagged", "root": "project",
                  "trust": "quarantined", "invocation": "/skill:flagged", "enableable": false },
            ])),
        );
        e.set("/api/skill", ok(&json!({ "active": "x" })));
        e.set("/api/skill/activated", ok(&json!({ "recorded": true })));
        e
    }

    fn set(&self, path: &str, body: String) {
        self.routes
            .lock()
            .expect("routes")
            .insert(path.to_owned(), body);
    }

    fn unset(&self, path: &str) {
        self.routes.lock().expect("routes").remove(path);
    }

    fn calls_to(&self, path: &str) -> Vec<Value> {
        self.calls
            .lock()
            .expect("calls")
            .iter()
            .filter(|c| c.path == path)
            .map(|c| serde_json::from_str(c.body.as_deref().unwrap_or("null")).expect("json"))
            .collect()
    }
}

impl Engine for Eng {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        if let Some(body) = lockdown_off::answer(&call.path) {
            return reply(Ok(body.to_owned()));
        }
        let path = call.path.clone();
        self.calls.lock().expect("calls").push(call);
        let body = self.routes.lock().expect("routes").get(&path).cloned();
        reply(body.ok_or_else(|| EngineError::Failed(format!("no route {path}"))));
    }

    fn is_running(&self) -> bool {
        true
    }

    fn stream(&self, call: StreamCall) -> EngineStream {
        stream_over(self, call)
    }
}

struct Direct {
    area: ChatArea,
    requests: Requests,
    engine: Eng,
}

fn direct(engine: &Eng) -> Harness<'static, Direct> {
    let state = Direct {
        area: ChatArea::default(),
        requests: Requests::default(),
        engine: engine.clone(),
    };
    let mut h = Harness::builder()
        .with_size(WIDE)
        .with_step_dt(0.25)
        .build_ui_state(
            |ui, s: &mut Direct| {
                let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &s.requests, &s.engine);
                s.area.composer_ui(ui, &ctx);
                s.area.ui(ui, &ctx);
                s.area.background(&ctx);
            },
            state,
        );
    h.run();
    h
}

fn type_in<S>(h: &mut Harness<'static, S>, text: &str) {
    h.get_by_role(Role::MultilineTextInput).focus();
    h.run();
    h.get_by_role(Role::MultilineTextInput).type_text(text);
    h.run();
}

fn press<S>(h: &mut Harness<'static, S>, key: Key) {
    h.key_press(key);
    h.run();
}

fn field<S>(h: &Harness<'static, S>) -> String {
    h.get_by_role(Role::MultilineTextInput)
        .value()
        .unwrap_or_default()
}

fn titles(h: &Harness<'static, Direct>) -> Vec<String> {
    h.state()
        .requests
        .take_toasts()
        .into_iter()
        .map(|t| t.title)
        .collect()
}

fn row<S>(h: &Harness<'static, S>, label: &str) -> bool {
    h.query_by_role_and_label(Role::ListBoxOption, label)
        .is_some()
}

/// APPD-021, APPD-023, APPD-024, APPD-028..APPD-032, APPD-488.
#[test]
fn popup_lists_filters_completes_and_dismisses() {
    let engine = Eng::new();
    let mut h = direct(&engine);
    assert!(
        engine.calls_to("/api/usercommand").is_empty(),
        "nothing asked unused"
    );
    type_in(&mut h, "fix this /");
    for label in ["/agent", "/command", "Code Review"] {
        assert!(row(&h, label), "{label}");
    }
    type_in(&mut h, "c");
    assert!(row(&h, "/command") && row(&h, "/compact"));
    type_in(&mut h, "omm");
    press(&mut h, Key::Tab);
    assert_eq!(field(&h), "fix this /command ");
    assert!(!row(&h, "/command"), "closed after the pick");
    assert_eq!(
        engine.calls_to("/api/usercommand").len(),
        1,
        "asked once per opening"
    );

    type_in(&mut h, "/pr");
    assert!(row(&h, "/pr-review"));
    press(&mut h, Key::Escape);
    assert!(!row(&h, "/pr-review"), "Esc closes");
    assert_eq!(field(&h), "fix this /command /pr");

    type_in(&mut h, " /skill:");
    assert!(row(&h, "/skill:good"));
    assert!(
        !row(&h, "/skill:flagged"),
        "a flagged skill is never offered"
    );
}

#[test]
fn arrows_pick_and_a_click_applies() {
    let engine = Eng::new();
    let mut h = direct(&engine);
    type_in(&mut h, "/");
    press(&mut h, Key::ArrowDown);
    press(&mut h, Key::Enter);
    assert_eq!(field(&h), "/command ", "the second row");
    assert!(
        engine.calls_to("/api/chat").is_empty(),
        "Enter picked, sent nothing"
    );
    type_in(&mut h, "/comp");
    h.get_by_role_and_label(Role::ListBoxOption, "/compact")
        .click();
    h.run();
    assert_eq!(field(&h), "/command /compact ");
}

/// APPD-026, APPC-319.
#[test]
fn a_built_in_skill_turns_on_and_clears() {
    let engine = Eng::new();
    let mut h = direct(&engine);
    type_in(&mut h, "/code-rev");
    press(&mut h, Key::Enter);
    assert_eq!(field(&h), "");
    let sent = engine.calls_to("/api/skill");
    assert_eq!(sent[0]["name"], "Code Review");
    assert_eq!(
        engine.calls_to("/api/skill/activated")[0]["command"],
        "code-review"
    );
    assert_eq!(titles(&h), ["Skill on: Code Review"]);
    h.get_by_label("Skill: Code Review \u{d7}").click();
    h.run();
    assert_eq!(engine.calls_to("/api/skill")[1], json!({ "clear": true }));
    assert!(h.query_by_label_contains("Skill: ").is_none());
}

#[test]
fn a_refused_skill_is_not_shown_as_on() {
    let engine = Eng::new();
    engine.set(
        "/api/skill",
        json!({ "ok": false, "error": "no" }).to_string(),
    );
    let mut h = direct(&engine);
    type_in(&mut h, "/code-rev");
    press(&mut h, Key::Enter);
    assert_eq!(titles(&h), ["Code Review is not on"]);
    assert!(h.query_by_label_contains("Skill: ").is_none());
    assert_eq!(engine.calls_to("/api/skill/activated").len(), 0);
}

/// APPA-322, APPA-324, APPA-325, APPC-317, APPC-318, APPC-319.
#[test]
fn sent_commands_expand_and_skill_commands_send_nothing() {
    let engine = Eng::new();
    let mut h = direct(&engine);
    type_in(&mut h, "/pr-review 42");
    press(&mut h, Key::Enter);
    let chat = engine.calls_to("/api/chat");
    assert_eq!(chat[0]["text"], "Review PR 42 carefully.");
    assert!(
        h.query_by_label("/pr-review 42").is_some(),
        "the thread shows what was typed"
    );

    type_in(&mut h, "/terse");
    press(&mut h, Key::Escape);
    press(&mut h, Key::Enter);
    assert_eq!(
        engine.calls_to("/api/chat").len(),
        1,
        "a skill sends no turn"
    );
    assert_eq!(engine.calls_to("/api/skill")[0]["prompt"], "Be terse.");

    type_in(&mut h, "look /terse at it");
    press(&mut h, Key::Enter);
    assert_eq!(engine.calls_to("/api/chat")[1]["text"], "look at it");

    type_in(&mut h, "/command a linter");
    press(&mut h, Key::Enter);
    let text = engine.calls_to("/api/chat")[2]["text"].clone();
    let text = text.as_str().expect("text");
    assert!(text.contains("slash_command_create with { name, description, body, mode }"));
    assert!(text.contains("The user's starting idea: a linter"));
}

#[test]
fn unknown_commands_are_said_and_not_sent_blind() {
    let engine = Eng::new();
    engine.unset("/api/usercommand");
    let mut h = direct(&engine);
    type_in(&mut h, "/pr-review 42 ");
    press(&mut h, Key::Enter);
    assert!(
        engine.calls_to("/api/chat").is_empty(),
        "not sent as plain text"
    );
    assert_eq!(field(&h), "/pr-review 42");
    assert_eq!(titles(&h), ["Your commands could not be loaded"]);
    h.get_by_role(Role::MultilineTextInput).focus();
    h.run();
    press(&mut h, Key::Enter);
    assert_eq!(engine.calls_to("/api/chat")[0]["text"], "/pr-review 42");

    type_in(&mut h, "/");
    assert!(
        h.query_by_label("Some commands could not be loaded.")
            .is_some()
    );
}

#[test]
fn goal_with_words_points_at_the_form() {
    let engine = Eng::new();
    let mut h = direct(&engine);
    type_in(&mut h, "/goal ship it");
    press(&mut h, Key::Enter);
    assert_eq!(engine.calls_to("/api/chat").len(), 0, "nothing sent");
    assert_eq!(field(&h), "/goal ship it");
    assert_eq!(titles(&h), ["The goal goes in its form"]);
}

/// APPA-382, APPC-320.
#[test]
fn a_command_the_agent_creates_is_saved_through_the_engine() {
    let engine = Eng::new();
    let made = command("ship", "Ship $ARGS", "send");
    engine.set(
        "/api/chat",
        format!(
            "{}\n{DONE}",
            json!({ "type": "slash-command-created", "command": made })
        ),
    );
    let mut h = direct(&engine);
    // The same route lists and saves: the reply carries both shapes in turn.
    engine.set(
        "/api/usercommand",
        ok(&json!({ "ok": true, "command": made })),
    );
    type_in(&mut h, "make it");
    press(&mut h, Key::Enter);
    assert_eq!(
        engine.calls_to("/api/usercommand")[0]["command"]["name"],
        "ship"
    );
    assert_eq!(titles(&h), ["Created /ship"]);

    engine.set(
        "/api/usercommand",
        ok(&json!({ "ok": false, "reason": "a secret in the body" })),
    );
    type_in(&mut h, "again");
    press(&mut h, Key::Enter);
    let toasts = h.state().requests.take_toasts();
    assert_eq!(toasts[0].title, "Couldn't create the command");
    assert_eq!(toasts[0].desc, "a secret in the body");
}

fn popup_evidence(theme: &str, size: Vec2, tag: &str) {
    let mut shell = Shell::new(Box::new(Eng::new()));
    shell.set_theme(theme);
    let mut h = Harness::builder()
        .with_size(size)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    h.run();
    type_in(&mut h, "Review this with /");
    let report = audit_harness(&h);
    assert!(report.is_clean(), "{tag}: {report:?}");
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(
        format!("APPD-021-after-{tag}"),
        &SnapshotOptions::new().output_path(out),
    );
}

#[test]
fn popup_lucid_dark_wide() {
    popup_evidence("lucid-dark", WIDE, "lucid-dark-wide");
}

#[test]
fn popup_lucid_dark_narrow() {
    popup_evidence("lucid-dark", NARROW, "lucid-dark-narrow");
}

#[test]
fn popup_lucid_light_wide() {
    popup_evidence("lucid-light", WIDE, "lucid-light-wide");
}

#[test]
fn popup_lucid_light_narrow() {
    popup_evidence("lucid-light", NARROW, "lucid-light-narrow");
}
