// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Ask Lucid panel driven through its widgets against a fake engine that answers with bodies
//! captured from the real route (`native/fixtures/lucid-ui/ask_lucid/panel_golden.json`), plus
//! snapshot evidence and a box audit of the empty, answered and error states.

use std::fmt;
use std::sync::{Arc, Mutex};

use egui::accesskit::Role;
use egui::{Key, Modifiers, Vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, SnapshotOptions, SnapshotResults};
use lucid_ui::areas::ask_lucid::AskLucid;
use lucid_ui::areas::ask_lucid::panel::IDLE_LINE;
use lucid_ui::areas::ask_lucid::wire::{
    ASK_PATH, ASK_SUGGESTIONS, Ask, BRIEF_QUESTION, COULD_NOT_REACH, Role as TurnRole, Turn,
    request_body,
};
use lucid_ui::areas::{
    AreaCtx, Engine, EngineCall, EngineError, EngineReply, EngineStream, Method, NoEngine,
    Requests, StreamCall, StreamSink,
};
use lucid_ui::shell::Shell;
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::theme::{self, Palette};
use serde_json::Value as Json;

const GOLDEN: &str = include_str!("../../../fixtures/lucid-ui/ask_lucid/panel_golden.json");
const WIDE: Vec2 = Vec2::new(900.0, 700.0);
const NARROW: Vec2 = Vec2::new(360.0, 700.0);
const EVIDENCE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");

/// One string of a golden case.
fn golden(case: &str, key: &str) -> String {
    serde_json::from_str::<Json>(GOLDEN)
        .expect("golden parses")
        .get(case)
        .and_then(|c| c.get(key))
        .and_then(Json::as_str)
        .unwrap_or_else(|| panic!("{case}.{key}"))
        .to_owned()
}

/// Answers every call with `body`, or holds the replies until [`Fake::release`] when it is None.
#[derive(Default)]
struct Fake {
    body: Option<String>,
    calls: Mutex<Vec<EngineCall>>,
    held: Mutex<Vec<EngineReply>>,
}

impl fmt::Debug for Fake {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Fake")
            .field("body", &self.body)
            .finish_non_exhaustive()
    }
}

impl Engine for Fake {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        self.calls.lock().expect("lock").push(call);
        match &self.body {
            Some(b) => reply(Ok(b.clone())),
            None => self.held.lock().expect("lock").push(reply),
        }
    }

    fn is_running(&self) -> bool {
        true
    }
}

impl Fake {
    fn answering(case: &str) -> Self {
        Self {
            body: Some(golden(case, "body")),
            ..Self::default()
        }
    }

    fn release(&self, body: &str) {
        for r in self.held.lock().expect("lock").drain(..) {
            r(Ok(body.to_owned()));
        }
    }

    /// The questions posted (the attachment policy read is the only other call).
    fn bodies(&self) -> Vec<String> {
        self.calls
            .lock()
            .expect("lock")
            .iter()
            .filter(|c| c.method == Method::Post)
            .map(|c| {
                assert_eq!(
                    (c.method, c.path.as_str()),
                    (Method::Post, ASK_PATH),
                    "every other call posts the question"
                );
                without_screen(c.body.as_deref().expect("a body"))
            })
            .collect()
    }
}

/// `body` without the screen view and picture (`tests/ask_lucid_screen.rs` covers those).
fn without_screen(body: &str) -> String {
    let Some(from) = body.find(",\"screen\":") else {
        return body.to_owned();
    };
    let to = [",\"images\":", ",\"attachments\":", ",\"stream\":"]
        .iter()
        .filter_map(|key| body[from..].find(key))
        .min()
        .expect("a question ends with stream");
    format!("{}{}", &body[..from], &body[from + to..])
}

struct App<E> {
    panel: AskLucid,
    engine: E,
    requests: Requests,
    palette: &'static Palette,
}

fn harness_with<E: Engine + 'static>(
    engine: E,
    palette: &'static Palette,
    size: Vec2,
) -> Harness<'static, App<E>> {
    let app = App {
        panel: AskLucid::new(),
        engine,
        requests: Requests::default(),
        palette,
    };
    let mut h = Harness::builder().with_size(size).build_ui_state(
        |ui, app: &mut App<E>| {
            theme::apply(ui.ctx(), app.palette);
            let ctx = AreaCtx::new(app.palette, &app.requests, &app.engine);
            app.panel.show(ui, &ctx);
        },
        app,
    );
    h.run();
    h
}

fn harness<E: Engine + 'static>(engine: E) -> Harness<'static, App<E>> {
    harness_with(engine, theme::lucid_dark(), WIDE)
}

/// Types `text` into the composer.
fn type_in<E>(h: &mut Harness<'_, App<E>>, text: &str) {
    h.get_by_role_and_label(Role::MultilineTextInput, "Ask Lucid")
        .focus();
    h.run();
    h.get_by_role_and_label(Role::MultilineTextInput, "Ask Lucid")
        .type_text(text);
    h.run();
}

/// Types `text` into the composer and presses Enter.
fn ask<E>(h: &mut Harness<'_, App<E>>, text: &str) {
    type_in(h, text);
    h.key_press(Key::Enter);
    h.run();
}

fn has(h: &Harness<'_, App<impl Engine>>, text: &str) -> bool {
    h.query_all_by_label_contains(text).next().is_some()
}

fn ask_button_disabled<E>(h: &Harness<'_, App<E>>) -> bool {
    h.get_by_role_and_label(Role::Button, "Ask")
        .accesskit_node()
        .is_disabled()
}

#[test]
fn empty_state_shows_welcome_and_idle_line() {
    let h = harness(Fake::default());
    assert!(has(&h, IDLE_LINE));
    assert!(has(
        &h,
        "A side conversation that does not interrupt your session."
    ));
    for s in ASK_SUGGESTIONS {
        h.get_by_role_and_label(Role::Button, s);
    }
    h.get_by_role_and_label(Role::Button, "Brief me");
    assert!(!ask_button_disabled(&h));
}

#[test]
fn enter_sends_and_answer_lands_with_meta() {
    let mut h = harness(Fake::answering("answered"));
    ask(&mut h, "  What now?  ");
    assert_eq!(
        h.state().engine.bodies(),
        [request_body("What now?", &[], Ask::Question)]
    );
    assert!(has(&h, "What now?"), "user turn in the transcript");
    assert!(has(&h, "Nothing is waiting on you."), "answer markdown");
    assert!(has(&h, &golden("answered", "meta")), "meta line");
    assert!(
        h.query_all_by_label("Answered").next().is_some(),
        "status line reads exactly Answered"
    );
    assert!(
        !has(&h, "A side conversation that does not interrupt"),
        "welcome removed on first message"
    );
    assert_eq!(
        h.get_by_role_and_label(Role::MultilineTextInput, "Ask Lucid")
            .value()
            .as_deref(),
        Some(""),
        "input cleared"
    );
}

#[test]
fn second_question_sends_the_earlier_turns() {
    let mut h = harness(Fake::answering("answered"));
    ask(&mut h, "First");
    ask(&mut h, "Second");
    let turns = [
        Turn {
            role: TurnRole::User,
            text: "First".to_owned(),
        },
        Turn {
            role: TurnRole::Lucid,
            text: golden("answered", "reply"),
        },
    ];
    assert_eq!(
        h.state().engine.bodies()[1],
        request_body("Second", &turns, Ask::Question)
    );
}

#[test]
fn shift_enter_is_a_newline_and_blank_input_sends_nothing() {
    let mut h = harness(Fake::answering("answered"));
    h.key_press(Key::Enter);
    h.run();
    h.get_by_role_and_label(Role::Button, "Ask").click();
    h.run();
    type_in(&mut h, "   ");
    h.key_press(Key::Enter);
    h.run();
    assert!(
        h.state().engine.bodies().is_empty(),
        "blank input sends nothing"
    );

    type_in(&mut h, "a");
    h.key_press_modifiers(Modifiers::SHIFT, Key::Enter);
    h.run();
    type_in(&mut h, "b");
    assert!(
        h.state().engine.bodies().is_empty(),
        "Shift+Enter does not send"
    );
    let value = h
        .get_by_role_and_label(Role::MultilineTextInput, "Ask Lucid")
        .value();
    assert!(
        value.as_deref().is_some_and(|v| v.contains('\n')),
        "{value:?}"
    );
}

#[test]
fn ctrl_enter_sends_like_enter() {
    // Electron sends on any Enter without Shift.
    let mut h = harness(Fake::answering("answered"));
    type_in(&mut h, "Ctrl sends");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Enter);
    h.run();
    assert_eq!(h.state().engine.bodies().len(), 1);
}

#[test]
fn ask_is_disabled_while_busy_and_error_lands() {
    let mut h = harness(Fake::default());
    ask(&mut h, "Is anything waiting on me?");
    assert!(ask_button_disabled(&h));
    assert!(h.state().panel.is_working());
    assert!(has(&h, "Reading the fleet and the knowledge graph"));
    // A second Enter while busy does not post again.
    ask(&mut h, "again");
    assert_eq!(h.state().engine.bodies().len(), 1);

    h.state().engine.release(&golden("provider_http", "body"));
    h.run();
    assert!(!ask_button_disabled(&h));
    assert!(!h.state().panel.is_working());
    assert!(has(&h, &golden("provider_http", "error")));
    assert!(has(&h, "Something went wrong"));
}

#[test]
fn route_errors_show_their_own_text() {
    for case in ["model_unavailable", "provider_rate", "blank_question"] {
        let mut h = harness(Fake::answering(case));
        ask(&mut h, "Hi");
        assert!(has(&h, &golden(case, "error")), "{case}");
    }
    let mut h = harness(Fake::answering("stream_failed"));
    ask(&mut h, "Hi");
    assert!(has(&h, COULD_NOT_REACH), "no reply line");
}

#[test]
fn text_and_enter_in_one_frame_send_that_text() {
    let mut h = harness(Fake::answering("answered"));
    h.get_by_role_and_label(Role::MultilineTextInput, "Ask Lucid")
        .focus();
    h.run();
    h.get_by_role_and_label(Role::MultilineTextInput, "Ask Lucid")
        .type_text("Same frame");
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(
        h.state().engine.bodies(),
        [request_body("Same frame", &[], Ask::Question)]
    );
}

#[test]
fn answer_links_open_through_open_external() {
    let body = r#"{"type":"reply","data":{"ok":true,"reply":"See [the docs](https://example.com/docs).","seen":{"lanes":0,"tasks":0,"hits":0},"withheld":[]}}"#;
    let mut h = harness(Fake {
        body: Some(body.to_owned()),
        ..Fake::default()
    });
    ask(&mut h, "Where?");
    h.get_by_label("the docs").click();
    h.step();
    let opened_by_egui = h
        .output()
        .platform_output
        .commands
        .iter()
        .any(|c| matches!(c, egui::OutputCommand::OpenUrl(_)));
    assert!(!opened_by_egui, "egui never opens the link itself");
    assert_eq!(
        h.state().requests.take_external(),
        ["https://example.com/docs"]
    );
}

#[test]
fn no_engine_could_not_be_reached() {
    let mut h = harness(NoEngine);
    ask(&mut h, "Hi");
    assert!(has(&h, COULD_NOT_REACH));
    assert!(has(&h, "Something went wrong"));
}

#[test]
fn copy_reads_copied() {
    let mut h = harness(Fake::answering("answered"));
    ask(&mut h, "Hi");
    h.get_by_role_and_label(Role::Button, "Copy").click();
    h.step();
    let copied = h.output().platform_output.commands.iter().any(
        |c| matches!(c, egui::OutputCommand::CopyText(t) if *t == golden("answered", "reply")),
    );
    assert!(copied, "the answer's markdown is on the clipboard");
    h.run();
    h.get_by_role_and_label(Role::Button, "Copied");
}

#[test]
fn chips_send_their_question() {
    let mut h = harness(Fake::answering("answered"));
    h.get_by_role_and_label(Role::Button, ASK_SUGGESTIONS[1])
        .click();
    h.run();
    h.get_by_role_and_label(Role::Button, "Brief me").click();
    h.run();
    let turns = [
        Turn {
            role: TurnRole::User,
            text: ASK_SUGGESTIONS[1].to_owned(),
        },
        Turn {
            role: TurnRole::Lucid,
            text: golden("answered", "reply"),
        },
    ];
    assert_eq!(
        h.state().engine.bodies(),
        [
            request_body(ASK_SUGGESTIONS[1], &[], Ask::Question),
            request_body(BRIEF_QUESTION, &turns, Ask::Brief),
        ]
    );
}

#[test]
fn unread_when_answer_lands_hidden_and_escape_closes() {
    let mut h = harness(Fake::default());
    ask(&mut h, "Hi");
    h.state_mut().panel.close();
    h.state().engine.release(&golden("answered", "body"));
    h.run();
    assert!(h.state().panel.is_unread());
    h.state_mut().panel.open();
    assert!(!h.state().panel.is_unread());

    h.get_by_role_and_label(Role::MultilineTextInput, "Ask Lucid")
        .focus();
    h.run();
    h.key_press(Key::Escape);
    h.run();
    assert!(!h.state().panel.is_open());
    assert!(h.state_mut().panel.take_close_request());
    assert!(!h.state_mut().panel.take_close_request(), "taken once");
}

#[test]
fn escape_closes_with_a_panel_button_focused() {
    let mut h = harness(Fake::default());
    h.get_by_label(ASK_SUGGESTIONS[0]).focus();
    h.run();
    h.key_press(Key::Escape);
    h.run();
    assert!(
        !h.state().panel.is_open(),
        "focus on a chip is inside the panel"
    );
}

/// Snapshot and box audit of one state.
fn evidence(
    row: &str,
    theme_id: &str,
    size: Vec2,
    setup: fn(&mut Harness<'_, App<Fake>>),
) -> SnapshotResults {
    let palette = theme::palette(theme_id).expect("theme");
    let case = if row == "ASK-058" {
        "provider_http"
    } else {
        "answered"
    };
    let mut h = harness_with(Fake::answering(case), palette, size);
    setup(&mut h);
    let width = if size.x > 500.0 { "wide" } else { "narrow" };
    let name = format!("{row}-after-{theme_id}-{width}");
    let report = audit_harness(&h);
    assert!(report.is_clean(), "{name}: {report:?}");
    h.snapshot_options(&name, &SnapshotOptions::new().output_path(EVIDENCE));
    h.take_snapshot_results()
}

fn answered(h: &mut Harness<'_, App<Fake>>) {
    ask(h, "What are my fleet agents doing right now?");
}

#[test]
fn evidence_snapshots() {
    let mut results = SnapshotResults::new();
    for theme_id in ["lucid-dark", "lucid-light"] {
        for size in [WIDE, NARROW] {
            results.extend(evidence("ASK-016", theme_id, size, |_| {}));
            results.extend(evidence("ASK-055", theme_id, size, answered));
            results.extend(evidence("ASK-058", theme_id, size, answered));
        }
    }
    results.unwrap();
}

/// An engine whose Ask answer is fed line by line by the test.
#[derive(Debug, Default, Clone)]
struct Live {
    /// Each question's body and sink, oldest first.
    asks: Arc<Mutex<Vec<(String, StreamSink)>>>,
    /// How many reads the app has ended.
    detached: Arc<Mutex<usize>>,
}

impl Engine for Live {
    fn call(&self, _: EngineCall, reply: EngineReply) {
        reply(Err(EngineError::NotStarted));
    }

    fn is_running(&self) -> bool {
        true
    }

    fn stream(&self, call: StreamCall) -> EngineStream {
        let StreamCall::Lines { path, body } = call else {
            panic!("Ask Lucid opens no chat turn: {call:?}");
        };
        assert_eq!(path, ASK_PATH, "only the question streams");
        let (stream, sink) = EngineStream::new();
        let detached = Arc::clone(&self.detached);
        sink.on_detach(move || *detached.lock().expect("lock") += 1);
        self.asks.lock().expect("lock").push((body, sink));
        stream
    }
}

impl Live {
    fn line(&self, question: usize, line: &str) {
        self.asks.lock().expect("lock")[question]
            .1
            .line(line.to_owned());
    }

    fn detached(&self) -> usize {
        *self.detached.lock().expect("lock")
    }
}

const READING: &str = r#"{"type":"phase","phase":"reading"}"#;
const SCANNING: &str = r#"{"type":"phase","phase":"scanning"}"#;
const ASKING: &str = r#"{"type":"phase","phase":"asking","model":"anthropic/claude-haiku-5-5"}"#;
const WRITING: &str = r#"{"type":"phase","phase":"writing"}"#;
const REPLY: &str = r#"{"type":"reply","data":{"ok":true,"reply":"Two lanes are running.","seen":{"lanes":2,"tasks":0,"hits":0,"screen":0,"activity":0,"sessions":0},"withheld":[],"actions":[],"actionsDropped":0}}"#;

#[test]
fn each_phase_line_shows_before_the_reply_ends() {
    let engine = Live::default();
    let mut h = harness(engine.clone());
    ask(&mut h, "What now?");
    for (line, shown) in [
        (SCANNING, "Checking what he read with the security scanner"),
        (ASKING, "Asking claude-haiku-5-5"),
        (WRITING, "claude-haiku-5-5 is writing"),
    ] {
        engine.line(0, line);
        h.run();
        // The header's status line and the waiting line.
        assert_eq!(h.query_all_by_label(shown).count(), 2, "{shown}");
        assert!(ask_button_disabled(&h), "still out");
    }
    // The answer shows with its line, before the stream ends.
    engine.line(0, REPLY);
    h.run();
    assert!(has(&h, "Two lanes are running."));
    assert!(!ask_button_disabled(&h));
    assert!(h.query_by_label("Stop").is_none());
}

#[test]
fn a_stream_that_ends_without_a_reply_could_not_be_reached() {
    let engine = Live::default();
    let mut h = harness(engine.clone());
    ask(&mut h, "What now?");
    engine.line(0, READING);
    engine.asks.lock().expect("lock")[0].1.finish(Ok(()));
    h.run();
    assert!(has(&h, COULD_NOT_REACH));
}

#[test]
fn stop_ends_only_the_question_that_is_out() {
    let engine = Live::default();
    let mut h = harness(engine.clone());
    ask(&mut h, "First?");
    engine.line(0, READING);
    h.run();
    h.get_by_role_and_label(Role::Button, "Stop").click();
    h.run();
    assert_eq!(engine.detached(), 1, "the read ended");
    assert!(has(&h, "Stopped."));
    assert!(has(&h, IDLE_LINE));
    assert!(!ask_button_disabled(&h));
    // A late reply of the stopped question is not shown, and it is not history.
    engine.line(0, REPLY);
    ask(&mut h, "Second?");
    assert!(!has(&h, "Two lanes are running."));
    assert_eq!(
        without_screen(&engine.asks.lock().expect("lock")[1].0),
        request_body("Second?", &[], Ask::Question)
    );
    assert_eq!(engine.detached(), 1, "the second read is live");
    engine.line(1, REPLY);
    h.run();
    assert!(has(&h, "Two lanes are running."));
}

/// The app's own shell: rail to Ask Lucid, type, and the phases arrive as the engine sends them.
#[test]
fn the_shell_shows_phases_as_they_arrive() {
    let engine = Live::default();
    let mut h = Harness::builder().with_size(WIDE).build_ui_state(
        |ui, s: &mut Shell| s.ui(ui),
        Shell::new(Box::new(engine.clone())),
    );
    h.run();
    h.get_by_role_and_label(Role::Button, "Ask Lucid").click();
    h.run();
    h.get_by_role_and_label(Role::MultilineTextInput, "Ask Lucid")
        .focus();
    h.run();
    h.get_by_role_and_label(Role::MultilineTextInput, "Ask Lucid")
        .type_text("What now?");
    h.run();
    h.key_press(Key::Enter);
    h.run();
    engine.line(0, SCANNING);
    h.run();
    assert!(
        h.query_all_by_label("Checking what he read with the security scanner")
            .next()
            .is_some()
    );
    h.get_by_role_and_label(Role::Button, "Stop").click();
    h.run();
    assert_eq!(engine.detached(), 1);
}

#[test]
fn evidence_waiting() {
    let mut results = SnapshotResults::new();
    for theme_id in ["lucid-dark", "lucid-light"] {
        for (size, width) in [(WIDE, "wide"), (NARROW, "narrow")] {
            for (row, lines) in [
                ("ASK-015", &[SCANNING][..]),
                ("ASK-054", &[SCANNING, ASKING]),
            ] {
                let engine = Live::default();
                let palette = theme::palette(theme_id).expect("theme");
                let mut h = harness_with(engine.clone(), palette, size);
                ask(&mut h, "What are my fleet agents doing right now?");
                for l in lines {
                    engine.line(0, l);
                }
                h.run();
                let name = format!("{row}-after-{theme_id}-{width}");
                let report = audit_harness(&h);
                assert!(report.is_clean(), "{name}: {report:?}");
                h.snapshot_options(&name, &SnapshotOptions::new().output_path(EVIDENCE));
                results.extend(h.take_snapshot_results());
            }
        }
    }
    results.unwrap();
}
