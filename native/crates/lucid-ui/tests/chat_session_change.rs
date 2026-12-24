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

fn focus<S>(h: &Harness<'static, S>) -> Option<Role> {
    #[expect(
        clippy::redundant_closure_for_method_calls,
        reason = "the method itself is not general enough over the node's lifetime"
    )]
    let node = h.query_all_by(|n| n.is_focused()).next();
    node.map(|n| n.accesskit_node().role())
}

#[test]
fn a_prompt_that_waits_for_its_skill_stays_in_the_session_it_was_sent_in() {
    let e = Eng::new();
    e.set(
        "/api/usercommand",
        ok(&json!([command("terse", "Be terse", "skill")])),
    );
    e.hold("/api/skill");
    let mut h = chat(&e);
    type_in(&mut h, "look /terse at it");
    press(&mut h, Key::Enter);
    press(&mut h, Key::Enter);
    assert_eq!(e.count("/api/skill"), 1);
    e.set("/api/session", ok(&json!({"messages": [], "total": 0})));
    raise(&mut h, &ShellEvent::SessionOpened { id: "s2".into() });
    e.release("/api/skill", &ok(&json!({"active": "terse"})));
    h.run_steps(8);
    assert_eq!(e.sends(), [""; 0], "the wait ended with the session");
    assert_eq!(field(&h), "look /terse at it", "the text is kept");
    // A press sends it.
    press(&mut h, Key::Enter);
    h.run_steps(4);
    assert_eq!(e.sends().len(), 1);
}

#[test]
fn a_prompt_goes_once_the_engine_has_its_skill() {
    let e = Eng::new();
    e.set(
        "/api/usercommand",
        ok(&json!([command("terse", "Be terse", "skill")])),
    );
    e.hold("/api/skill");
    let mut h = chat(&e);
    type_in(&mut h, "look /terse at it");
    press(&mut h, Key::Enter);
    press(&mut h, Key::Enter);
    assert_eq!(e.sends(), [""; 0]);
    assert_eq!(field(&h), "look /terse at it");
    assert_eq!(e.count("/api/skill"), 1);
    e.release("/api/skill", &ok(&json!({"active": "terse"})));
    h.run_steps(4);
    assert_eq!(e.sends().len(), 1);
    assert_eq!(field(&h), "");
    assert_eq!(e.count("/api/skill"), 1);

    // Refused, it stays in the field.
    e.done();
    h.run_steps(4);
    e.set("/api/skill", json!({"ok": false}).to_string());
    type_in(&mut h, "and /terse here");
    press(&mut h, Key::Enter);
    h.run_steps(4);
    assert_eq!(e.sends().len(), 1);
    assert_eq!(field(&h), "and /terse here");
}

#[test]
fn a_prompt_typed_while_a_skill_turns_on_waits_for_it() {
    let e = Eng::new();
    e.hold("/api/skill");
    let mut h = chat(&e);
    type_in(&mut h, "/code-rev");
    press(&mut h, Key::Enter);
    type_in(&mut h, "do it");
    press(&mut h, Key::Enter);
    assert_eq!(e.sends(), [""; 0]);
    e.release("/api/skill", &ok(&json!({"active": "code-review"})));
    h.run_steps(4);
    assert_eq!(e.sends(), ["do it"]);
}

#[test]
fn a_pasted_command_goes_once_the_saved_ones_are_read() {
    let e = Eng::new();
    e.hold("/api/usercommand");
    let mut h = chat(&e);
    h.get_by_role(Role::MultilineTextInput).focus();
    h.run_steps(3);
    h.event(Event::Paste("please look in /tmp for the log".into()));
    h.run_steps(1);
    press(&mut h, Key::Enter);
    e.release("/api/usercommand", &ok(&json!([])));
    h.run_steps(4);
    assert_eq!(e.sends(), ["please look in /tmp for the log"]);
    assert_eq!(field(&h), "");
}

#[test]
fn text_after_a_skill_command_stays_in_the_field() {
    let e = Eng::new();
    e.set(
        "/api/usercommand",
        ok(&json!([command("terse", "Be terse", "skill")])),
    );
    let mut h = chat(&e);
    type_in(&mut h, "/terse fix the bug");
    press(&mut h, Key::Enter);
    assert_eq!(e.sends(), [""; 0]);
    assert_eq!(field(&h), "fix the bug");
}

#[test]
fn a_command_from_search_goes_in_front_of_the_draft() {
    let e = Eng::new();
    e.set("/api/commands", ok(&json!([{"name": "compact"}])));
    let mut h = window(&e);
    type_in(&mut h, "a long draft");
    search(&mut h);
    h.get_by_role_and_label(Role::TextInput, SEARCH)
        .type_text("/compact");
    h.run_steps(4);
    press(&mut h, Key::Enter);
    h.run_steps(4);
    assert_eq!(field(&h), "/compact a long draft");
}

#[test]
fn the_message_box_gets_the_focus_back() {
    let e = Eng::new();
    let mut h = window(&e);
    start(&mut h, &e, "go");
    type_in(&mut h, "second");
    press(&mut h, Key::Enter);
    h.get_by_role_and_label(Role::Button, QUEUE).focus();
    h.run_steps(2);
    press(&mut h, Key::Enter);
    assert_eq!(
        focus(&h),
        Some(Role::MultilineTextInput),
        "after the choice"
    );

    search(&mut h);
    h.get_by_role_and_label(Role::TextInput, SEARCH)
        .type_text("Zoom in");
    h.run_steps(4);
    press(&mut h, Key::Enter);
    assert_eq!(
        focus(&h),
        Some(Role::MultilineTextInput),
        "after a row of search"
    );
}

#[test]
fn queued_prompts_and_the_message_box_have_names() {
    let e = Eng::new();
    let mut h = chat(&e);
    start(&mut h, &e, "go");
    queue(&mut h, "first one");
    queue(&mut h, "second one");
    for text in ["first one", "second one"] {
        let name = format!("Queued prompt: {text}");
        let pill = h.get_by_role_and_label(Role::Group, &name);
        assert_eq!(pill.query_all_by_label("Update").count(), 1);
    }
    h.get_by_role_and_label(Role::MultilineTextInput, "Message the agent");
}

#[test]
fn a_long_queue_leaves_stop_and_the_message_box_in_the_window() {
    let e = Eng::new();
    let size = Vec2::new(870.0, 556.0) / 1.5;
    let mut h = Harness::builder()
        .with_size(size)
        .with_pixels_per_point(1.5)
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(
            |ui, s: &mut Shell| s.ui(ui),
            Shell::new(Box::new(e.clone())),
        );
    h.run_steps(8);
    start(&mut h, &e, "go");
    for i in 0..8 {
        type_in(
            &mut h,
            &format!("queued prompt number {i} that goes on and on"),
        );
        press(&mut h, Key::Enter);
        click(&mut h, QUEUE);
    }
    let window = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
    let stop = h.get_by_role_and_label(Role::Button, "Stop").rect();
    let field = h.get_by_role(Role::MultilineTextInput).rect();
    assert!(window.contains_rect(stop), "{stop:?}");
    assert!(window.contains_rect(field), "{field:?}");
    // The last one is reached by scrolling.
    assert_eq!(h.query_all_by_label("Remove staged prompt").count(), 8);
}
