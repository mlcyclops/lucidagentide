// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The turn around a reply: the HUD (clock, phase, figures, Details, Check-in), the reasoning
//! block, permission cards inline and docked, the no-response card, health notes, a refused send,
//! re-attach after a dropped stream and the Reconnect banner. Driven by real clicks and keys
//! against a scripted engine; snapshot evidence in both themes, wide and narrow.

mod chat_fake;
mod lockdown_off;

mod double_press;

use std::collections::VecDeque;
use std::fmt;
use std::sync::{Arc, Mutex};

use chat_fake::stream_over;
use egui::accesskit::Role;
use egui::{Key, Vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::chat::ChatArea;
use lucid_ui::areas::chat::turn_end::{
    BACK_IN_COMPOSER, CONNECTION_LOST, MAY_STILL_RUN, NOT_SENT_BUSY,
};
use lucid_ui::areas::{
    Area, AreaCtx, Engine, EngineCall, EngineError, EngineReply, EngineStream, Method, Requests,
    StreamCall,
};
use lucid_ui::shell::{MIN_SIZE, Shell};
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(MIN_SIZE[0], MIN_SIZE[1]);

/// One scripted answer.
#[derive(Clone, Copy, Debug)]
enum Reply {
    Body(&'static str),
    Fail(&'static str),
}

/// Scripted replies per path.
type Queues = Vec<(&'static str, VecDeque<Reply>)>;

/// Answers each call with the next scripted reply for its path; a path with none left holds the
/// reply until the test releases it.
#[derive(Default, Clone)]
struct Script {
    calls: Arc<Mutex<Vec<EngineCall>>>,
    replies: Arc<Mutex<Queues>>,
    held: Arc<Mutex<Vec<(String, EngineReply)>>>,
}

impl fmt::Debug for Script {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Script")
    }
}

impl Script {
    fn on(self, path: &'static str, r: Reply) -> Self {
        {
            let mut rs = self.replies.lock().expect("lock");
            match rs.iter_mut().find(|(p, _)| *p == path) {
                Some((_, q)) => q.push_back(r),
                None => rs.push((path, VecDeque::from([r]))),
            }
        }
        self
    }

    /// Answers the oldest held call to `path`.
    fn release(&self, path: &str, r: Reply) {
        let reply = {
            let mut held = self.held.lock().expect("lock");
            let i = held
                .iter()
                .position(|(p, _)| p == path)
                .unwrap_or_else(|| panic!("no held call to {path}"));
            held.remove(i).1
        };
        answer(reply, r);
    }

    fn calls_to(&self, path: &str) -> Vec<EngineCall> {
        self.calls
            .lock()
            .expect("lock")
            .iter()
            .filter(|c| c.path == path)
            .cloned()
            .collect()
    }
}

fn answer(reply: EngineReply, r: Reply) {
    match r {
        Reply::Body(b) => reply(Ok(b.to_owned())),
        Reply::Fail(why) => reply(Err(EngineError::Failed(why.to_owned()))),
    }
}

impl Engine for Script {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        if let Some(body) = lockdown_off::answer(&call.path) {
            return reply(Ok(body.to_owned()));
        }
        let path = call.path.clone();
        self.calls.lock().expect("lock").push(call);
        let next = self
            .replies
            .lock()
            .expect("lock")
            .iter_mut()
            .find(|(p, _)| *p == path)
            .and_then(|(_, q)| q.pop_front());
        match next {
            Some(r) => answer(reply, r),
            None => self.held.lock().expect("lock").push((path, reply)),
        }
    }

    fn is_running(&self) -> bool {
        true
    }

    fn stream(&self, call: StreamCall) -> EngineStream {
        stream_over(self, call)
    }
}

/// The chat area alone, with its own request queue, so a test reads its toasts.
struct Direct {
    area: ChatArea,
    requests: Requests,
    engine: Script,
}

fn direct(engine: Script) -> Harness<'static, Direct> {
    let state = Direct {
        area: ChatArea::default(),
        requests: Requests::default(),
        engine,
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
    h
}

fn send<S>(h: &mut Harness<'static, S>, prompt: &str) {
    h.get_by_role(Role::MultilineTextInput).focus();
    h.run();
    h.get_by_role(Role::MultilineTextInput).type_text(prompt);
    h.run();
    h.key_press(Key::Enter);
    h.run();
}

/// Steps `quarters` quarter seconds of egui time (the harness steps 0.25 s a frame).
fn advance<S>(h: &mut Harness<'static, S>, quarters: u32) {
    for _ in 0..quarters {
        h.step();
    }
    h.run();
}

fn has(h: &Harness<'static, Direct>, label: &str) -> bool {
    h.query_by_label(label).is_some()
}

/// The HUD clock's text (`MM:SS`).
#[track_caller]
fn clock(h: &Harness<'static, Direct>) -> String {
    h.query_all_by_role(Role::Label)
        .filter_map(|n| n.accesskit_node().value())
        .find(|v| {
            let b = v.as_bytes();
            b.len() == 5 && b[2] == b':' && v.chars().filter(char::is_ascii_digit).count() == 4
        })
        .expect("a clock")
}

/// The Send button (a hover tip may show another "Send" label).
fn send_node<'a>(h: &'a Harness<'static, Direct>) -> egui_kittest::Node<'a> {
    h.query_all_by_label("Send")
        .find(|n| n.accesskit_node().role() == Role::Button)
        .expect("Send button")
}

/// Send is disabled.
fn send_button(h: &Harness<'static, Direct>) -> bool {
    send_node(h).accesskit_node().is_disabled()
}

fn toasts(h: &Harness<'static, Direct>) -> Vec<ToastOpts> {
    h.state().requests.take_toasts()
}

const FULL_TURN: &str = concat!(
    r#"{"type":"turn-snapshot","snapshot":{"turnId":"t1","running":true,"sessionId":"s","pending":[],"text":"","prompt":"p"}}"#,
    "\n",
    r#"{"type":"thinking","text":"Weighing it."}"#,
    "\n",
    r#"{"type":"tool","id":"c1","name":"read","detail":"read src/a.ts"}"#,
    "\n",
    r#"{"type":"token","text":"The answer is 4."}"#,
    "\n",
    r#"{"type":"usage","used":12345,"size":200000,"cost":0.125}"#,
    "\n",
    r#"{"type":"done"}"#,
    "\n"
);

#[test]
fn hud_clock_ticks_then_settles_with_figures() {
    // APPA-333, APPA-334, APPA-344, APPA-345, APPA-346, APPA-347, APPA-349
    let engine = Script::default();
    let mut h = direct(engine.clone());
    send(&mut h, "Fix the crash");
    assert_eq!(clock(&h), "00:00", "clock starts at 00:00");
    // seq 1 picks pool[1] of the debug warm lines.
    assert!(has(&h, "Putting on my detective hat\u{2026}"), "warm line");
    assert!(has(&h, "Check in"), "Check in while running");
    advance(&mut h, 8);
    let ticked = clock(&h);
    assert!(
        ticked == "00:02" || ticked == "00:03",
        "ticks each second: {ticked}"
    );
    engine.release("/api/chat", Reply::Body(FULL_TURN));
    h.run();
    assert!(has(&h, "Done"), "settled phase");
    assert!(has(&h, "\u{b7} 8 tokens out"), "thinking + answer counted");
    assert!(has(&h, "\u{b7} 12.3k context \u{b7} ~$0.13"));
    assert!(!has(&h, "Check in"), "Check in hidden once done");
    let settled = clock(&h);
    advance(&mut h, 8);
    assert_eq!(clock(&h), settled, "clock stopped");
}

#[test]
fn reasoning_streams_live_then_collapses_after_reattach() {
    // APPA-252, APPA-253, APPA-363, APPA-343, CHAT-128
    // The stream re-attaches by itself (tests/chat_stream.rs); the area sees one stream.
    const BODY: &str = concat!(
        r#"{"type":"turn-snapshot","snapshot":{"turnId":"t1","running":true,"sessionId":"s","pending":[],"text":"","prompt":"p"}}"#,
        "\n",
        r#"{"type":"thinking","text":"Weighing the options."}"#,
        "\n",
        r#"{"type":"token","text":"Part"}"#,
        "\n",
        r#"{"type":"connection","state":"reconnecting","message":"re-attaching"}"#,
        "\n",
        r#"{"type":"turn-snapshot","snapshot":{"turnId":"t1","running":true,"sessionId":"s","pending":[],"text":"Part","prompt":"p"}}"#,
        "\n",
        r#"{"type":"token","text":" two"}"#,
        "\n",
        r#"{"type":"done"}"#,
        "\n"
    );
    let mut h = direct(Script::default().on("/api/chat", Reply::Body(BODY)));
    send(&mut h, "think");
    assert!(
        h.query_by_label_contains("Thought for").is_some(),
        "the first token collapses the reasoning"
    );
    assert!(
        h.query_by_label("Weighing the options.").is_none(),
        "collapsed"
    );
    assert!(
        has(&h, "Part two"),
        "same turn continued, no duplicate text"
    );
    assert!(has(&h, "Done"));
    h.get_by_label_contains("Thought for").click();
    h.run();
    assert!(has(&h, "Weighing the options."), "expands on click");
}

#[test]
fn live_reasoning_reads_thinking() {
    // APPA-252
    const LIVE: &str = concat!(r#"{"type":"thinking","text":"Hmm."}"#, "\n");
    let engine = Script::default().on("/api/chat", Reply::Body(LIVE));
    let mut h = direct(engine);
    send(&mut h, "q");
    assert!(
        h.query_by_label_contains("Thinking\u{2026}").is_some(),
        "live head"
    );
    assert!(has(&h, "Hmm."), "open while streaming");
}

const ASKS: &str = concat!(
    r#"{"type":"turn-snapshot","snapshot":{"turnId":"t1","running":true,"sessionId":"s","pending":[],"text":"","prompt":"p"}}"#,
    "\n",
    r#"{"type":"permission","id":"p1","tool":"edit","detail":"a.ts","options":[{"optionId":"allow","name":"Allow","kind":"allow_once"},{"optionId":"deny","name":"Deny","kind":"reject_once"}]}"#,
    "\n",
    r#"{"type":"permission","id":"e1","tool":"fetch","detail":"https://example.com","egress":true,"url":"https://example.com","options":[{"optionId":"egress:allow-once","name":"Allow once","kind":"allow"},{"optionId":"egress:allow-site","name":"Always allow this site","kind":"allow"},{"optionId":"egress:danger","name":"Always allow every site","kind":"danger"},{"optionId":"egress:deny","name":"Block","kind":"reject"}]}"#,
    "\n",
    r#"{"type":"permission","id":"c1","tool":"bash","detail":"rm -rf build","exec":true,"program":"rm","reason":"deletes files","options":[{"optionId":"exec:allow-once","name":"Allow once (this command)","kind":"allow"},{"optionId":"exec:allow-turn","name":"Allow for the rest of this turn","kind":"allow"},{"optionId":"exec:deny","name":"Block","kind":"reject"}]}"#,
    "\n"
);

#[test]
fn permission_cards_answer_dock_and_deny_at_turn_end() {
    // APPA-254, APPA-264, APPA-265, APPA-266, APPA-351, APPA-375
    const TAKEN: &str = r#"{"ok":true,"data":{"resolved":true}}"#;
    let engine = Script::default()
        .on("/api/chat", Reply::Body(ASKS))
        .on("/api/chat/permission", Reply::Body(TAKEN))
        .on("/api/chat/permission", Reply::Body(TAKEN));
    let mut h = direct(engine.clone());
    send(&mut h, "fetch it");
    // A card takes no press in its first moments.
    advance(&mut h, 4);
    assert!(has(&h, "Approve tool call?"));
    assert!(has(&h, "edit \u{b7} a.ts"));
    assert!(has(&h, "The agent wants to visit a website"));
    assert!(has(&h, "https://example.com"));
    assert!(has(&h, "The agent wants to run a command"));
    assert!(has(&h, "rm \u{b7} deletes files"));
    // The dock sits above the prompt bar.
    let dock_y = h
        .get_by_label("The agent wants to visit a website")
        .rect()
        .top();
    let field_y = h.get_by_role(Role::MultilineTextInput).rect().top();
    assert!(dock_y < field_y, "dock above the composer");

    let block = h.query_all_by_label("Block").next();
    block.expect("the website's").click();
    advance(&mut h, 4);
    let perm = engine.calls_to("/api/chat/permission");
    assert_eq!(perm[0].method, Method::Post);
    assert_eq!(
        perm[0].body.as_deref(),
        Some(r#"{"id":"e1","optionId":"egress:deny"}"#)
    );
    let t = toasts(&h);
    assert_eq!(
        (t[0].title.as_str(), t[0].desc.as_str()),
        ("Blocked", "The agent won't reach that site.")
    );
    assert_eq!(t[0].tone, ToastTone::Warn);
    assert!(
        !has(&h, "The agent wants to visit a website"),
        "docked card leaves"
    );

    h.get_by_label("Allow").click();
    h.run();
    assert_eq!(
        engine.calls_to("/api/chat/permission")[1].body.as_deref(),
        Some(r#"{"id":"p1","optionId":"allow"}"#)
    );
    assert!(has(&h, "Allowed"), "inline result line");
    assert!(h.query_by_label("Deny").is_none(), "buttons gone");

    // Stop ends the turn; the open command ask is denied.
    let _ = engine.clone().on("/api/chat/cancel", Reply::Body("{}"));
    h.get_by_label("Stop").click();
    h.run();
    let perm = engine.calls_to("/api/chat/permission");
    assert_eq!(perm.len(), 3, "{perm:?}");
    assert_eq!(
        perm[2].body.as_deref(),
        Some(r#"{"id":"c1","optionId":null}"#)
    );
    let t = toasts(&h);
    assert_eq!(
        (t[0].title.as_str(), t[0].desc.as_str()),
        ("Blocked", "The agent won't run that command.")
    );
    assert!(
        !has(&h, "The agent wants to run a command"),
        "dock removed when empty"
    );
}

#[test]
fn inline_ask_left_open_reads_denied_turn_ended() {
    // APPA-264, APPA-351
    const BODY: &str = concat!(
        r#"{"type":"turn-snapshot","snapshot":{"turnId":"t1","running":true,"sessionId":"s","pending":[],"text":"","prompt":"p"}}"#,
        "\n",
        r#"{"type":"permission","id":"p1","tool":"edit","detail":"a.ts","options":[{"optionId":"allow","name":"Allow","kind":"allow_once"}]}"#,
        "\n",
        r#"{"type":"done","text":"ok"}"#,
        "\n"
    );
    let engine = Script::default().on("/api/chat", Reply::Body(BODY));
    let mut h = direct(engine.clone());
    send(&mut h, "x");
    assert!(has(&h, "Denied (turn ended)"));
    assert_eq!(
        engine.calls_to("/api/chat/permission")[0].body.as_deref(),
        Some(r#"{"id":"p1","optionId":null}"#)
    );
}

#[test]
fn website_radar_opens_through_open_external() {
    // APPA-254
    let engine = Script::default().on("/api/chat", Reply::Body(ASKS));
    let mut h = direct(engine);
    send(&mut h, "fetch it");
    h.get_by_label("Check it on Cloudflare Radar").click();
    h.run();
    assert_eq!(
        h.state().requests.take_external(),
        ["https://radar.cloudflare.com/scan"]
    );
    assert_eq!(toasts(&h)[0].title, "URL copied \u{b7} Radar opened");
}

#[test]
fn a_note_of_the_engine_is_kept_in_the_transcript() {
    const BODY: &str = concat!(
        r#"{"type":"turn-snapshot","snapshot":{"turnId":"t1","running":true,"sessionId":"s","pending":[],"text":"","prompt":"p"}}"#,
        "\n",
        r#"{"type":"note","text":"The agent process was restarted after an idle time."}"#,
        "\n",
        r#"{"type":"note","text":""}"#,
        "\n",
        r#"{"type":"token","text":"went on"}"#,
        "\n",
        r#"{"type":"done"}"#,
        "\n"
    );
    let engine = Script::default().on("/api/chat", Reply::Body(BODY));
    let mut h = direct(engine);
    send(&mut h, "hi");
    assert!(has(
        &h,
        "The agent process was restarted after an idle time."
    ));
    assert_eq!(h.query_all_by_label("Dismiss this note").count(), 1);
    h.get_by_label("Dismiss this note").click();
    h.run();
    assert!(!has(
        &h,
        "The agent process was restarted after an idle time."
    ));
}

#[test]
fn no_response_card_and_health_note_with_dismiss() {
    // APPA-289, APPA-307, APPA-386
    const BODY: &str = concat!(
        r#"{"type":"turn-snapshot","snapshot":{"turnId":"t1","running":true,"sessionId":"s","pending":[],"text":"","prompt":"p"}}"#,
        "\n",
        r#"{"type":"health","action":"recover","reason":"no output for 7 min","needsUser":true}"#,
        "\n",
        r#"{"type":"health","action":"probe","reason":"quiet","needsUser":false}"#,
        "\n",
        r#"{"type":"no-response","model":"anthropic/claude-x","reason":"overloaded_error"}"#,
        "\n",
        r#"{"type":"done"}"#,
        "\n"
    );
    let engine = Script::default().on("/api/chat", Reply::Body(BODY));
    let mut h = direct(engine);
    send(&mut h, "hi");
    assert!(has(&h, "No response from Anthropic"));
    assert!(has(
        &h,
        "anthropic/claude-x didn't respond (overloaded_error). The provider may be overloaded, or this model may be unavailable right now. Switch to another model and try again:"
    ));
    assert!(has(&h, "The session was restarted: no output for 7 min"));
    assert!(
        h.query_by_label_contains("Checked on this session")
            .is_none(),
        "self-healed probe leaves no note"
    );
    h.get_by_label("Dismiss this note").click();
    h.run();
    assert!(!has(&h, "The session was restarted: no output for 7 min"));
}

#[test]
fn a_send_with_no_account_in_use_says_why() {
    const BODY: &str = "{\"type\":\"error\",\"message\":\"No xAI account is in use. Pick one in Providers, then send again.\"}\n{\"type\":\"done\"}\n";
    let engine = Script::default().on("/api/chat", Reply::Body(BODY));
    let mut h = direct(engine);
    send(&mut h, "after removal");
    assert!(has(
        &h,
        "Not sent: No xAI account is in use. Pick one in Providers, then send again."
    ));
    assert!(!has(&h, NOT_SENT_BUSY));
}

#[test]
fn a_send_with_a_file_the_engine_cannot_read_says_why() {
    const BODY: &str = "{\"type\":\"error\",\"message\":\"notes.md is no longer staged. Attach it again.\"}\n{\"type\":\"done\"}\n";
    let engine = Script::default().on("/api/chat", Reply::Body(BODY));
    let mut h = direct(engine);
    send(&mut h, "read it");
    assert!(has(
        &h,
        "Not sent: notes.md is no longer staged. Attach it again."
    ));
    assert!(!has(&h, NOT_SENT_BUSY));
}

#[test]
fn refused_send_pauses_then_gives_the_prompt_back() {
    // APPA-357, APPA-358, APPA-404, APPA-403
    const BODY: &str = "{\"type\":\"error\",\"message\":\"A chat turn is already running\"}\n{\"type\":\"done\"}\n";
    let engine = Script::default().on("/api/chat", Reply::Body(BODY));
    let mut h = direct(engine.clone());
    send(&mut h, "second prompt");
    assert!(has(&h, NOT_SENT_BUSY));
    assert!(has(&h, "Not sent"));
    assert!(
        h.query_by_label_contains("already running").is_none(),
        "no error line"
    );
    assert_eq!(
        engine.calls_to("/api/chat/status").len(),
        1,
        "checks the engine"
    );
    assert!(send_button(&h), "Send paused");
    send_node(&h).hover();
    advance(&mut h, 4);
    assert!(has(
        &h,
        "Sending is paused until session status is confirmed"
    ));
    engine.release("/api/chat/status", Reply::Body(r#"{"data":null}"#));
    h.run();
    assert_eq!(
        h.get_by_role(Role::MultilineTextInput).value().as_deref(),
        Some("second prompt")
    );
    assert!(has(&h, BACK_IN_COMPOSER));
    assert!(!send_button(&h));
    send_node(&h).hover();
    advance(&mut h, 4);
    assert!(has(&h, "Enter"), "Send|Enter tooltip");
}

#[test]
fn a_refused_prompt_survives_a_folder_change() {
    const BODY: &str = "{\"type\":\"error\",\"message\":\"A chat turn is already running\"}\n{\"type\":\"done\"}\n";
    let engine = Script::default().on("/api/chat", Reply::Body(BODY));
    let mut h = direct(engine);
    send(&mut h, "second prompt");
    assert!(has(&h, NOT_SENT_BUSY));
    let s = h.state_mut();
    let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &s.requests, &s.engine);
    let moved = lucid_ui::areas::ShellEvent::WorkspaceOpened("/tmp/other".into());
    s.area.on_event(&moved, &ctx);
    h.run();
    assert_eq!(
        h.get_by_role(Role::MultilineTextInput).value().as_deref(),
        Some("second prompt")
    );
}

/// What the engine sends for a prompt when a part of LUCID is missing, taken from a run without
/// `harness/omp/checkin_extension.ts`. A reader may stop at the error, so `done` may be missing.
const NOT_STARTED: &str = concat!(
    r#"{"type":"turn-snapshot","snapshot":{"turnId":"1600da97be16e0d9","sessionId":null,"startedAt":1798084824824,"running":true,"prompt":"What does this project do?","text":"","pending":[]}}"#,
    "\n",
    r#"{"type":"error","message":"LUCID did not start this session: a part that protects it did not load: the check-in with other agents (checkin_extension). Reinstall LUCID to repair it: your settings and sessions stay."}"#,
    "\n",
    r#"{"type":"done","text":""}"#,
    "\n"
);

#[test]
fn a_session_that_did_not_start_ends_the_turn_and_the_next_prompt_goes_out() {
    const ANSWER: &str = concat!(
        r#"{"type":"turn-snapshot","snapshot":{"turnId":"t2","running":true,"sessionId":"s","pending":[],"text":"","prompt":"p"}}"#,
        "\n",
        r#"{"type":"done","text":"here again"}"#,
        "\n"
    );
    let cut = NOT_STARTED.find(r#"{"type":"done""#).expect("done");
    for stream in [NOT_STARTED, &NOT_STARTED[..cut]] {
        let engine = Script::default()
            .on("/api/chat", Reply::Body(stream))
            .on("/api/chat", Reply::Body(ANSWER));
        let mut h = direct(engine.clone());
        send(&mut h, "What does this project do?");
        assert!(has(&h, "The agent did not start"));
        assert!(
            h.query_all_by_label_contains("(checkin_extension). Reinstall LUCID")
                .count()
                == 1,
            "the reason, once"
        );
        for gone in [CONNECTION_LOST, MAY_STILL_RUN, "Stop"] {
            assert!(!has(&h, gone), "{gone}");
        }
        send(&mut h, "again");
        assert_eq!(engine.calls_to("/api/chat").len(), 2, "sent, not queued");
        assert!(has(&h, "here again"));
    }
}

#[test]
fn reconnect_banner_rejoins_or_says_why_not() {
    // APPA-394, APPA-395, CHAT-128
    const PARTIAL: &str = concat!(
        r#"{"type":"turn-snapshot","snapshot":{"turnId":"t1","running":true,"sessionId":"s","pending":[],"text":"","prompt":"p"}}"#,
        "\n",
        r#"{"type":"token","text":"partial"}"#,
        "\n",
        r#"{"type":"connection","state":"failed","message":"[backend error 409]"}"#,
        "\n"
    );
    const REST: &str = concat!(
        r#"{"type":"turn-snapshot","snapshot":{"turnId":"t1","running":true,"sessionId":"s","pending":[],"text":"partial","prompt":"p"}}"#,
        "\n",
        r#"{"type":"done","text":"partial and more"}"#,
        "\n"
    );
    let engine = Script::default()
        .on("/api/chat", Reply::Body(PARTIAL))
        .on(
            "/api/chat/status",
            Reply::Body(r#"{"data":{"turnId":"t0","running":true}}"#),
        )
        .on(
            "/api/chat/status",
            Reply::Body(r#"{"data":{"turnId":"t1","running":true}}"#),
        )
        .on("/api/chat/attach", Reply::Body(REST));
    let mut h = direct(engine.clone());
    send(&mut h, "q");
    assert!(has(&h, CONNECTION_LOST));
    assert!(has(&h, "[backend error 409]"), "says why, once");
    assert!(has(&h, MAY_STILL_RUN));
    assert!(has(&h, "Stop"), "the turn may still run");

    h.get_by_label("Reconnect").click();
    h.run();
    assert!(has(
        &h,
        "Unable to reconnect: The original turn is no longer available; Stop to release this composer"
    ));
    h.get_by_label("Reconnect").click();
    h.run();
    assert_eq!(
        engine.calls_to("/api/chat/attach").len(),
        1,
        "re-attached, nothing re-sent"
    );
    assert_eq!(engine.calls_to("/api/chat").len(), 1);
    assert!(has(&h, "partial and more"));
    assert!(h.query_by_label("Reconnect").is_none(), "banner gone");
    assert!(has(&h, "Send"));
}

#[test]
fn failed_stop_shows_the_banner() {
    // APPA-397
    let engine = Script::default().on("/api/chat/cancel", Reply::Fail("HTTP 500"));
    let mut h = direct(engine);
    send(&mut h, "q");
    h.get_by_label("Stop").click();
    h.run();
    assert!(has(
        &h,
        "Stop was not confirmed: HTTP 500. Reconnect or try Stop again."
    ));
    assert!(has(&h, "Reconnect"));
}

#[test]
fn a_rejoin_drops_asks_the_engine_no_longer_waits_on() {
    const ASK: &str = concat!(
        r#"{"type":"turn-snapshot","snapshot":{"turnId":"t1","running":true,"sessionId":"s","pending":[],"text":"","prompt":"p"}}"#,
        "\n",
        r#"{"type":"permission","id":"w1","tool":"fetch","egress":true,"url":"https://old.example","options":[{"optionId":"ok","name":"Allow","kind":"allow_once"}]}"#,
        "\n",
        r#"{"type":"connection","state":"reconnecting","message":"re-attaching"}"#,
        "\n",
        r#"{"type":"turn-snapshot","snapshot":{"turnId":"t1","running":true,"sessionId":"s","pending":[],"text":"","prompt":"p"}}"#,
        "\n"
    );
    let engine = Script::default().on("/api/chat", Reply::Body(ASK));
    let mut h = direct(engine.clone());
    send(&mut h, "q");
    assert!(!has(&h, "https://old.example"), "stale card removed");
    assert!(
        engine.calls_to("/api/chat/permission").is_empty(),
        "removed, not denied"
    );
}

#[test]
fn a_second_enter_does_not_answer_the_next_ask() {
    const TWO: &str = concat!(
        r#"{"type":"permission","id":"c1","tool":"bash","detail":"rm -rf x","exec":true,"danger":true,"options":[{"optionId":"once","name":"Run once","kind":"allow_once"},{"optionId":"session","name":"Allow this session","kind":"allow_always"},{"optionId":"deny","name":"Block","kind":"reject_once"}]}"#,
        "\n",
        r#"{"type":"permission","id":"c2","tool":"bash","detail":"ls","exec":true,"options":[{"optionId":"once","name":"Run once","kind":"allow_once"},{"optionId":"session","name":"Allow this session","kind":"allow_always"},{"optionId":"program","name":"Always allow this program","kind":"allow_always"},{"optionId":"deny","name":"Block","kind":"reject_once"}]}"#,
        "\n"
    );
    let engine = Script::default().on("/api/chat", Reply::Body(TWO));
    let mut h = direct(engine.clone());
    send(&mut h, "q");
    // A card takes no answer in its first moments.
    advance(&mut h, 4);
    h.get_all_by_label("Block")
        .next()
        .expect("first ask")
        .focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.key_press(Key::Enter);
    h.run();
    let perm = engine.calls_to("/api/chat/permission");
    assert_eq!(perm.len(), 1, "{perm:?}");
}

#[test]
fn checkin_card_opens_closes_and_asks() {
    // APPA-348
    let engine = Script::default().on(
        "/api/interject",
        Reply::Body(r#"{"ok":true,"data":{"pending":1}}"#),
    );
    let mut h = direct(engine.clone());
    send(&mut h, "hello");
    h.get_by_label("Check in").click();
    h.run();
    assert!(has(&h, "Check-in"));
    assert!(h.query_by_label_contains("Elapsed: 00:0").is_some());
    assert!(has(&h, "Now: Getting oriented\u{2026}"));
    assert!(has(&h, "No slow tool calls reported yet."));
    assert!(has(&h, "Staged prompts: 0"));
    h.key_press(Key::Escape);
    h.run();
    assert!(!has(&h, "Check-in"), "Esc closes");
    h.get_by_label("Check in").click();
    h.run();
    h.get_by_label("Ask agent for a status update").click();
    h.run();
    let c = engine.calls_to("/api/interject");
    let body: serde_json::Value =
        serde_json::from_str(c[0].body.as_deref().unwrap_or_default()).expect("json");
    assert_eq!(body["target"], "master");
    assert_eq!(body["live"], true);
    assert!(
        body["text"]
            .as_str()
            .is_some_and(|t| t.starts_with("Please give a brief status update"))
    );
    assert!(has(
        &h,
        "Check-in sent - the agent will answer at its next tool boundary."
    ));
}

#[test]
fn details_toggles_the_progress_strip() {
    // APPA-335, APPA-350 (quiet default)
    const BODY: &str = concat!(
        r#"{"type":"turn-snapshot","snapshot":{"turnId":"t1","running":true,"sessionId":"s","pending":[],"text":"","prompt":"p"}}"#,
        "\n",
        r#"{"type":"progress","progress":{"elapsedMs":4000,"lastSignalMs":1000,"stepsDone":1,"stepsOpen":[{"label":"bash"}],"liveness":{"state":"working","label":"waiting on bash for 3 s","detail":"d"}}}"#,
        "\n"
    );
    let engine = Script::default().on("/api/chat", Reply::Body(BODY));
    let mut h = direct(engine.clone());
    send(&mut h, "q");
    assert!(
        h.query_by_label_contains("waiting on bash").is_none(),
        "closed by default"
    );
    h.get_by_label("Details").click();
    h.run();
    assert!(has(&h, "Hide details"));
    assert!(h.query_by_label_contains("step 2").is_some());
    assert!(has(&h, "waiting on bash for 3 s \u{b7} signal just now"));
    h.get_by_label("Hide details").click();
    h.run();
    assert!(h.query_by_label_contains("waiting on bash").is_none());
    let _ = engine.on("/api/chat/cancel", Reply::Body("{}"));
    h.get_by_label("Details").click();
    h.run();
    h.get_by_label("Stop").click();
    h.run();
    assert!(
        h.query_by_label_contains("waiting on bash").is_none(),
        "strip closes with the turn"
    );
    assert!(h.query_by_label("Details").is_none());
}

fn shell(engine: Script, theme: &str, size: Vec2) -> Harness<'static, Shell> {
    let mut shell = Shell::new(Box::new(engine));
    shell.set_theme(theme);
    let mut h = Harness::builder()
        .with_size(size)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    h.run();
    h
}

fn snap(h: &mut Harness<'static, Shell>, name: &str) {
    let report = audit_harness(h);
    assert!(report.is_clean(), "{name}: {report:?}");
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(name, &SnapshotOptions::new().output_path(out));
}

/// Running turn with live reasoning, Details open and the Check-in card.
fn hud_scene(theme: &str, size: Vec2, tag: &str) {
    const BODY: &str = concat!(
        r#"{"type":"turn-snapshot","snapshot":{"turnId":"t1","running":true,"sessionId":"s","pending":[],"text":"","prompt":"p"}}"#,
        "\n",
        r#"{"type":"thinking","text":"Weighing the approach before touching any file."}"#,
        "\n",
        r#"{"type":"usage","used":12345,"size":200000,"cost":0.125}"#,
        "\n",
        r#"{"type":"progress","progress":{"elapsedMs":4000,"lastSignalMs":1000,"stepsDone":1,"stepsOpen":[],"liveness":{"state":"streaming","label":"alive, streaming","detail":"d"}}}"#,
        "\n"
    );
    let mut h = shell(
        Script::default().on("/api/chat", Reply::Body(BODY)),
        theme,
        size,
    );
    send(&mut h, "Build a small game");
    h.get_by_label("Details").click();
    h.run();
    h.get_by_label("Check in").click();
    h.run();
    snap(&mut h, &format!("APPA-333-after-{tag}"));
}

/// Inline ask plus the website and command dock.
fn approvals_scene(theme: &str, size: Vec2, tag: &str) {
    let mut h = shell(
        Script::default().on("/api/chat", Reply::Body(ASKS)),
        theme,
        size,
    );
    send(&mut h, "fetch it");
    snap(&mut h, &format!("APPA-254-after-{tag}"));
}

/// Settled turn: collapsed reasoning, no-response card, health note.
fn turn_end_scene(theme: &str, size: Vec2, tag: &str) {
    const BODY: &str = concat!(
        r#"{"type":"turn-snapshot","snapshot":{"turnId":"t1","running":true,"sessionId":"s","pending":[],"text":"","prompt":"p"}}"#,
        "\n",
        r#"{"type":"thinking","text":"Hmm."}"#,
        "\n",
        r#"{"type":"health","action":"recover","reason":"no output for 7 min","needsUser":true}"#,
        "\n",
        r#"{"type":"no-response","model":"anthropic/claude-x","stopReason":"end_turn"}"#,
        "\n",
        r#"{"type":"done"}"#,
        "\n"
    );
    let mut h = shell(
        Script::default().on("/api/chat", Reply::Body(BODY)),
        theme,
        size,
    );
    send(&mut h, "hello");
    snap(&mut h, &format!("APPA-289-after-{tag}"));
}

/// The Reconnect banner after re-attach failed.
fn reconnect_scene(theme: &str, size: Vec2, tag: &str) {
    const PARTIAL: &str = concat!(
        r#"{"type":"token","text":"Partial answer"}"#,
        "\n",
        r#"{"type":"connection","state":"failed","message":"[backend error 409]"}"#,
        "\n"
    );
    let engine = Script::default().on("/api/chat", Reply::Body(PARTIAL));
    let mut h = shell(engine, theme, size);
    send(&mut h, "q");
    snap(&mut h, &format!("APPA-394-after-{tag}"));
}

/// One snapshot test per scene, theme and size (a harness holds one snapshot result).
macro_rules! scenes {
    ($($name:ident: $scene:ident, $theme:literal, $size:expr, $tag:literal;)*) => {
        $(#[test]
        fn $name() {
            $scene($theme, $size, $tag);
        })*
    };
}

scenes! {
    hud_dark_wide: hud_scene, "lucid-dark", WIDE, "lucid-dark-wide";
    hud_dark_narrow: hud_scene, "lucid-dark", NARROW, "lucid-dark-narrow";
    hud_light_wide: hud_scene, "lucid-light", WIDE, "lucid-light-wide";
    hud_light_narrow: hud_scene, "lucid-light", NARROW, "lucid-light-narrow";
    approvals_dark_wide: approvals_scene, "lucid-dark", WIDE, "lucid-dark-wide";
    approvals_dark_narrow: approvals_scene, "lucid-dark", NARROW, "lucid-dark-narrow";
    approvals_light_wide: approvals_scene, "lucid-light", WIDE, "lucid-light-wide";
    approvals_light_narrow: approvals_scene, "lucid-light", NARROW, "lucid-light-narrow";
    turn_end_dark_wide: turn_end_scene, "lucid-dark", WIDE, "lucid-dark-wide";
    turn_end_dark_narrow: turn_end_scene, "lucid-dark", NARROW, "lucid-dark-narrow";
    turn_end_light_wide: turn_end_scene, "lucid-light", WIDE, "lucid-light-wide";
    turn_end_light_narrow: turn_end_scene, "lucid-light", NARROW, "lucid-light-narrow";
    reconnect_dark_wide: reconnect_scene, "lucid-dark", WIDE, "lucid-dark-wide";
    reconnect_dark_narrow: reconnect_scene, "lucid-dark", NARROW, "lucid-dark-narrow";
    reconnect_light_wide: reconnect_scene, "lucid-light", WIDE, "lucid-light-wide";
    reconnect_light_narrow: reconnect_scene, "lucid-light", NARROW, "lucid-light-narrow";
}

#[test]
fn a_prompt_typed_after_new_session_is_sent() {
    // "New session" tells the conversation `SessionSwitching`, then only `SessionReset` once Main
    // holds the new session (repo_git/switch.rs): Send must be back.
    let engine = Script::default();
    let mut h = direct(engine.clone());
    for event in [
        lucid_ui::areas::ShellEvent::SessionSwitching,
        lucid_ui::areas::ShellEvent::SessionReset,
    ] {
        let s = h.state_mut();
        let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &s.requests, &s.engine);
        s.area.on_event(&event, &ctx);
    }
    h.run();
    send(&mut h, "first prompt of the new session");
    assert_eq!(engine.calls_to("/api/chat").len(), 1, "the prompt was sent");
}

#[test]
fn a_finished_turn_raises_turn_ended_once() {
    // WORKSPACE-505: the session list reloads when a turn ends (app.ts `renderChatTurn` finally).
    let engine = Script::default();
    let mut h = direct(engine.clone());
    send(&mut h, "Fix the crash");
    let early = h.state().requests.take_events();
    assert!(
        !early.contains(&lucid_ui::areas::ShellEvent::TurnEnded),
        "still running: {early:?}"
    );
    engine.release("/api/chat", Reply::Body(FULL_TURN));
    h.run();
    // The turn's usage samples travel as slice events; only the turn's own are counted here.
    let mut ended = h.state().requests.take_events();
    ended.retain(|e| !matches!(e, lucid_ui::areas::ShellEvent::Slice(_)));
    assert_eq!(ended, [lucid_ui::areas::ShellEvent::TurnEnded]);
}

/// `n` command asks with four answers each.
fn asks(n: usize, command: &str, reason: &str) -> &'static str {
    use std::fmt::Write as _;

    let mut out = String::new();
    for i in 0..n {
        let _ = write!(
            out,
            r#"{{"type":"permission","id":"c{i}","tool":"bash","detail":"{command}","exec":true,"program":"python3","reason":"{reason}","options":[{{"optionId":"once","name":"Run once","kind":"allow_once"}},{{"optionId":"session","name":"Allow this session","kind":"allow_always"}},{{"optionId":"program","name":"Always allow this program","kind":"allow_always"}},{{"optionId":"deny","name":"Block","kind":"reject_once"}}]}}"#
        );
        out.push('\n');
    }
    out.leak()
}

#[test]
fn approvals_leave_stop_and_the_message_box_in_the_window() {
    let command =
        "python3 tools/rename_everything.py --root src --from old_name --to new_name && ".repeat(8);
    let reason = "It changes many files at once and cannot be taken back without git. ".repeat(6);
    let long = (command.as_str(), reason.as_str());
    let short = ("ls", "not on the list");
    // The app draws "100%" at 1.08 pixels per point, so a window holds that much less.
    for size in [NARROW, WIDE] {
        for (n, (command, reason)) in [
            (1, short),
            (1, long),
            (2, short),
            (2, long),
            (3, short),
            (3, long),
        ] {
            let what = format!("{n} asks of {} letters at {size}", command.len());
            let engine = Script::default().on("/api/chat", Reply::Body(asks(n, command, reason)));
            let mut shell = Shell::new(Box::new(engine.clone()));
            shell.set_theme("lucid-dark");
            let mut h = Harness::builder()
                .with_size(size / 1.08)
                .with_pixels_per_point(1.08)
                .with_max_steps(40)
                .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
            h.run();
            send(&mut h, "clean up");
            let window = h.ctx.content_rect();
            let field = h.get_by_role(Role::MultilineTextInput).rect();
            let stop = h
                .query_all_by_label("Stop")
                .find(|n| n.accesskit_node().role() == Role::Button)
                .expect("Stop")
                .rect();
            assert!(
                window.contains_rect(field),
                "{what}: the message box at {field:?}"
            );
            assert!(window.contains_rect(stop), "{what}: Stop at {stop:?}");
            let blocks: Vec<_> = h.query_all_by_label("Block").map(|b| b.rect()).collect();
            assert_eq!(blocks.len(), n);
            assert!(
                blocks[0].bottom() <= field.top() && blocks[0].top() > 0.0,
                "{what}: the first Block at {:?}, the message box at {field:?}",
                blocks[0]
            );
            // The last ask is reached by the keyboard, answered, and leaves.
            h.query_all_by_label("Block").last().expect("Block").focus();
            for _ in 0..6 {
                h.step();
            }
            let last = h.query_all_by_label("Block").last().expect("Block").rect();
            assert!(
                last.bottom() <= field.top(),
                "{what}: the last Block at {last:?}"
            );
            h.query_all_by_label("Block").last().expect("Block").click();
            h.run();
            let sent = engine.calls_to("/api/chat/permission");
            let want = format!(r#"{{"id":"c{}","optionId":"deny"}}"#, n - 1);
            assert_eq!(sent.len(), 1, "{what}");
            assert_eq!(sent[0].body.as_deref(), Some(want.as_str()), "{what}");
        }
    }
}

#[test]
fn a_report_names_the_model_that_answered() {
    let turn = |model: &str| -> &'static str {
        format!(
            "{}\n{}\n{}\n",
            r#"{"type":"tool","id":"c1","name":"read","detail":"read src/a.ts"}"#,
            r#"{"type":"token","text":"Read."}"#,
            format_args!(r#"{{"type":"done","model":"{model}"}}"#),
        )
        .leak()
    };
    let engine = Script::default()
        .on("/api/chat", Reply::Body(turn("first/model")))
        .on("/api/chat", Reply::Body(turn("second/model")));
    let mut h = direct(engine.clone());
    send(&mut h, "one");
    send(&mut h, "two");
    h.query_all_by_label("Generate engineering report")
        .next()
        .expect("the report of the first turn")
        .click();
    h.run();
    let sent = engine.calls_to("/api/eval/report");
    let body = sent[0].body.as_deref().unwrap_or_default();
    assert!(body.contains(r#""model":"first/model""#), "{body}");
}

/// Enter held down on Remove does not take away the prompt that moved up; the next Enter does.
#[test]
fn a_held_enter_removes_one_staged_prompt() {
    const RUNS: &str = concat!(r#"{"type":"thinking","text":"Hmm."}"#, "\n");
    let engine = Script::default().on("/api/chat", Reply::Body(RUNS));
    let mut h = direct(engine);
    send(&mut h, "go");
    for text in ["first", "second", "third"] {
        send(&mut h, text);
        h.get_by_label("Queue for next turn").click();
        h.run();
    }
    let staged = |h: &Harness<'static, Direct>| -> Vec<String> {
        h.state()
            .area
            .staged()
            .iter()
            .map(|q| q.text.clone())
            .collect()
    };
    assert_eq!(staged(&h), ["first", "second", "third"]);
    h.query_all_by_label("Remove staged prompt")
        .next()
        .expect("Remove")
        .focus();
    h.run();
    h.key_down(Key::Enter);
    h.run();
    assert_eq!(staged(&h), ["second", "third"]);
    double_press::enter_repeat(&h);
    h.run();
    assert_eq!(staged(&h), ["second", "third"]);
    h.key_up(Key::Enter);
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(
        staged(&h),
        ["third"],
        "the keyboard is on the prompt that moved up"
    );
}

/// The stack of staged prompts closes up when one leaves: a double click on a pill's cross must not take
/// the pill that moves into its place.
#[test]
fn a_double_click_takes_one_staged_prompt() {
    const RUNS: &str = concat!(r#"{"type":"thinking","text":"Hmm."}"#, "\n");
    let engine = Script::default().on("/api/chat", Reply::Body(RUNS));
    let mut h = direct(engine);
    send(&mut h, "go");
    for text in ["first", "second", "third"] {
        send(&mut h, text);
        h.get_by_label("Queue for next turn").click();
        h.run();
    }
    let label = "Remove staged prompt";
    let at = h.query_all_by_label(label).next().expect(label).rect();
    double_press::double_click(&mut h, at.center());
    let staged = h.state().area.staged();
    let staged: Vec<&str> = staged.iter().map(|q| q.text.as_str()).collect();
    assert_eq!(staged, ["second", "third"]);
}

/// Two notes: a double click dismisses the one under the pointer and leaves the one that moves up, and
/// so do two Enters.
#[test]
fn a_second_press_on_dismiss_leaves_the_next_note() {
    const BODY: &str = concat!(
        r#"{"type":"health","action":"recover","reason":"run 1","needsUser":true}"#,
        "\n",
        r#"{"type":"health","action":"recover","reason":"run 2","needsUser":true}"#,
        "\n",
        r#"{"type":"done","text":"ok"}"#,
        "\n"
    );
    for mouse in [true, false] {
        let engine = Script::default().on("/api/chat", Reply::Body(BODY));
        let mut h = direct(engine);
        send(&mut h, "hi");
        let first = h.query_all_by_label("Dismiss this note").next();
        let first = first.expect("a note");
        if mouse {
            let at = first.rect().center();
            double_press::double_click(&mut h, at);
        } else {
            first.focus();
            h.run_steps(2);
            double_press::enter_held(&mut h);
        }
        assert!(!has(&h, "The session was restarted: run 1"), "{mouse}");
        assert!(has(&h, "The session was restarted: run 2"), "{mouse}");
    }
}
