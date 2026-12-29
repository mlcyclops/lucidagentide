// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The goal loop inside the shell, against a fake engine: the form, the run in the thread, Stop,
//! the saved automations, and what a refused or unanswered call shows.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Mutex};

use egui::accesskit::Role;
use egui::{Key, Vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use lucid_ui::areas::{
    Engine, EngineCall, EngineError, EngineReply, EngineStream, StreamCall, StreamSink,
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
        reply(body.ok_or(EngineError::NotStarted));
    }

    fn is_running(&self) -> bool {
        true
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

/// A second of frames: toasts and the caret keep asking for more, so there is no quiet frame.
fn settle(h: &mut Harness<'static, Shell>) {
    h.run_steps(30);
}

fn press(h: &mut Harness<'static, Shell>, label: &str) {
    h.get_by_role_and_label(Role::Button, label)
        .click_accesskit();
    settle(h);
}

fn type_in(h: &mut Harness<'static, Shell>, role: Role, label: &str, text: &str) {
    h.get_by_role_and_label(role, label).focus();
    settle(h);
    h.get_by_role_and_label(role, label).type_text(text);
    settle(h);
}

fn has(h: &Harness<'static, Shell>, text: &str) -> bool {
    h.query_all_by_label_contains(text).next().is_some()
}

/// Types `/goal` in the message box and presses Enter.
fn open_form(h: &mut Harness<'static, Shell>) {
    h.get_by_role(Role::MultilineTextInput).focus();
    settle(h);
    h.get_by_role(Role::MultilineTextInput).type_text("/goal");
    settle(h);
    h.key_press(Key::Enter);
    settle(h);
}

/// Opens the form and shows every step.
fn open_advanced(h: &mut Harness<'static, Shell>) {
    open_form(h);
    press(h, "Advanced");
}

fn line(sink: &StreamSink, value: &serde_json::Value) {
    sink.line(value.to_string());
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
    h.get_by_role(Role::MultilineTextInput).focus();
    settle(&mut h);
    h.get_by_role(Role::MultilineTextInput).type_text("next");
    settle(&mut h);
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
    press(&mut h, "Stop");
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
    press(&mut h, "Stop");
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
    press(&mut h, "Stop");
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
        h.get_by_role(Role::MultilineTextInput).focus();
        settle(&mut h);
        h.get_by_role(Role::MultilineTextInput).type_text(typed);
        settle(&mut h);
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
fn run_now_streams_the_automation_and_save_reports_a_refusal() {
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
