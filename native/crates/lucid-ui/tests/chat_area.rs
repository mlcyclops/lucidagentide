// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The chat area inside the shell: a prompt typed into the real field and sent with Enter goes
//! to `/api/chat`, the NDJSON reply lands in the transcript, and a missing engine shows an honest
//! notice. Snapshot evidence in both themes, wide and narrow, with a clean box audit.

use std::sync::{Arc, Mutex};

use egui::accesskit::Role;
use egui::{Key, Vec2};
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::{Engine, EngineCall, EngineError, EngineReply, Method, NoEngine};
use lucid_ui::shell::{MIN_SIZE, Shell};
use lucid_ui_kit::audit::audit_harness;

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(MIN_SIZE[0], MIN_SIZE[1]);
const STREAM: &str = include_str!("../../../fixtures/lucid-ui/chat/stream_basic.ndjson");

/// Answers every call with the fixture stream and records what it was asked.
#[derive(Debug, Default, Clone)]
struct FakeEngine {
    calls: Arc<Mutex<Vec<EngineCall>>>,
}

impl Engine for FakeEngine {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        self.calls.lock().expect("calls lock").push(call);
        reply(Ok(STREAM.to_owned()));
    }

    fn is_running(&self) -> bool {
        true
    }
}

fn harness(engine: Box<dyn Engine>, theme: &str, size: Vec2) -> Harness<'static, Shell> {
    let mut shell = Shell::new(engine);
    shell.set_theme(theme);
    let mut h = Harness::builder()
        .with_size(size)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    h.run();
    h
}

fn send(h: &mut Harness<'static, Shell>, prompt: &str) {
    let field = h.get_by_role(Role::MultilineTextInput);
    field.focus();
    h.run();
    h.get_by_role(Role::MultilineTextInput).type_text(prompt);
    h.run();
    h.key_press(Key::Enter);
    h.run();
}

#[test]
fn enter_sends_and_answer_appears() {
    let engine = FakeEngine::default();
    let calls = Arc::clone(&engine.calls);
    let mut h = harness(Box::new(engine), "lucid-dark", WIDE);
    send(&mut h, "What is 2 + 2?");
    let calls = calls.lock().expect("calls lock");
    assert_eq!(calls.len(), 1, "one call: {calls:?}");
    assert_eq!(calls[0].method, Method::Post);
    assert_eq!(calls[0].path, "/api/chat");
    let body = calls[0].body.as_deref().unwrap_or_default();
    assert!(
        body.starts_with(r#"{"text":"What is 2 + 2?","requestId":"req-"#),
        "{body}"
    );
    drop(calls);
    assert!(
        h.query_by_label_contains("The answer is").is_some(),
        "answer shown"
    );
    assert!(
        h.query_by_label("Send").is_some(),
        "turn settled, button back to Send"
    );
}

#[test]
fn no_engine_shows_an_honest_error() {
    let mut h = harness(Box::new(NoEngine), "lucid-dark", WIDE);
    send(&mut h, "hello");
    let msg = format!("Could not reach the engine: {}.", EngineError::NotStarted);
    assert!(h.query_by_label(&msg).is_some(), "notice {msg:?} shown");
}

fn evidence(name: &str, theme: &str, size: Vec2) {
    let mut h = harness(Box::new(FakeEngine::default()), theme, size);
    send(&mut h, "What is 2 + 2?");
    let report = audit_harness(&h);
    assert!(report.is_clean(), "{name}: {report:?}");
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(name, &SnapshotOptions::new().output_path(out));
}

#[test]
fn chat_lucid_dark_wide() {
    evidence("CHAT-transcript-after-lucid-dark-wide", "lucid-dark", WIDE);
}

#[test]
fn chat_lucid_dark_narrow() {
    evidence(
        "CHAT-transcript-after-lucid-dark-narrow",
        "lucid-dark",
        NARROW,
    );
}

#[test]
fn chat_lucid_light_wide() {
    evidence(
        "CHAT-transcript-after-lucid-light-wide",
        "lucid-light",
        WIDE,
    );
}

#[test]
fn chat_lucid_light_narrow() {
    evidence(
        "CHAT-transcript-after-lucid-light-narrow",
        "lucid-light",
        NARROW,
    );
}
