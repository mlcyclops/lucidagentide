// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the user types in the first moments of the window, with an engine that comes up late and
//! answers late: nothing typed is lost, and Enter sends once.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::fmt;
use std::rc::Rc;

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use lucid_ui::areas::{
    Engine, EngineCall, EngineError, EngineReply, EngineStream, StreamCall, StreamSink,
};
use lucid_ui::shell::Shell;
use serde_json::json;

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
    upgraded: Cell<bool>,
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
                "/api/settings" => json!({ "whatsNewSeen": seen, "role": "developer" }),
                "/api/auth" => json!({}),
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

#[test]
fn keys_typed_under_the_splash_are_replayed() {
    let engine = Late::default();
    engine.0.up.set(true);
    let mut typed: Vec<Event> = TEXT.chars().map(|c| Event::Text(c.to_string())).collect();
    typed.push(Event::Key {
        key: Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    });
    typed.push(Event::Text("next".to_owned()));
    let mut shell = Shell::new(Box::new(engine.clone()));
    shell.type_ahead(typed);
    let mut h = Harness::builder()
        .with_size(vec2(1320.0, 860.0))
        .with_step_dt(0.05)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    for _ in 0..20 {
        step(&mut h, &engine);
    }
    sent_once(&engine, "splash");
    assert_eq!(message_box(&h), "next");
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
