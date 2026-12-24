// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The status bar's context ring through the whole window, against a fake engine.

mod lockdown_off;

use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use egui::{Key, Vec2, ViewportId};
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotOptions, SnapshotResults};
use lucid_api::ChatEvent;
use lucid_ui::areas::{
    Engine, EngineCall, EngineError, EngineReply, EngineStream, StreamCall, StreamSink,
};
use lucid_ui::shell::{MIN_SIZE, Shell};
use serde_json::{Value, json};

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(MIN_SIZE[0], MIN_SIZE[1]);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Answers `/api/memory` and `/api/config`; refuses the rest. The turn stream is the test's.
#[derive(Default, Clone)]
struct Fake {
    memory: Arc<Mutex<Option<Value>>>,
    model: Arc<Mutex<Option<&'static str>>>,
    reads: Arc<Mutex<usize>>,
    sinks: Arc<Mutex<Vec<StreamSink>>>,
}

impl fmt::Debug for Fake {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Fake").finish_non_exhaustive()
    }
}

impl Engine for Fake {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        if let Some(body) = lockdown_off::answer(&call.path) {
            return reply(Ok(body.to_owned()));
        }
        let data = match call.path.as_str() {
            "/api/memory" => {
                *lock(&self.reads) += 1;
                lock(&self.memory).clone()
            }
            "/api/config" => lock(&self.model).map(|m| {
                json!([{ "id": "model", "currentValue": m, "options": [{ "value": m, "name": m }] }])
            }),
            _ => None,
        };
        reply(match data {
            Some(d) => Ok(json!({ "ok": true, "data": d }).to_string()),
            None => Err(EngineError::Failed("refused".into())),
        });
    }

    fn is_running(&self) -> bool {
        true
    }

    fn stream(&self, _call: StreamCall) -> EngineStream {
        let (stream, sink) = EngineStream::new();
        lock(&self.sinks).push(sink);
        stream
    }
}

impl Fake {
    fn session(current: u64, window: u64) -> Self {
        let f = Self::default();
        *lock(&f.model) = Some("anthropic/claude-opus-5-5");
        *lock(&f.memory) = Some(json!({ "session": { "current": current, "window": window } }));
        f
    }

    fn event(&self, v: Value) {
        lock(&self.sinks)
            .last()
            .expect("a stream")
            .push(ChatEvent::from_value(v));
    }
}

fn harness(engine: &Fake, theme: &str, size: Vec2) -> Harness<'static, Shell> {
    let mut shell = Shell::new(Box::new(engine.clone()));
    shell.set_theme(theme);
    let mut h = Harness::builder()
        .with_size(size)
        .with_step_dt(0.25)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    h.run_steps(6);
    h
}

fn send(h: &mut Harness<'static, Shell>, prompt: &str) {
    let field = || egui::accesskit::Role::MultilineTextInput;
    h.get_by_role(field()).focus();
    h.run_steps(2);
    h.get_by_role(field()).type_text(prompt);
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(3);
}

fn reads(h: &Harness<'static, Shell>, said: &str) -> bool {
    h.query_by_label(said).is_some()
}

#[test]
fn the_ring_measures_against_the_selected_models_window() {
    let engine = Fake::session(100_000, 256_000);
    // A listed model counts with its own window, 1M, not the session's 256k.
    let h = harness(&engine, "lucid-dark", WIDE);
    assert!(reads(&h, "Context window: 10% used"));
    // A model the table does not know keeps the session's own window.
    let other = Fake::session(64_000, 256_000);
    *lock(&other.model) = Some("local/mine");
    let h = harness(&other, "lucid-dark", WIDE);
    assert!(reads(&h, "Context window: 25% used"));
}

#[test]
fn a_running_turn_moves_the_ring_and_its_end_reads_the_session_again() {
    let engine = Fake::session(100_000, 1_000_000);
    let mut h = harness(&engine, "lucid-dark", WIDE);
    send(&mut h, "Long task");
    engine.event(json!({ "type": "usage", "used": 420_000, "size": 256_000, "cost": 0.1 }));
    h.run_steps(3);
    assert!(reads(&h, "Context window: 42% used"), "live, over 1M");
    let before = *lock(&engine.reads);
    engine.event(json!({ "type": "done" }));
    lock(&engine.sinks).last().expect("a stream").finish(Ok(()));
    h.run_steps(3);
    assert!(*lock(&engine.reads) > before, "read at the turn's end");
    assert!(reads(&h, "Context window: 42% used"), "the sample stays");
}

#[test]
fn a_window_coming_back_reads_at_once() {
    let engine = Fake::session(100_000, 1_000_000);
    let mut h = harness(&engine, "lucid-dark", WIDE);
    let minimize = |h: &mut Harness<'static, Shell>, on: bool| {
        h.input_mut()
            .viewports
            .entry(ViewportId::ROOT)
            .or_default()
            .minimized = Some(on);
    };
    minimize(&mut h, true);
    h.run_steps(2);
    *lock(&engine.memory) = Some(json!({ "session": { "current": 500_000, "window": 1_000_000 } }));
    let before = *lock(&engine.reads);
    minimize(&mut h, false);
    h.run_steps(2);
    assert_eq!(*lock(&engine.reads), before + 1);
    assert!(reads(&h, "Context window: 50% used"));
}

#[test]
fn pictures() {
    let engine = Fake::session(730_000, 1_000_000);
    let mut shots = SnapshotResults::new();
    for (theme, size, width) in [
        ("lucid-dark", WIDE, "wide"),
        ("lucid-light", WIDE, "wide"),
        ("lucid-dark", NARROW, "narrow"),
        ("lucid-light", NARROW, "narrow"),
    ] {
        let opts = SnapshotOptions::new().output_path(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../docs/parity/evidence"
        ));
        let mut h = harness(&engine, theme, size);
        shots.add(h.try_snapshot_options(format!("APPC-274-after-{theme}-{width}"), &opts));
    }
}
