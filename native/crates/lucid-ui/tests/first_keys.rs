// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the user types in the first moments of the window, with an engine that comes up late and
//! answers late: nothing typed is lost, Enter sends once, and nothing typed before there was a
//! message box to look at is sent. And what the window reads by itself while the user is elsewhere:
//! a field of an area, another area, another window.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::fmt;
use std::rc::Rc;

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use lucid_ui::areas::chat::ChatArea;
use lucid_ui::areas::{
    Area, AreaCtx, AreaId, Engine, EngineCall, EngineError, EngineReply, EngineStream, Requests,
    ShellEvent, StreamCall, StreamSink,
};
use lucid_ui::shell::{Nav, Shell};
use serde_json::{Value, json};

const TEXT: &str = "Please read the notes and tell me what changed since last week.";

#[derive(Default)]
struct State {
    up: Cell<bool>,
    waiting: RefCell<VecDeque<(usize, String, EngineReply)>>,
    frame: Cell<usize>,
    /// Frames until a reply.
    slow: Cell<usize>,
    sent: RefCell<Vec<String>>,
    sinks: RefCell<Vec<StreamSink>>,
    /// The requests for another session that are not answered yet.
    switches: RefCell<Vec<StreamSink>>,
    upgraded: Cell<bool>,
    /// A first start: no role chosen yet.
    fresh: Cell<bool>,
    /// A secret request is pending.
    secret: Cell<bool>,
    /// The status of the one Fleet agent; `None` lists none.
    lane: Cell<Option<&'static str>>,
    /// Every path asked for.
    asked: RefCell<Vec<String>>,
}

/// An engine that is up from some frame on and answers some frames after it was asked.
#[derive(Default, Clone)]
struct Late(Rc<State>);

impl fmt::Debug for Late {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Late")
    }
}

impl Engine for Late {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        if !self.is_running() {
            return reply(Err(EngineError::NotStarted));
        }
        let path = call.path.split('?').next().unwrap_or_default();
        self.0.asked.borrow_mut().push(path.to_owned());
        let at = self.0.frame.get() + self.0.slow.get();
        self.0
            .waiting
            .borrow_mut()
            .push_back((at, call.path, reply));
    }

    fn is_running(&self) -> bool {
        self.0.up.get()
    }

    fn stream(&self, call: StreamCall) -> EngineStream {
        let (stream, sink) = EngineStream::new();
        if !self.is_running() {
            sink.finish(Err(EngineError::NotStarted));
        } else if let StreamCall::Send(p) = call {
            self.0.sent.borrow_mut().push(format!("{p:?}"));
            self.0.sinks.borrow_mut().push(sink);
        } else {
            self.0.switches.borrow_mut().push(sink);
        }
        stream
    }
}

impl Late {
    fn next_frame(&self) {
        self.0.frame.set(self.0.frame.get() + 1);
        loop {
            let due = {
                let mut w = self.0.waiting.borrow_mut();
                let i = w.iter().position(|(at, ..)| *at <= self.0.frame.get());
                i.and_then(|i| w.remove(i))
            };
            let Some((_, path, reply)) = due else { return };
            let seen = if self.0.upgraded.get() {
                "1.0.0"
            } else {
                "2.8.2-beta.4"
            };
            let data = match path.split('?').next().unwrap_or_default() {
                "/api/build-info" => json!({ "version": "2.8.2-beta.4" }),
                "/api/settings" if self.0.fresh.get() => json!({ "role": null }),
                "/api/settings" => json!({ "whatsNewSeen": seen, "role": "developer" }),
                "/api/managed" => json!({ "managed": false, "asksageOnly": false }),
                "/api/asksage" => json!({ "configured": false, "only": false }),
                "/api/local-providers" => json!([]),
                "/api/secret/pending" if self.0.secret.get() => json!({ "requests": [{
                    "id": "req-1", "requester": "Main agent", "name": "OpenAI API key",
                    "kind": "apikey", "purpose": "A job.", "envName": "OPENAI_API_KEY",
                    "workspace": "w", "ref": "ws:a1b2:OPENAI_API_KEY", "replaces": false,
                    "replacesLabel": null, "createdAt": 1_797_000_000_000_u64,
                    "expiresAt": 4_000_000_000_000_u64
                }] }),
                "/api/secret/pending" => json!({ "requests": [] }),
                "/api/fleet/status" => {
                    let mut v: Value = serde_json::from_str(include_str!(
                        "../../../fixtures/lucid-ui/fleet/status_empty.json"
                    ))
                    .expect("json");
                    if let Some(status) = self.0.lane.get() {
                        v["data"]["lanes"] = json!([{
                            "id": "l1", "name": "helper", "cwd": "/w", "model": "p/one",
                            "status": status, "turns": 0, "respawns": 0, "queued": [],
                            "promoted": false, "lastActivityAt": 1_766_300_500_000_u64,
                        }]);
                    }
                    reply(Ok(v.to_string()));
                    continue;
                }
                "/api/auth" | "/api/memory" | "/api/security" => json!({}),
                "/api/config" => json!([{ "id": "model", "currentValue": "p/one",
                    "options": [{ "value": "p/one", "name": "One" }] }]),
                "/api/workspace" => json!({ "current": "/w", "name": "w", "isGit": true }),
                "/api/session/busy" => json!({ "sessionId": "s1", "busy": false }),
                "/api/sessions" => json!({ "sessions": [], "groups": [] }),
                "/api/recovery/state" => json!({ "previous": null, "incidents": [] }),
                "/api/attachments/policy" => json!({ "enabled": true }),
                _ => {
                    reply(Ok(r#"{"ok":false}"#.to_owned()));
                    continue;
                }
            };
            reply(Ok(json!({ "ok": true, "data": data }).to_string()));
        }
    }
}

fn window(engine: &Late) -> Harness<'static, Shell> {
    let engine: Box<dyn Engine> = Box::new(engine.clone());
    Harness::builder()
        .with_size(vec2(1320.0, 860.0))
        .with_step_dt(0.05)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), Shell::new(engine))
}

/// One key, as a window system sends it.
fn key(h: &Harness<'_, Shell>, key: Key, text: Option<char>) {
    for pressed in [true, false] {
        h.event(Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        });
        if let Some(c) = text.filter(|_| pressed) {
            h.event(Event::Text(c.to_string()));
        }
    }
}

fn step(h: &mut Harness<'_, Shell>, engine: &Late) {
    engine.next_frame();
    h.step();
}

/// A key in every frame.
fn type_in(h: &mut Harness<'_, Shell>, engine: &Late, text: &str) {
    for c in text.chars() {
        key(h, Key::A, Some(c));
        step(h, engine);
    }
}

/// A click into the message box.
fn click(h: &mut Harness<'_, Shell>, engine: &Late) {
    let at = h.get_by_role(Role::MultilineTextInput).rect().center();
    h.event(Event::PointerMoved(at));
    for pressed in [true, false] {
        h.event(Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        step(h, engine);
    }
}

fn message_box(h: &Harness<'_, Shell>) -> String {
    h.get_by_role(Role::MultilineTextInput)
        .accesskit_node()
        .value()
        .unwrap_or_default()
}

fn sent_once(engine: &Late, how: &str) {
    let sent = engine.0.sent.borrow();
    assert_eq!(sent.len(), 1, "{how}: {sent:?}");
    assert!(sent[0].contains(TEXT), "{how}: {sent:?}");
}

#[test]
fn keys_from_the_first_frame_on_reach_the_message_box() {
    for slow in [0, 7] {
        for up_at in [0, 20] {
            let how = format!("up at {up_at}, answers after {slow}");
            let engine = Late::default();
            engine.0.slow.set(slow);
            engine.0.up.set(up_at == 0);
            let mut h = window(&engine);
            for (n, c) in TEXT.chars().enumerate() {
                engine.0.up.set(n >= up_at);
                key(&h, Key::A, Some(c));
                step(&mut h, &engine);
            }
            assert_eq!(message_box(&h), TEXT, "{how}");
            key(&h, Key::Enter, None);
            for _ in 0..40 {
                step(&mut h, &engine);
            }
            sent_once(&engine, &how);
            assert_eq!(message_box(&h), "", "{how}");
        }
    }
}

#[test]
fn enter_before_the_engine_is_up_sends_once_when_it_is() {
    let engine = Late::default();
    engine.0.slow.set(3);
    let mut h = window(&engine);
    type_in(&mut h, &engine, TEXT);
    key(&h, Key::Enter, None);
    for _ in 0..20 {
        step(&mut h, &engine);
    }
    assert!(engine.0.sent.borrow().is_empty());
    h.get_by_label_contains(TEXT);
    // What is typed after it stays in the box.
    type_in(&mut h, &engine, "and then");
    engine.0.up.set(true);
    for _ in 0..60 {
        step(&mut h, &engine);
    }
    sent_once(&engine, "late");
    assert_eq!(message_box(&h), "and then");
}

#[test]
fn whats_new_does_not_open_over_a_message_being_typed() {
    let engine = Late::default();
    engine.0.up.set(true);
    engine.0.upgraded.set(true);
    let mut h = window(&engine);
    step(&mut h, &engine);
    click(&mut h, &engine);
    // Longer than the wait before the popup.
    let long = TEXT.repeat(3);
    type_in(&mut h, &engine, &long);
    assert_eq!(message_box(&h), long);
    assert!(h.query_by_label_contains("What's new in LUCID").is_none());
    for _ in 0..200 {
        step(&mut h, &engine);
    }
    h.get_by_label_contains("What's new in LUCID");
    type_in(&mut h, &engine, "??");
    key(&h, Key::Escape, None);
    for _ in 0..5 {
        step(&mut h, &engine);
    }
    type_in(&mut h, &engine, "!");
    assert_eq!(message_box(&h), format!("{long}??!"));
}

fn enter(modifiers: Modifiers) -> Event {
    Event::Key {
        key: Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}

fn text(t: &str) -> Vec<Event> {
    t.chars().map(|c| Event::Text(c.to_string())).collect()
}

/// The window over what was typed while the splash showed.
fn after_splash(engine: &Late, typed: Vec<Event>) -> Harness<'static, Shell> {
    let mut shell = Shell::new(Box::new(engine.clone()));
    shell.type_ahead(typed);
    Harness::builder()
        .with_size(vec2(1320.0, 860.0))
        .with_step_dt(0.05)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell)
}

fn steps(h: &mut Harness<'_, Shell>, engine: &Late, n: usize) {
    for _ in 0..n {
        step(h, engine);
    }
}

fn nothing_sent(engine: &Late, how: &str) {
    let sent = engine.0.sent.borrow();
    assert!(sent.is_empty(), "{how}: {sent:?}");
}

#[test]
fn keys_typed_under_the_splash_are_in_the_box_and_not_sent() {
    let engine = Late::default();
    engine.0.up.set(true);
    let mut typed = text(TEXT);
    typed.push(enter(Modifiers::NONE));
    typed.extend(text("next"));
    let mut h = after_splash(&engine, typed);
    steps(&mut h, &engine, 40);
    nothing_sent(&engine, "splash");
    assert_eq!(message_box(&h), format!("{TEXT}next"));
    // The user reads it and sends it.
    key(&h, Key::Enter, None);
    steps(&mut h, &engine, 40);
    assert_eq!(engine.0.sent.borrow().len(), 1);
    assert_eq!(message_box(&h), "");
}

#[test]
fn a_line_break_typed_under_the_splash_does_not_send_later() {
    let engine = Late::default();
    engine.0.up.set(true);
    let mut typed = text("one");
    typed.push(enter(Modifiers::SHIFT));
    typed.extend(text("two"));
    let mut h = after_splash(&engine, typed);
    steps(&mut h, &engine, 40);
    nothing_sent(&engine, "Shift+Enter");
    assert_eq!(message_box(&h), "onetwo");
}

#[test]
fn what_was_typed_under_the_splash_waits_for_the_settings() {
    let engine = Late::default();
    engine.0.up.set(true);
    engine.0.slow.set(7);
    let mut h = after_splash(&engine, text(TEXT));
    steps(&mut h, &engine, 4);
    assert_eq!(message_box(&h), "", "nothing is known about the start yet");
    // What is typed meanwhile comes after it.
    type_in(&mut h, &engine, " ok");
    steps(&mut h, &engine, 30);
    assert_eq!(message_box(&h), format!("{TEXT} ok"));
    nothing_sent(&engine, "slow settings");
}

#[test]
fn a_click_into_the_box_brings_what_waits_also_without_the_settings() {
    let engine = Late::default();
    engine.0.up.set(true);
    // No answer in the time of this test.
    engine.0.slow.set(100_000);
    let mut h = after_splash(&engine, text("abc"));
    steps(&mut h, &engine, 20);
    assert_eq!(message_box(&h), "");
    click(&mut h, &engine);
    type_in(&mut h, &engine, "d");
    assert_eq!(message_box(&h), "abcd");
}

#[test]
fn the_first_start_question_comes_before_what_was_typed_under_the_splash() {
    let engine = Late::default();
    engine.0.up.set(true);
    engine.0.fresh.set(true);
    let mut typed = text("hunter2");
    typed.push(enter(Modifiers::NONE));
    let mut h = after_splash(&engine, typed);
    for _ in 0..60 {
        step(&mut h, &engine);
        nothing_sent(&engine, "first start");
    }
    assert!(
        h.query_all_by_label_contains("what's your role?")
            .next()
            .is_some()
    );
}

fn whats_new(engine: &Late) -> Harness<'static, Shell> {
    engine.0.up.set(true);
    engine.0.upgraded.set(true);
    let mut h = window(engine);
    steps(&mut h, engine, 200);
    h.get_by_label_contains("What's new in LUCID");
    h
}

#[test]
fn backspace_under_whats_new_takes_away_what_was_typed_there() {
    let engine = Late::default();
    let mut h = whats_new(&engine);
    type_in(&mut h, &engine, "ab");
    key(&h, Key::Backspace, None);
    step(&mut h, &engine);
    type_in(&mut h, &engine, "c");
    // Enter stays the popup's: it closes it and sends nothing.
    key(&h, Key::Enter, None);
    steps(&mut h, &engine, 8);
    assert!(h.query_by_label_contains("What's new in LUCID").is_none());
    assert_eq!(message_box(&h), "ac");
    nothing_sent(&engine, "Enter under What's new");
}

#[test]
fn ime_text_under_whats_new_reaches_the_box_as_without_it() {
    for open in [false, true] {
        let engine = Late::default();
        let mut h = if open {
            whats_new(&engine)
        } else {
            engine.0.up.set(true);
            let mut h = window(&engine);
            steps(&mut h, &engine, 30);
            h
        };
        h.event(Event::Ime(egui::ImeEvent::Preedit {
            text: "ni".into(),
            active_range_chars: None,
        }));
        step(&mut h, &engine);
        h.event(Event::Ime(egui::ImeEvent::Commit("NI".into())));
        step(&mut h, &engine);
        h.event(Event::Paste("PASTE".into()));
        step(&mut h, &engine);
        if open {
            key(&h, Key::Escape, None);
        }
        steps(&mut h, &engine, 8);
        assert_eq!(message_box(&h), "NIPASTE", "What's new open: {open}");
    }
}

#[test]
fn a_click_into_the_box_and_keys_while_answers_land() {
    for clicked_at in [1, 5] {
        for slow in [0, 9] {
            let how = format!("clicked at {clicked_at}, answers after {slow}");
            let engine = Late::default();
            engine.0.slow.set(slow);
            engine.0.up.set(true);
            let mut h = window(&engine);
            for _ in 0..clicked_at {
                step(&mut h, &engine);
            }
            click(&mut h, &engine);
            type_in(&mut h, &engine, TEXT);
            assert_eq!(message_box(&h), TEXT, "{how}");
            key(&h, Key::Enter, None);
            for _ in 0..40 {
                step(&mut h, &engine);
            }
            sent_once(&engine, &how);
        }
    }
}

fn click_at(h: &mut Harness<'_, Shell>, engine: &Late, at: egui::Pos2) {
    h.event(Event::PointerMoved(at));
    for pressed in [true, false] {
        h.event(Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        step(h, engine);
    }
}

fn search_field(h: &Harness<'_, Shell>) -> (egui::Pos2, String) {
    let n = h.get_by_role(Role::TextInput);
    (
        n.rect().center(),
        n.accesskit_node().value().unwrap_or_default(),
    )
}

#[test]
fn whats_new_does_not_open_over_a_field_of_an_area_being_used() {
    let engine = Late::default();
    engine.0.up.set(true);
    engine.0.upgraded.set(true);
    let mut h = window(&engine);
    steps(&mut h, &engine, 2);
    let (at, _) = search_field(&h);
    click_at(&mut h, &engine, at);
    h.event(Event::Paste("made-up".to_owned()));
    // The user pauses, far longer than the wait before the popup.
    steps(&mut h, &engine, 300);
    assert!(h.query_by_label_contains("What's new in LUCID").is_none());
    h.event(Event::Paste(" value".to_owned()));
    steps(&mut h, &engine, 4);
    assert_eq!(search_field(&h).1, "made-up value");
    assert_eq!(message_box(&h), "");
    // It comes once the user has left the field.
    click(&mut h, &engine);
    steps(&mut h, &engine, 300);
    h.get_by_label_contains("What's new in LUCID");
    assert_eq!(message_box(&h), "");
}

fn focused(h: &mut Harness<'_, Shell>, focused: Option<bool>) {
    let root = h.input().viewport_id;
    h.input_mut().viewports.entry(root).or_default().focused = focused;
}

/// The window in front of the others.
fn in_front(h: &mut Harness<'_, Shell>) {
    focused(h, Some(true));
}

/// The window behind another one.
fn behind(h: &mut Harness<'_, Shell>) {
    focused(h, Some(false));
}

fn asked(engine: &Late, path: &str) -> usize {
    engine
        .0
        .asked
        .borrow()
        .iter()
        .filter(|p| *p == path)
        .count()
}

#[test]
fn a_refresh_asked_for_while_a_read_is_out_follows_it() {
    let engine = Late::default();
    engine.0.up.set(true);
    let mut h = window(&engine);
    in_front(&mut h);
    steps(&mut h, &engine, 40);
    engine.0.slow.set(40);
    engine.0.asked.borrow_mut().clear();
    // Back in front reads at once; and once more while that read is still out.
    for _ in 0..2 {
        behind(&mut h);
        steps(&mut h, &engine, 2);
        in_front(&mut h);
        steps(&mut h, &engine, 2);
    }
    assert_eq!(asked(&engine, "/api/security"), 1, "one read at a time");
    steps(&mut h, &engine, 100);
    for path in ["/api/security", "/api/memory", "/api/config"] {
        assert_eq!(asked(&engine, path), 2, "{path}");
    }
}

#[test]
fn a_turn_that_ends_under_another_area_ends_the_fast_reads() {
    let engine = Late::default();
    engine.0.up.set(true);
    let mut h = window(&engine);
    in_front(&mut h);
    steps(&mut h, &engine, 30);
    click(&mut h, &engine);
    type_in(&mut h, &engine, "go");
    key(&h, Key::Enter, None);
    steps(&mut h, &engine, 5);
    assert_eq!(engine.0.sent.borrow().len(), 1);
    engine.0.asked.borrow_mut().clear();
    steps(&mut h, &engine, 600);
    let in_turn = asked(&engine, "/api/secret/pending");
    assert!(in_turn >= 9, "every 3 s while the agent can ask: {in_turn}");
    // Another area fills the window; the turn ends under it.
    h.state_mut().set_nav(Nav::default().open(AreaId::Viz));
    steps(&mut h, &engine, 5);
    let sink = engine.0.sinks.borrow_mut().pop().expect("a turn");
    sink.push(lucid_api::ChatEvent::Done {
        text: Some("done".to_owned()),
        model: None,
        usage_limit: None,
        provider_status: None,
    });
    sink.finish(Ok(()));
    steps(&mut h, &engine, 10);
    engine.0.asked.borrow_mut().clear();
    steps(&mut h, &engine, 600);
    let at_rest = asked(&engine, "/api/secret/pending");
    assert!(at_rest <= 3, "every 15 s at rest: {at_rest}");
}

#[test]
fn the_fleet_reads_the_lockdown_rules_again_after_a_gap_without_frames() {
    let engine = Late::default();
    engine.0.up.set(true);
    let mut shell = Shell::new(Box::new(engine.clone()));
    shell.set_nav(Nav::default().open(AreaId::Fleet));
    let mut h = Harness::builder()
        .with_size(vec2(1320.0, 860.0))
        .with_step_dt(0.05)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    in_front(&mut h);
    steps(&mut h, &engine, 60);
    assert!(asked(&engine, "/api/local-providers") >= 1, "read at first");
    engine.0.asked.borrow_mut().clear();
    steps(&mut h, &engine, 200);
    assert_eq!(
        asked(&engine, "/api/local-providers"),
        0,
        "not while it is drawn"
    );
    // No frame for ten minutes: the window was covered, or the computer slept.
    let now = h.ctx.input(|i| i.time);
    h.input_mut().time = Some(now + 600.0);
    step(&mut h, &engine);
    h.input_mut().time = None;
    steps(&mut h, &engine, 20);
    assert_eq!(asked(&engine, "/api/local-providers"), 1);
    // A window behind another one is drawn less often, and that is no gap.
    behind(&mut h);
    steps(&mut h, &engine, 20);
    engine.0.asked.borrow_mut().clear();
    for _ in 0..6 {
        let now = h.ctx.input(|i| i.time);
        h.input_mut().time = Some(now + 10.0);
        step(&mut h, &engine);
    }
    assert_eq!(asked(&engine, "/api/local-providers"), 0);
}

/// Longer than the slowest of the reads that take a field away.
const GONE: usize = 400;

/// The agent's request dialog comes up and takes the keys.
fn open_request(h: &mut Harness<'_, Shell>, engine: &Late) {
    engine.0.secret.set(true);
    steps(h, engine, GONE);
    h.get_by_label("A secret is needed");
}

#[test]
fn typing_goes_on_nowhere_after_a_dialog_closed_by_itself() {
    let engine = Late::default();
    engine.0.up.set(true);
    let mut h = window(&engine);
    steps(&mut h, &engine, 30);
    open_request(&mut h, &engine);
    type_in(&mut h, &engine, "first part ");
    engine.0.secret.set(false);
    steps(&mut h, &engine, GONE);
    assert!(h.query_by_label("A secret is needed").is_none(), "it ended");
    type_in(&mut h, &engine, "second part");
    h.event(Event::Paste("pasted".to_owned()));
    steps(&mut h, &engine, 2);
    key(&h, Key::Enter, None);
    steps(&mut h, &engine, 40);
    assert_eq!(message_box(&h), "");
    nothing_sent(&engine, "after the dialog");
    // With that Enter the user has left the field.
    type_in(&mut h, &engine, "next");
    assert_eq!(message_box(&h), "next");
}

#[test]
fn what_is_typed_for_a_dialog_above_whats_new_does_not_wait_for_the_box() {
    let engine = Late::default();
    let mut h = whats_new(&engine);
    open_request(&mut h, &engine);
    type_in(&mut h, &engine, "one");
    // The save is refused; the focus goes to the other way of giving the value.
    key(&h, Key::Enter, None);
    steps(&mut h, &engine, 10);
    type_in(&mut h, &engine, "again");
    engine.0.secret.set(false);
    steps(&mut h, &engine, GONE);
    key(&h, Key::Escape, None);
    steps(&mut h, &engine, 10);
    assert_eq!(message_box(&h), "");
    nothing_sent(&engine, "a dialog above What's new");
}

#[test]
fn what_is_typed_to_an_agent_that_stops_does_not_reach_main() {
    for after in [Some("stopped"), None] {
        let engine = Late::default();
        engine.0.up.set(true);
        engine.0.lane.set(Some("awaiting-input"));
        let mut shell = Shell::new(Box::new(engine.clone()));
        shell.set_nav(Nav::default().open(AreaId::Fleet));
        let mut h = Harness::builder()
            .with_size(vec2(1320.0, 860.0))
            .with_step_dt(0.05)
            .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
        steps(&mut h, &engine, 60);
        h.get_by_label("Prompt this agent").focus();
        step(&mut h, &engine);
        type_in(&mut h, &engine, "delete the ");
        engine.0.lane.set(after);
        steps(&mut h, &engine, GONE);
        type_in(&mut h, &engine, "build folder");
        key(&h, Key::Enter, None);
        steps(&mut h, &engine, 40);
        nothing_sent(&engine, "an agent that stopped");
        let boxed = h
            .get_all_by_role(Role::MultilineTextInput)
            .filter_map(|n| n.accesskit_node().value())
            .any(|v| v.contains("build folder"));
        assert!(!boxed, "{after:?}");
    }
}

/// A turn runs, HELD is queued and Stop holds it.
fn held_by_stop(engine: &Late) -> Harness<'static, Shell> {
    engine.0.up.set(true);
    let mut h = window(engine);
    steps(&mut h, engine, 30);
    click(&mut h, engine);
    type_in(&mut h, engine, "first");
    key(&h, Key::Enter, None);
    steps(&mut h, engine, 20);
    type_in(&mut h, engine, "HELD");
    key(&h, Key::Enter, None);
    steps(&mut h, engine, 5);
    h.get_by_label("Queue for next turn").click();
    steps(&mut h, engine, 20);
    h.get_by_label("Stop").click();
    steps(&mut h, engine, 5);
    let sink = engine.0.sinks.borrow_mut().pop().expect("a turn");
    sink.push(lucid_api::ChatEvent::Done {
        text: Some("done".to_owned()),
        model: None,
        usage_limit: None,
        provider_status: None,
    });
    sink.finish(Ok(()));
    steps(&mut h, engine, 20);
    assert_eq!(engine.0.sent.borrow().len(), 1, "HELD waits");
    engine.0.sent.borrow_mut().clear();
    h
}

#[test]
fn the_message_that_waited_for_the_engine_goes_and_not_one_that_stop_holds() {
    for removed in [false, true] {
        let engine = Late::default();
        let mut h = held_by_stop(&engine);
        engine.0.up.set(false);
        click(&mut h, &engine);
        type_in(&mut h, &engine, "NEW");
        key(&h, Key::Enter, None);
        steps(&mut h, &engine, 10);
        if removed {
            let last = h
                .get_all_by_label("Remove staged prompt")
                .last()
                .expect("the new message");
            last.click();
            steps(&mut h, &engine, 5);
        }
        engine.0.up.set(true);
        steps(&mut h, &engine, 60);
        let sent = engine.0.sent.borrow();
        if removed {
            assert!(sent.is_empty(), "{sent:?}");
        } else {
            assert_eq!(sent.len(), 1, "{sent:?}");
            assert!(sent[0].contains("NEW"), "{sent:?}");
        }
    }
}

#[test]
fn a_waiting_message_with_a_command_is_not_promised_to_go_out() {
    let engine = Late::default();
    let mut h = window(&engine);
    type_in(&mut h, &engine, "please /review the notes");
    key(&h, Key::Enter, None);
    steps(&mut h, &engine, 10);
    h.get_by_label_contains("it comes back into the box");
    assert!(h.query_by_label_contains("goes out as soon as").is_none());
}

fn shell_on(engine: &Late, open: Option<AreaId>) -> Harness<'static, Shell> {
    engine.0.up.set(true);
    let mut shell = Shell::new(Box::new(engine.clone()));
    if let Some(id) = open {
        shell.set_nav(Nav::default().open(id));
    }
    let mut h = Harness::builder()
        .with_size(vec2(1320.0, 860.0))
        .with_step_dt(0.05)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    steps(&mut h, engine, 30);
    h
}

/// The press and the release come in two frames, as from a hand.
fn click_label(h: &mut Harness<'_, Shell>, engine: &Late, label: &str) {
    let at = h.get_by_label(label).rect().center();
    click_at(h, engine, at);
    steps(h, engine, 3);
}

/// Types into the sessions search of the sidebar.
fn search_sessions(h: &mut Harness<'_, Shell>, engine: &Late) {
    click_label(h, engine, "Search sessions by title or by what was said");
    type_in(h, engine, "old");
}

fn shortcut(h: &mut Harness<'_, Shell>, engine: &Late) {
    let keys = lucid_ui::shell::SHORTCUTS[0].keys;
    h.key_press_modifiers(keys.modifiers, keys.logical_key);
    steps(h, engine, 5);
}

/// Every way out of a field gives the typing back to the message box.
#[test]
fn typing_reaches_the_box_after_each_way_out_of_a_field() {
    type Way = fn(&Late) -> Harness<'static, Shell>;
    let ways: [(&str, Way); 5] = [
        ("Cancel of a request", |engine| {
            let mut h = shell_on(engine, None);
            open_request(&mut h, engine);
            type_in(&mut h, engine, "x");
            click_label(&mut h, engine, "Cancel");
            h
        }),
        ("Close of Settings", |engine| {
            let mut h = shell_on(engine, Some(AreaId::Settings));
            click_label(&mut h, engine, "Search settings");
            type_in(&mut h, engine, "theme");
            click_label(&mut h, engine, "Close Settings");
            h
        }),
        ("a click beside the sidebar search", |engine| {
            let mut h = shell_on(engine, None);
            search_sessions(&mut h, engine);
            click_at(&mut h, engine, egui::pos2(700.0, 300.0));
            steps(&mut h, engine, 3);
            h
        }),
        ("the Ask Lucid shortcut", |engine| {
            let mut h = shell_on(engine, None);
            shortcut(&mut h, engine);
            let field = h.get_by_role_and_label(Role::MultilineTextInput, "Ask Lucid");
            let at = field.rect().center();
            click_at(&mut h, engine, at);
            type_in(&mut h, engine, "why");
            shortcut(&mut h, engine);
            h
        }),
        ("a screen reader's focus", |engine| {
            let mut h = shell_on(engine, None);
            search_sessions(&mut h, engine);
            h.get_by_role(Role::MultilineTextInput).focus();
            steps(&mut h, engine, 3);
            h
        }),
    ];
    let lost: Vec<&str> = ways
        .iter()
        .filter(|(_, way)| {
            let engine = Late::default();
            let mut h = way(&engine);
            type_in(&mut h, &engine, "after");
            let boxed = h
                .get_all_by_role(Role::MultilineTextInput)
                .filter_map(|n| n.accesskit_node().value())
                .any(|v| v == "after");
            !boxed
        })
        .map(|(how, _)| *how)
        .collect();
    assert!(lost.is_empty(), "{lost:?}");
}

/// The message box had the focus before the dialog came: it does not get it back by itself.
#[test]
fn the_box_gets_nothing_of_a_dialog_that_closed_over_it() {
    let engine = Late::default();
    let mut h = shell_on(&engine, None);
    click(&mut h, &engine);
    open_request(&mut h, &engine);
    type_in(&mut h, &engine, "first part ");
    engine.0.secret.set(false);
    steps(&mut h, &engine, GONE);
    type_in(&mut h, &engine, "second part");
    assert_eq!(message_box(&h), "");
}

struct Direct {
    area: ChatArea,
    requests: Requests,
    engine: Late,
}

/// The conversation alone, so that a test can raise what the window would.
fn conversation(engine: &Late) -> Harness<'static, Direct> {
    let state = Direct {
        area: ChatArea::default(),
        requests: Requests::default(),
        engine: engine.clone(),
    };
    let mut h = Harness::builder().with_step_dt(0.05).build_ui_state(
        |ui, s: &mut Direct| {
            let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &s.requests, &s.engine);
            s.area.composer_ui(ui, &ctx);
            s.area.ui(ui, &ctx);
        },
        state,
    );
    h.run_steps(3);
    h
}

fn send_direct(h: &mut Harness<'_, Direct>, engine: &Late, prompt: &str) {
    h.get_by_role(Role::MultilineTextInput).focus();
    engine.next_frame();
    h.step();
    h.get_by_role(Role::MultilineTextInput).type_text(prompt);
    engine.next_frame();
    h.step();
    h.key_press(Key::Enter);
    for _ in 0..5 {
        engine.next_frame();
        h.step();
    }
}

fn steps_direct(h: &mut Harness<'_, Direct>, engine: &Late, n: usize) {
    for _ in 0..n {
        engine.next_frame();
        h.step();
    }
}

#[test]
fn a_waiting_message_does_not_go_into_another_session() {
    for moved in [
        ShellEvent::SessionReset,
        ShellEvent::WorkspaceOpened("/other".into()),
    ] {
        let engine = Late::default();
        let mut h = conversation(&engine);
        send_direct(&mut h, &engine, "for the first session");
        let s = h.state_mut();
        let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &s.requests, &s.engine);
        s.area.on_event(&moved, &ctx);
        engine.0.up.set(true);
        steps_direct(&mut h, &engine, 40);
        nothing_sent(&engine, "another session");
        assert_eq!(h.state().area.staged().len(), 1, "{moved:?}");
    }
}

#[test]
fn the_second_waiting_message_goes_when_the_first_comes_back_into_the_box() {
    let engine = Late::default();
    let mut h = conversation(&engine);
    send_direct(&mut h, &engine, "please /review the notes");
    send_direct(&mut h, &engine, "and the second one");
    engine.0.up.set(true);
    steps_direct(&mut h, &engine, 60);
    let sent = engine.0.sent.borrow();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(sent[0].contains("and the second one"), "{sent:?}");
}

/// Settings closes by itself under the typing: the box, which had the focus before, does not get it back.
#[test]
fn what_is_typed_into_settings_that_closes_by_itself_does_not_reach_the_box() {
    let engine = Late::default();
    let mut h = shell_on(&engine, None);
    click_label(&mut h, &engine, "New session");
    click(&mut h, &engine);
    click_label(&mut h, &engine, "Settings");
    click_label(&mut h, &engine, "Search settings");
    type_in(&mut h, &engine, "first part ");
    let answer = engine.0.switches.borrow_mut().pop().expect("a request");
    answer.line(r#"{"ok":true}"#.to_owned());
    answer.finish(Ok(()));
    steps(&mut h, &engine, 10);
    assert!(h.query_by_label("Search settings").is_none(), "it closed");
    type_in(&mut h, &engine, "second part");
    key(&h, Key::Enter, None);
    steps(&mut h, &engine, 20);
    assert_eq!(message_box(&h), "");
    nothing_sent(&engine, "Settings closed by itself");
}
