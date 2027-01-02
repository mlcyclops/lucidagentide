// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Sharing as the whole window has it, against a fake engine: a guest who drives the host's
//! conversation (COLLAB-093, 095..097), the live dot on the rail (APPA-051), joining and driving
//! someone else's session (COLLAB-046, 109..112, 272, 279) and sending a preview to a phone
//! (APPC-107, 108).

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};

use base64::Engine as _;
use egui::accesskit::Role;
use egui::{Key, Vec2};
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotOptions, SnapshotResults};
use lucid_ui::areas::jobs::about::{UpdatePhase, UpdateState};
use lucid_ui::areas::{
    AreaId, Engine, EngineCall, EngineError, EngineReply, EngineStream, StreamCall, StreamSink,
};
use lucid_ui::shell::Shell;
use lucid_ui_kit::audit::audit_harness;
use serde_json::{Value, json};

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(940.0, 600.0);
const INVITE: &str = "wss://relay.example/r/room1.s3cr3tk3y";
const PIXEL: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "independent switches of a fake"
)]
#[derive(Debug, Default)]
struct World {
    live: bool,
    edit: bool,
    /// Inboxes, front first; then empty ones.
    inbox: VecDeque<Value>,
    /// `error` for a path.
    refuse: Option<(&'static str, &'static str)>,
    /// Never answer this path, unless [`Fake::answer_held`] does.
    silent: Option<&'static str>,
    /// Never answer this path either.
    silent_too: Option<&'static str>,
    held: Held,
    /// The folder the engine works in.
    folder: String,
    /// The engine keeps its folder whatever is asked.
    keeps_folder: bool,
    /// Whether the previewed file opens.
    resolves: bool,
    /// Whether `/api/collab/preview` reached a guest.
    delivered: bool,
    calls: Vec<(String, String)>,
    /// The turns sent, and their streams.
    turns: Vec<(lucid_api::SendPrompt, StreamSink)>,
    joins: Vec<StreamSink>,
}

/// Replies not given yet, oldest first.
#[derive(Default)]
struct Held(Vec<lucid_ui::areas::EngineReply>);

impl std::fmt::Debug for Held {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Held({})", self.0.len())
    }
}

#[derive(Debug, Clone, Default)]
struct Fake(Arc<Mutex<World>>);

impl Fake {
    fn with(change: impl FnOnce(&mut World)) -> Self {
        let fake = Self::default();
        change(&mut lock(&fake.0));
        fake
    }

    fn sent(&self, path: &str) -> Vec<Value> {
        lock(&self.0)
            .calls
            .iter()
            .filter(|(p, _)| p == path)
            .map(|(_, b)| serde_json::from_str(b).unwrap_or_default())
            .collect()
    }

    /// Gives the oldest held reply a plain success.
    fn answer_held(&self) {
        let reply = lock(&self.0).held.0.remove(0);
        reply(Ok(json!({"ok": true, "data": {"sent": true}}).to_string()));
    }

    fn prompts(&self) -> Vec<(String, Option<String>, usize)> {
        lock(&self.0)
            .turns
            .iter()
            .map(|(p, _)| (p.text.clone(), p.from.clone(), p.images.len()))
            .collect()
    }

    /// Ends the last turn.
    fn finish_turn(&self) {
        let w = lock(&self.0);
        let (_, sink) = w.turns.last().expect("a turn");
        sink.push(lucid_api::ChatEvent::from_value(
            json!({"type": "done", "text": "ok"}),
        ));
        sink.finish(Ok(()));
    }

    /// A frame of the joined session.
    fn frame(&self, frame: &Value) {
        lock(&self.0)
            .joins
            .last()
            .expect("a join")
            .line(frame.to_string());
    }
}

impl World {
    fn status(&self) -> Value {
        json!({
            "active": self.live, "allowEdit": self.edit, "participantCount": 0,
            "participants": [], "relay": null,
        })
    }

    fn answer(&mut self, path: &str, body: &Value) -> Result<Value, EngineError> {
        Ok(match path {
            "/api/collab/status" => self.status(),
            "/api/collab/stop" => {
                self.live = false;
                self.status()
            }
            "/api/collab/guest-inbox" => self.inbox.pop_front().unwrap_or_else(
                || json!({"prompt": null, "abort": false, "model": null, "workspace": null}),
            ),
            "/api/setConfig" => json!([{
                "id": "model", "currentValue": body["value"],
                "options": [{"value": "a/two", "name": "Two"}],
            }]),
            "/api/workspace" => {
                if let (Some(path), false) = (body["path"].as_str(), self.keeps_folder) {
                    path.clone_into(&mut self.folder);
                }
                json!({"current": self.folder, "name": self.folder, "isGit": true, "recent": []})
            }
            "/api/collab/guest-prompt" => json!({"sent": true}),
            "/api/collab/guest-abort" => json!({"aborted": true}),
            "/api/collab/leave" => json!({"left": true}),
            "/api/collab/preview" => json!({"sent": self.delivered}),
            p if p.starts_with("/api/preview/probe") => json!({"resolves": self.resolves}),
            p if p.starts_with("/api/preview/file") => {
                json!({"kind": "text", "label": "notes.txt", "html": "one\ntwo", "mime": "x"})
            }
            other => return Err(EngineError::Failed(format!("not scripted: {other}"))),
        })
    }
}

impl Engine for Fake {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        // The badge says nothing of a mode that is not full auto.
        if call.path == "/api/modes" {
            return reply(Ok(r#"{"ok":true,"data":{"ui":"plan"}}"#.to_owned()));
        }
        let body = call.body.unwrap_or_default();
        let answer = {
            let mut w = lock(&self.0);
            w.calls.push((call.path.clone(), body.clone()));
            if [w.silent, w.silent_too].contains(&Some(call.path.as_str())) {
                w.held.0.push(reply);
                return;
            }
            let body = serde_json::from_str(&body).unwrap_or_default();
            match w.refuse {
                Some((path, why)) if path == call.path => {
                    Ok(json!({"ok": false, "error": why}).to_string())
                }
                _ => w
                    .answer(&call.path, &body)
                    .map(|data| json!({"ok": true, "data": data}).to_string()),
            }
        };
        reply(answer);
    }

    fn is_running(&self) -> bool {
        true
    }

    fn stream(&self, call: StreamCall) -> EngineStream {
        let (stream, sink) = EngineStream::new();
        let mut w = lock(&self.0);
        match call {
            StreamCall::Send(prompt) => {
                sink.on_cancel(|sink| {
                    sink.finish(Ok(()));
                    sink.stopped(Ok(()));
                });
                w.turns.push((prompt, sink));
            }
            StreamCall::Lines { path, body } => {
                w.calls.push((path, body));
                w.joins.push(sink);
            }
            _ => sink.finish(Err(EngineError::NotStarted)),
        }
        stream
    }
}

type H = Harness<'static, Shell>;

fn window_at(engine: &Fake, theme: &str, size: Vec2) -> H {
    let mut shell = Shell::new(Box::new(engine.clone()));
    shell.set_theme(theme);
    let mut h = Harness::builder()
        .with_size(size)
        .with_step_dt(0.05)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    h.run_steps(6);
    h
}

fn window(engine: &Fake) -> H {
    window_at(engine, "lucid-dark", WIDE)
}

fn has(h: &H, label: &str) -> bool {
    h.query_all_by_label(label).next().is_some()
}

/// Whether anything on screen, a toast included, holds `part`.
fn says(h: &H, part: &str) -> bool {
    h.query_all_by_label_contains(part).next().is_some()
}

fn click(h: &mut H, label: &str) {
    h.get_by_role_and_label(Role::Button, label).click();
    h.run_steps(4);
}

/// "Send to phone" in the Preview's More menu.
fn to_phone(h: &mut H) {
    click(h, "More preview actions");
    h.get_by_role_and_label(Role::MenuItem, "Send to phone")
        .click();
}

fn type_into(h: &mut H, field: &str, text: &str) {
    h.get_by_role_and_label(Role::TextInput, field).focus();
    h.run_steps(2);
    h.get_by_role_and_label(Role::TextInput, field)
        .type_text(text);
    h.run_steps(2);
}

/// Past the next inbox read (2 s).
fn next_read(h: &mut H) {
    h.run_steps(48);
}

fn asks(prompt: &Value) -> Value {
    json!({"prompt": prompt, "abort": false, "model": null, "workspace": null})
}

fn driven() -> Fake {
    Fake::with(|w| {
        w.live = true;
        w.edit = true;
        w.folder = "/work/one".into();
    })
}

/// Types into the message box and sends.
fn compose(h: &mut H, text: &str) {
    h.get_by_role(Role::MultilineTextInput).focus();
    h.run_steps(2);
    h.get_by_role(Role::MultilineTextInput).type_text(text);
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(4);
}

#[test]
fn a_guests_prompt_runs_once_as_their_own_and_leaves_the_draft_alone() {
    let engine = driven();
    let mut h = window(&engine);
    assert!(has(&h, "A share is live"));
    lock(&engine.0).inbox.push_back(asks(&json!({
        "text": "run the tests", "from": "Priya",
        "images": [PIXEL, "data:text/html,<b>x</b>", "https://example.com/x.png"],
    })));
    next_read(&mut h);
    // One picture is one; what is no picture was left out.
    assert_eq!(
        engine.prompts(),
        [("run the tests".to_owned(), Some("Priya".to_owned()), 1)]
    );
    assert!(says(&h, "Running Priya's prompt"));
    next_read(&mut h);
    assert_eq!(engine.prompts().len(), 1);
}

#[test]
fn nothing_is_read_while_guests_may_only_watch() {
    let engine = Fake::with(|w| w.live = true);
    let mut h = window(&engine);
    lock(&engine.0)
        .inbox
        .push_back(asks(&json!({"text": "rm", "from": "x"})));
    next_read(&mut h);
    next_read(&mut h);
    assert_eq!(engine.sent("/api/collab/guest-inbox"), Vec::<Value>::new());
    assert_eq!(engine.prompts(), []);
}

#[test]
fn a_prompt_that_comes_mid_turn_waits_for_the_end_and_can_be_dropped() {
    let engine = driven();
    let mut h = window(&engine);
    let ask = |text: &str| asks(&json!({"text": text, "from": "Priya"}));
    lock(&engine.0).inbox.push_back(ask("first"));
    next_read(&mut h);
    lock(&engine.0).inbox.extend([ask("second"), ask("third")]);
    next_read(&mut h);
    next_read(&mut h);
    assert_eq!(engine.prompts().len(), 1);
    assert!(says(&h, "Priya's prompt is waiting: second"));
    h.get_all_by_role_and_label(Role::Button, "Drop")
        .last()
        .expect("a second one")
        .click();
    h.run_steps(3);
    engine.finish_turn();
    h.run_steps(6);
    let texts: Vec<String> = engine.prompts().into_iter().map(|p| p.0).collect();
    assert_eq!(texts, ["first", "second"]);
    engine.finish_turn();
    h.run_steps(6);
    assert_eq!(engine.prompts().len(), 2);
}

#[test]
fn a_waiting_prompt_is_dropped_with_the_share() {
    let engine = driven();
    let mut h = window(&engine);
    let ask = |text: &str| asks(&json!({"text": text, "from": "Priya"}));
    lock(&engine.0).inbox.push_back(ask("first"));
    next_read(&mut h);
    lock(&engine.0).inbox.push_back(ask("second"));
    next_read(&mut h);
    click(&mut h, "Share session (live)");
    click(&mut h, "Stop sharing");
    assert!(!has(&h, "A share is live"));
    engine.finish_turn();
    h.run_steps(20);
    assert_eq!(engine.prompts().len(), 1);
}

#[test]
fn a_waiting_prompt_waits_while_the_share_stops() {
    let engine = driven();
    let mut h = window(&engine);
    let ask = |text: &str| asks(&json!({"text": text, "from": "Priya"}));
    lock(&engine.0).inbox.push_back(ask("first"));
    next_read(&mut h);
    lock(&engine.0).inbox.push_back(ask("second"));
    next_read(&mut h);
    lock(&engine.0).silent = Some("/api/collab/stop");
    click(&mut h, "Share session (live)");
    h.get_by_role_and_label(Role::Button, "Stop sharing")
        .click();
    h.step();
    // The turn ends right after the press, before the engine answers the stop.
    engine.finish_turn();
    h.run_steps(20);
    assert_eq!(engine.prompts().len(), 1);
    assert!(!has(&h, "Run now"));
}

#[test]
fn a_waiting_prompt_still_waits_when_the_stop_got_no_answer() {
    let engine = driven();
    let mut h = window(&engine);
    let ask = |text: &str| asks(&json!({"text": text, "from": "Priya"}));
    lock(&engine.0).inbox.push_back(ask("first"));
    next_read(&mut h);
    lock(&engine.0).inbox.push_back(ask("second"));
    next_read(&mut h);
    lock(&engine.0).silent = Some("/api/collab/stop");
    click(&mut h, "Share session (live)");
    click(&mut h, "Stop sharing");
    engine.finish_turn();
    // Nothing answers: the share may or may not have ended.
    lock(&engine.0).silent_too = Some("/api/collab/status");
    // Past the 30 s the stop may take.
    h.run_steps(660);
    assert_eq!(engine.prompts().len(), 1, "the second prompt never ran");
}

#[test]
fn an_inbox_read_before_a_stop_runs_nothing_after_it() {
    let engine = driven();
    let mut h = window(&engine);
    click(&mut h, "Share session (live)");
    lock(&engine.0).silent = Some("/api/collab/stop");
    lock(&engine.0)
        .inbox
        .push_back(asks(&json!({"text": "late", "from": "Priya"})));
    click(&mut h, "Stop sharing");
    next_read(&mut h);
    next_read(&mut h);
    assert_eq!(engine.prompts(), []);
}

#[test]
fn a_guest_stops_the_turn() {
    let engine = driven();
    let mut h = window(&engine);
    compose(&mut h, "work");
    assert_eq!(engine.prompts(), [("work".to_owned(), None, 0)]);
    lock(&engine.0)
        .inbox
        .push_back(json!({"prompt": null, "abort": true, "model": null, "workspace": null}));
    next_read(&mut h);
    assert!(says(&h, "Guest asked to stop"));
    // Stopped for real: the next prompt is sent, not staged.
    compose(&mut h, "again");
    assert_eq!(engine.prompts().len(), 2);
}

#[test]
fn a_guests_model_and_folder_are_switched_once_and_named_when_the_engine_did_it() {
    let model = json!({
        "prompt": null, "abort": false, "workspace": null,
        "model": {"value": "a/two", "from": "Priya"},
    });
    let folder = json!({
        "prompt": null, "abort": false, "model": null,
        "workspace": {"path": "/work/two", "from": "Priya"},
    });
    let engine = driven();
    let mut h = window(&engine);
    lock(&engine.0).inbox.push_back(model.clone());
    next_read(&mut h);
    assert_eq!(
        engine.sent("/api/setConfig"),
        [json!({"configId": "model", "value": "a/two"})]
    );
    // A guest's pick is not the host's default for the next start.
    assert_eq!(engine.sent("/api/model/chosen"), Vec::<Value>::new());
    assert!(says(&h, "Priya switched the model"));
    lock(&engine.0).inbox.push_back(folder.clone());
    next_read(&mut h);
    assert!(says(&h, "Priya switched the folder"));

    let engine = driven();
    {
        let mut w = lock(&engine.0);
        w.keeps_folder = true;
        w.refuse = Some(("/api/setConfig", "no such model"));
    }
    let mut h = window(&engine);
    lock(&engine.0).inbox.push_back(model);
    next_read(&mut h);
    assert!(says(&h, "Priya could not switch the model"));
    lock(&engine.0).inbox.push_back(folder);
    next_read(&mut h);
    assert!(says(&h, "Priya could not switch the folder"));
    assert!(!says(&h, "Priya switched"));
}

#[expect(clippy::fn_params_excessive_bools, reason = "the field of the frame")]
fn welcome(read_only: bool) -> Value {
    json!({
        "kind": "welcome", "readOnly": read_only,
        "header": {"sessionId": "s", "title": "Release 2.1", "model": "opus", "hostName": "mira", "startedAt": 1},
        "transcript": [
            {"role": "user", "text": "Fix the flaky login test."},
            {"role": "assistant", "text": "The test races the token refresh. I will wait for it."},
        ],
        "participants": [{"name": "you", "access": "view"}, {"name": "sam", "access": "view"}],
    })
}

fn event(e: &Value) -> Value {
    json!({"kind": "event", "event": e})
}

fn join(engine: &Fake, h: &mut H) {
    click(h, "Share session (live)");
    click(h, "Join someone else's session");
    type_into(h, "Invite link", INVITE);
    click(h, "Connect");
    let sent = engine.sent("/api/collab/join");
    assert_eq!(sent, [json!({ "link": INVITE })], "one join, by the link");
}

/// A joined session at work.
fn stream_some(engine: &Fake) {
    for e in [
        json!({"type": "thinking", "text": "The refresh is async."}),
        json!({"type": "tool", "name": "edit", "detail": "", "code": {"path": "tests/login.rs"}}),
        json!({"type": "subagent", "agent": "tester", "title": "run it 50 times"}),
        json!({"type": "block", "tool": "bash", "reason": "network access"}),
        json!({"type": "token", "text": "Waiting for the refresh now."}),
    ] {
        engine.frame(&event(&e));
    }
}

#[test]
fn an_empty_invite_is_refused_and_a_joined_session_streams_in() {
    let engine = Fake::default();
    let mut h = window(&engine);
    click(&mut h, "Share session (live)");
    click(&mut h, "Join someone else's session");
    click(&mut h, "Connect");
    assert!(has(&h, "Paste the invite link you were sent."));
    type_into(&mut h, "Invite link", INVITE);
    click(&mut h, "Connect");
    assert!(has(&h, "Waiting for the host\u{2026}"));
    engine.frame(&welcome(true));
    stream_some(&engine);
    h.run_steps(3);
    assert!(has(&h, "Watching \u{b7} Release 2.1"));
    assert!(has(&h, "Watching Release 2.1 \u{b7} mira \u{b7} opus"));
    assert!(has(&h, "2 watching") && has(&h, "read-only"));
    for line in [
        "Fix the flaky login test.",
        "The refresh is async.",
        "edit tests/login.rs",
        "delegate \u{b7} tester run it 50 times",
        "blocked \u{b7} bash network access",
    ] {
        assert!(has(&h, line), "{line}");
    }
    // The finished answer replaces what streamed, and its thinking folds away.
    engine.frame(&event(&json!({"type": "done", "text": "It waits now."})));
    engine
        .frame(&json!({"kind": "state", "participants": [], "model": "sonnet", "contextPct": 41}));
    h.run_steps(3);
    assert!(has(&h, "It waits now.") && !has(&h, "The refresh is async."));
    assert!(has(&h, "0 watching \u{b7} context 41%"));
    assert!(has(&h, "Watching Release 2.1 \u{b7} mira \u{b7} sonnet"));
    // Read-only: no way to send, and nothing was sent.
    assert!(!has(&h, "Prompt for the host") && !has(&h, "Send to the host"));
    assert_eq!(engine.sent("/api/collab/guest-prompt"), Vec::<Value>::new());
}

#[test]
fn every_end_has_its_own_line() {
    type End = fn(&Fake);
    let ends: [(End, &str); 4] = [
        (
            |e| e.frame(&json!({"kind": "end", "reason": "host ended the session"})),
            "host ended the session",
        ),
        (
            |e| e.frame(&json!({"ok": false, "error": "that invite link is malformed"})),
            "that invite link is malformed",
        ),
        (
            |e| lock(&e.0).joins[0].finish(Ok(())),
            "the connection to the session was lost",
        ),
        (
            |e| lock(&e.0).joins[0].finish(Err(EngineError::Failed("HTTP 500".into()))),
            "the connection to the session was lost: engine call failed: HTTP 500",
        ),
    ];
    for (end, words) in ends {
        let engine = Fake::default();
        let mut h = window(&engine);
        join(&engine, &mut h);
        end(&engine);
        h.run_steps(3);
        assert!(has(&h, "Session ended") && has(&h, words), "{words}");
        assert!(has(&h, "Close") && !has(&h, "Leave"));
        assert_eq!(engine.sent("/api/collab/leave"), Vec::<Value>::new());
    }
}

#[test]
fn a_trouble_note_goes_when_the_session_comes_back() {
    let engine = Fake::default();
    let mut h = window(&engine);
    join(&engine, &mut h);
    engine.frame(&welcome(true));
    engine.frame(&json!({"kind": "error", "message": "relay hiccup"}));
    h.run_steps(3);
    assert!(has(&h, "relay hiccup") && has(&h, "Leave"));
    engine.frame(&event(&json!({"type": "token", "text": "on"})));
    h.run_steps(3);
    assert!(!has(&h, "relay hiccup"));
}

#[test]
fn a_lost_link_is_said_until_it_is_back() {
    const LOST: &str =
        "connection lost - retrying (the relay closed the connection: 1006 abnormal closure)";
    const WATCH: &str = "the host's room was closed and opened again: you are watching only. To drive the session again, join once more with your invite link";
    let sizes = [
        NARROW,
        WIDE,
        Vec2::new(1920.0, 1080.0),
        Vec2::new(2560.0, 1440.0),
    ];
    let notice = |message: &str, redialing: bool| json!({"kind": "notice", "message": message, "redialing": redialing});
    for theme in ["lucid-dark", "lucid-light"] {
        for size in sizes {
            let engine = Fake::default();
            let mut h = window_at(&engine, theme, size);
            let clean = |h: &H| {
                let report = audit_harness(h);
                let in_dock = |name: &str| DOCK.iter().any(|d| name.contains(d));
                let real = report.violations.iter().filter(|v| {
                    let (a, b) = v
                        .message
                        .split_once(" overlaps ")
                        .unwrap_or((&v.message, ""));
                    b.is_empty() || in_dock(a) == in_dock(b)
                });
                assert_eq!(real.count(), 0, "{theme} {size}: {report:?}");
            };
            join(&engine, &mut h);
            engine.frame(&welcome(false));
            h.run_steps(3);
            type_into(&mut h, "Prompt for the host", "ship it");
            engine.frame(&notice(LOST, true));
            h.run_steps(3);
            assert!(has(&h, "Reconnecting \u{b7} Release 2.1") && has(&h, LOST));
            assert!(has(&h, "Reconnecting Release 2.1 \u{b7} mira \u{b7} opus"));
            let draft = h
                .get_by_role_and_label(Role::TextInput, "Prompt for the host")
                .value();
            assert_eq!(draft.as_deref(), Some("ship it"));
            clean(&h);
            // What was on its way still arrives; only the relay's own word says that the link is back.
            engine.frame(&event(&json!({"type": "token", "text": "on"})));
            h.run_steps(3);
            assert!(has(&h, LOST));
            engine.frame(
                &json!({"kind": "state", "participants": [], "model": "opus", "contextPct": null}),
            );
            h.run_steps(3);
            assert!(has(&h, "Watching \u{b7} Release 2.1") && !has(&h, LOST));
            // A join that only watches from now on says so as long as it lasts.
            engine.frame(&welcome(true));
            engine.frame(&notice(WATCH, false));
            engine.frame(
                &json!({"kind": "state", "participants": [], "model": "opus", "contextPct": null}),
            );
            h.run_steps(3);
            assert!(has(&h, "Watching \u{b7} Release 2.1") && has(&h, WATCH));
            clean(&h);
            engine.frame(&notice(LOST, true));
            h.run_steps(3);
            click(&mut h, "Leave");
            assert!(has(&h, "you left the session") && !has(&h, LOST));
            assert_eq!(engine.sent("/api/collab/leave").len(), 1);
        }
    }
}

#[test]
fn a_silent_host_is_said_to_be_silent() {
    let engine = Fake::default();
    let mut h = window(&engine);
    join(&engine, &mut h);
    h.run_steps(420);
    assert!(says(&h, "No answer from the host yet."));
    assert!(has(&h, "Leave"));
}

#[test]
fn closing_or_leaving_tells_the_engine_once() {
    let engine = Fake::default();
    let mut h = window(&engine);
    join(&engine, &mut h);
    engine.frame(&welcome(true));
    h.run_steps(3);
    click(&mut h, "Leave");
    assert!(has(&h, "you left the session"));
    assert!(has(&h, "Fix the flaky login test."));
    click(&mut h, "Close and leave");
    assert_eq!(engine.sent("/api/collab/leave"), [json!({})]);

    let engine = Fake::with(|w| w.refuse = Some(("/api/collab/leave", "busy")));
    let mut h = window(&engine);
    join(&engine, &mut h);
    click(&mut h, "Close and leave");
    assert_eq!(engine.sent("/api/collab/leave").len(), 1);
    assert!(says(&h, "Leaving was not confirmed"));
    // It starts over, without the old invite.
    click(&mut h, "Share session (live)");
    click(&mut h, "Join someone else's session");
    assert!(has(&h, "Connect"));
}

#[test]
fn an_edit_guest_sends_a_prompt_and_stops_the_turn_and_keeps_a_refused_draft() {
    let engine = Fake::default();
    let mut h = window(&engine);
    join(&engine, &mut h);
    engine.frame(&welcome(false));
    h.run_steps(3);
    lock(&engine.0).refuse = Some((
        "/api/collab/guest-prompt",
        "you are watching read-only - ask the host for an edit link",
    ));
    type_into(&mut h, "Prompt for the host", "ship it");
    // The session goes on while the guest types; the draft stays.
    stream_some(&engine);
    h.run_steps(3);
    let value = |h: &H| {
        h.get_by_role_and_label(Role::TextInput, "Prompt for the host")
            .value()
            .unwrap_or_default()
    };
    assert_eq!(value(&h), "ship it");
    send(&mut h);
    assert!(says(&h, "Couldn't send"));
    assert_eq!(value(&h), "ship it");
    lock(&engine.0).refuse = None;
    send(&mut h);
    assert!(says(&h, "Sent to the host"));
    assert_eq!(value(&h), "");
    assert_eq!(
        engine.sent("/api/collab/guest-prompt"),
        [json!({"text": "ship it"}), json!({"text": "ship it"})]
    );
    stop(&mut h);
    assert_eq!(engine.sent("/api/collab/guest-abort"), [json!({})]);
}

/// The buttons beside the prompt; the main composer has a Send and a Stop of its own.
fn beside_prompt(h: &mut H, label: &str) {
    let field = h
        .get_by_role_and_label(Role::TextInput, "Prompt for the host")
        .rect();
    let button = h
        .get_all_by_role_and_label(Role::Button, label)
        .find(|b| b.rect().y_range().contains(field.center().y))
        .expect("a button in the row");
    button.click();
    h.run_steps(4);
}

fn send(h: &mut H) {
    beside_prompt(h, "Send");
}

fn stop(h: &mut H) {
    beside_prompt(h, "Stop");
}

#[test]
fn an_unanswered_prompt_keeps_the_draft_and_says_so() {
    let engine = Fake::with(|w| w.silent = Some("/api/collab/guest-prompt"));
    let mut h = window(&engine);
    join(&engine, &mut h);
    engine.frame(&welcome(false));
    h.run_steps(3);
    type_into(&mut h, "Prompt for the host", "ship it");
    send(&mut h);
    send(&mut h);
    assert_eq!(engine.sent("/api/collab/guest-prompt").len(), 1);
    h.run_steps(310);
    assert!(says(
        &h,
        "The engine has not answered; the host may still get it."
    ));
}

#[test]
fn a_late_answer_to_a_timed_out_prompt_leaves_the_next_one_sending() {
    let engine = Fake::with(|w| w.silent = Some("/api/collab/guest-prompt"));
    let mut h = window(&engine);
    join(&engine, &mut h);
    engine.frame(&welcome(false));
    h.run_steps(3);
    type_into(&mut h, "Prompt for the host", "first");
    send(&mut h);
    h.run_steps(310);
    let value = |h: &H| {
        h.get_by_role_and_label(Role::TextInput, "Prompt for the host")
            .value()
            .unwrap_or_default()
    };
    h.get_by_role_and_label(Role::TextInput, "Prompt for the host")
        .focus();
    h.run_steps(2);
    for _ in 0.."first".len() {
        h.key_press(Key::Backspace);
    }
    h.run_steps(2);
    h.get_by_role_and_label(Role::TextInput, "Prompt for the host")
        .type_text("second");
    h.run_steps(2);
    send(&mut h);
    assert_eq!(engine.sent("/api/collab/guest-prompt").len(), 2);
    engine.answer_held();
    h.run_steps(4);
    assert!(!says(&h, "Sent to the host"));
    assert_eq!(value(&h), "second");
    // The second is still under way: Send waits for it.
    send(&mut h);
    assert_eq!(engine.sent("/api/collab/guest-prompt").len(), 2);
}

#[test]
fn a_late_answer_from_before_closing_the_dock_does_not_count_after_joining_again() {
    let engine = Fake::with(|w| w.silent = Some("/api/collab/guest-prompt"));
    let mut h = window(&engine);
    join(&engine, &mut h);
    engine.frame(&welcome(false));
    h.run_steps(3);
    type_into(&mut h, "Prompt for the host", "first");
    send(&mut h);
    h.run_steps(310);
    click(&mut h, "Close and leave");
    lock(&engine.0).calls.clear();
    join(&engine, &mut h);
    engine.frame(&welcome(false));
    h.run_steps(3);
    type_into(&mut h, "Prompt for the host", "second");
    send(&mut h);
    assert_eq!(engine.sent("/api/collab/guest-prompt").len(), 1);
    engine.answer_held();
    h.run_steps(4);
    assert!(!says(&h, "Sent to the host"));
    send(&mut h);
    assert_eq!(
        engine.sent("/api/collab/guest-prompt").len(),
        1,
        "still sending"
    );
}

#[test]
fn esc_puts_a_watched_session_behind_its_pill_and_it_goes_on() {
    let engine = Fake::default();
    let mut h = window(&engine);
    join(&engine, &mut h);
    engine.frame(&welcome(true));
    h.run_steps(3);
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(!has(&h, "Leave"));
    assert_eq!(engine.sent("/api/collab/leave"), Vec::<Value>::new());
    engine.frame(&event(
        &json!({"type": "done", "text": "While you were away."}),
    ));
    h.run_steps(2);
    click(&mut h, "Restore the watched session");
    assert!(has(&h, "While you were away."));
}

#[test]
fn a_joined_link_shows_in_no_debug_output() {
    let engine = Fake::default();
    let mut h = window(&engine);
    click(&mut h, "Share session (live)");
    click(&mut h, "Join someone else's session");
    type_into(&mut h, "Invite link", INVITE);
    assert!(!format!("{:?}", h.state()).contains("s3cr3t"));
    let call = StreamCall::Lines {
        path: "/x".into(),
        body: INVITE.into(),
    };
    assert!(!format!("{call:?}").contains("s3cr3t"));
}

fn open_preview(h: &mut H) {
    click(h, "Preview");
    let field = h
        .get_all_by_role(Role::TextInput)
        .find(|f| f.rect().left() > 660.0 && f.rect().top() < 200.0)
        .expect("the path field");
    field.focus();
    h.run_steps(2);
    let field = h
        .get_all_by_role(Role::TextInput)
        .find(|f| f.rect().left() > 660.0 && f.rect().top() < 200.0)
        .expect("the path field");
    field.type_text("/work/one/notes.txt");
    h.run_steps(2);
    click(h, "Open");
}

/// Steps until `done`; the picture is cut on a thread of its own.
fn until(h: &mut H, what: &str, mut done: impl FnMut(&H) -> bool) {
    for _ in 0..300 {
        h.step();
        if done(h) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("timed out: {what}");
}

fn phone_ready() -> Fake {
    Fake::with(|w| {
        w.live = true;
        w.resolves = true;
        w.delivered = true;
    })
}

#[test]
fn a_preview_under_the_fleet_dock_is_not_sent() {
    let engine = phone_ready();
    let mut h = window(&engine);
    open_preview(&mut h);
    let nav = h.state().nav().open(AreaId::Fleet);
    h.state_mut().set_nav(nav);
    h.run_steps(4);
    assert!(has(&h, "LUCID Fleet"));
    to_phone(&mut h);
    until(&mut h, "a word about it", |h| {
        says(h, "Something lay over the preview")
    });
    // The dock stayed in view, and no guest got a picture.
    assert!(has(&h, "LUCID Fleet"));
    assert_eq!(engine.sent("/api/collab/preview"), Vec::<Value>::new());
}

#[test]
fn a_dialog_that_opens_while_the_picture_is_taken_stays_drawn_and_stops_the_send() {
    let engine = phone_ready();
    let mut h = window(&engine);
    open_preview(&mut h);
    to_phone(&mut h);
    h.step();
    let nav = h.state().nav().open(AreaId::Settings);
    h.state_mut().set_nav(nav);
    h.run_steps(2);
    for _ in 0..300 {
        h.step();
        // Settings is drawn in every pass, so it never reads one as being opened again.
        assert!(has(&h, "Search settings"), "Settings drawn");
        if says(&h, "Something lay over the preview") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(says(&h, "Something lay over the preview"));
    assert_eq!(engine.sent("/api/collab/preview"), Vec::<Value>::new());
}

#[test]
fn the_update_card_is_left_out_of_the_picture() {
    let engine = phone_ready();
    let mut h = window(&engine);
    open_preview(&mut h);
    h.state_mut()
        .set_update_state(Some(UpdateState::new(UpdatePhase::Download, "2.9.0", 0.4)));
    h.run_steps(3);
    assert!(says(&h, "Updating to LUCID 2.9.0"));
    to_phone(&mut h);
    let mut hidden = false;
    until(&mut h, "the picture", |h| {
        hidden |= !says(h, "Updating to LUCID 2.9.0");
        !engine.sent("/api/collab/preview").is_empty()
    });
    assert!(hidden, "the card was hidden while the picture was taken");
    h.run_steps(3);
    assert!(says(&h, "Updating to LUCID 2.9.0"), "and is back");
}

#[test]
fn a_preview_goes_to_the_phone_without_the_toasts_and_docks_over_it() {
    let engine = phone_ready();
    // Light docks and toasts over a page that is dark in every theme.
    let mut h = window_at(&engine, "lucid-light", WIDE);
    open_preview(&mut h);
    click(&mut h, "Share session (live)");
    assert!(has(&h, "Stop sharing"), "the share is live");
    to_phone(&mut h);
    until(&mut h, "the picture", |_| {
        !engine.sent("/api/collab/preview").is_empty()
    });
    let sent = engine.sent("/api/collab/preview");
    assert_eq!(sent.len(), 1, "one picture");
    assert_eq!(sent[0]["label"], "Preview snapshot", "its label");
    let png = sent[0]["image"]
        .as_str()
        .and_then(|i| i.strip_prefix("data:image/png;base64,"))
        .expect("a PNG data URL");
    let png = base64::engine::general_purpose::STANDARD
        .decode(png)
        .expect("base64");
    let picture = image::load_from_memory(&png).expect("a picture").to_rgb8();
    assert!(
        picture.width() > 500 && picture.height() > 500,
        "{:?}",
        picture.dimensions()
    );
    let light = picture.pixels().filter(|p| p.0[0] > 200).count();
    let all = picture.pixels().len();
    assert!(light * 100 < all, "{light} light pixels of {all}");
    h.run_steps(3);
    assert!(
        says(&h, "Preview sent to phone") && has(&h, "Stop sharing"),
        "sent, and the dock is back"
    );
}

#[test]
fn every_refusal_to_send_a_preview_says_why() {
    // No share.
    let engine = Fake::default();
    let mut h = window(&engine);
    open_preview(&mut h);
    to_phone(&mut h);
    h.run_steps(4);
    assert!(says(&h, "Start a share first"));

    // Nothing open.
    let engine = Fake::with(|w| w.live = true);
    let mut h = window(&engine);
    click(&mut h, "Preview");
    to_phone(&mut h);
    h.run_steps(4);
    assert!(says(&h, "Nothing to send"));

    // The file is gone by now.
    let mut h = window(&engine);
    open_preview(&mut h);
    to_phone(&mut h);
    h.run_steps(8);
    assert!(says(&h, "Nothing to send yet"));

    // No guest got it.
    let engine = Fake::with(|w| {
        w.live = true;
        w.resolves = true;
    });
    let mut h = window(&engine);
    open_preview(&mut h);
    to_phone(&mut h);
    until(&mut h, "a word about it", |h| says(h, "Not sent"));
}

/// The controls of the join dock.
const DOCK: [&str; 9] = [
    "\"Send\"",
    "\"Stop\"",
    "\"Close\"",
    "\"Leave\"",
    "\"Connect\"",
    "\"Invite link\"",
    "\"Prompt for the host\"",
    "\"Minimize the watched session\"",
    "\"Close and leave\"",
];

fn stills(row: &str, engine: fn() -> Fake, arrange: fn(&Fake, &mut H)) {
    let mut results = SnapshotResults::new();
    for theme in ["lucid-dark", "lucid-light"] {
        for (size, tag) in [(WIDE, "wide"), (NARROW, "narrow")] {
            let engine = engine();
            let mut h = window_at(&engine, theme, size);
            arrange(&engine, &mut h);
            h.remove_cursor();
            // Toasts are gone, and nothing still moves.
            h.run_steps(130);
            let report = audit_harness(&h);
            // A dock lies over the page by design: only two controls of the same layer may not
            // touch.
            let in_dock = |name: &str| DOCK.iter().any(|d| name.contains(d));
            let real = report.violations.iter().filter(|v| {
                let mut names = v.message.split(" overlaps ");
                let (a, b) = (names.next().unwrap_or(""), names.next().unwrap_or(""));
                b.is_empty() || in_dock(a) == in_dock(b)
            });
            assert_eq!(real.count(), 0, "{row} {theme} {tag}: {report:?}");
            let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
            h.snapshot_options(
                format!("{row}-after-{theme}-{tag}"),
                &SnapshotOptions::new().output_path(out),
            );
            results.extend(h.take_snapshot_results());
        }
    }
}

#[test]
fn stills_of_the_invite_form() {
    stills("APPD-128", Fake::default, |_, h| {
        click(h, "Share session (live)");
        click(h, "Join someone else's session");
    });
}

#[test]
fn stills_of_a_watched_session() {
    stills("APPD-131", Fake::default, |engine, h| {
        join(engine, h);
        engine.frame(&welcome(false));
        stream_some(engine);
    });
}

#[test]
fn stills_of_an_ended_session() {
    stills("APPD-133", Fake::default, |engine, h| {
        join(engine, h);
        engine.frame(&welcome(true));
        engine.frame(&json!({"kind": "end", "reason": "host ended the session"}));
    });
}

#[test]
fn stills_of_a_waiting_guest_prompt() {
    stills("COLLAB-093", driven, |engine, h| {
        for text in ["Run the tests again", "Then open a pull request"] {
            lock(&engine.0)
                .inbox
                .push_back(asks(&json!({"text": text, "from": "Priya"})));
        }
        next_read(h);
        next_read(h);
    });
}

#[test]
fn stills_of_to_phone() {
    stills(
        "APPC-108",
        || Fake::with(|w| w.live = true),
        |_, h| {
            click(h, "Preview");
            click(h, "More preview actions");
        },
    );
}
