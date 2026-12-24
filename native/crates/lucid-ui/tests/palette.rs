// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Global search driven through the whole window: how it opens and closes, what it lists and
//! what each kind of entry does.

use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use egui::accesskit::Role;
use egui::{Key, Modifiers, Vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use lucid_ui::areas::{Engine, EngineCall, EngineError, EngineReply};
use lucid_ui::shell::Shell;
use serde_json::{Value, json};

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const FIELD: &str = "Search views, settings, sessions, agents and commands";

/// `(path, body)` of every call.
type Calls = Arc<Mutex<Vec<(String, Option<String>)>>>;

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Default, Clone)]
struct Fake {
    calls: Calls,
    /// The `AskSage` policy read fails.
    policy_down: bool,
    /// Only enclave models may run.
    lockdown: bool,
}

impl fmt::Debug for Fake {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Fake").finish_non_exhaustive()
    }
}

impl Engine for Fake {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        let path = call.path.clone();
        lock(&self.calls).push((path.clone(), call.body));
        let config = json!([{ "id": "model", "currentValue": "anthropic/claude-opus-5-5",
            "options": [
                { "value": "anthropic/claude-opus-5-5", "name": "Opus Five" },
                { "value": "anthropic/claude-sonnet-5-5", "name": "Sonnet Five" }
            ] }]);
        let data: Value = match path.as_str() {
            "/api/asksage" if self.policy_down => {
                return reply(Err(EngineError::Failed("refused".into())));
            }
            "/api/asksage" => json!({ "configured": self.lockdown, "only": self.lockdown }),
            "/api/managed" => json!({ "asksageOnly": false }),
            "/api/config" | "/api/setConfig" => config,
            "/api/auth" => json!({ "majors": [{ "id": "anthropic", "oauthActive": true }] }),
            "/api/commands" => {
                json!([{ "name": "compact", "description": "Shrink the context", "hint": "[focus]" }])
            }
            _ => return reply(Ok(r#"{"ok":false}"#.to_owned())),
        };
        reply(Ok(json!({ "ok": true, "data": data }).to_string()));
    }

    fn is_running(&self) -> bool {
        true
    }
}

impl Fake {
    fn count(&self, path: &str) -> usize {
        lock(&self.calls).iter().filter(|c| c.0 == path).count()
    }

    fn body(&self, path: &str) -> Option<String> {
        lock(&self.calls)
            .iter()
            .rev()
            .find(|c| c.0 == path)
            .and_then(|c| c.1.clone())
    }
}

fn harness(engine: &Fake) -> Harness<'static, Shell> {
    let shell = Shell::new(Box::new(engine.clone()));
    let mut h = Harness::builder()
        .with_size(WIDE)
        .with_step_dt(0.25)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    h.run_steps(3);
    h
}

fn is_open(h: &Harness<'static, Shell>) -> bool {
    h.query_by_role_and_label(Role::TextInput, FIELD).is_some()
}

fn ctrl_k(h: &mut Harness<'static, Shell>) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run_steps(3);
}

fn press(h: &mut Harness<'static, Shell>, key: Key) {
    h.key_press(key);
    h.run_steps(3);
}

fn search(h: &mut Harness<'static, Shell>, text: &str) {
    ctrl_k(h);
    h.get_by_role_and_label(Role::TextInput, FIELD)
        .type_text(text);
    h.run_steps(3);
}

fn run(h: &mut Harness<'static, Shell>, text: &str) {
    search(h, text);
    press(h, Key::Enter);
}

fn composer(h: &Harness<'static, Shell>) -> String {
    h.get_by_role(Role::MultilineTextInput)
        .value()
        .unwrap_or_default()
}

#[test]
fn appa_s05_title_bar_and_rail_open_it_and_escape_closes() {
    let fake = Fake::default();
    let mut h = harness(&fake);
    assert_eq!(
        fake.count("/api/commands"),
        0,
        "nothing is read while closed"
    );
    for opener in ["Search LUCID", "Search"] {
        h.get_by_role_and_label(Role::Button, opener).click();
        h.run_steps(3);
        assert!(is_open(&h), "{opener}");
        press(&mut h, Key::Escape);
        assert!(!is_open(&h), "{opener}");
    }
}

#[test]
fn shell_250_251_254_keys_open_it_and_the_composer_gets_the_focus_back() {
    let mut h = harness(&Fake::default());
    press(&mut h, Key::Slash);
    assert!(is_open(&h));
    ctrl_k(&mut h);
    assert!(!is_open(&h), "Ctrl+K toggles");

    h.get_by_role(Role::MultilineTextInput).focus();
    h.run_steps(2);
    press(&mut h, Key::Slash);
    assert!(!is_open(&h), "/ is typed text in a field");
    ctrl_k(&mut h);
    assert!(is_open(&h));
    press(&mut h, Key::Escape);
    assert!(!is_open(&h));
    assert!(h.get_by_role(Role::MultilineTextInput).is_focused());
}

#[test]
fn shell_250_a_dialog_above_keeps_the_key() {
    let mut h = harness(&Fake::default());
    h.get_by_label("About").click();
    h.run_steps(3);
    ctrl_k(&mut h);
    assert!(!is_open(&h));
}

#[test]
fn shell_249_253_footer_and_empty_state() {
    let mut h = harness(&Fake::default());
    search(&mut h, "qzxv");
    assert!(
        h.query_by_label("Nothing matches \u{201c}qzxv\u{201d}")
            .is_some()
    );
    for foot in ["move", "open", "close"] {
        assert!(h.query_by_label(foot).is_some(), "{foot}");
    }
}

#[test]
fn shell_270_picking_a_model_posts_it() {
    let fake = Fake::default();
    let mut h = harness(&fake);
    run(&mut h, "Model: Sonnet");
    assert!(!is_open(&h));
    let body = fake.body("/api/setConfig").expect("a model was set");
    assert!(body.contains("claude-sonnet-5-5"), "{body}");
}

#[test]
fn shell_270_no_model_is_offered_without_the_policy_or_under_lockdown() {
    for fake in [
        Fake {
            policy_down: true,
            ..Fake::default()
        },
        Fake {
            lockdown: true,
            ..Fake::default()
        },
    ] {
        let mut h = harness(&fake);
        if fake.lockdown {
            // The consent notice covers the window until it is agreed to.
            h.run_steps(3);
            h.get_by_label("OK - I Agree").click();
            h.run_steps(4);
        }
        search(&mut h, "Model: Sonnet");
        assert!(h.query_by_label("Model: Sonnet Five").is_none());
        press(&mut h, Key::Enter);
        assert_eq!(fake.count("/api/setConfig"), 0);
    }
}

#[test]
fn shell_271_272_commands_and_task_fill_the_composer() {
    let fake = Fake::default();
    let mut h = harness(&fake);
    run(&mut h, "/compact");
    assert_eq!(composer(&h), "/compact ");
    run(&mut h, "delegate to subagents");
    let text = composer(&h);
    assert!(text.starts_with("/compact\n\n/task:"), "{text:?}");
    assert!(text.contains("Subagent 3 task: "), "{text:?}");
    assert!(fake.body("/api/skill/activated").is_some());
}

#[test]
fn shell_256_257_provider_entries_open_their_screen() {
    let mut h = harness(&Fake::default());
    run(&mut h, "Choose model");
    assert!(h.query_by_label_contains("Search models").is_some());
    press(&mut h, Key::Escape);
    run(&mut h, "Connect a provider");
    assert!(h.query_by_label_contains("Search models").is_none());
}

#[test]
fn shell_264_new_session_asks_the_engine() {
    let fake = Fake::default();
    let mut h = harness(&fake);
    run(&mut h, "New session");
    assert!(
        fake.count("/api/newSession")
            + fake.count("/api/session/busy")
            + fake.count("/api/chat/status")
            > 0
    );
}

#[test]
fn shell_267_refresh_reads_the_dashboards_now() {
    let fake = Fake::default();
    let mut h = harness(&fake);
    let before = fake.count("/api/security");
    run(&mut h, "Refresh dashboards");
    h.run_steps(2);
    assert!(fake.count("/api/security") > before);
}

#[test]
fn shell_255_places_on_hold_are_not_listed() {
    let mut h = harness(&Fake::default());
    for name in [
        "Creator Studio",
        "Visualize",
        "Knowledge World",
        "Fleet Orbit",
        "Design editor",
        "Mascot",
        "Tour",
    ] {
        // The window has buttons of its own with some of these names.
        let before = h.query_all_by_role_and_label(Role::Button, name).count();
        search(&mut h, name);
        let now = h.query_all_by_role_and_label(Role::Button, name).count();
        assert_eq!(now, before, "{name}");
        press(&mut h, Key::Escape);
    }
}
