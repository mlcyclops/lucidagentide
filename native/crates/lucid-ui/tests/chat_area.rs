// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The chat area inside the shell: a prompt typed into the real field and sent with Enter goes
//! to `/api/chat`, the NDJSON reply lands in the transcript, and a missing engine shows an honest
//! notice. Snapshot evidence in both themes, wide and narrow, with a clean box audit.

mod chat_fake;
mod lockdown_off;

use std::fmt;
use std::sync::{Arc, Mutex};

use chat_fake::stream_over;
use egui::accesskit::Role;
use egui::{Key, Vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::chat::ChatArea;
use lucid_ui::areas::{
    Area, AreaCtx, Engine, EngineCall, EngineError, EngineReply, EngineStream, Method, NoEngine,
    Requests, StreamCall,
};
use lucid_ui::shell::{MIN_SIZE, Shell};
use lucid_ui_kit::audit::audit_harness;

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(MIN_SIZE[0], MIN_SIZE[1]);
const STREAM: &str = include_str!("../../../fixtures/lucid-ui/chat/stream_basic.ndjson");
const POLICY_ON: &str =
    r#"{"ok":true,"data":{"enabled":true,"files":10,"bytes":26214400,"retentionDays":7}}"#;

/// Records every call. Answers it at once with `body`, or (`body` is `None`) holds the reply
/// until the test releases it.
#[derive(Default, Clone)]
struct FakeEngine {
    calls: Arc<Mutex<Vec<EngineCall>>>,
    body: Option<Arc<str>>,
    /// Per-test replies for workspace and policy reads.
    reads: std::collections::HashMap<&'static str, String>,
    held: Arc<Mutex<Vec<EngineReply>>>,
    needed: Arc<Mutex<usize>>,
}

impl fmt::Debug for FakeEngine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FakeEngine")
            .field("body", &self.body)
            .finish_non_exhaustive()
    }
}

impl FakeEngine {
    fn answering(body: &str) -> Self {
        Self {
            body: Some(Arc::from(body)),
            ..Self::default()
        }
    }

    /// Takes the held replies, oldest first.
    fn take_held(&self) -> Vec<EngineReply> {
        std::mem::take(&mut *self.held.lock().expect("held lock"))
    }
}

impl Engine for FakeEngine {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        if let Some(body) = self.reads.get(call.path.as_str()) {
            return reply(Ok(body.clone()));
        }
        if let Some(body) = lockdown_off::answer(&call.path) {
            return reply(Ok(body.to_owned()));
        }
        // The composer asks for the attachment policy on its first frame; these tests count only
        // the chat routes (tests/chat_attach.rs covers the policy). It answers enabled, as shipped.
        if call.path == "/api/attachments/policy" {
            return reply(Ok(POLICY_ON.to_owned()));
        }
        // Nor the shell's own reads (the voice settings, the bell, What's new, startup recovery, the
        // frame, the sessions sidebar, the share), which get no answer here.
        if [
            "/api/attention?names=app",
            "/api/build-info",
            "/api/left-out",
            "/api/settings",
            "/api/voice-settings",
            "/api/auth",
            "/api/config",
            "/api/memory",
            "/api/security",
            "/api/sessions",
            "/api/session/busy",
            "/api/workspace",
            // The vault area asks for a waiting secret request on every screen.
            "/api/secret/pending",
            "/api/recovery/state",
            "/api/collab/status",
            "/api/asksage",
            "/api/managed",
        ]
        .contains(&call.path.as_str())
            || call.path.starts_with("/api/net-status")
        {
            return reply(Err(EngineError::NotStarted));
        }
        // Nor the word that somebody is in front of the window; `needed` counts it.
        if call.path == "/api/needed" {
            *self.needed.lock().expect("needed lock") += 1;
            return;
        }
        // So does the title bar repo chip (tests/repo_git_repo_chip.rs covers it). No repo here.
        if call.path == "/api/repo/context" {
            return reply(Ok(r#"{"ok":true,"data":null}"#.to_owned()));
        }
        self.calls.lock().expect("calls lock").push(call);
        match &self.body {
            Some(body) => reply(Ok(body.to_string())),
            None => self.held.lock().expect("held lock").push(reply),
        }
    }

    fn is_running(&self) -> bool {
        true
    }

    fn stream(&self, call: StreamCall) -> EngineStream {
        stream_over(self, call)
    }
}

fn harness(engine: Box<dyn Engine>, theme: &str, size: Vec2) -> Harness<'static, Shell> {
    let mut shell = Shell::new(engine);
    shell.set_theme(theme);
    let mut h = Harness::builder()
        .with_size(size)
        // Several timers of the window may fall due one after the other.
        .with_max_steps(16)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    h.run();
    h
}

fn send<S>(h: &mut Harness<'static, S>, prompt: &str) {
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
    let engine = FakeEngine::answering(STREAM);
    let calls = Arc::clone(&engine.calls);
    let mut h = harness(Box::new(engine), "lucid-dark", WIDE);
    send(&mut h, "What is 2 + 2?");
    let calls = calls.lock().expect("calls lock");
    assert_eq!(calls.len(), 1, "one call: {calls:?}");
    assert_eq!(calls[0].method, Method::Post);
    assert_eq!(calls[0].path, "/api/chat");
    let body: serde_json::Value =
        serde_json::from_str(calls[0].body.as_deref().unwrap_or_default()).expect("JSON body");
    assert_eq!(body["text"], "What is 2 + 2?");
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
fn send_is_disabled_until_the_composer_has_text() {
    // APPA-402
    let mut h = harness(Box::new(FakeEngine::default()), "lucid-dark", WIDE);
    assert!(
        h.get_by_label("Send").accesskit_node().is_disabled(),
        "empty composer"
    );
    h.get_by_role(Role::MultilineTextInput).focus();
    h.run();
    h.get_by_role(Role::MultilineTextInput).type_text("   ");
    h.run();
    assert!(
        h.get_by_label("Send").accesskit_node().is_disabled(),
        "whitespace only"
    );
    h.get_by_role(Role::MultilineTextInput).type_text("hi");
    h.run();
    assert!(
        !h.get_by_label("Send").accesskit_node().is_disabled(),
        "text enables Send"
    );
}

#[test]
fn without_an_engine_the_message_waits_and_says_so() {
    let mut h = harness(Box::new(NoEngine), "lucid-dark", WIDE);
    send(&mut h, "hello");
    assert!(h.query_by_label("next turn").is_some(), "it waits");
    assert!(
        h.query_by_label_contains("The engine is not ready yet")
            .is_some()
    );
}

#[test]
fn stop_then_late_reply_adds_no_turn() {
    let engine = FakeEngine::default();
    let (calls, held) = (Arc::clone(&engine.calls), engine.clone());
    let mut h = harness(Box::new(engine), "lucid-dark", WIDE);
    send(&mut h, "What is 2 + 2?");
    h.get_by_label("Stop").click();
    h.run();
    {
        let calls = calls.lock().expect("calls lock");
        assert_eq!(calls.len(), 2, "{calls:?}");
        assert_eq!(calls[1].path, "/api/chat/cancel");
    }
    let mut replies = held.take_held().into_iter();
    let (chat, cancel) = (
        replies.next().expect("chat"),
        replies.next().expect("cancel"),
    );
    cancel(Ok("{}".to_owned()));
    chat(Ok(STREAM.to_owned()));
    h.run();
    assert!(
        h.query_by_label_contains("The answer is").is_none(),
        "a stale reply after Stop adds nothing"
    );
    assert!(h.query_by_label("Send").is_some(), "settled by the cancel");
}

#[test]
fn enter_while_running_stages_the_prompt() {
    let engine = FakeEngine::default();
    let calls = Arc::clone(&engine.calls);
    let mut h = harness(Box::new(engine), "lucid-dark", WIDE);
    send(&mut h, "first");
    h.get_by_role(Role::MultilineTextInput).type_text("more");
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.get_by_label("Queue for next turn").click();
    h.run();
    let value = h.get_by_role(Role::MultilineTextInput).value();
    assert_eq!(value.as_deref(), Some(""));
    assert!(
        h.query_by_label("next turn").is_some(),
        "staged above the composer"
    );
    assert_eq!(calls.lock().expect("calls lock").len(), 1, "nothing sent");
}

#[test]
fn dropped_stream_shows_a_notice_not_answer_text() {
    // What the stream delivers once its re-attach tries ran out.
    let engine = FakeEngine::answering(concat!(
        r#"{"type":"token","text":"partial"}"#,
        "\n",
        r#"{"type":"connection","state":"failed","message":"[connection to the engine dropped mid-turn - gone]"}"#,
        "\n"
    ));
    let mut h = harness(Box::new(engine), "lucid-dark", WIDE);
    send(&mut h, "q");
    assert!(
        h.query_by_label_contains("connection to the engine dropped mid-turn")
            .is_some(),
        "notice shown"
    );
    assert!(h.query_by_label("partial").is_some(), "answer text alone");
    // app.ts showTurnReconnect: the turn may still run, so the composer stays held on Stop.
    assert!(h.query_by_label("Stop").is_some(), "turn held until Stop");
}

#[test]
fn prompt_is_sent_trimmed() {
    let engine = FakeEngine::answering(STREAM);
    let calls = Arc::clone(&engine.calls);
    let mut h = harness(Box::new(engine), "lucid-dark", WIDE);
    send(&mut h, "  hello \t");
    let calls = calls.lock().expect("calls lock");
    let body: serde_json::Value =
        serde_json::from_str(calls[0].body.as_deref().unwrap_or_default()).expect("JSON body");
    assert_eq!(body["text"], "hello");
}

#[test]
fn failed_send_holds_the_turn_until_stop() {
    let engine = FakeEngine::default();
    let held = engine.clone();
    let mut h = harness(Box::new(engine), "lucid-dark", WIDE);
    send(&mut h, "q");
    let chat = held.take_held().pop().expect("chat");
    chat(Err(EngineError::Failed("timed out".to_owned())));
    h.run();
    assert!(h.query_by_label("Stop").is_some(), "held: the turn may run");
    h.get_by_label("Stop").click();
    h.run();
    let cancel = held.take_held().pop().expect("cancel");
    cancel(Ok("{}".to_owned()));
    h.run();
    assert!(h.query_by_label("Send").is_some(), "released by Stop");
}

#[test]
fn a_failed_stop_can_be_reconnected_to_the_reply() {
    let engine = FakeEngine::default();
    let held = engine.clone();
    let mut h = harness(Box::new(engine), "lucid-dark", WIDE);
    send(&mut h, "What is 2 + 2?");
    h.get_by_label("Stop").click();
    h.run();
    let cancel = held.take_held().pop().expect("cancel");
    cancel(Err(EngineError::Failed("timed out".to_owned())));
    h.run();
    assert!(h.query_by_label("Stop").is_some(), "still running");
    // Stop ended the read (bridge.ts `cancelChat`); Reconnect adopts the turn again.
    h.get_by_label("Reconnect").click();
    h.run();
    let attach = held.take_held().pop().expect("attach");
    attach(Ok(STREAM.to_owned()));
    h.run();
    assert!(
        h.query_by_label_contains("The answer is").is_some(),
        "the real reply is kept"
    );
    assert!(h.query_by_label("Send").is_some(), "settled by its done");
}

/// The chat area alone, with its own request queue, so a test reads what it asked of the shell.
struct Direct {
    area: ChatArea,
    requests: Requests,
    engine: FakeEngine,
}

#[test]
fn transcript_links_go_through_open_external() {
    const LINKS: &str = "{\"type\":\"done\",\"text\":\"[docs](https://techlead187.com/docs)\\n\\n[bad](https://user@evil.example/)\\n\\n[js](javascript:alert(1))\"}\n";
    let state = Direct {
        area: ChatArea::default(),
        requests: Requests::default(),
        engine: FakeEngine::answering(LINKS),
    };
    let mut h = Harness::builder().with_size(WIDE).build_ui_state(
        |ui, s: &mut Direct| {
            let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &s.requests, &s.engine);
            s.area.composer_ui(ui, &ctx);
            s.area.ui(ui, &ctx);
        },
        state,
    );
    h.run();
    send(&mut h, "links");

    h.get_by_label("docs").click();
    h.run();
    assert_eq!(
        h.state().requests.take_external(),
        ["https://techlead187.com/docs"]
    );

    h.get_by_label("bad").click();
    h.run();
    assert!(
        h.state().requests.take_external().is_empty(),
        "userinfo refused"
    );
    let toasts = h.state().requests.take_toasts();
    assert_eq!(toasts.len(), 1, "{toasts:?}");
    assert_eq!(toasts[0].title, "Link not opened");

    // The kit drops a `javascript:` href, so the text is plain and a press opens nothing.
    h.get_by_label("js").click();
    h.run();
    assert!(
        h.state().requests.take_external().is_empty(),
        "javascript refused"
    );
}

#[derive(Clone, Copy)]
enum Viewer {
    Installed,
    Missing,
}

fn document_chat(
    size: Vec2,
    href: &str,
    viewer: Viewer,
) -> (Harness<'static, Direct>, std::sync::mpsc::Receiver<String>) {
    let reply = serde_json::json!({"type": "done", "text": format!("[Read report]({href})")});
    let mut engine = FakeEngine::answering(&reply.to_string());
    engine.reads.insert(
        "/api/managed",
        r#"{"ok":true,"data":{"chatDocumentsBlocked":false}}"#.to_owned(),
    );
    let state = Direct {
        area: ChatArea::default(),
        requests: Requests::default(),
        engine,
    };
    let (tx, rx) = std::sync::mpsc::channel();
    let mut opener =
        matches!(viewer, Viewer::Installed).then(|| lucid_ui::areas::preview::Desktop {
            views: None,
            show_in_folder: Arc::new(|_| panic!("a document is not a folder")),
            open_file: Arc::new(move |path| tx.send(path.to_owned()).is_ok()),
        });
    let mut h = Harness::builder()
        .with_size(size)
        .with_step_dt(0.2)
        .build_ui_state(
            move |ui, s: &mut Direct| {
                if let Some(desktop) = opener.take() {
                    desktop.install(ui.ctx());
                }
                let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &s.requests, &s.engine);
                s.area.composer_ui(ui, &ctx);
                s.area.ui(ui, &ctx);
            },
            state,
        );
    h.run();
    send(&mut h, "links");
    (h, rx)
}

fn press_document(h: &mut Harness<'_, Direct>, label: &str) {
    h.get_by_label(label).click();
    // Allow the dialog's first paint, movement and half-second input guard to settle.
    h.run_steps(7);
    assert!(
        h.state().requests.take_external().is_empty(),
        "document reached the URL opener"
    );
    assert!(
        !h.output()
            .platform_output
            .commands
            .iter()
            .any(|c| matches!(c, egui::OutputCommand::OpenUrl(_))),
        "document escaped to egui"
    );
}

#[test]
fn document_outside_workspace_needs_a_new_decision_each_time() {
    let temp = std::env::temp_dir().canonicalize().expect("temp directory");
    let temp = std::path::Path::new(
        temp.to_str()
            .expect("temp path")
            .trim_start_matches(r"\\?\"),
    );
    for (i, size) in [WIDE, NARROW].into_iter().enumerate() {
        let path = temp.join(format!("lucid report {}-{i}.txt", std::process::id()));
        let href = url::Url::from_file_path(&path).expect("file URI");
        let (mut h, opened) = document_chat(size, href.as_str(), Viewer::Installed);
        press_document(&mut h, "Read report");
        // The file is not there yet. The question shows the decoded path, not the label or URI.
        h.get_by_label(path.to_str().expect("path"));
        let report = audit_harness(&h);
        assert!(report.is_clean(), "{report:?}");
        press_document(&mut h, "Cancel");
        assert!(h.query_by_label("Open once").is_none());
        assert_eq!(h.state().requests.take_toasts().len(), 0);
        assert!(opened.try_recv().is_err());

        press_document(&mut h, "Read report");
        std::fs::File::create_new(&path).expect("create only after the question");
        press_document(&mut h, "Open once");
        let actual = opened.recv_timeout(std::time::Duration::from_secs(3));
        std::fs::remove_file(&path).expect("remove report");
        assert_eq!(
            actual.expect("native handoff"),
            path.to_str().expect("path")
        );
        h.run_steps(2);
        press_document(&mut h, "Read report");
        h.get_by_label("Open once");
        h.key_press(Key::Escape);
        h.run_steps(3);
        assert!(h.query_by_label("Open once").is_none());
        assert!(opened.try_recv().is_err());
    }
}

#[test]
fn document_uses_the_current_workspace_and_drops_a_stale_question() {
    let root = std::env::temp_dir();
    let (mut h, opened) = document_chat(WIDE, "draft.md", Viewer::Installed);
    h.state_mut().engine.reads.insert(
        "/api/workspace",
        serde_json::json!({"ok":true,"data":{"current":root}}).to_string(),
    );
    press_document(&mut h, "Read report");
    h.get_by_label(root.join("draft.md").to_str().expect("path"));
    let s = h.state_mut();
    let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &s.requests, &s.engine);
    s.area
        .on_event(&lucid_ui::areas::ShellEvent::SessionReset, &ctx);
    h.run_steps(3);
    assert!(h.query_by_label("Open once").is_none());
    assert!(opened.try_recv().is_err());
}

#[test]
fn document_refuses_missing_desktop_and_rechecks_policy_on_approval() {
    let href = url::Url::from_file_path(std::env::temp_dir().join("notes.txt")).expect("file URI");
    let (mut h, _) = document_chat(WIDE, href.as_str(), Viewer::Missing);
    press_document(&mut h, "Read report");
    assert!(
        h.state()
            .requests
            .take_toasts()
            .iter()
            .any(|t| t.desc.contains("unavailable"))
    );
    assert!(h.query_by_label("Open once").is_none());

    let (mut h, opened) = document_chat(WIDE, href.as_str(), Viewer::Installed);
    for policy in [
        r#"{"ok":true,"data":{"chatDocumentsBlocked":true}}"#,
        r#"{"ok":true,"data":{"asksageOnly":false}}"#,
        r#"{"ok":false,"data":{"chatDocumentsBlocked":false}}"#,
        r#"{"ok":true,"data":{"chatDocumentsBlocked":"false"}}"#,
    ] {
        press_document(&mut h, "Read report");
        h.state_mut()
            .engine
            .reads
            .insert("/api/managed", policy.to_owned());
        press_document(&mut h, "Open once");
        assert!(
            h.state()
                .requests
                .take_toasts()
                .iter()
                .any(|t| t.desc.contains("policy")),
            "{policy}"
        );
        assert!(opened.try_recv().is_err());
    }
}

#[test]
fn a_part_that_did_not_load_is_named_in_a_toast() {
    const LEFT_OUT: &str = "{\"type\":\"extension-left-out\",\"name\":\"the second opinion on answers (judgment_extension)\"}\n{\"type\":\"done\",\"text\":\"ok\"}\n";
    let state = Direct {
        area: ChatArea::default(),
        requests: Requests::default(),
        engine: FakeEngine::answering(LEFT_OUT),
    };
    let mut h = Harness::builder().with_size(WIDE).build_ui_state(
        |ui, s: &mut Direct| {
            let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &s.requests, &s.engine);
            s.area.composer_ui(ui, &ctx);
            s.area.ui(ui, &ctx);
        },
        state,
    );
    h.run();
    send(&mut h, "hi");

    let toasts = h.state().requests.take_toasts();
    assert_eq!(toasts.len(), 1, "{toasts:?}");
    assert_eq!(toasts[0].title, "A part of LUCID did not load");
    assert_eq!(
        toasts[0].desc,
        "Not available in this session: the second opinion on answers (judgment_extension). Everything that protects the session is. Reinstall LUCID to repair it."
    );
}

fn evidence(name: &str, theme: &str, size: Vec2) {
    let mut h = harness(Box::new(FakeEngine::answering(STREAM)), theme, size);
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

/// `docs/parity/lean-start.md`: a window in front has omp started once; one behind others starts nothing.
#[test]
fn the_window_in_front_has_omp_started() {
    for in_front in [true, false] {
        let engine = FakeEngine::answering(STREAM);
        let needed = Arc::clone(&engine.needed);
        let mut shell = Shell::new(Box::new(engine));
        shell.set_theme("lucid-dark");
        let mut h = Harness::builder()
            .with_size(WIDE)
            .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
        // Building it has drawn it: one that was in front the whole time has told by now.
        *needed.lock().expect("needed lock") = 0;
        h.input_mut().focused = false;
        h.run_steps(5);
        assert_eq!(*needed.lock().expect("needed lock"), 0);
        // More than a minute, so that the first word does not count any more.
        h.input_mut().time = Some(100.0);
        h.step();
        h.input_mut().focused = in_front;
        for i in 0..20_u8 {
            h.input_mut().time = Some(100.1 + f64::from(i));
            h.step();
        }
        assert_eq!(*needed.lock().expect("needed lock"), usize::from(in_front));
    }
}
