// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The running turn's flow (APPA-206, 207, 210, 231, 248, 304 to 306, 339, 500, CHAT-153, CO-17):
//! message actions, sent images, keyboard scroll, Restart agent, Stop command and the dock's kept
//! place, driven with real clicks and keys against a scripted engine.

mod chat_fake;

use std::collections::VecDeque;
use std::fmt;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use chat_fake::stream_over;
use egui::accesskit::Role;
use egui::{Key, OutputCommand, Vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::chat::ChatArea;
use lucid_ui::areas::chat::transcript::Transcript;
use lucid_ui::areas::{
    Area, AreaCtx, Engine, EngineCall, EngineError, EngineReply, EngineStream, MemPrefs, Requests,
    StreamCall, UiPrefs,
};
use lucid_ui::shell::{MIN_SIZE, Shell};
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::widgets::ToastOpts;

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(MIN_SIZE[0], MIN_SIZE[1]);

type Scripted = Vec<(&'static str, VecDeque<Result<String, String>>)>;

/// Answers each call with the next scripted reply for its path; a path with none left never
/// answers.
#[derive(Default, Clone)]
struct Fake {
    calls: Arc<Mutex<Vec<EngineCall>>>,
    replies: Arc<Mutex<Scripted>>,
    held: Arc<Mutex<Vec<EngineReply>>>,
}

impl fmt::Debug for Fake {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Fake")
    }
}

impl Fake {
    fn on(self, path: &'static str, reply: Result<&str, &str>) -> Self {
        let reply = reply.map(str::to_owned).map_err(str::to_owned);
        {
            let mut all = self.replies.lock().expect("lock");
            match all.iter_mut().find(|(p, _)| *p == path) {
                Some((_, q)) => q.push_back(reply),
                None => all.push((path, VecDeque::from([reply]))),
            }
        }
        self
    }

    fn bodies(&self, path: &str) -> Vec<String> {
        self.calls
            .lock()
            .expect("lock")
            .iter()
            .filter(|c| c.path == path)
            .map(|c| c.body.clone().unwrap_or_default())
            .collect()
    }
}

impl Engine for Fake {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        let path = call.path.clone();
        self.calls.lock().expect("lock").push(call);
        let next = self
            .replies
            .lock()
            .expect("lock")
            .iter_mut()
            .find(|(p, _)| path.starts_with(*p))
            .and_then(|(_, q)| q.pop_front());
        match next {
            Some(r) => reply(r.map_err(EngineError::Failed)),
            None => self.held.lock().expect("lock").push(reply),
        }
    }

    fn is_running(&self) -> bool {
        true
    }

    fn stream(&self, call: StreamCall) -> EngineStream {
        stream_over(self, call)
    }
}

struct Chat {
    area: ChatArea,
    requests: Requests,
    engine: Fake,
    prefs: Rc<MemPrefs>,
    copied: Vec<String>,
}

fn chat_with(engine: &Fake, prefs: &Rc<MemPrefs>, size: Vec2) -> Harness<'static, Chat> {
    let state = Chat {
        area: ChatArea::default(),
        requests: Requests::default(),
        engine: engine.clone(),
        prefs: Rc::clone(prefs),
        copied: Vec::new(),
    };
    let mut h = Harness::builder().with_size(size).build_ui_state(
        |ui, s: &mut Chat| {
            let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &s.requests, &s.engine)
                .with_prefs(&*s.prefs);
            s.area.composer_ui(ui, &ctx);
            s.area.ui(ui, &ctx);
            ui.ctx().output(|o| {
                s.copied.extend(o.commands.iter().filter_map(|c| match c {
                    OutputCommand::CopyText(t) => Some(t.clone()),
                    _ => None,
                }));
            });
        },
        state,
    );
    h.run();
    h
}

fn chat(engine: &Fake) -> Harness<'static, Chat> {
    chat_with(engine, &Rc::default(), WIDE)
}

fn send(h: &mut Harness<'static, Chat>, prompt: &str) {
    h.get_by_role(Role::MultilineTextInput).focus();
    h.run();
    h.get_by_role(Role::MultilineTextInput).type_text(prompt);
    h.run();
    h.key_press(Key::Enter);
    h.run();
}

fn has(h: &Harness<'static, Chat>, label: &str) -> bool {
    h.query_all_by_label(label).next().is_some()
}

fn click(h: &mut Harness<'static, Chat>, label: &str) {
    h.get_by_role_and_label(Role::Button, label).click();
    h.run();
}

fn toasts(h: &Harness<'static, Chat>) -> Vec<(String, String)> {
    h.state()
        .requests
        .take_toasts()
        .into_iter()
        .map(|t: ToastOpts| (t.title, t.desc))
        .collect()
}

fn toast(title: &str, desc: &str) -> Vec<(String, String)> {
    vec![(title.to_owned(), desc.to_owned())]
}

/// A turn whose stream is still open after `lines`.
fn running(lines: &[&str]) -> Fake {
    let mut body = String::from(
        r#"{"type":"turn-snapshot","snapshot":{"turnId":"t1","running":true,"sessionId":"s","pending":[],"text":"","prompt":"p"}}"#,
    );
    for l in lines {
        body.push('\n');
        body.push_str(l);
    }
    Fake::default().on("/api/chat", Ok(&body))
}

#[expect(clippy::fn_params_excessive_bools, reason = "the engine's own flag")]
fn liveness(state: &str, can_stop: bool) -> String {
    format!(
        r#"{{"type":"progress","progress":{{"elapsedMs":4000,"lastSignalMs":1000,"stepsDone":0,"stepsOpen":[],"liveness":{{"state":"{state}","label":"quiet for 5 m","detail":"d","canStopCall":{can_stop}}}}}}}"#
    )
}

#[test]
fn a_reply_is_copied_and_saved_as_markdown() {
    let engine = running(&[
        r#"{"type":"token","text":"**Four.**"}"#,
        r#"{"type":"done"}"#,
    ]);
    let dir = std::env::temp_dir().join(format!("lucid-chat-flow-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let mut h = chat(&engine);
    h.state_mut().area.set_downloads_dir(dir.clone());
    send(&mut h, "what is 2+2");
    // Prompt first, then the reply: both roles carry the two actions.
    let copy: Vec<_> = h.query_all_by_label("Copy markdown").collect();
    assert_eq!(copy.len(), 2);
    copy[1].click();
    h.run();
    assert_eq!(h.state().copied, ["**Four.**"]);
    h.query_all_by_label("Save as .md")
        .nth(1)
        .expect("save")
        .click();
    h.run();
    let path = dir.join("lucid-reply.md");
    assert_eq!(std::fs::read_to_string(&path).expect("saved"), "**Four.**");
    assert_eq!(
        toasts(&h),
        toast("Reply saved", &path.display().to_string())
    );
    std::fs::remove_dir_all(&dir).expect("clean");
}

#[test]
fn a_streaming_reply_has_no_actions_yet() {
    let engine = running(&[r#"{"type":"token","text":"Fo"}"#]);
    let mut h = chat(&engine);
    send(&mut h, "count");
    assert_eq!(
        h.query_all_by_label("Copy markdown").count(),
        1,
        "the prompt's only"
    );
}

#[test]
fn a_sent_image_stays_under_its_prompt() {
    // A 1 by 1 PNG, and bytes that are no picture.
    const PNG: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
    let mut t = Transcript::new();
    t.push_user("look");
    t.set_sent_images([PNG.to_owned(), "data:image/png;base64,aGVsbG8=".to_owned()]);
    let mut h = Harness::builder()
        .with_size(WIDE)
        .build_ui_state(|ui, t: &mut Transcript| drop(t.ui(ui, 0.0)), t);
    h.run();
    assert!(h.query_by_label("attached image").is_some());
    assert!(
        h.query_by_label("attached image (cannot be shown)")
            .is_some()
    );
}

#[test]
fn keys_scroll_the_thread_only_while_nothing_has_the_keyboard() {
    let mut t = Transcript::new();
    t.push_restored("user", "first line");
    for n in 0..60 {
        t.push_restored("assistant", &format!("answer {n}"));
    }
    let mut h = Harness::builder()
        .with_size(Vec2::new(900.0, 500.0))
        .build_ui_state(|ui, t: &mut Transcript| drop(t.ui(ui, 0.0)), t);
    h.run();
    let top = |h: &Harness<'static, Transcript>| h.get_by_label("first line").rect().top();
    let bottom = top(&h);
    h.key_press(Key::PageUp);
    h.run();
    let paged = top(&h);
    assert!(paged > bottom + 200.0, "{bottom} {paged}");
    h.key_press(Key::Home);
    h.run();
    assert!(top(&h) > 0.0, "the first line is in view");
    h.key_press(Key::End);
    h.run();
    assert!((top(&h) - bottom).abs() < 2.0, "back at the end");
}

#[test]
fn a_dead_agent_offers_restart_and_says_how_it_went() {
    let engine = running(&[&liveness("dead", false)])
        .on(
            "/api/recovery/recover",
            Ok(r#"{"ok":true,"data":{"ok":false,"reason":"still down"}}"#),
        )
        .on(
            "/api/recovery/recover",
            Ok(r#"{"ok":true,"data":{"ok":true,"reason":"Back up."}}"#),
        );
    let mut h = chat(&engine);
    send(&mut h, "go");
    assert!(has(
        &h,
        "The agent process exited. Restart it here; the conversation is kept."
    ));
    assert!(h.query_by_label("Stop command").is_none());
    click(&mut h, "Restart agent");
    assert_eq!(toasts(&h), toast("The agent did not restart", "still down"));
    click(&mut h, "Restart agent");
    assert_eq!(toasts(&h), toast("Agent restarted", "Back up."));
    assert_eq!(engine.bodies("/api/recovery/recover"), ["{}", "{}"]);
}

#[test]
fn a_stuck_call_can_be_stopped_and_an_unanswered_stop_is_not_success() {
    let engine = running(&[&liveness("stuck", true)]);
    let mut h = chat(&engine);
    send(&mut h, "go");
    assert!(has(
        &h,
        "The running tool call is quiet for 5 m. It may be waiting on something that will never answer."
    ));
    click(&mut h, "Stop command");
    assert_eq!(
        engine.bodies("/api/liveness/stop-call"),
        [r#"{"target":"master"}"#]
    );
    assert!(has(&h, "Stopping\u{2026}"), "waits for the engine");
    assert_eq!(toasts(&h), []);
    // Past the 90 s the renderer waits.
    for _ in 0..400 {
        h.step();
    }
    h.run();
    assert_eq!(
        toasts(&h),
        toast("Nothing was stopped", "The engine did not answer.")
    );
    assert!(has(&h, "Stop command"), "offered again");
}

#[test]
fn a_stopped_call_loses_its_stop_button() {
    let engine = running(&[&liveness("stuck", true)]).on(
        "/api/liveness/stop-call",
        Ok(r#"{"ok":true,"data":{"ok":true,"reason":"Ended 1 process."}}"#),
    );
    let mut h = chat(&engine);
    send(&mut h, "go");
    click(&mut h, "Stop command");
    assert_eq!(toasts(&h), toast("Command stopped", "Ended 1 process."));
    assert!(h.query_by_label("Stop command").is_none());
    assert!(h.query_by_label("Restart agent").is_some());
}

#[test]
fn an_agent_that_never_started_gets_the_engine_card() {
    let engine = Fake::default()
        .on(
            "/api/chat",
            Ok(concat!(
                r#"{"type":"no-response","model":"claude","reason":"acp: initialize timed out after 60s"}"#,
                "\n",
                r#"{"type":"done"}"#
            )),
        )
        .on("/api/recovery/recover", Err("boom"))
        .on(
            "/api/recovery/recover",
            Ok(r#"{"ok":true,"data":{"ok":true,"reason":"r"}}"#),
        );
    let mut h = chat(&engine);
    send(&mut h, "hello");
    assert!(has(&h, "The agent engine did not start"));
    assert!(h.query_by_label_contains("No response from").is_none());
    click(&mut h, "Restart agent");
    assert_eq!(
        toasts(&h),
        toast("The agent did not restart", "The engine did not answer.")
    );
    click(&mut h, "Restart agent");
    assert_eq!(
        toasts(&h),
        toast(
            "Agent restarted",
            "Send your message again when you are ready."
        )
    );
}

#[test]
fn check_in_closes_on_a_click_elsewhere() {
    let engine = running(&[]);
    let mut h = chat(&engine);
    send(&mut h, "go");
    click(&mut h, "Check in");
    assert!(has(&h, "Staged prompts: 0"), "the opening click keeps it");
    h.get_by_label("Staged prompts: 0").click();
    h.run();
    assert!(has(&h, "Staged prompts: 0"), "a click inside keeps it");
    h.get_by_label("go").click();
    h.run();
    assert!(!has(&h, "Staged prompts: 0"));
}

#[test]
fn a_running_step_says_how_long() {
    let engine = running(&[r#"{"type":"tool","id":"c1","name":"bash","detail":"cargo test"}"#]);
    let mut h = chat(&engine);
    send(&mut h, "go");
    for _ in 0..24 {
        h.step();
    }
    let row = h.get_by_label_contains("running ");
    let name = row.accesskit_node().label().expect("a name");
    let (_, ran) = name.split_once("running ").expect("elapsed");
    assert!(ran.ends_with(" s") && ran != "0 s", "{name}");
}

#[test]
fn the_dock_reopens_where_it_was_left() {
    let list = r#"{"ok":true,"data":{"entries":[],"total":0,"selfTest":0}}"#;
    let engine = Fake::default()
        .on("/api/timeline", Ok(list))
        .on("/api/timeline", Ok(list));
    let prefs = Rc::new(MemPrefs::default());
    let mut h = chat_with(&engine, &prefs, WIDE);
    click(&mut h, "Timeline - review any session");
    assert_eq!(prefs.get("lucid.timelineDock.open").as_deref(), Some("1"));
    assert!(
        prefs
            .get("lucid.timelineDock.v1")
            .expect("place")
            .contains("shape")
    );
    drop(h);
    let mut h = chat_with(&engine, &prefs, WIDE);
    assert!(has(&h, "Refresh"), "open after a restart");
    click(&mut h, "Close the timeline");
    assert_eq!(prefs.get("lucid.timelineDock.open").as_deref(), Some("0"));
    drop(h);
    let h = chat_with(&engine, &prefs, WIDE);
    assert!(!has(&h, "Refresh"), "stays closed");
}

#[test]
fn tldr_explains_a_command_once_and_says_why_when_it_cannot() {
    let ask = r#"{"type":"permission","id":"c","tool":"bash","exec":true,"detail":"rm -rf build","options":[{"optionId":"ok","name":"Run once","kind":"allow"}]}"#;
    let engine = running(&[ask])
        .on(
            "/api/explain",
            Ok(r#"{"ok":false,"data":{"ok":false,"error":"CUI lockdown: no."},"error":"CUI lockdown: no."}"#),
        )
        .on(
            "/api/explain",
            Ok(r#"{"ok":true,"data":{"ok":true,"text":"Deletes the build folder.","model":"haiku"}}"#),
        );
    let mut h = chat(&engine);
    send(&mut h, "clean");
    click(&mut h, "TLDR");
    assert!(has(&h, "CUI lockdown: no."));
    click(&mut h, "TLDR");
    assert!(has(&h, "Deletes the build folder."));
    assert!(has(&h, "explained by haiku"));
    click(&mut h, "TLDR");
    assert!(!has(&h, "Deletes the build folder."), "hidden");
    click(&mut h, "TLDR");
    assert!(has(&h, "Deletes the build folder."));
    assert_eq!(
        engine.bodies("/api/explain"),
        [r#"{"command":"rm -rf build"}"#; 2]
    );
    assert_eq!(
        engine.bodies("/api/chat/permission"),
        [""; 0],
        "asks nothing else"
    );
}

/// A stuck turn in the whole window: the reply's actions under the pointer, the quiet line with
/// Stop command and Restart agent, and a command card with its TLDR.
fn scene(theme: &str, size: Vec2, tag: &str) {
    let ask = r#"{"type":"permission","id":"c","tool":"bash","exec":true,"detail":"rm -rf build","options":[{"optionId":"ok","name":"Run once","kind":"allow"}]}"#;
    let engine = running(&[
        r#"{"type":"token","text":"Cleaning the build folder first."}"#,
        &liveness("stuck", true),
        ask,
    ])
    .on(
        "/api/explain",
        Ok(r#"{"ok":true,"data":{"ok":true,"text":"Deletes the build folder and everything in it.","model":"claude-haiku"}}"#),
    );
    let mut shell = Shell::new(Box::new(engine));
    shell.set_theme(theme);
    let mut h = Harness::builder()
        .with_size(size)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    h.run();
    h.get_by_role(Role::MultilineTextInput).focus();
    h.run();
    h.get_by_role(Role::MultilineTextInput)
        .type_text("clean up");
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.get_by_role_and_label(Role::Button, "TLDR").click();
    h.run();
    h.get_by_label("clean up").hover();
    h.run();
    let name = format!("APPA-339-after-{tag}");
    let report = audit_harness(&h);
    assert!(report.is_clean(), "{name}: {report:?}");
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(&name, &SnapshotOptions::new().output_path(out));
}

#[test]
fn flow_lucid_dark_wide() {
    scene("lucid-dark", WIDE, "lucid-dark-wide");
}

#[test]
fn flow_lucid_dark_narrow() {
    scene("lucid-dark", NARROW, "lucid-dark-narrow");
}

#[test]
fn flow_lucid_light_wide() {
    scene("lucid-light", WIDE, "lucid-light-wide");
}

#[test]
fn flow_lucid_light_narrow() {
    scene("lucid-light", NARROW, "lucid-light-narrow");
}
