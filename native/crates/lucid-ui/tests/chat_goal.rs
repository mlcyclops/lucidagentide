// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The goal loop inside the shell, against a fake engine: the form, the run in the thread, Stop,
//! the saved automations, and what a refused or unanswered call shows.

mod double_press;

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Mutex};

use egui::accesskit::Role;
use egui::{Key, Vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use lucid_ui::areas::chat::ChatArea;
use lucid_ui::areas::{
    Area, AreaCtx, Engine, EngineCall, EngineError, EngineReply, EngineStream, Requests,
    ShellEvent, StreamCall, StreamSink,
};
use lucid_ui::shell::Shell;
use serde_json::json;

const SIZE: Vec2 = Vec2::new(1320.0, 860.0);

/// Answers each path from `answers`; other paths fail. Keeps every call and every stream.
#[derive(Default, Clone)]
struct Fake {
    answers: Arc<Mutex<BTreeMap<String, String>>>,
    calls: Arc<Mutex<Vec<EngineCall>>>,
    streams: Arc<Mutex<Vec<(String, String, StreamSink)>>>,
    /// Paths whose replies wait in `held` until the test sends them.
    hold: Arc<Mutex<Vec<String>>>,
    held: Arc<Mutex<Vec<(String, EngineReply)>>>,
    /// Chat turns sent.
    sends: Arc<Mutex<usize>>,
    /// The turns the window attached to.
    attached: Arc<Mutex<Vec<StreamSink>>>,
    /// The engine is gone.
    down: Arc<std::sync::atomic::AtomicBool>,
}

impl fmt::Debug for Fake {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Fake")
    }
}

impl Fake {
    fn answer(self, path: &str, body: &str) -> Self {
        self.answers
            .lock()
            .expect("lock")
            .insert(path.to_owned(), body.to_owned());
        self
    }

    fn hold(self, path: &str) -> Self {
        self.hold.lock().expect("lock").push(path.to_owned());
        self
    }

    /// Sends the held replies.
    fn release(&self) {
        let held = std::mem::take(&mut *self.held.lock().expect("lock"));
        for (path, reply) in held {
            let body = self.answers.lock().expect("lock").get(&path).cloned();
            reply(body.ok_or(EngineError::NotStarted));
        }
    }

    fn count(&self, path: &str) -> usize {
        self.paths().iter().filter(|p| *p == path).count()
    }

    fn sends(&self) -> usize {
        *self.sends.lock().expect("lock")
    }

    fn paths(&self) -> Vec<String> {
        let calls = self.calls.lock().expect("lock");
        calls.iter().map(|c| c.path.clone()).collect()
    }

    fn body_of(&self, path: &str) -> serde_json::Value {
        let calls = self.calls.lock().expect("lock");
        let call = calls
            .iter()
            .rev()
            .find(|c| c.path == path && c.body.is_some())
            .unwrap_or_else(|| panic!("no call to {path}"));
        serde_json::from_str(call.body.as_deref().expect("a body")).expect("JSON")
    }

    fn stream_count(&self) -> usize {
        self.streams.lock().expect("lock").len()
    }

    fn stream_at(&self, n: usize) -> (String, serde_json::Value, StreamSink) {
        let (path, body, sink) = self.streams.lock().expect("lock")[n].clone();
        (path, serde_json::from_str(&body).expect("JSON"), sink)
    }
}

impl Engine for Fake {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        let path = call.path.clone();
        self.calls.lock().expect("lock").push(call);
        if self.hold.lock().expect("lock").contains(&path) {
            self.held.lock().expect("lock").push((path, reply));
            return;
        }
        let body = self.answers.lock().expect("lock").get(&path).cloned();
        // Unless a test says otherwise, the chat is in Agent: the goal form runs nothing without the mode.
        let body = body
            .or_else(|| (path == "/api/modes").then(|| mode_answer("agent", FullAutoIs::Accepted)))
            // Nor does a loop drive the chat.
            .or_else(|| (path == "/api/session/busy").then(|| busy_answer("")));
        reply(body.ok_or(EngineError::NotStarted));
    }

    fn is_running(&self) -> bool {
        !self.down.load(std::sync::atomic::Ordering::Relaxed)
    }

    fn stream(&self, call: StreamCall) -> EngineStream {
        let (stream, sink) = EngineStream::new();
        match call {
            StreamCall::Lines { path, body } => {
                self.streams.lock().expect("lock").push((path, body, sink));
            }
            StreamCall::Send(_) => {
                *self.sends.lock().expect("lock") += 1;
                sink.finish(Err(EngineError::NotStarted));
            }
            StreamCall::Attach { .. } => self.attached.lock().expect("lock").push(sink),
            _ => sink.finish(Err(EngineError::NotStarted)),
        }
        stream
    }
}

fn harness(engine: &Fake) -> Harness<'static, Shell> {
    let mut shell = Shell::new(Box::new(engine.clone()));
    shell.set_theme("lucid-dark");
    let mut h = Harness::builder()
        .with_size(SIZE)
        .with_step_dt(1.0 / 30.0)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    settle(&mut h);
    h
}

/// The conversation alone, with what it raises handed back to it, so that a test can open a
/// session under it.
struct Direct {
    area: ChatArea,
    requests: Requests,
    engine: Fake,
}

impl Direct {
    fn raise(&mut self, event: &ShellEvent) {
        let theme = lucid_ui_kit::theme::lucid_dark();
        let ctx = AreaCtx::new(theme, &self.requests, &self.engine);
        Area::on_event(&mut self.area, event, &ctx);
    }
}

fn direct(engine: &Fake) -> Harness<'static, Direct> {
    let state = Direct {
        area: ChatArea::default(),
        requests: Requests::default(),
        engine: engine.clone(),
    };
    let mut h = Harness::builder()
        .with_size(SIZE)
        .with_step_dt(1.0 / 30.0)
        .build_ui_state(
            |ui, s: &mut Direct| {
                for event in s.requests.take_events() {
                    s.raise(&event);
                }
                let theme = lucid_ui_kit::theme::lucid_dark();
                let ctx =
                    AreaCtx::new(theme, &s.requests, &s.engine).with_time(ui.input(|i| i.time));
                s.area.composer_ui(ui, &ctx);
                s.area.ui(ui, &ctx);
                s.area.background(&ctx);
            },
            state,
        );
    settle(&mut h);
    h
}

/// A second of frames: toasts and the caret keep asking for more, so there is no quiet frame.
fn settle<S>(h: &mut Harness<'static, S>) {
    h.run_steps(30);
}

fn press<S>(h: &mut Harness<'static, S>, label: &str) {
    h.get_by_role_and_label(Role::Button, label)
        .click_accesskit();
    settle(h);
}

fn type_in<S>(h: &mut Harness<'static, S>, role: Role, label: &str, text: &str) {
    h.get_by_role_and_label(role, label).focus();
    settle(h);
    h.get_by_role_and_label(role, label).type_text(text);
    settle(h);
}

fn has<S>(h: &Harness<'static, S>, text: &str) -> bool {
    h.query_all_by_label_contains(text).next().is_some()
}

/// Presses into the message box, as a user does to type there, and types `text`.
fn type_message<S>(h: &mut Harness<'static, S>, text: &str) {
    h.get_by_role(Role::MultilineTextInput).click();
    settle(h);
    h.get_by_role(Role::MultilineTextInput).type_text(text);
    settle(h);
}

/// Types `/goal` in the message box and presses Enter.
fn open_form<S>(h: &mut Harness<'static, S>) {
    type_message(h, "/goal");
    h.key_press(Key::Enter);
    settle(h);
}

/// Opens the form and shows every step.
fn open_advanced<S>(h: &mut Harness<'static, S>) {
    open_form(h);
    press(h, "Advanced");
}

fn line(sink: &StreamSink, value: &serde_json::Value) {
    sink.line(value.to_string());
}

/// Presses Stop with the pointer, whose last press the double-press guard reads.
fn stop<S>(h: &mut Harness<'static, S>) {
    h.get_by_role_and_label(Role::Button, "Stop").click();
    settle(h);
}

/// Opens the form and starts a loop for `goal`.
fn run_loop<S>(h: &mut Harness<'static, S>, goal: &str) {
    open_advanced(h);
    type_in(h, Role::MultilineTextInput, "Goal", goal);
    press(h, "Run loop");
}

/// Picks `option` in the form's select `name`.
fn choose<S>(h: &mut Harness<'static, S>, name: &str, option: &str) {
    h.get_by_role_and_label(Role::ComboBox, name)
        .click_accesskit();
    settle(h);
    h.get_by_label(option).click_accesskit();
    settle(h);
}

fn chosen<S>(h: &Harness<'static, S>, name: &str) -> String {
    let select = h.get_by_role_and_label(Role::ComboBox, name);
    select.value().unwrap_or_default()
}

/// The answers of an engine on the model `model`, with two models and two thinking levels.
fn run_with(engine: Fake, model: &str) -> Fake {
    engine
        .answer(
            "/api/asksage",
            r#"{"ok":true,"data":{"only":false,"persona":""}}"#,
        )
        .answer(
            "/api/managed",
            r#"{"ok":true,"data":{"asksageOnly":false}}"#,
        )
        .answer(
            "/api/local-providers",
            r#"{"ok":true,"data":{"providers":[]}}"#,
        )
        .answer("/api/auth", r#"{"ok":true,"data":{"majors":[]}}"#)
        .answer("/api/config", &config(model))
}

/// The reply of `/api/config` and `/api/setConfig` for a session on `model`.
fn config(model: &str) -> String {
    config_at(model, "low")
}

/// [`config`] with the thinking level `level`.
fn config_at(model: &str, level: &str) -> String {
    json!({"ok": true, "data": [
        {"id": "model", "currentValue": model, "options": [
            {"value": "p/one", "name": "One"}, {"value": "p/two", "name": "Two"}]},
        {"id": "thinking", "currentValue": level, "options": [
            {"value": "low", "name": "low"}, {"value": "high", "name": "high"}]},
    ]})
    .to_string()
}

#[test]
fn a_field_that_is_not_a_number_refuses_the_run() {
    let engine = Fake::default();
    let mut h = harness(&engine);
    open_advanced(&mut h);
    type_in(&mut h, Role::MultilineTextInput, "Goal", "g");
    type_in(&mut h, Role::TextInput, "Budget cap", "$5");
    press(&mut h, "Run loop");
    assert_eq!(engine.stream_count(), 0, "no loop without its spending cap");
    assert!(has(&h, "Budget cap is not a number"));
    type_in(&mut h, Role::TextInput, "Max iterations", " rounds");
    press(&mut h, "Run loop");
    assert_eq!(engine.stream_count(), 0);
    assert!(has(&h, "Max iterations is not a number"));
}

#[test]
fn a_loop_keeps_its_turn_when_its_own_session_opens_again() {
    let engine = Fake::default();
    let mut h = direct(&engine);
    run_loop(&mut h, "tidy");
    let sink = engine.stream_at(0).2;
    line(
        &sink,
        &json!({"type":"turn-snapshot","snapshot":{"turnId":"t1","sessionId":"s1","startedAt":1,"running":true,"pending":[]}}),
    );
    line(&sink, &json!({"type":"goal-iter","n":1,"max":6}));
    settle(&mut h);
    h.state_mut()
        .raise(&ShellEvent::SessionOpened { id: "s1".into() });
    settle(&mut h);
    assert!(has(&h, "Iteration 1 of 6"), "the loop's turn stays");
    stop(&mut h);
    assert_eq!(engine.count("/api/goal/cancel"), 1);
    let paths = engine.paths();
    assert!(
        !paths.iter().any(|p| p.starts_with("/api/session?")),
        "{paths:?}"
    );
}

#[test]
fn a_loop_out_of_the_thread_can_be_stopped_and_gets_no_staged_prompt() {
    let engine = Fake::default()
        .answer(
            "/api/session?id=s2&limit=400",
            r#"{"ok":true,"data":{"messages":[],"total":0}}"#,
        )
        .answer(
            "/api/chat/status",
            r#"{"data":{"turnId":"t2","running":true,"sessionId":"s2"}}"#,
        );
    let mut h = direct(&engine);
    run_loop(&mut h, "tidy");
    // The window does not know the loop's session yet: opening one drops its turn.
    h.state_mut()
        .raise(&ShellEvent::SessionOpened { id: "s2".into() });
    settle(&mut h);
    type_message(&mut h, "next");
    h.key_press(Key::Enter);
    settle(&mut h);
    press(&mut h, "Queue for next turn");
    let round = engine.attached.lock().expect("lock")[0].clone();
    round.push(lucid_api::ChatEvent::Done {
        text: None,
        model: None,
        usage_limit: None,
        provider_status: None,
    });
    round.finish(Ok(()));
    settle(&mut h);
    assert_eq!(engine.sends(), 0, "the staged prompt waits for the loop");
    stop(&mut h);
    assert_eq!(engine.count("/api/goal/cancel"), 1);
}

#[test]
fn links_in_the_goal_form_go_through_the_checked_opener() {
    let engine = Fake::default()
        .answer(
            "/api/goal/reports",
            r#"{"ok":true,"data":[{"rel":".omp/loops/a.report.md","goal":"old goal","outcome":"met","updatedAt":0}]}"#,
        )
        .answer(
            "/api/goal/reports?rel=.omp%2Floops%2Fa.report.md",
            r#"{"ok":true,"data":{"markdown":"[open the report](/etc/hostname)"}}"#,
        )
        .answer(
            "/api/brief",
            r#"{"ok":true,"data":{"brief":"[open the brief](/etc/hostname)","counts":{}}}"#,
        )
        .answer(
            "/api/goal/preflight",
            r#"{"ok":true,"data":{"maturedGoal":"m","criteria":"c","reportMd":"[open the design](/etc/hostname)","reportPath":"p.md","readiness":{"level":"L1","summary":"L1"},"prior":{"total":0,"relevant":0}}}"#,
        );
    let mut h = harness(&engine);
    // Presses the link: nothing asks the window to open it, and the refusal is said.
    let follow = |h: &mut Harness<'static, Shell>, label: &str| {
        h.get_by_role_and_label(Role::Link, label).click_accesskit();
        for _ in 0..10 {
            h.step();
            let commands = &h.output().platform_output.commands;
            assert!(
                !commands
                    .iter()
                    .any(|c| matches!(c, egui::OutputCommand::OpenUrl(_))),
                "{label}: {commands:?}"
            );
        }
        assert!(has(h, "Link not opened"), "{label}");
        h.run_steps(150);
    };
    open_advanced(&mut h);
    h.get_by_label_contains("old goal").click_accesskit();
    settle(&mut h);
    follow(&mut h, "open the report");
    press(&mut h, "Close");
    h.get_by_label_contains("Engineering Update")
        .click_accesskit();
    settle(&mut h);
    press(&mut h, "Generate update now");
    follow(&mut h, "open the brief");
    type_in(&mut h, Role::MultilineTextInput, "Goal", "g");
    h.get_by_label_contains("Pre-Flight Audit \u{b7} optional")
        .click_accesskit();
    settle(&mut h);
    press(&mut h, "Run Pre-Flight Audit");
    follow(&mut h, "open the design");
}

#[test]
fn a_choice_the_engine_did_not_apply_starts_no_loop() {
    let engine = run_with(Fake::default(), "p/one").answer("/api/setConfig", &config("p/one"));
    let mut h = harness(&engine);
    open_advanced(&mut h);
    type_in(&mut h, Role::MultilineTextInput, "Goal", "g");
    choose(&mut h, "Base model", "Two \u{b7} p");
    press(&mut h, "Run loop");
    assert_eq!(engine.stream_count(), 0);
    assert!(has(&h, "The engine still uses one."));
    assert_eq!(chosen(&h, "Base model"), "One \u{b7} p", "the real model");
}

#[test]
fn a_partly_applied_choice_shows_what_the_engine_uses() {
    let engine = run_with(Fake::default(), "p/one").hold("/api/setConfig");
    let mut h = harness(&engine);
    open_advanced(&mut h);
    type_in(&mut h, Role::MultilineTextInput, "Goal", "g");
    choose(&mut h, "Base model", "Two \u{b7} p");
    choose(&mut h, "Thinking", "High");
    press(&mut h, "Run loop");
    let goal = h.get_by_role_and_label(Role::MultilineTextInput, "Goal");
    assert!(
        goal.accesskit_node().is_disabled(),
        "the run takes the fields as they stood"
    );
    let engine = engine.answer("/api/setConfig", &config("p/two"));
    engine.release();
    settle(&mut h);
    let engine = engine
        .answer("/api/setConfig", r#"{"ok":false,"error":"no"}"#)
        .answer("/api/config", &config("p/two"));
    engine.release();
    settle(&mut h);
    assert!(has(&h, "Could not set the thinking level: no"));
    assert_eq!(chosen(&h, "Base model"), "Two \u{b7} p");
    choose(&mut h, "Base model", "One \u{b7} p");
    press(&mut h, "Run loop");
    assert_eq!(engine.body_of("/api/setConfig")["value"], "p/one");
    assert_eq!(engine.stream_count(), 0, "not before the engine says so");
}

#[test]
fn the_shown_thinking_level_runs_when_a_model_brings_another() {
    let engine = run_with(Fake::default(), "p/one").hold("/api/setConfig");
    let mut h = harness(&engine);
    open_advanced(&mut h);
    type_in(&mut h, Role::MultilineTextInput, "Goal", "g");
    choose(&mut h, "Base model", "Two \u{b7} p");
    press(&mut h, "Run loop");
    let engine = engine.answer("/api/setConfig", &config_at("p/two", "high"));
    engine.release();
    settle(&mut h);
    assert_eq!(engine.stream_count(), 0, "not on the model's own level");
    assert_eq!(
        engine.body_of("/api/setConfig"),
        json!({"configId": "thinking", "value": "low"})
    );
    let engine = engine.answer("/api/setConfig", &config_at("p/two", "low"));
    engine.release();
    settle(&mut h);
    assert_eq!(engine.stream_count(), 1);
}

#[test]
fn a_picked_model_without_the_sessions_level_still_runs() {
    let engine =
        run_with(Fake::default(), "p/one").answer("/api/setConfig", &config_at("p/two", "medium"));
    let mut h = harness(&engine);
    open_advanced(&mut h);
    type_in(&mut h, Role::MultilineTextInput, "Goal", "g");
    choose(&mut h, "Base model", "Two \u{b7} p");
    press(&mut h, "Run loop");
    assert_eq!(engine.count("/api/setConfig"), 2, "the level is tried");
    assert_eq!(engine.stream_count(), 1);
}

#[test]
fn a_picked_level_the_engine_did_not_take_starts_no_loop() {
    let engine =
        run_with(Fake::default(), "p/one").answer("/api/setConfig", &config_at("p/two", "low"));
    let mut h = harness(&engine);
    open_advanced(&mut h);
    type_in(&mut h, Role::MultilineTextInput, "Goal", "g");
    choose(&mut h, "Base model", "Two \u{b7} p");
    choose(&mut h, "Thinking", "High");
    press(&mut h, "Run loop");
    assert_eq!(engine.stream_count(), 0);
    assert!(has(&h, "The engine still uses Low."));
}

#[test]
fn no_level_is_sent_to_a_model_that_has_it_or_has_none() {
    let none = json!({"ok": true, "data": [
        {"id": "model", "currentValue": "p/two", "options": [{"value": "p/two", "name": "Two"}]},
    ]})
    .to_string();
    for reply in [config_at("p/two", "low"), none] {
        let engine = run_with(Fake::default(), "p/one").answer("/api/setConfig", &reply);
        let mut h = harness(&engine);
        open_advanced(&mut h);
        type_in(&mut h, Role::MultilineTextInput, "Goal", "g");
        choose(&mut h, "Base model", "Two \u{b7} p");
        press(&mut h, "Run loop");
        assert_eq!(engine.count("/api/setConfig"), 1, "{reply}");
        assert_eq!(engine.stream_count(), 1, "{reply}");
    }
}

#[test]
fn a_skill_the_engine_took_after_cancel_still_gets_its_chip() {
    let engine = Fake::default()
        .answer("/api/skill", r#"{"ok":true,"data":{"active":"Debug"}}"#)
        .hold("/api/skill");
    let mut h = harness(&engine);
    open_advanced(&mut h);
    type_in(&mut h, Role::MultilineTextInput, "Goal", "g");
    choose(&mut h, "Skill", "Debug");
    press(&mut h, "Run loop");
    press(&mut h, "Cancel");
    engine.release();
    settle(&mut h);
    assert_eq!(engine.stream_count(), 0, "cancelled");
    assert!(h.query_by_label_contains("Skill: Debug").is_some());
}

#[test]
fn a_pre_flight_reads_the_budget_as_the_run_does() {
    let engine = Fake::default();
    let mut h = harness(&engine);
    open_advanced(&mut h);
    type_in(&mut h, Role::MultilineTextInput, "Goal", "g");
    type_in(&mut h, Role::TextInput, "Budget cap", "$5");
    h.get_by_label_contains("Pre-Flight Audit \u{b7} optional")
        .click_accesskit();
    settle(&mut h);
    press(&mut h, "Run Pre-Flight Audit");
    assert!(has(&h, "Budget cap is not a number"));
    let paths = engine.paths();
    assert!(
        !paths.iter().any(|p| p == "/api/goal/preflight"),
        "{paths:?}"
    );
}

#[test]
fn a_lost_stream_of_a_loop_out_of_the_thread_waits_for_a_stop() {
    // The stream breaks before the turn leaves the thread, and after.
    for lost_first in [true, false] {
        let engine = Fake::default()
            .answer(
                "/api/session?id=s2&limit=400",
                r#"{"ok":true,"data":{"messages":[],"total":0}}"#,
            )
            .answer("/api/chat/status", r#"{"data":{"running":false}}"#)
            .answer(
                "/api/goal/cancel",
                r#"{"ok":true,"data":{"cancelled":true}}"#,
            );
        let mut h = direct(&engine);
        run_loop(&mut h, "tidy");
        let sink = engine.stream_at(0).2;
        let lose = || sink.finish(Err(EngineError::Failed("reset".to_owned())));
        if lost_first {
            lose();
            settle(&mut h);
        }
        h.state_mut()
            .raise(&ShellEvent::SessionOpened { id: "s2".into() });
        settle(&mut h);
        if !lost_first {
            lose();
            settle(&mut h);
        }
        let told = h.state().requests.take_toasts();
        let said = |t: &&lucid_ui_kit::widgets::ToastOpts| t.desc.contains("may still be running");
        assert_eq!(
            told.iter().filter(said).count(),
            1,
            "lost first: {lost_first}"
        );
        type_message(&mut h, "next");
        h.key_press(Key::Enter);
        settle(&mut h);
        assert_eq!(engine.sends(), 0, "lost first: {lost_first}");
        press(&mut h, "Queue for next turn");
        stop(&mut h);
        assert_eq!(engine.count("/api/goal/cancel"), 1);
        assert!(h.query_by_label("Stop").is_none(), "the Stop was confirmed");
        assert_eq!(engine.sends(), 0, "a Stop holds the staged prompt");
    }
}

#[test]
fn the_form_shows_the_active_skill_and_none_clears_it() {
    let engine = Fake::default().answer("/api/skill", r#"{"ok":true,"data":{"active":"Debug"}}"#);
    let mut h = harness(&engine);
    type_message(&mut h, "/debug");
    h.key_press(Key::Tab);
    settle(&mut h);
    open_advanced(&mut h);
    assert_eq!(chosen(&h, "Skill"), "Debug", "the skill that is on");
    type_in(&mut h, Role::MultilineTextInput, "Goal", "g");
    choose(&mut h, "Skill", "None");
    let engine = engine.answer("/api/skill", r#"{"ok":true,"data":{"active":""}}"#);
    press(&mut h, "Run loop");
    assert_eq!(engine.body_of("/api/skill"), json!({"clear": true}));
    assert_eq!(engine.stream_count(), 1);
    assert!(h.query_by_label_contains("Skill: Debug").is_none());
    engine.stream_at(0).2.finish(Ok(()));
    settle(&mut h);
    let engine = engine.answer("/api/skill", r#"{"ok":true,"data":{"active":"Debug"}}"#);
    open_form(&mut h);
    type_in(&mut h, Role::MultilineTextInput, "Goal", "h");
    choose(&mut h, "Skill", "Debug");
    press(&mut h, "Run loop");
    assert_eq!(engine.stream_count(), 2);
    assert_eq!(engine.body_of("/api/skill")["name"], "Debug");
    assert!(
        h.query_by_label_contains("Skill: Debug").is_some(),
        "its chip"
    );
}

#[test]
fn a_failed_tool_is_not_drawn_as_a_block_and_a_quarantine_is_told() {
    let engine = Fake::default();
    let mut h = harness(&engine);
    run_loop(&mut h, "g");
    let sink = engine.stream_at(0).2;
    line(&sink, &json!({"type":"goal-iter","n":1,"max":6}));
    line(
        &sink,
        &json!({"type":"block","tool":"execute","reason":"exit code 1","severity":"","findings":"","quarantined":false}),
    );
    settle(&mut h);
    assert!(h.query_by_label("Tool Call Actions").is_some());
    assert!(!has(&h, "exit code 1"), "no block row, no toast");
    line(
        &sink,
        &json!({"type":"block","tool":"bash","reason":"pipe to shell","severity":"high","findings":"","quarantined":true}),
    );
    settle(&mut h);
    assert!(has(&h, "pipe to shell"));
    assert!(has(&h, "Tool call quarantined"));
}

#[test]
fn a_reports_outcome_marks_are_drawn_as_the_badge() {
    // The marks of `renderLoopReport`, which the app's fonts lack; a missing glyph ends the test.
    let report = "# After-Action Report: g\n\n**\u{23f9}\u{fe0f} Stopped** - budget\n\n| Iter | Checker |\n|---|---|\n| 1 | \u{2705} met - ok |\n\n_No errors recorded. \u{1f389}_\n\n_Nothing blocked. \u{2705}_\n";
    let engine = Fake::default()
        .answer(
            "/api/goal/reports",
            r#"{"ok":true,"data":[{"rel":".omp/loops/a.report.md","goal":"old goal","outcome":"cancelled","updatedAt":0}]}"#,
        )
        .answer(
            "/api/goal/reports?rel=.omp%2Floops%2Fa.report.md",
            &json!({"ok":true,"data":{"markdown":"**\u{1f6d1} Cancelled** - by you"}})
                .to_string(),
        );
    let mut h = harness(&engine);
    run_loop(&mut h, "g");
    let sink = engine.stream_at(0).2;
    line(
        &sink,
        &json!({"type":"goal-report","path":"r.md","summary":"1 iter","markdown":report}),
    );
    sink.finish(Ok(()));
    settle(&mut h);
    assert!(has(&h, "Stopped") && has(&h, "met - ok"));
    open_form(&mut h);
    h.get_by_label_contains("old goal").click_accesskit();
    settle(&mut h);
    assert!(has(&h, "Cancelled"));
}

#[test]
fn a_refused_save_says_why() {
    let engine = Fake::default().answer("/api/automations", r#"{"ok":false,"error":"no room"}"#);
    let mut h = harness(&engine);
    open_advanced(&mut h);
    type_in(&mut h, Role::MultilineTextInput, "Goal", "g");
    choose(&mut h, "Schedule", "Daily at\u{2026}");
    press(&mut h, "Save automation");
    assert!(has(&h, "Could not save") && has(&h, "no room"));
}

#[test]
fn a_goal_is_needed_before_the_next_step_and_before_a_run() {
    let engine = Fake::default();
    let mut h = harness(&engine);
    open_form(&mut h);
    assert!(has(&h, "STEP 1 OF 5"));
    press(&mut h, "Next");
    assert!(has(&h, "Add a goal"));
    assert!(has(&h, "STEP 1 OF 5"));
    press(&mut h, "Advanced");
    press(&mut h, "Run loop");
    assert_eq!(engine.stream_count(), 0, "nothing started");
}

#[test]
fn a_run_streams_into_the_thread_in_order_and_settles() {
    let engine = Fake::default();
    let mut h = harness(&engine);
    open_advanced(&mut h);
    type_in(&mut h, Role::MultilineTextInput, "Goal", "fix the tests");
    type_in(&mut h, Role::TextInput, "Verification command", "make test");
    press(&mut h, "Run loop");
    let (path, body, sink) = engine.stream_at(0);
    assert_eq!(path, "/api/goal");
    assert_eq!(body["goal"], "fix the tests");
    assert_eq!(body["command"], "make test");
    assert_eq!(body["condition"], "make test");
    assert_eq!(body["maxIters"], 6);
    assert!(h.query_by_label("Run loop").is_none(), "the form closed");
    assert!(has(&h, "/goal: fix the tests"));
    assert!(has(&h, "up to 6 iterations"));

    line(
        &sink,
        &json!({"type":"goal-memory","path":".omp/loops/1-fix.md"}),
    );
    line(&sink, &json!({"type":"goal-iter","n":1,"max":6}));
    line(
        &sink,
        &json!({"type":"token","text":"Looking at the failure."}),
    );
    line(
        &sink,
        &json!({"type":"tool","name":"bash","detail":"make test"}),
    );
    line(&sink, &json!({"type":"subagent","agent":"reviewer"}));
    line(
        &sink,
        &json!({"type":"goal-check","n":1,"done":false,"reason":"2 tests fail"}),
    );
    settle(&mut h);
    assert!(has(&h, "Running tests\u{2026}") && has(&h, "Delegated to reviewer"));
    assert!(has(&h, "loop memory: .omp/loops/1-fix.md"));
    assert!(has(&h, "Iteration 1 of 6"));
    assert!(has(&h, "Looking at the failure."));
    assert!(has(&h, "checker: not yet \u{b7} 2 tests fail"));
    assert!(
        h.query_by_label("Stop").is_some(),
        "the loop is the running turn"
    );

    line(
        &sink,
        &json!({"type":"goal-check","n":1,"done":true,"reason":"all pass"}),
    );
    line(
        &sink,
        &json!({"type":"goal-done","iters":1,"reason":"exit 0"}),
    );
    line(
        &sink,
        &json!({"type":"goal-report","path":"r.md","summary":"1 iter","markdown":"Scoreboard text"}),
    );
    sink.finish(Ok(()));
    settle(&mut h);
    assert!(has(&h, "checker: condition met \u{b7} all pass"));
    assert!(has(&h, "Goal met in 1 iteration. exit 0"));
    assert!(has(&h, "After-Action Report \u{b7} 1 iter \u{b7} r.md"));
    assert!(has(&h, "Scoreboard text"));
    assert!(h.query_by_label("Stop").is_none());
}

#[test]
fn a_stream_that_ends_without_a_result_is_not_a_success() {
    let engine = Fake::default();
    let mut h = harness(&engine);
    open_advanced(&mut h);
    type_in(&mut h, Role::MultilineTextInput, "Goal", "g");
    press(&mut h, "Run loop");
    engine.stream_at(0).2.finish(Ok(()));
    settle(&mut h);
    assert!(has(&h, "ended without a result"));
    assert!(!has(&h, "Goal met"));
    assert!(h.query_by_label("Stop").is_none());
}

#[test]
fn a_lost_stream_keeps_the_loop_running_until_stop_and_holds_staged_prompts() {
    let engine = Fake::default()
        .answer(
            "/api/goal/cancel",
            r#"{"ok":true,"data":{"cancelled":true}}"#,
        )
        .hold("/api/goal/cancel");
    let mut h = harness(&engine);
    open_advanced(&mut h);
    type_in(&mut h, Role::MultilineTextInput, "Goal", "g");
    press(&mut h, "Run loop");
    type_message(&mut h, "next");
    h.key_press(Key::Enter);
    settle(&mut h);
    engine
        .stream_at(0)
        .2
        .finish(Err(EngineError::Failed("reset".to_owned())));
    settle(&mut h);
    assert!(has(&h, "It may still be running"));
    assert!(
        h.query_by_label("Stop").is_some(),
        "the loop can still be stopped"
    );
    assert_eq!(engine.sends(), 0, "the staged prompt waits");
    assert!(has(&h, "next"), "the prompt is staged");
    stop(&mut h);
    assert_eq!(engine.count("/api/goal/cancel"), 1);
    assert!(
        h.query_by_label("Stop").is_some(),
        "until the engine confirms"
    );
    assert_eq!(engine.sends(), 0, "still held");
    engine.release();
    settle(&mut h);
    assert!(h.query_by_label("Stop").is_none());
    assert_eq!(
        engine.sends(),
        0,
        "a Stop holds the staged prompt, as for any turn"
    );
}

#[test]
fn a_stop_answered_late_leaves_the_next_loop_running() {
    let engine = Fake::default()
        .answer(
            "/api/goal/cancel",
            r#"{"ok":true,"data":{"cancelled":true}}"#,
        )
        .hold("/api/goal/cancel");
    let mut h = harness(&engine);
    open_advanced(&mut h);
    type_in(&mut h, Role::MultilineTextInput, "Goal", "first");
    press(&mut h, "Run loop");
    stop(&mut h);
    // The first loop ends on its stream before the Stop is answered.
    let first = engine.stream_at(0).2;
    line(&first, &json!({"type":"goal-stop","reason":"cancelled"}));
    first.finish(Ok(()));
    settle(&mut h);
    assert!(has(&h, "cancelled"), "the loop says why it stopped");
    open_form(&mut h);
    type_in(&mut h, Role::MultilineTextInput, "Goal", "second");
    press(&mut h, "Run loop");
    engine.release();
    settle(&mut h);
    engine
        .stream_at(1)
        .2
        .finish(Err(EngineError::Failed("reset".to_owned())));
    settle(&mut h);
    assert!(has(&h, "It may still be running"));
    assert!(
        h.query_by_label("Stop").is_some(),
        "nobody stopped the second loop"
    );
}

#[test]
fn save_automation_is_off_until_the_engine_answers() {
    let engine = Fake::default()
        .answer("/api/automations", r#"{"ok":true,"data":{"id":"a1"}}"#)
        .hold("/api/automations");
    let mut h = harness(&engine);
    open_advanced(&mut h);
    type_in(&mut h, Role::MultilineTextInput, "Goal", "g");
    h.get_by_role_and_label(Role::ComboBox, "Schedule")
        .click_accesskit();
    settle(&mut h);
    h.get_by_label("Daily at\u{2026}").click();
    settle(&mut h);
    let posts = || {
        let calls = engine.calls.lock().expect("lock");
        calls
            .iter()
            .filter(|c| c.path == "/api/automations" && c.body.is_some())
            .count()
    };
    press(&mut h, "Save automation");
    press(&mut h, "Save automation");
    assert_eq!(posts(), 1, "one schedule for two presses");
    engine.release();
    settle(&mut h);
    assert!(has(&h, "Automation saved"));
    press(&mut h, "Save automation");
    assert_eq!(posts(), 2, "on again after the answer");
}

#[test]
fn a_refused_run_shows_the_engines_reason() {
    let engine = Fake::default();
    let mut h = harness(&engine);
    open_advanced(&mut h);
    type_in(&mut h, Role::MultilineTextInput, "Goal", "g");
    press(&mut h, "Run loop");
    let sink = engine.stream_at(0).2;
    sink.line(r#"{"ok":false,"error":"another turn holds the session"}"#.to_owned());
    sink.finish(Ok(()));
    settle(&mut h);
    assert!(has(&h, "another turn holds the session"));
}

#[test]
fn stop_cancels_the_loop_and_says_when_it_was_not_confirmed() {
    let engine = Fake::default().answer("/api/goal/cancel", r#"{"ok":false,"error":"no loop"}"#);
    let mut h = harness(&engine);
    open_advanced(&mut h);
    type_in(&mut h, Role::MultilineTextInput, "Goal", "g");
    press(&mut h, "Run loop");
    stop(&mut h);
    let paths = engine.paths();
    assert!(paths.iter().any(|p| p == "/api/goal/cancel"), "{paths:?}");
    assert!(!paths.iter().any(|p| p == "/api/chat/cancel"), "{paths:?}");
    assert!(has(&h, "Stop was not confirmed"));
}

#[test]
fn typing_slash_goal_opens_the_form_and_sends_nothing() {
    let engine = Fake::default();
    let mut h = harness(&engine);
    open_form(&mut h);
    assert!(has(&h, "STEP 1 OF 5"));
    assert!(!engine.paths().iter().any(|p| p == "/api/chat"));
    assert_eq!(engine.stream_count(), 0);
}

#[test]
fn goal_sent_or_picked_opens_the_form_and_turns_no_skill_on() {
    let engine = Fake::default();
    let mut h = harness(&engine);
    for (typed, pick) in [("/goal", None), ("/go", Some(Key::Tab))] {
        type_message(&mut h, typed);
        match pick {
            Some(key) => h.key_press(key),
            None => h
                .get_by_role_and_label(Role::Button, "Send")
                .click_accesskit(),
        }
        settle(&mut h);
        assert!(has(&h, "STEP 1 OF 5"), "{typed}");
        press(&mut h, "Cancel");
        assert!(!has(&h, "STEP 1 OF 5"), "Cancel closes the form");
    }
    let paths = engine.paths();
    assert!(!paths.iter().any(|p| p == "/api/skill"), "{paths:?}");
    assert_eq!(engine.sends(), 0);
}

#[test]
fn an_unanswered_read_says_so_instead_of_looking_empty() {
    let engine = Fake::default();
    let mut h = harness(&engine);
    open_form(&mut h);
    assert!(has(&h, "Could not read the loop history"));
    assert!(has(&h, "Could not read the automations"));
}

#[test]
fn run_now_streams_the_automation() {
    let engine = Fake::default().answer(
        "/api/automations",
        r#"{"ok":true,"data":[{"id":"a1","goal":"nightly lint","command":"make lint","maxIters":3,"cadence":{"kind":"daily","hhmm":"02:00"},"enabled":false}]}"#,
    );
    let mut h = harness(&engine);
    open_form(&mut h);
    assert!(has(&h, "daily at 02:00 \u{b7} not run yet"));
    let switch = h.get_by_role_and_label(Role::Button, "Off").rect();
    let name = h.get_by_label("nightly lint").rect();
    let gap = name.left() - switch.right();
    assert!(
        gap >= lucid_ui_kit::audit::MIN_GAP,
        "switch and name: {gap}"
    );
    press(&mut h, "Run now");
    let (path, body, _) = engine.stream_at(0);
    assert_eq!(path, "/api/automations/run");
    assert_eq!(body["id"], "a1");
    assert!(!has(&h, "STEP 1 OF 5"), "the form closed");
    assert!(has(&h, "automation: nightly lint"));
    assert!(has(&h, "up to 3 iterations"));
}

#[test]
fn history_lists_reports_and_resume_sends_the_memory_file() {
    let engine = Fake::default()
        .answer(
            "/api/goal/stats",
            r#"{"ok":true,"data":{"summary":"2 runs","stats":{"runs":2,"successRate":0.5,"avgItersToSucceed":2,"avgDurationMs":61000,"totalTools":4,"toolsByType":{},"totalSpendUsd":0,"topBlockers":[]}}}"#,
        )
        .answer(
            "/api/goal/reports",
            r#"{"ok":true,"data":[{"rel":".omp/loops/a.report.md","goal":"old goal","outcome":"met","updatedAt":0}]}"#,
        )
        .answer(
            "/api/goal/reports?rel=.omp%2Floops%2Fa.report.md",
            r#"{"ok":true,"data":{"markdown":"Report body here"}}"#,
        )
        .answer(
            "/api/goal/resumable",
            r#"{"ok":true,"data":[{"rel":".omp/loops/b.md","goal":"half done","condition":"c","iterations":2}]}"#,
        );
    let mut h = harness(&engine);
    open_form(&mut h);
    assert!(has(&h, "50%") && has(&h, "1m 01s"));
    h.get_by_label_contains("Past After-Action Reports \u{b7} 1 saved")
        .click_accesskit();
    settle(&mut h);
    h.get_by_label_contains("old goal").click_accesskit();
    settle(&mut h);
    assert!(has(&h, "Report body here"));
    press(&mut h, "Close");
    h.get_by_label_contains("half done").click_accesskit();
    settle(&mut h);
    let (path, body, _) = engine.stream_at(0);
    assert_eq!(path, "/api/goal");
    assert_eq!(body["resume"], ".omp/loops/b.md");
}

#[test]
fn an_adopted_pre_flight_design_goes_to_the_checker() {
    let engine = Fake::default().answer(
        "/api/goal/preflight",
        r#"{"ok":true,"data":{"maturedGoal":"matured goal","criteria":"Done when: green","reportMd":"Loop design","reportPath":"p.md","readiness":{"level":"L2","summary":"L2 (70/100)"},"prior":{"total":1,"relevant":0}}}"#,
    );
    let mut h = harness(&engine);
    open_advanced(&mut h);
    type_in(&mut h, Role::MultilineTextInput, "Goal", "rough goal");
    h.get_by_label_contains("Pre-Flight Audit \u{b7} optional")
        .click_accesskit();
    settle(&mut h);
    press(&mut h, "Run Pre-Flight Audit");
    assert_eq!(engine.body_of("/api/goal/preflight")["goal"], "rough goal");
    assert!(has(&h, "L2 (70/100)") && has(&h, "1 prior run on record, 0 relevant"));
    press(&mut h, "Adopt as goal");
    press(&mut h, "Run loop");
    let (_, body, _) = engine.stream_at(0);
    assert_eq!(body["goal"], "matured goal");
    assert_eq!(body["criteria"], "Done when: green");
}

#[test]
fn the_brief_shows_counts_and_a_missing_voice_is_not_a_success() {
    let engine = Fake::default()
        .answer(
            "/api/brief",
            r#"{"ok":true,"data":{"brief":"Weekly words","counts":{"risks":2}}}"#,
        )
        .answer(
            "/api/brief/audio",
            r#"{"ok":true,"data":{"audioB64":null,"mime":"audio/wav","note":"add a key"}}"#,
        );
    let mut h = harness(&engine);
    open_advanced(&mut h);
    h.get_by_label_contains("Engineering Update")
        .click_accesskit();
    settle(&mut h);
    press(&mut h, "Generate update now");
    assert!(has(&h, "2 risks") && has(&h, "Weekly words"));
    assert!(!engine.paths().iter().any(|p| p == "/api/brief/audio"));
}

#[test]
fn every_section_of_the_form_ends_at_the_same_right_edge() {
    let engine = run_with(Fake::default(), "p/one").answer(
        "/api/checker-model",
        r#"{"ok":true,"data":{"selected":"","recommended":"p/two","current":"p/one","options":[{"value":"p/two","name":"Two"}]}}"#,
    );
    let mut h = harness(&engine);
    open_advanced(&mut h);
    let edge = h
        .get_by_role_and_label(Role::MultilineTextInput, "Goal")
        .rect()
        .right();
    for name in ["Base model", "Thinking", "Skill", "Checker model"] {
        let right = h.get_by_role_and_label(Role::ComboBox, name).rect().right();
        assert!(
            (right - edge).abs() <= 1.0,
            "{name}: {right} against {edge}"
        );
    }
}

#[test]
fn the_form_opens_at_its_top_again() {
    let engine = Fake::default();
    let mut h = harness(&engine);
    open_advanced(&mut h);
    let top = h.get_by_label("Guided walkthrough").rect().top();
    h.get_by_role_and_label(Role::ComboBox, "Schedule")
        .scroll_to_me();
    settle(&mut h);
    assert!(
        h.get_by_label("Guided walkthrough").rect().top() < top,
        "the form scrolled"
    );
    press(&mut h, "Cancel");
    open_form(&mut h);
    let again = h.get_by_label("Guided walkthrough").rect().top();
    assert!((again - top).abs() <= 1.0, "{again} against {top}");
}

/// As Electron, which only ever appends its `.goal-act` rows.
#[test]
fn a_finished_round_keeps_its_tool_lines() {
    let engine = Fake::default();
    let mut h = harness(&engine);
    run_loop(&mut h, "g");
    let sink = engine.stream_at(0).2;
    line(&sink, &json!({"type":"goal-iter","n":1,"max":6}));
    line(&sink, &json!({"type":"tool","name":"bash","detail":"ls"}));
    line(&sink, &json!({"type":"goal-done","iters":1,"reason":"ok"}));
    sink.finish(Ok(()));
    settle(&mut h);
    assert!(has(&h, "Goal met in 1 iteration."));
    assert!(has(&h, "Running commands\u{2026}"));
}

#[test]
fn a_reports_charts_are_drawn_as_bars() {
    let report = "## Tool calls by type\n\n```mermaid\npie showData title Tool calls by type\n  \"bash\" : 2\n```\n";
    let engine = Fake::default();
    let mut h = harness(&engine);
    run_loop(&mut h, "g");
    let sink = engine.stream_at(0).2;
    line(
        &sink,
        &json!({"type":"goal-report","path":"r.md","summary":"1 iter","markdown":report}),
    );
    sink.finish(Ok(()));
    settle(&mut h);
    assert!(h.query_by_role_and_label(Role::Image, "bash: 2").is_some());
    assert!(!has(&h, "pie showData"));
}

// Full auto (P-AUTO.FULL2): the engine decides, the window asks and shows.

/// What the engine says of the organization's policy and the risk note.
#[derive(Clone, Copy)]
enum FullAutoIs {
    New,
    Accepted,
    Forbidden,
}

/// `GET /api/modes` and `POST /api/uimode` answers.
fn mode_answer(ui: &str, full: FullAutoIs) -> String {
    let allowed = !matches!(full, FullAutoIs::Forbidden);
    let accepted = !matches!(full, FullAutoIs::New);
    json!({ "ok": true, "data": {
        "ui": ui,
        "fullAuto": { "allowed": allowed, "accepted": accepted, "guests": true },
    } })
    .to_string()
}

fn badge_says_full_auto(h: &Harness<'static, Shell>) -> bool {
    has(h, ". Full auto is on")
}

/// Opens the model picker from the title bar and Agent's two kinds.
fn open_kinds(h: &mut Harness<'static, Shell>) {
    let badge = h
        .get_all_by_label_contains("Model: ")
        .next()
        .expect("badge");
    badge.click_accesskit();
    settle(h);
    h.get_by_role_and_label(Role::RadioButton, "Agent").click();
    settle(h);
}

fn press_full_auto(h: &mut Harness<'static, Shell>) {
    h.get_by_label_contains("Full auto: ").click();
    settle(h);
}

#[test]
fn full_auto_takes_the_risk_note_first_and_the_badge_shows_only_what_the_engine_took() {
    let engine = Fake::default()
        .answer("/api/modes", &mode_answer("agent", FullAutoIs::New))
        .answer("/api/uimode", &mode_answer("auto", FullAutoIs::Accepted))
        .answer("/api/fleet/auto", r#"{"ok":true}"#);
    let mut h = harness(&engine);
    assert!(!badge_says_full_auto(&h));
    open_kinds(&mut h);
    press_full_auto(&mut h);
    assert!(has(&h, "Enable full auto-mode?"), "the note comes first");
    assert!(has(&h, "Whoever you give an edit link"));
    h.key_press(Key::Escape);
    settle(&mut h);
    assert!(!has(&h, "Enable full auto-mode?"));
    assert_eq!(engine.count("/api/uimode"), 0, "Esc sends nothing");

    h.get_by_role_and_label(Role::RadioButton, "Agent").click();
    settle(&mut h);
    press_full_auto(&mut h);
    // From here the engine is in full auto, also for a read.
    engine.answers.lock().expect("lock").insert(
        "/api/modes".into(),
        mode_answer("auto", FullAutoIs::Accepted),
    );
    press(&mut h, "Accept risk and enable");
    let body = engine.body_of("/api/uimode");
    assert_eq!(body, json!({ "uiMode": "auto", "acceptRisk": true }));
    assert_eq!(engine.count("/api/fleet/auto"), 0, "the box was not ticked");
    assert!(badge_says_full_auto(&h), "{:?}", engine.paths());
    assert!(has(&h, "Mode: Full auto"));
}

#[test]
fn a_refused_full_auto_is_never_shown_as_on() {
    let engine = Fake::default()
        .answer("/api/modes", &mode_answer("agent", FullAutoIs::Accepted))
        .answer(
            "/api/uimode",
            r#"{"ok":false,"error":"your organization turned full auto off"}"#,
        );
    let mut h = harness(&engine);
    open_kinds(&mut h);
    press_full_auto(&mut h);
    assert_eq!(engine.count("/api/uimode"), 1, "accepted before: no note");
    assert!(!badge_says_full_auto(&h));
    assert!(has(&h, "your organization turned full auto off"));
}

#[test]
fn a_policy_that_forbids_full_auto_blocks_the_choice() {
    let engine = Fake::default().answer("/api/modes", &mode_answer("agent", FullAutoIs::Forbidden));
    let mut h = harness(&engine);
    open_kinds(&mut h);
    assert!(has(&h, "Your organization turned full auto off."));
    press_full_auto(&mut h);
    assert_eq!(engine.count("/api/uimode"), 0);
    assert!(!has(&h, "Enable full auto-mode?"));
}

#[test]
fn the_badge_drops_full_auto_when_the_engine_is_gone_or_says_something_else() {
    // Left on at the last run: shown at once, without the picker.
    let engine = Fake::default().answer("/api/modes", &mode_answer("auto", FullAutoIs::Accepted));
    let mut h = harness(&engine);
    assert!(badge_says_full_auto(&h));

    engine
        .down
        .store(true, std::sync::atomic::Ordering::Relaxed);
    settle(&mut h);
    assert!(!badge_says_full_auto(&h), "no engine: off");

    // The engine that comes back restored nothing it could read.
    engine.answers.lock().expect("lock").insert(
        "/api/modes".into(),
        mode_answer("turbo", FullAutoIs::Accepted),
    );
    engine
        .down
        .store(false, std::sync::atomic::Ordering::Relaxed);
    settle(&mut h);
    assert!(!badge_says_full_auto(&h), "an unknown answer: off");
}

#[test]
fn the_mode_is_read_again_when_a_turn_ends() {
    let engine = Fake::default().answer("/api/modes", &mode_answer("auto", FullAutoIs::Accepted));
    let mut h = harness(&engine);
    assert!(badge_says_full_auto(&h));
    engine.answers.lock().expect("lock").insert(
        "/api/modes".into(),
        mode_answer("agent", FullAutoIs::Accepted),
    );
    type_message(&mut h, "hello");
    h.key_press(Key::Enter);
    settle(&mut h);
    assert!(!badge_says_full_auto(&h));
}

fn open_dial(h: &mut Harness<'static, Shell>) {
    h.get_by_label("Speed vs risk \u{b7} per-command auto-run ceiling")
        .click_accesskit();
    settle(h);
}

#[test]
fn unmoved_dial_rows_stand_at_their_defaults() {
    let engine = Fake::default();
    let mut h = harness(&engine);
    open_advanced(&mut h);
    open_dial(&mut h);
    for (word, rows) in [
        ("T0 read-only", 1),
        ("T1 allowed", 1),
        ("T0 blocked", 1),
        ("T2 allowed", 3),
    ] {
        assert_eq!(h.query_all_by_label(word).count(), rows, "{word}");
    }
}

#[test]
fn in_full_auto_the_dial_is_locked_at_t4_and_a_schedule_is_saved_in_full_auto_after_the_note() {
    let engine = Fake::default()
        .answer("/api/modes", &mode_answer("auto", FullAutoIs::New))
        .answer("/api/automations", r#"{"ok":true,"data":{"id":"a1"}}"#);
    let mut h = harness(&engine);
    open_advanced(&mut h);
    open_dial(&mut h);
    assert_eq!(h.query_all_by_label("T4 full auto").count(), 6);
    let row = h.get_by_role_and_label(Role::Slider, "Delete auto-run ceiling");
    assert!(row.accesskit_node().is_disabled());
    assert!(has(&h, "every row at T4"));

    type_in(&mut h, Role::MultilineTextInput, "Goal", "g");
    choose(&mut h, "Schedule", "Daily at\u{2026}");
    press(&mut h, "Save automation");
    assert!(has(&h, "Enable full auto-mode?"));
    let saved = |e: &Fake| {
        let calls = e.calls.lock().expect("lock");
        calls
            .iter()
            .filter(|c| c.path == "/api/automations" && c.body.is_some())
            .count()
    };
    assert_eq!(saved(&engine), 0, "nothing before the note");
    press(&mut h, "Accept risk and enable");
    let body = engine.body_of("/api/automations");
    assert_eq!(body["fullAuto"], true);
    assert_eq!(body["acceptRisk"], true);
    assert!(has(&h, "Run a goal loop"), "the form stays");
}

#[test]
fn a_saved_automations_full_auto_takes_the_note_before_it_is_turned_on() {
    let list = json!({ "ok": true, "data": [
        { "id": "a1", "goal": "nightly", "cadence": { "kind": "daily", "hhmm": "02:00" },
          "enabled": false, "fullAuto": false },
        { "id": "a2", "goal": "an agent", "kind": "agent",
          "cadence": { "kind": "daily", "hhmm": "03:00" }, "enabled": false },
    ] });
    let engine = Fake::default()
        .answer("/api/modes", &mode_answer("agent", FullAutoIs::New))
        .answer("/api/automations", &list.to_string())
        .answer("/api/automations/full-auto", r#"{"ok":false,"error":"no"}"#);
    let mut h = harness(&engine);
    open_form(&mut h);
    assert_eq!(
        h.query_all_by_role_and_label(Role::Button, "Full auto")
            .count(),
        1,
        "a built agent has none"
    );
    press(&mut h, "Full auto");
    assert_eq!(engine.count("/api/automations/full-auto"), 0);
    press(&mut h, "Accept risk and enable");
    let body = engine.body_of("/api/automations/full-auto");
    assert_eq!(body, json!({ "id": "a1", "on": true, "acceptRisk": true }));
    assert!(has(&h, "The schedule keeps its setting."));
}

/// The four window sizes of the UX checklist, smallest first.
const SIZES: [Vec2; 4] = [
    Vec2::new(940.0, 600.0),
    Vec2::new(1320.0, 860.0),
    Vec2::new(1920.0, 1080.0),
    Vec2::new(2560.0, 1440.0),
];

fn sized(engine: &Fake, theme: &str, size: Vec2) -> Harness<'static, Shell> {
    let mut h = harness(engine);
    h.state_mut().set_theme(theme);
    h.set_size(size);
    settle(&mut h);
    h
}

/// A press with the pointer at the control's middle: it works only when nothing lies over it.
fn point<S>(h: &mut Harness<'static, S>, role: Role, label: &str) {
    h.get_by_role_and_label(role, label).scroll_to_me();
    settle(h);
    // What is still under a dialog's fold is brought to the middle with the wheel, as a user does; a
    // control that does not move is in no scrolled list, or at its end.
    for _ in 0..60 {
        let window = h.ctx.content_rect();
        let y = h.get_by_role_and_label(role, label).rect().center().y;
        if (y - window.center().y).abs() < window.height() * 0.2 {
            break;
        }
        h.hover_at(window.center());
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, if y > window.center().y { -60.0 } else { 60.0 }),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
            source: egui::MouseWheelSource::Wheel,
        });
        // egui scrolls smoothly: read the place once it stands.
        settle(h);
        if (h.get_by_role_and_label(role, label).rect().center().y - y).abs() < 0.5 {
            break;
        }
    }
    let at = h.get_by_role_and_label(role, label).rect().center();
    h.hover_at(at);
    h.drag_at(at);
    h.drop_at(at);
    settle(h);
}

fn clean<S>(h: &Harness<'static, S>, what: &str) {
    let report = lucid_ui_kit::audit::audit_harness(h);
    assert!(report.is_clean(), "{what}: {report:?}");
}

/// With `LUCID_SHOTS` set, the frame goes there as `<name>.png`.
fn shot<S>(h: &mut Harness<'static, S>, name: &str) {
    if let Ok(dir) = std::env::var("LUCID_SHOTS") {
        let png = h.render().expect("render");
        png.save(format!("{dir}/{name}.png")).expect("save");
    }
}

fn focused<S>(h: &Harness<'static, S>, role: Role, label: &str) -> bool {
    h.query_all_by_role_and_label(role, label)
        .any(|n| n.accesskit_node().is_focused())
}

#[test]
fn the_mode_row_and_the_risk_note_work_by_pointer_and_keys_at_every_size() {
    for theme in ["lucid-dark", "lucid-light"] {
        for size in SIZES {
            let at = format!("{theme} {}x{}", size.x, size.y);
            let shade = theme.trim_start_matches("lucid-");
            let engine = Fake::default()
                .answer("/api/modes", &mode_answer("agent", FullAutoIs::New))
                .answer("/api/uimode", &mode_answer("auto", FullAutoIs::Accepted));
            let mut h = sized(&engine, theme, size);
            let badge = h
                .get_all_by_label_contains("Model: ")
                .next()
                .expect("badge")
                .rect()
                .center();
            h.hover_at(badge);
            h.drag_at(badge);
            h.drop_at(badge);
            settle(&mut h);
            point(&mut h, Role::RadioButton, "Agent");
            clean(&h, &format!("{at} kinds"));
            // Both kinds are whole inside the window, also where the description wraps.
            let last = h.get_by_label_contains("Full auto: ").rect();
            assert!(last.max.y <= size.y - 8.0, "{at}: {last:?}");
            shot(&mut h, &format!("mode-kinds-{shade}-{}", size.x));
            let full = "Full auto: Never asks. Runs every command and opens every site; only CUI lockdown and your organization's policy stop it.";
            point(&mut h, Role::RadioButton, full);
            assert!(focused(&h, Role::Button, "Cancel"), "{at}: focus goes in");
            clean(&h, &format!("{at} note"));
            shot(&mut h, &format!("risk-note-{shade}-{}", size.x));
            h.key_press(Key::Escape);
            settle(&mut h);
            assert!(!has(&h, "Enable full auto-mode?"), "{at}: Esc closes");
            assert!(
                focused(&h, Role::RadioButton, "Agent"),
                "{at}: focus returns"
            );
            // The keyboard alone: Space on Agent opens its kinds.
            h.key_press(Key::Space);
            settle(&mut h);
            point(&mut h, Role::RadioButton, full);
            engine.answers.lock().expect("lock").insert(
                "/api/modes".into(),
                mode_answer("auto", FullAutoIs::Accepted),
            );
            point(&mut h, Role::Button, "Accept risk and enable");
            assert!(badge_says_full_auto(&h), "{at}: {:?}", engine.paths());
            shot(&mut h, &format!("badge-on-{shade}-{}", size.x));
        }
    }
}

#[test]
fn the_dial_the_schedule_box_and_the_automations_switch_work_by_pointer_at_every_size() {
    let list = json!({ "ok": true, "data": [
        { "id": "a1", "goal": "nightly", "cadence": { "kind": "daily", "hhmm": "02:00" },
          "enabled": false, "fullAuto": false },
    ] });
    for theme in ["lucid-dark", "lucid-light"] {
        for size in SIZES {
            let at = format!("{theme} {}x{}", size.x, size.y);
            let shade = theme.trim_start_matches("lucid-");
            let engine = Fake::default()
                .answer("/api/modes", &mode_answer("agent", FullAutoIs::New))
                .answer("/api/automations", &list.to_string())
                .answer("/api/automations/full-auto", r#"{"ok":true,"data":{}}"#);
            let mut h = sized(&engine, theme, size);
            open_form(&mut h);
            point(&mut h, Role::Button, "Full auto");
            assert!(focused(&h, Role::Button, "Cancel"), "{at}: focus goes in");
            clean(&h, &format!("{at} schedule note"));
            h.key_press(Key::Escape);
            settle(&mut h);
            assert!(has(&h, "Run a goal loop"), "{at}: only the note closes");
            assert!(
                focused(&h, Role::Button, "Full auto"),
                "{at}: focus returns"
            );
            assert_eq!(engine.count("/api/automations/full-auto"), 0);
            shot(&mut h, &format!("goal-automations-{shade}-{}", size.x));

            point(&mut h, Role::Button, "Advanced");
            open_dial(&mut h);
            h.get_all_by_label("T2 allowed")
                .last()
                .expect("row")
                .scroll_to_me();
            settle(&mut h);
            shot(&mut h, &format!("goal-dial-{shade}-{}", size.x));
            choose(&mut h, "Schedule", "Daily at\u{2026}");
            assert!(
                h.query_by_label("Run once now").is_none(),
                "{at}: the list closed with the pick"
            );
            point(&mut h, Role::CheckBox, "Run it in full auto");
            shot(&mut h, &format!("goal-schedule-{shade}-{}", size.x));
            let ticked = h
                .get_by_role_and_label(Role::CheckBox, "Run it in full auto")
                .accesskit_node()
                .toggled();
            assert_eq!(ticked, Some(egui::accesskit::Toggled::True), "{at}");
            clean(&h, &format!("{at} form"));
            point(&mut h, Role::Button, "Full auto");
            point(&mut h, Role::Button, "Accept risk and enable");
            let body = engine.body_of("/api/automations/full-auto");
            assert_eq!(body["on"], true, "{at}");
        }
    }
}

/// The first click of a double click opens Agent's kinds, which moves the row: the second one lands on Full
/// auto and must answer nothing.
#[test]
fn a_double_click_on_agent_turns_nothing_on() {
    let engine = Fake::default()
        .answer("/api/modes", &mode_answer("agent", FullAutoIs::Accepted))
        .answer("/api/uimode", &mode_answer("auto", FullAutoIs::Accepted));
    let mut h = harness(&engine);
    let badge = h
        .get_all_by_label_contains("Model: ")
        .next()
        .expect("badge");
    badge.click_accesskit();
    settle(&mut h);
    let at = h
        .get_by_role_and_label(Role::RadioButton, "Agent")
        .rect()
        .center();
    double_press::double_click(&mut h, at);
    settle(&mut h);
    assert_eq!(engine.count("/api/uimode"), 0, "{:?}", engine.paths());
    assert!(!badge_says_full_auto(&h));
}

const UNREAD: &str = r#"{"ok":false,"error":"no"}"#;

fn set_answer(engine: &Fake, path: &str, body: &str) {
    engine
        .answers
        .lock()
        .expect("lock")
        .insert(path.to_owned(), body.to_owned());
}

#[test]
fn a_failed_read_after_full_auto_is_not_shown_as_off() {
    let engine = Fake::default().answer("/api/modes", &mode_answer("auto", FullAutoIs::Accepted));
    let mut h = harness(&engine);
    assert!(badge_says_full_auto(&h));
    set_answer(&engine, "/api/modes", UNREAD);
    type_message(&mut h, "hello");
    h.key_press(Key::Enter);
    settle(&mut h);
    assert!(has(&h, "Full auto may be on: the mode could not be read"));
}

#[test]
fn a_first_read_that_fails_is_said() {
    let engine = Fake::default().answer("/api/modes", UNREAD);
    let mut h = harness(&engine);
    // Asked again after five seconds; that answer is no better.
    h.run_steps(400);
    assert!(has(&h, "The mode could not be read"));
}

/// `switchBlocker`'s answer while a goal loop drives the chat, a scheduled one too
/// (`desktop/acp_backend_recovery.test.ts`).
const LOOP_RUNS: &str = "a goal loop is running";

fn busy_answer(busy: &str) -> String {
    json!({ "ok": true, "data": { "busy": busy } }).to_string()
}

/// A timer-started goal without full auto, over a chat that is in full auto: what the engine says is the
/// schedule's, and the badge must not take it for the chat's.
#[test]
fn a_scheduled_goal_does_not_turn_the_badge_off() {
    let engine = Fake::default()
        .answer("/api/modes", &mode_answer("auto", FullAutoIs::Accepted))
        .answer("/api/session/busy", &busy_answer(""));
    let mut h = harness(&engine);
    assert!(badge_says_full_auto(&h));
    set_answer(&engine, "/api/session/busy", &busy_answer(LOOP_RUNS));
    set_answer(
        &engine,
        "/api/modes",
        &mode_answer("agent", FullAutoIs::Accepted),
    );
    type_message(&mut h, "hello");
    h.key_press(Key::Enter);
    settle(&mut h);
    assert!(has(&h, "Full auto may be on: the mode could not be read"));
    // The run ends: the chat's mode is read again.
    set_answer(&engine, "/api/session/busy", &busy_answer(""));
    set_answer(
        &engine,
        "/api/modes",
        &mode_answer("auto", FullAutoIs::Accepted),
    );
    h.run_steps(200);
    assert!(badge_says_full_auto(&h), "{:?}", engine.paths());
}

/// Whether a schedule runs could not be read, so whose mode the engine said is not known.
#[test]
fn a_mode_is_not_taken_for_the_chats_when_it_is_not_known_whose_it_is() {
    let engine = Fake::default().answer("/api/modes", &mode_answer("auto", FullAutoIs::Accepted));
    let mut h = harness(&engine);
    assert!(badge_says_full_auto(&h));
    set_answer(&engine, "/api/session/busy", UNREAD);
    set_answer(
        &engine,
        "/api/modes",
        &mode_answer("agent", FullAutoIs::Accepted),
    );
    type_message(&mut h, "hello");
    h.key_press(Key::Enter);
    settle(&mut h);
    assert!(has(&h, "Full auto may be on: the mode could not be read"));
    // Asked again after five seconds: no schedule ran, the chat is in Agent.
    set_answer(&engine, "/api/session/busy", &busy_answer(""));
    h.run_steps(200);
    assert!(!badge_says_full_auto(&h));
    assert!(!has(&h, "could not be read"), "{:?}", engine.paths());
}

/// The chat's own mode is in no doubt, whatever else could not be read.
#[test]
fn the_mode_the_chat_was_in_stays_when_the_rest_could_not_be_read() {
    let engine = Fake::default().answer("/api/modes", &mode_answer("auto", FullAutoIs::Accepted));
    let mut h = harness(&engine);
    set_answer(&engine, "/api/session/busy", UNREAD);
    type_message(&mut h, "hello");
    h.key_press(Key::Enter);
    settle(&mut h);
    assert!(badge_says_full_auto(&h));
    assert!(!has(&h, "could not be read"));
}

#[test]
fn a_window_at_rest_does_not_ask_for_ever_whose_mode_it_is() {
    let engine = Fake::default().answer("/api/session/busy", UNREAD);
    let mut h = harness(&engine);
    h.run_steps(1500);
    assert!(has(&h, "The mode could not be read"));
    let asked = engine.count("/api/modes");
    h.run_steps(1500);
    assert_eq!(engine.count("/api/modes"), asked);
    assert!(asked <= 4, "{asked}");
}

#[test]
fn a_goal_form_promises_no_limits_when_it_is_not_known_whose_mode_it_is() {
    let engine = Fake::default().answer("/api/modes", &mode_answer("auto", FullAutoIs::Accepted));
    let mut h = harness(&engine);
    set_answer(&engine, "/api/session/busy", UNREAD);
    set_answer(
        &engine,
        "/api/modes",
        &mode_answer("agent", FullAutoIs::Accepted),
    );
    open_advanced(&mut h);
    open_dial(&mut h);
    assert!(has(&h, "Couldn't read the mode"));
    assert!(!has(&h, "runs read-only commands only"));
    let run = h.get_by_role_and_label(Role::Button, "Run loop");
    assert!(run.accesskit_node().is_disabled());
}

/// What the loop takes is what stood at the press: the fields rest until the mode is read.
#[test]
fn run_loop_runs_the_fields_as_they_stood_at_the_press() {
    let engine = Fake::default();
    let mut h = harness(&engine);
    open_advanced(&mut h);
    type_in(&mut h, Role::MultilineTextInput, "Goal", "fix it");
    let engine = engine
        .answer("/api/modes", &mode_answer("agent", FullAutoIs::Accepted))
        .hold("/api/modes");
    press(&mut h, "Run loop");
    let rests = |h: &Harness<'static, Shell>, role, label: &str| {
        let field = h.get_by_role_and_label(role, label);
        field.accesskit_node().is_disabled()
    };
    assert!(
        rests(&h, Role::ComboBox, "Schedule"),
        "Daily cannot be picked"
    );
    assert!(rests(&h, Role::MultilineTextInput, "Goal"));
    assert!(!rests(&h, Role::Button, "Cancel"));
    assert_eq!(engine.stream_count(), 0);
    engine.release();
    settle(&mut h);
    assert_eq!(engine.stream_count(), 1);
    assert_eq!(engine.stream_at(0).1["goal"], "fix it");
}

#[test]
fn the_fields_answer_again_when_the_mode_changed_or_could_not_be_read() {
    for (answer, says) in [
        (
            mode_answer("auto", FullAutoIs::Accepted),
            "The mode changed",
        ),
        (UNREAD.to_owned(), "Couldn't read the mode"),
    ] {
        let engine = Fake::default();
        let mut h = harness(&engine);
        open_advanced(&mut h);
        type_in(&mut h, Role::MultilineTextInput, "Goal", "fix it");
        set_answer(&engine, "/api/modes", &answer);
        press(&mut h, "Run loop");
        assert!(has(&h, says));
        let schedule = h.get_by_role_and_label(Role::ComboBox, "Schedule");
        assert!(!schedule.accesskit_node().is_disabled(), "{says}");
        assert_eq!(engine.stream_count(), 0);
    }
}

/// The user's own goal in full auto answers the mode the chat was in: nothing is in doubt.
#[test]
fn the_users_own_goal_in_full_auto_stays_quiet() {
    let engine = Fake::default()
        .answer("/api/modes", &mode_answer("auto", FullAutoIs::Accepted))
        .answer("/api/session/busy", &busy_answer(""));
    let mut h = harness(&engine);
    set_answer(&engine, "/api/session/busy", &busy_answer(LOOP_RUNS));
    type_message(&mut h, "hello");
    h.key_press(Key::Enter);
    settle(&mut h);
    assert!(badge_says_full_auto(&h));
    assert!(!has(&h, "could not be read"));
}

/// Full auto picked while a schedule runs: the engine keeps the choice and answers with the
/// schedule's mode, so the badge does not claim it is off.
#[test]
fn full_auto_picked_during_a_schedule_is_not_shown_as_off() {
    let engine = Fake::default()
        .answer("/api/modes", &mode_answer("agent", FullAutoIs::Accepted))
        .answer("/api/uimode", &mode_answer("agent", FullAutoIs::Accepted))
        .answer("/api/session/busy", &busy_answer(""));
    let mut h = harness(&engine);
    // A schedule starts.
    set_answer(&engine, "/api/session/busy", &busy_answer(LOOP_RUNS));
    open_kinds(&mut h);
    press_full_auto(&mut h);
    assert!(
        has(&h, "The mode could not be read"),
        "{:?}",
        engine.paths()
    );
    // The run ends: the chat is in full auto, and the badge says so.
    set_answer(&engine, "/api/session/busy", &busy_answer(""));
    set_answer(
        &engine,
        "/api/modes",
        &mode_answer("auto", FullAutoIs::Accepted),
    );
    h.run_steps(200);
    assert!(badge_says_full_auto(&h), "{:?}", engine.paths());
}

/// The form takes the mode for the chat's by the same rule.
#[test]
fn a_goal_form_opened_over_a_schedule_promises_no_limits() {
    let engine = Fake::default()
        .answer("/api/modes", &mode_answer("auto", FullAutoIs::Accepted))
        .answer("/api/session/busy", &busy_answer(""));
    let mut h = harness(&engine);
    set_answer(&engine, "/api/session/busy", &busy_answer(LOOP_RUNS));
    set_answer(
        &engine,
        "/api/modes",
        &mode_answer("agent", FullAutoIs::Accepted),
    );
    open_advanced(&mut h);
    open_dial(&mut h);
    assert!(has(&h, "a goal or schedule is running"));
    assert!(!has(&h, "runs read-only commands only"));
    let run = h.get_by_role_and_label(Role::Button, "Run loop");
    assert!(run.accesskit_node().is_disabled());
}

#[test]
fn run_loop_reads_the_mode_again_and_starts_nothing_when_it_changed() {
    let engine = Fake::default().answer("/api/modes", &mode_answer("agent", FullAutoIs::Accepted));
    let mut h = harness(&engine);
    open_advanced(&mut h);
    type_in(&mut h, Role::MultilineTextInput, "Goal", "g");
    set_answer(
        &engine,
        "/api/modes",
        &mode_answer("auto", FullAutoIs::Accepted),
    );
    press(&mut h, "Run loop");
    assert_eq!(engine.stream_count(), 0, "not on limits that changed");
    assert!(has(&h, "The mode changed"));
    press(&mut h, "Run loop");
    assert_eq!(engine.stream_count(), 1, "what is shown now runs");
}

#[test]
fn a_mode_read_that_hangs_offers_retry_and_holds_resume_and_run_now() {
    let list = json!({ "ok": true, "data": [
        { "id": "a1", "goal": "nightly", "cadence": { "kind": "daily", "hhmm": "02:00" },
          "enabled": false },
    ] });
    let engine = Fake::default()
        .answer("/api/automations", &list.to_string())
        .answer(
            "/api/goal/resumable",
            r#"{"ok":true,"data":[{"rel":"g/1","goal":"fix it","condition":"","command":"","iterations":2}]}"#,
        )
        .hold("/api/modes");
    let mut h = harness(&engine);
    open_form(&mut h);
    assert!(!has(&h, "Retry"), "a read is given its time");
    let run_now = h.get_by_role_and_label(Role::Button, "Run now");
    assert!(run_now.accesskit_node().is_disabled());
    let resume = h.get_by_label_contains("fix it");
    assert!(resume.accesskit_node().is_disabled());
    h.run_steps(160);
    let before = engine.count("/api/modes");
    press(&mut h, "Retry");
    assert_eq!(engine.count("/api/modes"), before + 1);
}

/// A timer-started schedule answers the mode with its own choice. The badge says it cannot tell, and reads
/// the chat's mode again once the run ended.
#[test]
fn a_schedules_mode_is_not_taken_for_the_chats() {
    let engine = Fake::default()
        .answer("/api/modes", &mode_answer("agent", FullAutoIs::Accepted))
        .answer(
            "/api/session/busy",
            &busy_answer("an automation is running"),
        );
    let mut h = harness(&engine);
    assert!(has(&h, "The mode could not be read"));
    set_answer(&engine, "/api/session/busy", &busy_answer(""));
    set_answer(
        &engine,
        "/api/modes",
        &mode_answer("auto", FullAutoIs::Accepted),
    );
    // Asked again after five seconds.
    h.run_steps(200);
    assert!(badge_says_full_auto(&h), "{:?}", engine.paths());
}

#[test]
fn the_goal_form_runs_nothing_and_promises_no_limits_without_the_mode() {
    let engine = Fake::default().answer("/api/modes", UNREAD);
    let mut h = harness(&engine);
    open_advanced(&mut h);
    open_dial(&mut h);
    assert!(has(&h, "Couldn't read the mode"));
    assert!(!has(&h, "runs read-only commands only"));
    let run = h.get_by_role_and_label(Role::Button, "Run loop");
    assert!(run.accesskit_node().is_disabled());
    set_answer(
        &engine,
        "/api/modes",
        &mode_answer("agent", FullAutoIs::New),
    );
    press(&mut h, "Retry");
    assert!(has(&h, "runs read-only commands only"));
}

#[test]
fn an_empty_goal_is_said_before_the_risk_note() {
    let engine = Fake::default().answer("/api/modes", &mode_answer("auto", FullAutoIs::New));
    let mut h = harness(&engine);
    open_advanced(&mut h);
    choose(&mut h, "Schedule", "Daily at\u{2026}");
    press(&mut h, "Save automation");
    assert!(has(&h, "Add a goal"));
    assert!(!has(&h, "Enable full auto-mode?"));
}

#[test]
fn a_refused_schedule_full_auto_is_said() {
    let engine = Fake::default()
        .answer("/api/modes", &mode_answer("auto", FullAutoIs::Accepted))
        .answer(
            "/api/automations",
            r#"{"ok":true,"data":{"id":"a1","fullAuto":false}}"#,
        );
    let mut h = harness(&engine);
    open_advanced(&mut h);
    type_in(&mut h, Role::MultilineTextInput, "Goal", "g");
    choose(&mut h, "Schedule", "Daily at\u{2026}");
    press(&mut h, "Save automation");
    assert!(has(&h, "Full auto was not turned on for it"));
}

/// The kinds close when one is picked: the keyboard stays on Agent's segment.
#[test]
fn a_picked_kind_leaves_the_focus_on_agents_segment() {
    let engine = Fake::default()
        .answer("/api/modes", &mode_answer("agent", FullAutoIs::Accepted))
        .answer("/api/uimode", &mode_answer("auto", FullAutoIs::Accepted));
    let mut h = harness(&engine);
    open_kinds(&mut h);
    set_answer(
        &engine,
        "/api/modes",
        &mode_answer("auto", FullAutoIs::Accepted),
    );
    press_full_auto(&mut h);
    assert!(focused(&h, Role::RadioButton, "Full auto"));
}

/// The window at its smallest and its usual size.
const FOLD: [Vec2; 2] = [Vec2::new(940.0, 600.0), Vec2::new(1320.0, 860.0)];

/// A press with the pointer where the control is drawn now: no scrolling to it first.
fn tap<S>(h: &mut Harness<'static, S>, role: Role, label: &str) {
    h.get_by_role_and_label(role, label).click();
    settle(h);
}

fn saved_list(n: usize) -> String {
    let list: Vec<_> = (0..n)
        .map(|i| {
            json!({ "id": format!("a{i}"), "goal": format!("nightly {i}"), "enabled": false,
                "cadence": { "kind": "daily", "hhmm": "02:00" } })
        })
        .collect();
    json!({ "ok": true, "data": list }).to_string()
}

#[test]
fn next_and_back_are_on_screen_at_every_step_of_the_guided_goal() {
    for size in FOLD {
        let mut h = sized(&Fake::default(), "lucid-dark", size);
        open_form(&mut h);
        type_in(&mut h, Role::MultilineTextInput, "Goal", "g");
        for step in 1..5 {
            tap(&mut h, Role::Button, "Next");
            assert!(
                has(&h, &format!("STEP {} OF 5", step + 1)),
                "{size:?}: Next of step {step} is out of reach"
            );
        }
        for step in (2..=5).rev() {
            tap(&mut h, Role::Button, "Back");
            assert!(
                has(&h, &format!("STEP {} OF 5", step - 1)),
                "{size:?}: Back of step {step} is out of reach"
            );
        }
    }
}

#[test]
fn a_closed_goal_form_keeps_the_typed_goal_until_it_is_used() {
    let engine = Fake::default().answer("/api/automations", r#"{"ok":true,"data":[]}"#);
    let mut h = harness(&engine);
    let goal = |h: &Harness<'static, Shell>| {
        h.get_by_role_and_label(Role::MultilineTextInput, "Goal")
            .value()
            .unwrap_or_default()
    };
    open_form(&mut h);
    type_in(&mut h, Role::MultilineTextInput, "Goal", "tidy");
    h.key_press(Key::Escape);
    settle(&mut h);
    assert!(!has(&h, "Run a goal loop"));
    open_form(&mut h);
    assert_eq!(goal(&h), "tidy", "after Escape");
    press(&mut h, "Cancel");
    open_advanced(&mut h);
    assert_eq!(goal(&h), "tidy", "after Cancel");
    // Saved: nothing is left over.
    choose(&mut h, "Schedule", "Daily at\u{2026}");
    press(&mut h, "Save automation");
    press(&mut h, "Cancel");
    open_form(&mut h);
    assert_eq!(goal(&h), "", "after a save");
    type_in(&mut h, Role::MultilineTextInput, "Goal", "sweep");
    press(&mut h, "Run loop");
    assert_eq!(engine.stream_count(), 1);
    engine.stream_at(0).2.finish(Ok(()));
    settle(&mut h);
    open_form(&mut h);
    assert_eq!(goal(&h), "", "after a start");
}

#[test]
fn a_schedule_leaves_one_main_button() {
    let mut h = harness(&Fake::default());
    open_advanced(&mut h);
    assert!(
        h.query_by_role_and_label(Role::Button, "Run loop")
            .is_some()
    );
    choose(&mut h, "Schedule", "Daily at\u{2026}");
    assert!(
        h.query_by_role_and_label(Role::Button, "Run loop")
            .is_none()
    );
    assert!(
        h.query_by_role_and_label(Role::Button, "Save automation")
            .is_some()
    );
}

#[test]
fn the_last_step_says_in_words_when_the_run_is_in_full_auto() {
    const NOW: &str = "this loop will use every tool without asking";
    const LATER: &str = "each scheduled run will use every tool without asking";
    let auto = Fake::default().answer("/api/modes", &mode_answer("auto", FullAutoIs::Accepted));
    let mut h = harness(&auto);
    open_advanced(&mut h);
    assert!(has(&h, NOW) && !has(&h, LATER));
    choose(&mut h, "Schedule", "Daily at\u{2026}");
    assert!(has(&h, LATER) && !has(&h, NOW));
    h.get_by_role_and_label(Role::CheckBox, "Run it in full auto")
        .click_accesskit();
    settle(&mut h);
    assert!(!has(&h, LATER), "the box is off");
    let mut h = harness(&Fake::default());
    open_advanced(&mut h);
    assert!(!has(&h, NOW) && !has(&h, LATER), "an Agent chat");
}

#[test]
fn saving_an_automation_does_not_move_the_buttons() {
    for size in FOLD {
        let engine = Fake::default().answer("/api/automations", &saved_list(0));
        let mut h = sized(&engine, "lucid-dark", size);
        open_form(&mut h);
        type_in(&mut h, Role::MultilineTextInput, "Goal", "g");
        for _ in 1..5 {
            press(&mut h, "Next");
        }
        choose(&mut h, "Schedule", "Daily at\u{2026}");
        let at = |h: &Harness<'static, Shell>| {
            ["Back", "Cancel", "Save automation"]
                .map(|b| h.get_by_role_and_label(Role::Button, b).rect())
        };
        let before = at(&h);
        set_answer(&engine, "/api/automations", &saved_list(4));
        tap(&mut h, Role::Button, "Save automation");
        assert!(has(&h, "nightly 3"), "{size:?}: the list is shown");
        assert_eq!(at(&h), before, "{size:?}");
    }
}

#[test]
fn deleting_a_saved_automation_asks_first() {
    let engine = Fake::default().answer("/api/automations", &saved_list(1));
    let mut h = harness(&engine);
    open_form(&mut h);
    let ask = "Delete this automation?";
    tap(&mut h, Role::Button, "Delete");
    assert_eq!(engine.count("/api/automations/delete"), 0, "asked first");
    assert!(has(&h, ask));
    h.key_press(Key::Escape);
    settle(&mut h);
    assert!(!has(&h, ask));
    assert!(
        has(&h, "Run a goal loop"),
        "Escape closes the question only"
    );
    assert!(focused(&h, Role::Button, "Delete"), "focus is back");
    tap(&mut h, Role::Button, "Delete");
    tap(&mut h, Role::Button, "OK");
    assert_eq!(
        engine.body_of("/api/automations/delete"),
        json!({ "id": "a0" })
    );
}
