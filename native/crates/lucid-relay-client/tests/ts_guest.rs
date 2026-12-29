// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/collab/guest.test.ts` (17 tests), of the `CollabGuest` tests in `user_turn.test.ts` (1),
//! `model_folder_select.test.ts` (3) and `fleet_remote.test.ts` (2), and of `prompt_audio.test.ts` (6), over
//! a mock transport.

#![expect(
    clippy::assert_is_empty,
    reason = "the message would print the empty side only"
)]
#![expect(
    clippy::fn_params_excessive_bools,
    reason = "test builders mirror the TS flags"
)]

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use lucid_relay_client::frames::{
    Access, AnswerScope, COLLAB_PROTOCOL_VERSION, CollabOptions, Frame, GuestFrame, HostFrame,
    MAX_PROMPT_AUDIO_BYTES, ModelChoice, Participant, PeerRole, Posture, PromptAudio,
    SessionHeader, SttSource, Welcome, WorkspaceOption,
};
use lucid_relay_client::guest::{
    CollabGuest, GuestHooks, GuestPhase, GuestStartOpts, GuestTransport,
};
use lucid_relay_client::support::{CloseHandler, FrameHandler, OpenHandler};
use lucid_relay_client::turn_journal::{Role, TranscriptTurn};
use serde_json::{Value, json};

#[derive(Default)]
struct Wire {
    sent: RefCell<Vec<(GuestFrame, u32)>>,
    closed: Cell<bool>,
    on_open: RefCell<Option<Rc<OpenHandler>>>,
    on_frame: RefCell<Option<Rc<FrameHandler>>>,
    on_close: RefCell<Option<Rc<CloseHandler>>>,
}

#[derive(Clone, Default)]
struct Mock(Rc<Wire>);

impl GuestTransport for Mock {
    fn set_on_open(&self, sink: OpenHandler) {
        *self.0.on_open.borrow_mut() = Some(Rc::new(sink));
    }
    fn set_on_frame(&self, sink: FrameHandler) {
        *self.0.on_frame.borrow_mut() = Some(Rc::new(sink));
    }
    fn set_on_close(&self, sink: CloseHandler) {
        *self.0.on_close.borrow_mut() = Some(Rc::new(sink));
    }
    fn connect(&self) {
        self.open();
    }
    fn send(&self, frame: &Frame, target_peer: u32) {
        let (Frame::Guest(f) | Frame::Write { frame: f, .. }) = frame else {
            panic!("a guest sends guest frames")
        };
        self.0.sent.borrow_mut().push((f.clone(), target_peer));
    }
    fn close(&self) {
        self.0.closed.set(true);
    }
}

impl Mock {
    fn open(&self) {
        let sink = self.0.on_open.borrow().clone().expect("wired");
        sink();
    }
    fn host(&self, frame: HostFrame) {
        let sink = self.0.on_frame.borrow().clone().expect("wired");
        sink(Frame::Host(frame), 0);
    }
    fn drop_link(&self, reason: &str, again: bool) {
        let sink = self.0.on_close.borrow().clone().expect("wired");
        sink(reason, again);
    }
    fn sent(&self) -> Vec<GuestFrame> {
        self.0
            .sent
            .borrow()
            .iter()
            .map(|(f, _)| f.clone())
            .collect()
    }
    fn all_to_host(&self) -> bool {
        self.0.sent.borrow().iter().all(|(_, p)| *p == 0)
    }
    fn clear(&self) {
        self.0.sent.borrow_mut().clear();
    }
    /// `since` of every hello sent.
    fn hellos(&self) -> Vec<Option<u64>> {
        self.sent()
            .into_iter()
            .filter_map(|f| match f {
                GuestFrame::Hello { since, .. } => Some(since),
                _ => None,
            })
            .collect()
    }
}

#[derive(Default)]
struct Seen {
    welcomes: Cell<usize>,
    events: RefCell<Vec<(String, Option<u64>)>>,
    lane_events: RefCell<Vec<String>>,
    lane_syncs: RefCell<Vec<(String, usize)>>,
    ends: RefCell<Vec<String>>,
    errors: RefCell<Vec<String>>,
    options: RefCell<Vec<CollabOptions>>,
    user_turns: RefCell<Vec<(String, String, Option<u64>)>>,
    states: Cell<usize>,
    views: Cell<usize>,
}

impl GuestHooks for Seen {
    fn welcome(&self, _: &Welcome) {
        self.welcomes.set(self.welcomes.get() + 1);
    }
    fn event(&self, event: &Value, seq: Option<u64>) {
        let kind = event["type"].as_str().unwrap_or_default().to_owned();
        self.events.borrow_mut().push((kind, seq));
    }
    fn lane_event(&self, lane_id: &str, _: &Value) {
        self.lane_events.borrow_mut().push(lane_id.to_owned());
    }
    fn lane_sync(&self, lane_id: &str, transcript: &[TranscriptTurn]) {
        self.lane_syncs
            .borrow_mut()
            .push((lane_id.to_owned(), transcript.len()));
    }
    fn state(&self, _: &[Participant], _: &str, _: Option<f64>) {
        self.states.set(self.states.get() + 1);
    }
    fn end(&self, reason: &str) {
        self.ends.borrow_mut().push(reason.to_owned());
    }
    fn error(&self, message: &str) {
        self.errors.borrow_mut().push(message.to_owned());
    }
    fn options(&self, options: &CollabOptions) {
        self.options.borrow_mut().push(options.clone());
    }
    fn user_turn(&self, text: &str, from: &str, seq: Option<u64>) {
        self.user_turns
            .borrow_mut()
            .push((text.into(), from.into(), seq));
    }
    fn view_changed(&self) {
        self.views.set(self.views.get() + 1);
    }
}

fn join(name: &str, write_token: Option<Vec<u8>>) -> (CollabGuest, Mock, Rc<Seen>) {
    let mock = Mock::default();
    let seen = Rc::new(Seen::default());
    let hooks: Rc<dyn GuestHooks> = Rc::<Seen>::clone(&seen);
    let opts = GuestStartOpts {
        name: name.to_owned(),
        write_token,
    };
    (CollabGuest::new(mock.clone(), opts, hooks), mock, seen)
}

fn started() -> (CollabGuest, Mock, Rc<Seen>) {
    let (guest, mock, seen) = join("bob", None);
    guest.start();
    (guest, mock, seen)
}

fn header() -> SessionHeader {
    SessionHeader {
        session_id: "s1".into(),
        title: "Fix the guard".into(),
        model: "claude-opus-4-8".into(),
        host_name: "alice".into(),
        started_at: 1_000.0,
    }
}

fn turn(role: Role, text: &str, seq: Option<u64>) -> TranscriptTurn {
    let mut t = TranscriptTurn::new(role, text);
    t.seq = seq;
    t
}

fn welcome_with(read_only: bool, transcript: Vec<TranscriptTurn>, since: Option<u64>) -> HostFrame {
    HostFrame::Welcome(Box::new(Welcome {
        protocol: f64::from(COLLAB_PROTOCOL_VERSION),
        header: header(),
        transcript,
        participants: vec![Participant {
            peer_id: 1,
            name: "bob".into(),
            role: PeerRole::Guest,
            access: Access::View,
        }],
        read_only,
        posture: None,
        since,
        complete: true,
    }))
}

fn welcome(read_only: bool) -> HostFrame {
    welcome_with(read_only, vec![turn(Role::User, "hi", None)], None)
}

fn event(event: Value, seq: Option<u64>) -> HostFrame {
    HostFrame::Event {
        event,
        lane: None,
        seq,
    }
}

fn done(text: &str, seq: Option<u64>) -> HostFrame {
    event(json!({ "type": "done", "text": text }), seq)
}

fn last_turn(guest: &CollabGuest) -> TranscriptTurn {
    guest.view().transcript.last().cloned().expect("a turn")
}

// --- guest.test.ts: P-COLLAB.4 ---

#[test]
fn sends_a_hello_to_the_host_on_connect() {
    let (_guest, mock, _) = started();
    assert_eq!(
        mock.sent(),
        [GuestFrame::Hello {
            protocol: json!(COLLAB_PROTOCOL_VERSION),
            name: "bob".into(),
            write_token: None,
            since: None
        }]
    );
    assert!(mock.all_to_host());
}

#[test]
fn includes_the_base64url_write_token_from_a_full_link() {
    let (guest, mock, _) = join("bob", Some(vec![7; 16]));
    guest.start();
    let GuestFrame::Hello { write_token, .. } = &mock.sent()[0] else {
        panic!("hello")
    };
    assert_eq!(write_token.as_deref(), Some("BwcHBwcHBwcHBwcHBwcHBw"));
}

#[test]
fn applies_a_welcome_and_goes_live() {
    let (guest, mock, seen) = started();
    mock.host(welcome(true));
    assert_eq!(seen.welcomes.get(), 1);
    let v = guest.view();
    assert_eq!(v.phase, GuestPhase::Live);
    assert_eq!(v.header.expect("header").title, "Fix the guard");
    assert_eq!(
        v.transcript
            .iter()
            .map(|t| t.text.as_str())
            .collect::<Vec<_>>(),
        ["hi"]
    );
    assert_eq!(v.participants[0].name, "bob");
    assert!(v.read_only);
}

#[test]
fn streams_live_events_in_order_and_folds_done_and_usage() {
    let (guest, mock, seen) = started();
    mock.host(welcome(true));
    mock.host(event(json!({ "type": "token", "text": "hi" }), None));
    mock.host(event(
        json!({ "type": "usage", "used": 50, "size": 200, "cost": 0 }),
        None,
    ));
    mock.host(done("all done", None));
    let kinds: Vec<String> = seen.events.borrow().iter().map(|e| e.0.clone()).collect();
    assert_eq!(kinds, ["token", "usage", "done"]);
    assert_eq!(guest.view().context_pct, Some(25.0));
    assert_eq!(last_turn(&guest), turn(Role::Assistant, "all done", None));
}

#[test]
fn refreshes_roster_model_and_context_on_a_state_frame() {
    let (guest, mock, seen) = started();
    mock.host(welcome(true));
    let who = |peer_id, name: &str| Participant {
        peer_id,
        name: name.into(),
        role: PeerRole::Guest,
        access: Access::View,
    };
    mock.host(HostFrame::State {
        participants: vec![who(1, "bob"), who(2, "carol")],
        model: "claude-sonnet-5".into(),
        context_pct: Some(40.0),
        posture: None,
    });
    let v = guest.view();
    assert_eq!(v.participants.len(), 2);
    assert_eq!(v.model, "claude-sonnet-5");
    assert_eq!(v.context_pct, Some(40.0));
    assert_eq!(seen.states.get(), 1);
}

#[test]
fn ends_on_bye_and_ignores_later_frames() {
    let (guest, mock, seen) = started();
    mock.host(welcome(true));
    mock.host(HostFrame::Bye {
        reason: "host ended the session".into(),
    });
    assert_eq!(*seen.ends.borrow(), ["host ended the session"]);
    assert_eq!(guest.view().phase, GuestPhase::Ended);
    let before = guest.view().transcript.len();
    mock.host(done("late", None));
    assert_eq!(guest.view().transcript.len(), before);
}

#[test]
fn surfaces_a_host_error_without_ending_the_join() {
    let (guest, mock, seen) = started();
    mock.host(HostFrame::Error {
        message: "protocol mismatch: host speaks v1, guest sent v99".into(),
        wid: None,
    });
    assert!(seen.errors.borrow()[0].contains("protocol mismatch"));
    assert!(
        guest
            .view()
            .note
            .expect("note")
            .contains("protocol mismatch")
    );
    assert_ne!(guest.view().phase, GuestPhase::Ended);
}

#[test]
fn reconnecting_on_a_transient_drop_then_ended_on_a_fatal_one() {
    let (guest, mock, _) = started();
    mock.host(welcome(true));
    mock.drop_link("connection lost", true);
    assert_eq!(guest.view().phase, GuestPhase::Reconnecting);
    mock.drop_link("bad key or corrupted frame", false);
    assert_eq!(guest.view().phase, GuestPhase::Ended);
    assert!(guest.view().note.expect("note").contains("bad key"));
}

#[test]
fn only_ever_sends_a_hello_when_nothing_is_asked_of_it() {
    let (_guest, mock, _) = started();
    mock.host(welcome(true));
    mock.host(event(json!({ "type": "token", "text": "hi" }), None));
    assert_eq!(mock.sent().len(), 1);
    assert_eq!(mock.sent()[0].kind(), "hello");
}

#[test]
fn leave_closes_the_transport_and_is_idempotent() {
    let (guest, mock, seen) = started();
    mock.host(welcome(true));
    guest.leave("you left the session");
    assert!(mock.0.closed.get());
    assert_eq!(guest.view().phase, GuestPhase::Ended);
    guest.leave("again");
    assert_eq!(seen.ends.borrow().len(), 1);
}

#[test]
fn prompt_and_abort_are_refused_when_read_only() {
    let (guest, mock, _) = started();
    mock.host(welcome(true));
    assert!(guest.read_only());
    assert!(!guest.send_prompt("do a thing", &[], None, None));
    assert!(!guest.abort());
    assert_eq!(mock.sent().len(), 1);
}

#[test]
fn prompt_and_abort_go_to_the_host_with_edit_access() {
    let (guest, mock, _) = started();
    mock.host(welcome(false));
    assert!(!guest.read_only());
    assert!(guest.send_prompt("refactor it", &[], None, None));
    assert!(guest.abort());
    assert_eq!(
        mock.sent()[1..],
        [
            GuestFrame::Prompt {
                text: "refactor it".into(),
                images: None,
                audio: None,
                stt_source: None
            },
            GuestFrame::Abort
        ]
    );
    assert!(mock.all_to_host());
    assert!(!guest.send_prompt("   ", &[String::new()], None, None));
}

// --- guest.test.ts: the settled-seq cursor ---

#[test]
fn a_fresh_hello_has_no_since_and_the_next_one_carries_the_highest_settled_seq() {
    let (guest, mock, _) = started();
    assert_eq!(mock.hellos(), [None]);
    assert_eq!(guest.since(), 0);
    let mut live = turn(Role::Assistant, "half", Some(3));
    live.live = true;
    let replay = vec![
        turn(Role::User, "a", Some(1)),
        turn(Role::Assistant, "b", Some(2)),
        live,
    ];
    mock.host(welcome_with(true, replay, None));
    assert_eq!(guest.since(), 2);
    mock.drop_link("cap", true);
    mock.open();
    assert_eq!(mock.hellos()[1], Some(2));
}

#[test]
fn settled_events_and_user_turns_advance_the_cursor() {
    let (guest, mock, seen) = started();
    mock.host(welcome(true));
    mock.host(event(json!({ "type": "token", "text": "x" }), Some(4)));
    assert_eq!(guest.since(), 0);
    mock.host(done("xy", Some(4)));
    assert_eq!(guest.since(), 4);
    mock.host(HostFrame::UserTurn {
        text: "next".into(),
        from: "alice".into(),
        seq: Some(5),
    });
    assert_eq!(guest.since(), 5);
    mock.host(event(
        json!({ "type": "no-response", "model": "m" }),
        Some(6),
    ));
    assert_eq!(guest.since(), 6);
    mock.host(done("old host", None));
    assert_eq!(guest.since(), 6);
    let seqs: Vec<Option<u64>> = seen.events.borrow().iter().map(|e| e.1).collect();
    assert_eq!(seqs, [Some(4), Some(4), Some(6), None]);
    assert_eq!(seen.user_turns.borrow()[0].2, Some(5));
    let turns = guest.view().transcript;
    assert_eq!(
        turns[turns.len() - 1],
        turn(Role::Assistant, "old host", None)
    );
    assert_eq!(turns[turns.len() - 2], turn(Role::Assistant, "xy", Some(4)));
    mock.open();
    assert_eq!(mock.hellos().last(), Some(&Some(6)));
}

#[test]
fn a_welcome_echoing_since_merges() {
    let (guest, mock, _) = started();
    let first = vec![
        turn(Role::User, "a", Some(1)),
        turn(Role::Assistant, "b", Some(2)),
    ];
    mock.host(welcome_with(true, first.clone(), None));
    mock.host(done("partial", Some(3)));
    let rest = vec![
        turn(Role::Assistant, "full three", Some(3)),
        turn(Role::User, "d", Some(4)),
    ];
    mock.host(welcome_with(true, rest.clone(), Some(2)));
    assert_eq!(guest.view().transcript, [first, rest].concat());
    assert_eq!(guest.since(), 4);
}

#[test]
fn a_welcome_without_since_replaces_everything() {
    let (guest, mock, _) = join("bob", None);
    guest.seed_since(40.0);
    guest.start();
    assert_eq!(mock.hellos(), [Some(40)]);
    let fresh = vec![turn(Role::User, "fresh", Some(7))];
    mock.host(welcome_with(true, fresh.clone(), None));
    assert_eq!(guest.view().transcript, fresh);
    assert_eq!(guest.since(), 7);
}

#[test]
fn seed_since_only_moves_up_and_ignores_junk() {
    let (guest, mock, _) = join("bob", None);
    for seq in [12.0, 5.0, f64::NAN, -3.0, f64::INFINITY] {
        guest.seed_since(seq);
    }
    assert_eq!(guest.since(), 12);
    guest.start();
    assert_eq!(mock.hellos(), [Some(12)]);
    let (other, _, _) = join("bob", None);
    other.seed_since(0.0);
    assert_eq!(other.since(), 0);
}

// --- user_turn.test.ts (guest half) ---

#[test]
fn reports_each_broadcast_user_turn() {
    let (_guest, mock, seen) = started();
    mock.host(welcome(false));
    for (text, from) in [("what changed?", "alice"), ("add a test", "bob")] {
        mock.host(HostFrame::UserTurn {
            text: text.into(),
            from: from.into(),
            seq: None,
        });
    }
    assert_eq!(
        *seen.user_turns.borrow(),
        [
            ("what changed?".to_owned(), "alice".to_owned(), None),
            ("add a test".to_owned(), "bob".to_owned(), None)
        ]
    );
}

// --- model_folder_select.test.ts (guest half) ---

fn options() -> CollabOptions {
    CollabOptions {
        models: vec![ModelChoice {
            value: "claude-opus-4-8".into(),
            name: "Opus 4.8".into(),
        }],
        active_model: "claude-opus-4-8".into(),
        workspaces: vec![WorkspaceOption {
            id: "w-old".into(),
            name: "sandbox".into(),
            is_git: false,
        }],
        active_workspace_id: None,
    }
}

#[test]
fn stores_an_options_frame_and_reports_it() {
    let (guest, mock, seen) = started();
    mock.host(welcome(false));
    mock.host(HostFrame::Options(options()));
    assert_eq!(guest.view().options, Some(options()));
    assert_eq!(*seen.options.borrow(), [options()]);
}

#[test]
fn set_model_and_folder_send_only_offered_values() {
    let (guest, mock, _) = started();
    mock.host(welcome(false));
    mock.host(HostFrame::Options(options()));
    mock.clear();
    assert!(guest.set_model("claude-opus-4-8"));
    assert!(guest.set_workspace("w-old"));
    let sent = [
        GuestFrame::SetModel {
            value: "claude-opus-4-8".into(),
        },
        GuestFrame::SetWorkspace { id: "w-old".into() },
    ];
    assert_eq!(mock.sent(), sent);
    mock.clear();
    assert!(!guest.set_model("not-offered"));
    assert!(!guest.set_workspace("not-offered"));
    assert!(mock.sent().is_empty());
}

#[test]
fn set_model_and_folder_are_refused_when_read_only() {
    let (guest, mock, _) = started();
    mock.host(welcome(true));
    mock.host(HostFrame::Options(options()));
    mock.clear();
    assert!(!guest.set_model("claude-opus-4-8"));
    assert!(!guest.set_workspace("w-old"));
    assert!(mock.sent().is_empty());
}

// --- fleet_remote.test.ts (guest half) ---

#[test]
fn fleet_methods_send_nothing_read_only_and_the_exact_frames_when_writable() {
    let (guest, mock, _) = started();
    mock.host(welcome(true));
    mock.clear();
    assert!(!guest.fleet_prompt("l1", "x"));
    assert!(!guest.fleet_stop("l1"));
    assert!(!guest.fleet_answer("l1", "ask-1", true, Some(AnswerScope::Once)));
    assert!(!guest.interject("master", "x"));
    assert!(mock.sent().is_empty());
    mock.host(welcome(false));
    assert!(guest.fleet_prompt("l1", "do it"));
    assert!(guest.fleet_answer("l1", "ask-1", false, None));
    assert!(guest.fleet_answer("l1", "", false, None));
    assert!(guest.interject("lane-2", "note"));
    assert!(guest.fleet_stop("l1"));
    let wire: Vec<Value> = mock
        .sent()
        .into_iter()
        .map(|f| Frame::Guest(f).to_json())
        .collect();
    assert_eq!(
        wire,
        [
            json!({ "t": "fleet-prompt", "laneId": "l1", "text": "do it" }),
            json!({ "t": "fleet-answer", "laneId": "l1", "askId": "ask-1", "allow": false }),
            json!({ "t": "fleet-answer", "laneId": "l1", "allow": false }),
            json!({ "t": "interject", "target": "lane-2", "text": "note" }),
            json!({ "t": "fleet-stop", "laneId": "l1" }),
        ]
    );
}

#[test]
fn fleet_methods_refuse_an_empty_target_or_blank_text() {
    let (guest, mock, _) = started();
    mock.host(welcome(false));
    mock.clear();
    assert!(!guest.fleet_prompt("", "x"));
    assert!(!guest.fleet_prompt("l1", "  "));
    assert!(!guest.fleet_stop(""));
    assert!(!guest.fleet_answer("", "ask-1", true, None));
    assert!(!guest.interject("", "x"));
    assert!(!guest.interject("master", " "));
    assert!(mock.sent().is_empty());
}

// --- prompt_audio.test.ts ---

const CLIP_B64: &str = "QUJDREVGRw==";

fn audio(b64: &str, mime: &str) -> PromptAudio {
    PromptAudio {
        b64: b64.into(),
        mime: mime.into(),
    }
}

/// Whether the wire reader keeps the clip.
fn kept(clip: &Value) -> bool {
    match Frame::from_json(&json!({ "t": "prompt", "text": "x", "audio": clip })) {
        Some(Frame::Guest(GuestFrame::Prompt { audio, .. })) => audio.is_some(),
        _ => panic!("a prompt"),
    }
}

#[test]
fn accepts_real_clips() {
    for mime in [
        "audio/wav",
        "audio/x-wav",
        "audio/webm",
        "audio/webm;codecs=opus",
        "audio/mp4",
        "audio/ogg",
        "AUDIO/WAV",
    ] {
        assert!(audio(CLIP_B64, mime).is_valid(), "{mime}");
        assert!(kept(&json!({ "b64": CLIP_B64, "mime": mime })));
    }
}

#[test]
fn rejects_wrong_shapes_empty_payloads_and_non_audio_types() {
    let bad = [
        json!(null),
        json!("hi"),
        json!(42),
        json!({}),
        json!({ "b64": "", "mime": "audio/wav" }),
        json!({ "b64": CLIP_B64 }),
        json!({ "mime": "audio/wav" }),
        json!({ "b64": CLIP_B64, "mime": "video/mp4" }),
        json!({ "b64": CLIP_B64, "mime": "text/html" }),
        json!({ "b64": CLIP_B64, "mime": "image/png" }),
        json!({ "b64": CLIP_B64, "mime": "audiox/wav" }),
        json!({ "b64": CLIP_B64, "mime": "audio/wavx" }),
    ];
    for clip in bad {
        assert!(!kept(&clip), "{clip}");
    }
}

#[test]
fn rejects_non_base64_payloads() {
    assert!(!audio("<script>alert(1)</script>", "audio/wav").is_valid());
    assert!(!audio("abc def", "audio/wav").is_valid());
}

#[test]
fn rejects_clips_over_the_hard_cap() {
    let huge = "A".repeat((MAX_PROMPT_AUDIO_BYTES * 4).div_ceil(3) + 8);
    assert!(!audio(&huge, "audio/wav").is_valid());
    assert!(audio(&"A".repeat(MAX_PROMPT_AUDIO_BYTES * 4 / 3 + 4), "audio/wav").is_valid());
}

#[test]
fn an_audio_only_prompt_carries_the_clip_to_the_host() {
    let (guest, mock, _) = started();
    mock.host(welcome(false));
    mock.clear();
    let clip = audio(CLIP_B64, "audio/wav");
    assert!(guest.send_prompt("", &[], Some(clip.clone()), Some(SttSource::DeviceLocal)));
    assert_eq!(
        mock.sent(),
        [GuestFrame::Prompt {
            text: String::new(),
            images: None,
            audio: Some(clip),
            stt_source: Some(SttSource::DeviceLocal)
        }]
    );
    assert!(mock.all_to_host());
}

#[test]
fn an_invalid_clip_is_dropped_before_it_leaves() {
    let (guest, mock, _) = started();
    mock.host(welcome(false));
    mock.clear();
    assert!(guest.send_prompt("hello", &[], Some(audio(CLIP_B64, "text/html")), None));
    let GuestFrame::Prompt { audio: sent, .. } = &mock.sent()[0] else {
        panic!("a prompt")
    };
    assert_eq!(*sent, None);
    assert!(!guest.send_prompt("", &[], Some(audio("", "audio/wav")), None));
}

// --- branches the TS tests do not name ---

#[test]
fn posture_starts_strict_and_relaxes_only_on_an_explicit_false() {
    let (guest, mock, _) = started();
    assert_eq!(guest.posture(), Posture::STRICT);
    let state = |posture: Value| {
        let frame = Frame::from_json(
            &json!({ "t": "state", "participants": [], "model": "m", "contextPct": null, "posture": posture }),
        );
        let Some(Frame::Host(frame)) = frame else {
            panic!("state")
        };
        frame
    };
    mock.host(state(json!({ "cui": false, "lockdown": true })));
    assert_eq!(
        guest.posture(),
        Posture {
            cui: false,
            lockdown: true
        }
    );
    mock.host(state(json!({ "cui": 0, "lockdown": "no" })));
    assert_eq!(guest.posture(), Posture::STRICT);
    mock.host(state(json!({ "cui": false, "lockdown": false })));
    assert_eq!(
        guest.posture(),
        Posture {
            cui: false,
            lockdown: false
        }
    );
    mock.host(welcome(true));
    assert_eq!(
        guest.posture(),
        Posture::STRICT,
        "a welcome without posture"
    );
}

#[test]
fn a_welcome_without_a_read_only_flag_stays_read_only() {
    let (guest, mock, _) = started();
    let frame = Frame::from_json(
        &json!({ "t": "welcome", "header": {}, "transcript": [], "participants": [] }),
    );
    let Some(Frame::Host(frame)) = frame else {
        panic!("welcome")
    };
    mock.host(frame);
    assert!(guest.read_only());
}

#[test]
fn lane_traffic_stays_out_of_the_master_transcript_and_watch_survives_a_reconnect() {
    let (guest, mock, seen) = started();
    mock.host(welcome(true));
    mock.clear();
    assert!(guest.watch("lane-1"));
    assert_eq!(guest.watching(), "lane-1");
    mock.host(HostFrame::Event {
        event: json!({ "type": "done", "text": "lane answer" }),
        lane: Some("lane-1".into()),
        seq: Some(9),
    });
    mock.host(HostFrame::LaneSync {
        lane: "lane-1".into(),
        transcript: vec![turn(Role::User, "x", None)],
    });
    assert_eq!(*seen.lane_events.borrow(), ["lane-1"]);
    assert_eq!(*seen.lane_syncs.borrow(), [("lane-1".to_owned(), 1)]);
    assert!(seen.events.borrow().is_empty());
    assert_eq!((guest.since(), guest.view().transcript.len()), (0, 1));
    mock.clear();
    mock.open();
    assert_eq!(
        mock.sent().iter().map(GuestFrame::kind).collect::<Vec<_>>(),
        ["hello", "watch"]
    );
    assert!(guest.watch(""));
    assert_eq!(guest.watching(), "master");
    guest.leave("bye");
    assert!(!guest.watch("lane-1"));
}

#[test]
fn live_traffic_clears_the_retry_note_but_not_a_host_error() {
    let (guest, mock, _) = started();
    mock.host(welcome(true));
    mock.drop_link("net", true);
    assert_eq!(
        guest.view().note.as_deref(),
        Some("connection lost - retrying (net)")
    );
    mock.open();
    assert_eq!(guest.view().phase, GuestPhase::Connecting);
    mock.host(event(json!({ "type": "token", "text": "x" }), None));
    let v = guest.view();
    assert_eq!((v.phase, v.note), (GuestPhase::Live, None));
    mock.host(HostFrame::Error {
        message: "nope".into(),
        wid: None,
    });
    mock.host(event(json!({ "type": "token", "text": "x" }), None));
    assert_eq!(guest.view().note.as_deref(), Some("nope"));
}

#[test]
fn debug_of_a_view_hides_the_transcript() {
    let (guest, mock, _) = started();
    mock.host(welcome_with(
        true,
        vec![turn(Role::User, "secret words", None)],
        None,
    ));
    let shown = format!("{:?} {:?}", guest.view(), guest);
    assert!(
        !shown.contains("secret words") && !shown.contains("alice"),
        "{shown}"
    );
}
