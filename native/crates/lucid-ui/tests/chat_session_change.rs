// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What happens to a prompt the message box, its queue or its chooser holds while the session changes, a
//! command is named or text comes back; and which row Enter runs in search and in the "/" popup.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use egui::accesskit::{Role, Toggled};
use egui::{Event, Key, Modifiers, PointerButton, Vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use lucid_api::ChatEvent;
use lucid_ui::areas::chat::ChatArea;
use lucid_ui::areas::{
    Area, AreaCtx, Engine, EngineCall, EngineError, EngineReply, EngineStream, MemPrefs, Requests,
    ShellEvent, StreamCall, StreamSink, UiPrefs,
};
use lucid_ui::shell::Shell;
use serde_json::{Value, json};

const QUEUE: &str = "Queue for next turn";
const SEARCH: &str = "Search views, settings, sessions, agents and commands";

/// An engine whose turns, session loads and chosen routes answer when the test says so.
#[derive(Default, Clone, Debug)]
struct Eng(Arc<World>);

#[derive(Default)]
struct World {
    routes: Mutex<HashMap<String, String>>,
    hold: Mutex<Vec<String>>,
    held: Mutex<Vec<(String, EngineReply)>>,
    calls: Mutex<Vec<(String, String)>>,
    sends: Mutex<Vec<String>>,
    turns: Mutex<Vec<StreamSink>>,
    loads: Mutex<Vec<StreamSink>>,
}

impl std::fmt::Debug for World {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("World")
    }
}

fn ok(data: &Value) -> String {
    json!({ "ok": true, "data": data }).to_string()
}

fn command(name: &str, body: &str, mode: &str) -> Value {
    json!({"name": name, "description": "", "body": body, "mode": mode,
        "spec_version": 1, "created_at": 1, "updated_at": 1})
}

impl Eng {
    fn new() -> Self {
        let e = Self::default();
        for path in ["/api/commands", "/api/usercommand", "/api/skills"] {
            e.set(path, ok(&json!([])));
        }
        e
    }

    fn set(&self, path: &str, body: String) {
        let mut routes = self.0.routes.lock().expect("lock");
        routes.insert(path.to_owned(), body);
    }

    fn hold(&self, path: &str) {
        self.0.hold.lock().expect("lock").push(path.to_owned());
    }

    /// Answers every held call of `path` with `body`, and later ones at once.
    fn release(&self, path: &str, body: &str) {
        self.0.hold.lock().expect("lock").retain(|p| p != path);
        self.set(path, body.to_owned());
        let held = std::mem::take(&mut *self.0.held.lock().expect("lock"));
        let (now, later) = held.into_iter().partition(|(p, _)| p == path);
        *self.0.held.lock().expect("lock") = later;
        for (_, reply) in now {
            reply(Ok(body.to_owned()));
        }
    }

    fn count(&self, path: &str) -> usize {
        let calls = self.0.calls.lock().expect("lock");
        calls.iter().filter(|(p, _)| p == path).count()
    }

    fn sends(&self) -> Vec<String> {
        self.0.sends.lock().expect("lock").clone()
    }

    fn event(&self, v: Value) {
        let turns = self.0.turns.lock().expect("lock");
        turns.last().expect("a turn").push(ChatEvent::from_value(v));
    }

    fn done(&self) {
        self.event(json!({"type": "done", "text": "ok"}));
        let turns = self.0.turns.lock().expect("lock");
        turns.last().expect("a turn").finish(Ok(()));
    }
}

impl Engine for Eng {
    fn call(&self, c: EngineCall, reply: EngineReply) {
        let path = c.path.split('?').next().unwrap_or_default().to_owned();
        let body = c.body.unwrap_or_default();
        self.0
            .calls
            .lock()
            .expect("lock")
            .push((path.clone(), body));
        if self.0.hold.lock().expect("lock").contains(&path) {
            self.0.held.lock().expect("lock").push((path, reply));
            return;
        }
        let answer = self.0.routes.lock().expect("lock").get(&path).cloned();
        reply(answer.ok_or(EngineError::Failed("refused".into())));
    }

    fn is_running(&self) -> bool {
        true
    }

    fn stream(&self, call: StreamCall) -> EngineStream {
        let (stream, sink) = EngineStream::new();
        match call {
            StreamCall::Lines { .. } => self.0.loads.lock().expect("lock").push(sink),
            StreamCall::Send(p) => {
                self.0.sends.lock().expect("lock").push(p.text);
                self.0.turns.lock().expect("lock").push(sink);
            }
            _ => self.0.turns.lock().expect("lock").push(sink),
        }
        stream
    }
}

struct Direct {
    area: ChatArea,
    requests: Requests,
    engine: Eng,
    prefs: MemPrefs,
}

type Chat = Harness<'static, Direct>;

fn chat(e: &Eng) -> Chat {
    let state = Direct {
        area: ChatArea::default(),
        requests: Requests::default(),
        engine: e.clone(),
        prefs: MemPrefs::default(),
    };
    let mut h = Harness::builder()
        .with_size(Vec2::new(1100.0, 800.0))
        .with_step_dt(1.0 / 60.0)
        // Descriptions of bundled skills hold an arrow the test fonts lack.
        .allow_missing_glyphs()
        .build_ui_state(
            |ui, s: &mut Direct| {
                let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &s.requests, &s.engine)
                    .with_prefs(&s.prefs)
                    .with_time(ui.input(|i| i.time));
                s.area.composer_ui(ui, &ctx);
                s.area.ui(ui, &ctx);
            },
            state,
        );
    h.run_steps(4);
    h
}

fn window(e: &Eng) -> Harness<'static, Shell> {
    let shell = Shell::new(Box::new(e.clone()));
    let mut h = Harness::builder()
        .with_size(Vec2::new(1320.0, 860.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, s: &mut Shell| s.ui(ui), shell);
    h.run_steps(8);
    h
}

fn type_in<S>(h: &mut Harness<'static, S>, text: &str) {
    h.get_by_role(Role::MultilineTextInput).focus();
    h.run_steps(3);
    h.get_by_role(Role::MultilineTextInput).type_text(text);
    h.run_steps(3);
}

fn press<S>(h: &mut Harness<'static, S>, key: Key) {
    h.key_press(key);
    h.run_steps(4);
}

fn click<S>(h: &mut Harness<'static, S>, label: &str) {
    h.get_by_role_and_label(Role::Button, label).click();
    h.run_steps(5);
}

fn field<S>(h: &Harness<'static, S>) -> String {
    let field = h.get_by_role(Role::MultilineTextInput);
    field.value().unwrap_or_default()
}

/// Sends `text` and lets its turn begin.
fn start<S>(h: &mut Harness<'static, S>, e: &Eng, text: &str) {
    type_in(h, text);
    press(h, Key::Enter);
    e.event(json!({"type": "turn-snapshot", "snapshot":
        {"turnId": "t1", "running": true, "sessionId": "s1", "startedAt": 0, "pending": []}}));
    h.run_steps(3);
}

fn queue<S>(h: &mut Harness<'static, S>, text: &str) {
    type_in(h, text);
    press(h, Key::Enter);
    click(h, QUEUE);
}

fn raise(h: &mut Chat, event: &ShellEvent) {
    let s = h.state_mut();
    let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &s.requests, &s.engine)
        .with_prefs(&s.prefs);
    Area::on_event(&mut s.area, event, &ctx);
    h.run_steps(3);
}

fn staged(h: &Chat) -> Vec<&str> {
    let staged = h.state().area.staged();
    staged.iter().map(|q| q.text.as_str()).collect()
}

fn toasts(h: &Chat) -> Vec<String> {
    let toasts = h.state().requests.take_toasts();
    toasts.into_iter().map(|t| t.title).collect()
}

#[test]
fn a_queued_prompt_waits_while_the_session_changes() {
    let e = Eng::new();
    let mut h = chat(&e);
    start(&mut h, &e, "go");
    queue(&mut h, "for session one");
    raise(&mut h, &ShellEvent::SessionSwitching);
    e.done();
    h.run_steps(4);
    assert_eq!(e.sends(), ["go"], "the end of the turn sends nothing");
    toasts(&h);
    click(&mut h, "Send now");
    assert_eq!(e.sends(), ["go"], "neither does Send now");
    assert_eq!(toasts(&h), ["Not sent yet"]);
    assert_eq!(staged(&h), ["for session one"]);

    raise(&mut h, &ShellEvent::SessionKept);
    click(&mut h, "Send now");
    assert_eq!(e.sends(), ["go", "for session one"]);
}

#[test]
fn the_chooser_keeps_its_prompt_while_the_session_changes() {
    let e = Eng::new();
    let mut h = chat(&e);
    start(&mut h, &e, "go");
    type_in(&mut h, "second");
    press(&mut h, Key::Enter);
    raise(&mut h, &ShellEvent::SessionSwitching);
    toasts(&h);
    click(&mut h, "Push mid-turn");
    assert_eq!(e.count("/api/interject"), 0, "the turn is about to stop");
    assert_eq!(toasts(&h), ["Not sent yet"]);
    e.done();
    h.run_steps(4);
    click(&mut h, QUEUE);
    assert_eq!(e.sends(), ["go"]);
    raise(&mut h, &ShellEvent::SessionKept);
    click(&mut h, QUEUE);
    assert_eq!(e.sends(), ["go", "second"]);
}

#[test]
fn the_chooser_closes_when_another_session_opens() {
    let e = Eng::new();
    let mut h = chat(&e);
    start(&mut h, &e, "go");
    type_in(&mut h, "for session one");
    press(&mut h, Key::Enter);
    assert!(h.query_by_label(QUEUE).is_some());
    e.set("/api/session", ok(&json!({"messages": [], "total": 0})));
    raise(&mut h, &ShellEvent::SessionOpened { id: "s2".into() });
    h.run_steps(4);
    assert!(
        h.query_by_label(QUEUE).is_none(),
        "no choice about the last session's turn"
    );
    assert_eq!(field(&h).trim(), "for session one", "the text is kept");
    assert_eq!(e.sends(), ["go"]);
}

/// The rows of the "/" popup after `typed`, with `off` as the stored skill switches.
fn slash_rows(off: &str, typed: &str) -> Vec<String> {
    let skill = |name: &str| {
        json!({"name": name, "description": "", "root": "project", "trust": "trusted",
            "invocation": format!("/skill:{name}"), "enableable": true})
    };
    let e = Eng::new();
    e.set(
        "/api/skills",
        ok(&json!([skill("zed-kept"), skill("zed-off")])),
    );
    let mut h = chat(&e);
    h.state()
        .prefs
        .set("lucid.skill-enabled", off)
        .expect("kept");
    type_in(&mut h, typed);
    h.query_all_by_role(Role::ListBoxOption)
        .filter_map(|n| n.accesskit_node().label())
        .collect()
}

#[test]
fn the_slash_popup_leaves_out_skills_that_are_switched_off() {
    let has = |rows: &[String], label: &str| rows.iter().any(|r| r == label);
    let all = slash_rows("{}", "/skill:zed");
    assert!(has(&all, "/skill:zed-kept") && has(&all, "/skill:zed-off"));
    assert!(has(&slash_rows("{}", "/code"), "Code Review"));

    let off = r#"{"project:zed-off":false,"bundled:code-review":false}"#;
    let rows = slash_rows(off, "/skill:zed");
    assert!(has(&rows, "/skill:zed-kept"), "{rows:?}");
    assert!(!has(&rows, "/skill:zed-off"), "{rows:?}");
    let rows = slash_rows(off, "/code");
    assert!(!has(&rows, "Code Review"), "{rows:?}");
}

#[test]
fn a_push_refused_while_the_session_changes_is_queued() {
    let e = Eng::new();
    e.hold("/api/interject");
    let mut h = chat(&e);
    start(&mut h, &e, "go");
    type_in(&mut h, "note");
    press(&mut h, Key::Enter);
    click(&mut h, "Push mid-turn");
    raise(&mut h, &ShellEvent::SessionSwitching);
    e.done();
    h.run_steps(4);
    let idle = json!({"ok": false, "code": "idle", "error": "the turn had already ended"});
    e.release("/api/interject", &idle.to_string());
    h.run_steps(4);
    assert_eq!(e.sends(), ["go"]);
    assert_eq!(staged(&h), ["note"]);
}

/// The whole window: a queued prompt, another session, "Stop it and switch".
#[test]
fn a_queued_prompt_stays_queued_through_stop_and_switch() {
    let e = Eng::new();
    e.set(
        "/api/sessions",
        ok(&json!({"sessions": [
            {"id": "s1", "title": "First work", "model": "m", "updatedAt": 2, "turns": 3},
            {"id": "s2", "title": "Second work", "model": "m", "updatedAt": 1, "turns": 3}]})),
    );
    e.set(
        "/api/session/busy",
        ok(&json!({"busy": "a turn is running", "sessionId": "s1"})),
    );
    e.set("/api/fleet/status", ok(&json!({"lanes": []})));
    e.set(
        "/api/session",
        ok(&json!({"messages": [{"role": "assistant", "text": "Answer of s2"}], "total": 1})),
    );
    e.set("/api/chat/status", ok(&json!({"running": false})));
    let mut h = window(&e);
    start(&mut h, &e, "go");
    queue(&mut h, "meant for session one");
    h.get_by_label("Session: Second work").click();
    h.run_steps(10);
    h.query_all_by_role(Role::Button)
        .find(|n| {
            let label = n.accesskit_node().label();
            label.is_some_and(|l| l.starts_with("Stop") && l.len() > 4)
        })
        .expect("stop and switch")
        .click();
    h.run_steps(10);
    e.done();
    h.run_steps(10);
    let load = e.0.loads.lock().expect("lock").pop().expect("a load");
    load.line(r#"{"ok":true}"#.into());
    load.finish(Ok(()));
    h.run_steps(20);
    assert_eq!(e.sends(), ["go"]);
    assert_eq!(h.query_all_by_label("Remove staged prompt").count(), 1);
}

#[test]
fn a_double_click_removes_one_queued_prompt() {
    let e = Eng::new();
    // The whole window: there the queue grows upward from the message box.
    let mut h = window(&e);
    start(&mut h, &e, "go");
    queue(&mut h, "alpha");
    queue(&mut h, "gamma");
    let x = h.query_all_by_label("Remove staged prompt").last();
    let pos = x.expect("a queued prompt").rect().center();
    for pressed in [true, false, true, false] {
        h.hover_at(pos);
        h.step();
        h.event(Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        // A frame each to lay the queue out again.
        h.run_steps(2);
    }
    h.run_steps(4);
    assert_eq!(h.query_all_by_label("Remove staged prompt").count(), 1);
}

#[test]
fn a_command_is_named_by_its_whole_word() {
    let e = Eng::new();
    let saved = [
        command("pr", "Open a PR now: $ARGS", "send"),
        command("pr-review", "Only review PR $1.", "send"),
        command("terse", "Be terse", "skill"),
    ];
    e.set("/api/usercommand", ok(&json!(saved)));
    let mut h = chat(&e);
    type_in(&mut h, "/pr-review 42");
    press(&mut h, Key::Enter);
    assert_eq!(e.sends(), ["Only review PR 42."]);

    let mut h = chat(&e);
    type_in(&mut h, "/terse-mode fix the bug");
    press(&mut h, Key::Enter);
    assert_eq!(e.sends()[1..], ["/terse-mode fix the bug"]);
    assert_eq!(e.count("/api/skill"), 0);
}

#[test]
fn a_prompt_handed_back_goes_ahead_of_newer_text() {
    let e = Eng::new();
    e.hold("/api/usercommand");
    for prompt in ["/goal ship it", "clean /tmp please"] {
        let mut h = chat(&e);
        start(&mut h, &e, "go");
        type_in(&mut h, prompt);
        press(&mut h, Key::Enter);
        type_in(&mut h, "my next long thought");
        e.done();
        h.run_steps(4);
        click(&mut h, QUEUE);
        assert_eq!(field(&h), format!("{prompt}\nmy next long thought"));
    }
}

/// The highlighted row of search.
fn highlighted(h: &Harness<'static, Shell>) -> Vec<String> {
    h.query_all_by_role(Role::Button)
        .filter(|n| n.accesskit_node().toggled() == Some(Toggled::True))
        .filter_map(|n| n.accesskit_node().label())
        // The rail marks the open area the same way.
        .filter(|l| l != "Conversation")
        .collect()
}

fn search(h: &mut Harness<'static, Shell>) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run_steps(4);
}

#[test]
fn search_keeps_the_highlighted_row_when_a_list_lands() {
    let e = Eng::new();
    e.hold("/api/commands");
    let mut h = window(&e);
    search(&mut h);
    h.get_by_role_and_label(Role::TextInput, SEARCH)
        .type_text("co");
    h.run_steps(4);
    for _ in 0..3 {
        press(&mut h, Key::ArrowDown);
    }
    let before = highlighted(&h);
    assert_eq!(before.len(), 1);
    let names = json!([{"name": "compact"}, {"name": "copy"}, {"name": "cost"}]);
    e.release("/api/commands", &ok(&names));
    h.run_steps(4);
    assert!(h.query_by_label("/copy").is_some(), "the list landed");
    assert_eq!(highlighted(&h), before);
}

#[test]
fn search_highlights_the_row_with_the_focus() {
    let e = Eng::new();
    let mut h = window(&e);
    search(&mut h);
    let focused = |h: &Harness<'static, Shell>| {
        #[expect(
            clippy::redundant_closure_for_method_calls,
            reason = "the method itself is not general enough over the node's lifetime"
        )]
        let node = h.query_all_by(|n| n.is_focused()).next();
        node.and_then(|n| n.accesskit_node().label())
    };
    for _ in 0..4 {
        press(&mut h, Key::Tab);
    }
    let ring = focused(&h).expect("a row");
    assert_eq!(highlighted(&h), [ring]);
    // An arrow moves the highlight on, and the ring does not stay behind.
    press(&mut h, Key::ArrowDown);
    assert_eq!(focused(&h).as_deref(), Some(SEARCH));
}

#[test]
fn the_slash_popup_keeps_its_marked_row_when_a_list_lands() {
    let e = Eng::new();
    e.hold("/api/usercommand");
    e.set(
        "/api/commands",
        ok(&json!([{"name": "zeta"}, {"name": "zulu"}])),
    );
    let mut h = chat(&e);
    type_in(&mut h, "/z");
    press(&mut h, Key::ArrowDown);
    let saved = [command("zap", "x", "send"), command("zip", "x", "send")];
    e.release("/api/usercommand", &ok(&json!(saved)));
    h.run_steps(4);
    press(&mut h, Key::Tab);
    assert_eq!(field(&h).trim(), "/zulu");
}

#[test]
fn queued_prompts_wait_for_send_now_in_another_session() {
    let e = Eng::new();
    let mut h = chat(&e);
    start(&mut h, &e, "go");
    queue(&mut h, "for session one");
    e.set("/api/session", ok(&json!({"messages": [], "total": 0})));
    raise(&mut h, &ShellEvent::SessionOpened { id: "s2".into() });
    h.run_steps(4);
    start(&mut h, &e, "hello");
    e.done();
    h.run_steps(4);
    assert_eq!(
        e.sends(),
        ["go", "hello"],
        "the end of a turn sends nothing"
    );
    assert_eq!(staged(&h), ["for session one"]);

    // What is queued here still goes out by itself.
    start(&mut h, &e, "again");
    queue(&mut h, "for session two");
    e.done();
    h.run_steps(4);
    assert_eq!(e.sends()[2..], ["again", "for session two"]);
    e.done();
    h.run_steps(4);
    click(&mut h, "Send now");
    assert_eq!(e.sends()[4..], ["for session one"]);
}

#[test]
fn a_push_refused_after_the_session_changed_is_queued() {
    let e = Eng::new();
    e.hold("/api/interject");
    let mut h = chat(&e);
    start(&mut h, &e, "go");
    type_in(&mut h, "note");
    press(&mut h, Key::Enter);
    click(&mut h, "Push mid-turn");
    e.set("/api/session", ok(&json!({"messages": [], "total": 0})));
    raise(&mut h, &ShellEvent::SessionOpened { id: "s2".into() });
    h.run_steps(4);
    let idle = json!({"ok": false, "code": "idle", "error": "the turn had already ended"});
    e.release("/api/interject", &idle.to_string());
    h.run_steps(4);
    assert_eq!(e.sends(), ["go"]);
    assert_eq!(staged(&h), ["note"]);
}
