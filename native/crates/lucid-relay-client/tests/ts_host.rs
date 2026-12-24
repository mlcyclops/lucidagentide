// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/collab/host.test.ts` (20 tests) and of the `CollabHost` tests in `user_turn.test.ts` (4),
//! `model_folder_select.test.ts` (4) and `fleet_remote.test.ts` (3), over a mock transport; then the branches
//! and bounds those do not name.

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

use lucid_relay_client::crypto::ShareKey;
use lucid_relay_client::fanout_host::RelayControlMessage;
use lucid_relay_client::frames::{
    Access, AnswerScope, COLLAB_PROTOCOL_VERSION, CollabOptions, Frame, GuestFrame, HostFrame,
    ModelChoice, Participant, Posture, PromptAudio, SessionHeader, SttSource, Welcome,
    WorkspaceOption,
};
use lucid_relay_client::host::{
    CollabHost, GuestPrompt, HostHooks, HostStartOpts, HostTransport, MAX_GUEST_IMAGES,
    MAX_GUEST_TEXT_UNITS, MAX_GUESTS, ParticipantChange,
};
use lucid_relay_client::intake::Intake;
use lucid_relay_client::support::{ControlHandler, FrameHandler, OpenHandler, system_clock};
use lucid_relay_client::turn_journal::{Role, ToolRecord, TranscriptTurn};
use serde_json::{Value, json};

const TOKEN: [u8; 16] = [7; 16];
/// `b64url(TOKEN)`.
const TOKEN_B64: &str = "BwcHBwcHBwcHBwcHBwcHBw";

#[derive(Default)]
struct Wire {
    sent: RefCell<Vec<(Frame, u32)>>,
    connected: Cell<bool>,
    closed: Cell<bool>,
    on_frame: RefCell<Option<Rc<FrameHandler>>>,
    on_control: RefCell<Option<Rc<ControlHandler>>>,
    on_open: RefCell<Option<Rc<OpenHandler>>>,
}

#[derive(Clone, Default)]
struct Mock(Rc<Wire>);

impl HostTransport for Mock {
    fn intake(&self) -> Intake {
        let key = ShareKey::generate().expect("rng");
        Intake::new(key, system_clock())
    }
    fn set_on_open(&self, sink: OpenHandler) {
        *self.0.on_open.borrow_mut() = Some(Rc::new(sink));
    }
    fn set_on_frame(&self, sink: FrameHandler) {
        *self.0.on_frame.borrow_mut() = Some(Rc::new(sink));
    }
    fn set_on_control(&self, sink: ControlHandler) {
        *self.0.on_control.borrow_mut() = Some(Rc::new(sink));
    }
    fn connect(&self) {
        self.0.connected.set(true);
    }
    fn send(&self, frame: &Frame, target_peer: u32) {
        self.0.sent.borrow_mut().push((frame.clone(), target_peer));
    }
    fn close(&self) {
        self.0.closed.set(true);
    }
}

impl Mock {
    fn open(&self) {
        let sink = self.0.on_open.borrow().clone().expect("started");
        sink();
    }
    fn guest(&self, peer: u32, frame: GuestFrame) {
        let sink = self.0.on_frame.borrow().clone().expect("started");
        sink(Frame::Guest(frame), peer);
    }
    fn hello(&self, peer: u32, name: &str) {
        self.hello_with(peer, name, None, None);
    }
    fn hello_with(&self, peer: u32, name: &str, token: Option<&str>, since: Option<u64>) {
        self.guest(
            peer,
            GuestFrame::Hello {
                protocol: json!(COLLAB_PROTOCOL_VERSION),
                name: name.to_owned(),
                write_token: token.map(str::to_owned),
                since,
            },
        );
    }
    fn prompt(&self, peer: u32, text: &str) {
        self.guest(peer, prompt(text));
    }
    fn control(&self, msg: RelayControlMessage) {
        let sink = self.0.on_control.borrow().clone().expect("started");
        sink(msg);
    }
    fn host_frames(&self) -> Vec<(HostFrame, u32)> {
        self.0
            .sent
            .borrow()
            .iter()
            .filter_map(|(f, peer)| match f {
                Frame::Host(h) => Some((h.clone(), *peer)),
                _ => None,
            })
            .collect()
    }
    fn of(&self, kind: &str) -> Vec<(HostFrame, u32)> {
        self.host_frames()
            .into_iter()
            .filter(|(f, _)| f.kind() == kind)
            .collect()
    }
    fn last(&self, kind: &str) -> (HostFrame, u32) {
        self.of(kind)
            .pop()
            .unwrap_or_else(|| panic!("no {kind} frame"))
    }
    fn welcome(&self) -> Welcome {
        match self.last("welcome").0 {
            HostFrame::Welcome(w) => *w,
            _ => unreachable!(),
        }
    }
    fn state(&self) -> (Vec<Participant>, String, Option<f64>) {
        match self.last("state").0 {
            HostFrame::State {
                participants,
                model,
                context_pct,
                ..
            } => (participants, model, context_pct),
            _ => unreachable!(),
        }
    }
    fn errors_to(&self, peer: u32) -> Vec<String> {
        self.of("error")
            .into_iter()
            .filter(|(_, p)| *p == peer)
            .map(|(f, _)| match f {
                HostFrame::Error { message, .. } => message,
                _ => unreachable!(),
            })
            .collect()
    }
    fn options_to(&self, peer: u32) -> Vec<CollabOptions> {
        self.of("options")
            .into_iter()
            .filter(|(_, p)| *p == peer)
            .map(|(f, _)| match f {
                HostFrame::Options(o) => o,
                _ => unreachable!(),
            })
            .collect()
    }
    fn user_turns(&self) -> Vec<(String, String, Option<u64>, u32)> {
        self.of("user-turn")
            .into_iter()
            .map(|(f, p)| match f {
                HostFrame::UserTurn { text, from, seq } => (text, from, seq, p),
                _ => unreachable!(),
            })
            .collect()
    }
    fn clear(&self) {
        self.0.sent.borrow_mut().clear();
    }
}

fn prompt(text: &str) -> GuestFrame {
    GuestFrame::Prompt {
        text: text.to_owned(),
        images: None,
        audio: None,
        stt_source: None,
    }
}

/// The lane, the request named, allow, the scope.
type Answer = (String, String, bool, Option<AnswerScope>);

#[derive(Default)]
struct Calls {
    prompts: RefCell<Vec<(GuestPrompt, String)>>,
    aborts: RefCell<Vec<String>>,
    models: RefCell<Vec<String>>,
    workspaces: RefCell<Vec<String>>,
    fleet_prompts: RefCell<Vec<(String, String)>>,
    stops: RefCell<Vec<String>>,
    answers: RefCell<Vec<Answer>>,
    notes: RefCell<Vec<(String, String)>>,
    changes: RefCell<Vec<(ParticipantChange, String, Access)>>,
    posture: Cell<Option<Posture>>,
    lane: RefCell<Vec<TranscriptTurn>>,
}

impl Calls {
    fn texts(&self) -> Vec<String> {
        self.prompts
            .borrow()
            .iter()
            .map(|(p, _)| p.text.clone())
            .collect()
    }
}

impl HostHooks for Calls {
    fn guest_prompt(&self, prompt: GuestPrompt, guest: &Participant) {
        self.prompts.borrow_mut().push((prompt, guest.name.clone()));
    }
    fn guest_abort(&self, guest: &Participant) {
        self.aborts.borrow_mut().push(guest.name.clone());
    }
    fn guest_set_model(&self, value: &str, _: &Participant) {
        self.models.borrow_mut().push(value.to_owned());
    }
    fn guest_set_workspace(&self, id: &str, _: &Participant) {
        self.workspaces.borrow_mut().push(id.to_owned());
    }
    fn guest_fleet_prompt(&self, lane: &str, text: &str, _: &Participant) {
        self.fleet_prompts
            .borrow_mut()
            .push((lane.into(), text.into()));
    }
    fn guest_fleet_stop(&self, lane: &str, _: &Participant) {
        self.stops.borrow_mut().push(lane.to_owned());
    }
    fn guest_fleet_answer(
        &self,
        lane: &str,
        ask: &str,
        allow: bool,
        scope: Option<AnswerScope>,
        _: &Participant,
    ) -> Option<String> {
        self.answers
            .borrow_mut()
            .push((lane.into(), ask.into(), allow, scope));
        (ask == "gone").then(|| "changed".to_owned())
    }
    fn guest_interject(&self, target: &str, text: &str, _: &Participant) {
        self.notes.borrow_mut().push((target.into(), text.into()));
    }
    fn participant(&self, change: ParticipantChange, guest: &Participant) {
        self.changes
            .borrow_mut()
            .push((change, guest.name.clone(), guest.access));
    }
    fn posture(&self) -> Option<Posture> {
        self.posture.get()
    }
    fn lane_transcript(&self, _: &str) -> Vec<TranscriptTurn> {
        self.lane.borrow().clone()
    }
}

fn header() -> SessionHeader {
    SessionHeader {
        session_id: "s1".into(),
        title: "Demo".into(),
        model: "claude-opus-4-8".into(),
        host_name: "alice".into(),
        started_at: 1_000.0,
    }
}

fn options() -> CollabOptions {
    let model = |value: &str, name: &str| ModelChoice {
        value: value.into(),
        name: name.into(),
    };
    let folder = |id: &str, name: &str, is_git| WorkspaceOption {
        id: id.into(),
        name: name.into(),
        is_git,
    };
    CollabOptions {
        models: vec![
            model("claude-haiku-4-5", "Haiku 4.5"),
            model("claude-opus-4-8", "Opus 4.8"),
        ],
        active_model: "claude-haiku-4-5".into(),
        workspaces: vec![
            folder("w-cur", "project-alpha", true),
            folder("w-old", "sandbox", false),
        ],
        active_workspace_id: Some("w-cur".into()),
    }
}

struct Setup {
    token: bool,
    write: bool,
    limit: Option<usize>,
    options: Option<CollabOptions>,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            token: true,
            write: true,
            limit: None,
            options: None,
        }
    }
}

fn start(setup: Setup) -> (CollabHost, Mock, Rc<Calls>) {
    let calls = Rc::new(Calls::default());
    let mock = Mock::default();
    let mut opts = HostStartOpts::new(header());
    opts.write_token = setup.token.then(|| TOKEN.to_vec());
    opts.allow_guest_write = setup.write;
    opts.transcript_limit = setup.limit;
    opts.options = setup.options;
    let hooks: Rc<dyn HostHooks> = Rc::<Calls>::clone(&calls);
    opts.hooks = hooks;
    let host = CollabHost::new(mock.clone(), opts);
    host.start();
    (host, mock, calls)
}

fn view_only() -> (CollabHost, Mock, Rc<Calls>) {
    start(Setup {
        token: false,
        write: false,
        ..Setup::default()
    })
}

fn editor() -> (CollabHost, Mock, Rc<Calls>) {
    let (host, mock, calls) = start(Setup::default());
    mock.hello_with(3, "editor", Some(TOKEN_B64), None);
    mock.clear();
    (host, mock, calls)
}

fn token(text: &str) -> Value {
    json!({ "type": "token", "text": text })
}
fn done(text: &str) -> Value {
    json!({ "type": "done", "text": text })
}
fn usage(used: u32, size: u32) -> Value {
    json!({ "type": "usage", "used": used, "size": size, "cost": 0 })
}
fn texts(turns: &[TranscriptTurn]) -> Vec<&str> {
    turns.iter().map(|t| t.text.as_str()).collect()
}
fn seqs(turns: &[TranscriptTurn]) -> Vec<Option<u64>> {
    turns.iter().map(|t| t.seq).collect()
}
fn names(host: &CollabHost) -> Vec<(u32, String, Access)> {
    host.participants()
        .into_iter()
        .map(|p| (p.peer_id, p.name, p.access))
        .collect()
}

// --- host.test.ts: P-COLLAB.2 ---

#[test]
fn answers_a_hello_with_a_unicast_welcome() {
    let (host, mock, _) = view_only();
    host.push_user_turn("hello there", None);
    host.push_event(&done("hi back"), None);
    mock.hello(7, "bob");
    assert_eq!(mock.last("welcome").1, 7);
    let w = mock.welcome();
    assert!((w.protocol - f64::from(COLLAB_PROTOCOL_VERSION)).abs() < f64::EPSILON);
    assert_eq!(w.header.session_id, "s1");
    assert!(w.read_only);
    assert_eq!(texts(&w.transcript), ["hello there", "hi back"]);
    assert_eq!(
        w.participants
            .iter()
            .map(|p| p.name.as_str())
            .collect::<Vec<_>>(),
        ["bob"]
    );
}

#[test]
fn broadcasts_state_on_join_and_on_leave() {
    let (host, mock, _) = view_only();
    mock.hello(7, "bob");
    assert_eq!(mock.last("state").1, 0);
    let (participants, model, _) = mock.state();
    assert_eq!(participants.len(), 1);
    assert_eq!(model, "claude-opus-4-8");
    mock.control(RelayControlMessage::PeerLeft { peer: 7 });
    assert!(mock.state().0.is_empty());
    assert_eq!(host.participant_count(), 0);
}

#[test]
fn broadcasts_every_event_and_folds_usage_into_the_context_fill() {
    let (host, mock, _) = view_only();
    mock.hello(1, "bob");
    host.push_event(&token("streaming"), None);
    host.push_event(&usage(50, 200), None);
    let events = mock.of("event");
    assert_eq!(events.len(), 2);
    assert!(events.iter().all(|(_, p)| *p == 0));
    mock.hello(2, "carol");
    assert_eq!(mock.state().2, Some(25.0));
}

#[test]
fn refuses_a_protocol_mismatch_and_does_not_register() {
    let (host, mock, _) = view_only();
    mock.guest(
        5,
        GuestFrame::Hello {
            protocol: json!(999),
            name: "evil".into(),
            write_token: None,
            since: None,
        },
    );
    assert_eq!(
        mock.errors_to(5),
        ["protocol mismatch: host speaks v1, guest sent v999"]
    );
    assert_eq!(host.participant_count(), 0);
    assert!(mock.of("welcome").is_empty());
}

#[test]
fn stays_view_only_for_a_valid_token_while_guest_write_is_disabled() {
    let (host, mock, _) = start(Setup {
        write: false,
        ..Setup::default()
    });
    mock.hello_with(3, "bob", Some(TOKEN_B64), None);
    assert!(mock.welcome().read_only);
    assert_eq!(names(&host)[0].2, Access::View);
}

#[test]
fn grants_edit_only_when_enabled_and_the_token_matches() {
    let (host, mock, _) = start(Setup::default());
    mock.hello_with(3, "good", Some(TOKEN_B64), None);
    mock.hello_with(4, "wrong", Some("CAgICAgICAgICAgICAgICA"), None);
    mock.hello_with(5, "prefix", Some(&TOKEN_B64[..10]), None);
    mock.hello_with(6, "empty", Some(""), None);
    let access: Vec<Access> = names(&host).iter().map(|n| n.2).collect();
    assert_eq!(
        access,
        [Access::Edit, Access::View, Access::View, Access::View]
    );
}

#[test]
fn sanitizes_a_guest_name_and_falls_back_to_the_peer_id() {
    let (host, mock, _) = view_only();
    mock.hello(9, "  a\u{1}b\tc  ");
    mock.hello(10, "");
    mock.hello(11, &"\u{1f600}".repeat(40));
    let got: Vec<String> = names(&host).into_iter().map(|n| n.1).collect();
    assert_eq!(
        got,
        [
            "a b c".to_owned(),
            "guest-10".to_owned(),
            "\u{1f600}".repeat(24)
        ]
    );
}

#[test]
fn stop_broadcasts_bye_closes_the_transport_and_is_idempotent() {
    let (host, mock, _) = view_only();
    mock.hello(1, "bob");
    host.stop("host ended the session");
    assert_eq!(
        mock.last("bye").0,
        HostFrame::Bye {
            reason: "host ended the session".into()
        }
    );
    assert!(mock.0.closed.get());
    assert_eq!(host.participant_count(), 0);
    host.stop("again");
    assert_eq!(mock.of("bye").len(), 1);
    host.push_event(&token("late"), None);
    assert!(mock.of("event").is_empty());
}

// --- host.test.ts: guest write ---

#[test]
fn runs_an_edit_guests_prompt_and_abort() {
    let (_host, mock, calls) = editor();
    mock.prompt(3, "refactor the auth guard");
    mock.guest(3, GuestFrame::Abort);
    assert_eq!(calls.texts(), ["refactor the auth guard"]);
    assert_eq!(calls.prompts.borrow()[0].1, "editor");
    assert_eq!(*calls.aborts.borrow(), ["editor"]);
    assert!(mock.of("error").is_empty());
}

#[test]
fn refuses_a_view_only_guests_prompt() {
    let (_host, mock, calls) = view_only();
    mock.hello(4, "watcher");
    mock.prompt(4, "rm -rf /");
    mock.guest(4, GuestFrame::Abort);
    assert!(calls.prompts.borrow().is_empty() && calls.aborts.borrow().is_empty());
    assert!(mock.errors_to(4)[0].contains("read-only"));
}

#[test]
fn refuses_a_prompt_from_an_unknown_peer() {
    let (_host, mock, calls) = start(Setup::default());
    mock.prompt(99, "sneaky");
    assert!(calls.prompts.borrow().is_empty());
    assert!(mock.errors_to(99)[0].contains("read-only"));
}

#[test]
fn ignores_an_empty_prompt_from_an_edit_guest() {
    let (_host, mock, calls) = editor();
    mock.prompt(3, "   ");
    assert!(calls.prompts.borrow().is_empty());
}

#[test]
fn reports_join_and_leave() {
    let (_host, mock, calls) = start(Setup::default());
    mock.hello(5, "viewer");
    mock.hello_with(6, "driver", Some(TOKEN_B64), None);
    let joined = [
        (ParticipantChange::Join, "viewer".to_owned(), Access::View),
        (ParticipantChange::Join, "driver".to_owned(), Access::Edit),
    ];
    assert_eq!(*calls.changes.borrow(), joined);
    mock.control(RelayControlMessage::PeerLeft { peer: 5 });
    assert_eq!(
        calls.changes.borrow()[2],
        (ParticipantChange::Leave, "viewer".to_owned(), Access::View)
    );
    mock.control(RelayControlMessage::PeerLeft { peer: 999 });
    assert_eq!(calls.changes.borrow().len(), 3);
}

// --- host.test.ts: rich seq-numbered replay ---

#[test]
fn welcome_carries_rich_turns() {
    let (host, mock, _) = view_only();
    host.push_user_turn("fix it", None);
    host.push_event(&json!({ "type": "thinking", "text": "hmm" }), None);
    host.push_event(
        &json!({ "type": "tool", "id": "c1", "name": "edit", "detail": "a.ts",
                 "code": { "path": "a.ts", "oldText": "a\n", "newText": "b\n" } }),
        None,
    );
    host.push_event(
        &json!({ "type": "tool-meta", "id": "c1", "name": "edit", "ok": true, "elapsedMs": 9 }),
        None,
    );
    host.push_event(
        &json!({ "type": "block", "tool": "bash", "reason": "secret", "severity": "high", "findings": "" }),
        None,
    );
    host.push_event(&done("fixed"), None);
    mock.hello(7, "phone");
    let w = mock.welcome();
    assert_eq!(w.since, None);
    assert!(w.complete);
    let got: Value = w.transcript.iter().map(TranscriptTurn::to_json).collect();
    assert_eq!(
        got,
        json!([
            { "role": "user", "text": "fix it", "seq": 1 },
            { "role": "assistant", "text": "fixed", "seq": 2, "thinking": "hmm",
              "tools": [{ "name": "edit", "detail": "a.ts", "id": "c1",
                          "code": { "path": "a.ts", "oldText": "a\n", "newText": "b\n" },
                          "ok": true, "elapsedMs": 9, "add": 1, "del": 1 }],
              "blocks": [{ "reason": "secret", "severity": "high" }] }
        ])
    );
}

#[test]
fn a_fresh_join_gets_only_the_last_turns_plus_the_live_one() {
    let (host, mock, _) = start(Setup {
        limit: Some(2),
        ..Setup::default()
    });
    for i in 1..=5 {
        host.push_user_turn(&format!("u{i}"), None);
    }
    host.push_event(&token("wip"), None);
    mock.hello(7, "phone");
    let got: Vec<(Option<u64>, String, bool)> = mock
        .welcome()
        .transcript
        .iter()
        .map(|t| (t.seq, t.text.clone(), t.live))
        .collect();
    assert_eq!(
        got,
        [
            (Some(4), "u4".to_owned(), false),
            (Some(5), "u5".to_owned(), false),
            (Some(6), "wip".to_owned(), true)
        ]
    );
}

#[test]
fn since_gets_only_newer_turns_and_is_echoed() {
    let (host, mock, _) = start(Setup {
        limit: Some(2),
        ..Setup::default()
    });
    for i in 1..=4 {
        host.push_user_turn(&format!("u{i}"), None);
    }
    mock.hello_with(7, "phone", None, Some(2));
    let w = mock.welcome();
    assert_eq!(w.since, Some(2));
    assert!(w.complete);
    assert_eq!(seqs(&w.transcript), [Some(3), Some(4)]);
}

#[test]
fn complete_is_false_once_a_turn_after_since_was_evicted() {
    let (host, mock, _) = start(Setup {
        limit: Some(2),
        ..Setup::default()
    });
    for i in 1..=6 {
        host.push_user_turn(&format!("u{i}"), None);
    }
    mock.hello_with(7, "phone", None, Some(1));
    let gap = mock.welcome();
    assert_eq!((gap.since, gap.complete), (Some(1), false));
    let all = [Some(3), Some(4), Some(5), Some(6)];
    assert_eq!(seqs(&gap.transcript), all);
    mock.hello_with(8, "phone", None, Some(2));
    let ok = mock.welcome();
    assert!(ok.complete);
    assert_eq!(seqs(&ok.transcript), all);
}

#[test]
fn event_frames_carry_the_seq_of_their_turn() {
    let (host, mock, _) = view_only();
    mock.hello(1, "bob");
    host.push_user_turn("q", None);
    host.push_event(&token("a"), None);
    host.push_event(&usage(1, 4), None);
    host.push_event(&done("a"), None);
    host.push_user_turn("q2", None);
    let events: Vec<Option<u64>> = mock
        .of("event")
        .into_iter()
        .map(|(f, _)| match f {
            HostFrame::Event { seq, .. } => seq,
            _ => unreachable!(),
        })
        .collect();
    assert_eq!(events, [Some(2), None, Some(2)]);
    let turns: Vec<Option<u64>> = mock.user_turns().iter().map(|t| t.2).collect();
    assert_eq!(turns, [Some(1), Some(3)]);
}

#[test]
fn a_malformed_since_is_a_fresh_join() {
    let (host, mock, _) = view_only();
    for i in 1..=3 {
        host.push_user_turn(&format!("u{i}"), None);
    }
    for (peer, junk) in [
        (20, json!(-1)),
        (21, json!(1.5)),
        (22, json!("2")),
        (23, Value::Null),
    ] {
        let frame = Frame::from_json(
            &json!({ "t": "hello", "protocol": 1, "name": "phone", "since": junk }),
        )
        .expect("hello");
        let Frame::Guest(hello) = frame else {
            unreachable!()
        };
        mock.guest(peer, hello);
        let w = mock.welcome();
        assert_eq!(w.since, None);
        assert!(w.complete);
        assert_eq!(seqs(&w.transcript), [Some(1), Some(2), Some(3)]);
    }
}

fn lane_turns() -> Vec<TranscriptTurn> {
    let mut answer = TranscriptTurn::new(Role::Assistant, "[ran: edit a.ts]\ndone");
    answer.thinking = Some("t".into());
    answer.error = Some("boom".into());
    answer.tools = Some(vec![ToolRecord {
        id: Some("x".into()),
        name: "edit".into(),
        detail: "a.ts".into(),
        code: None,
        input: None,
        intent: None,
        ok: Some(true),
        elapsed_ms: None,
        add: Some(0),
        del: Some(0),
    }]);
    let mut wip = TranscriptTurn::new(Role::Assistant, "wip");
    wip.live = true;
    vec![TranscriptTurn::new(Role::User, "lane task"), answer, wip]
}

fn watch(target: &str) -> GuestFrame {
    GuestFrame::Watch {
        target: target.into(),
    }
}

#[test]
fn lane_sync_replays_the_providers_turns() {
    let (_host, mock, calls) = view_only();
    calls.lane.replace(lane_turns());
    mock.hello(3, "bob");
    mock.guest(3, watch("lane-1"));
    let (frame, peer) = mock.last("lane-sync");
    assert_eq!(peer, 3);
    assert_eq!(
        frame,
        HostFrame::LaneSync {
            lane: "lane-1".into(),
            transcript: lane_turns()
        }
    );
}

// --- user_turn.test.ts (host half) ---

#[test]
fn broadcasts_a_host_turn_attributed_to_the_host_name() {
    let (host, mock, _) = view_only();
    host.push_user_turn("check the auth guard", None);
    assert_eq!(
        mock.user_turns(),
        [(
            "check the auth guard".to_owned(),
            "alice".to_owned(),
            Some(1),
            0
        )]
    );
}

#[test]
fn attributes_a_guest_driven_turn_to_the_passed_author() {
    let (host, mock, _) = view_only();
    host.push_user_turn("tighten it", Some("bob"));
    assert_eq!(
        mock.user_turns(),
        [("tighten it".to_owned(), "bob".to_owned(), Some(1), 0)]
    );
}

#[test]
fn records_the_turn_in_the_replay_a_later_joiner_gets() {
    let (host, mock, _) = view_only();
    host.push_user_turn("earlier question", Some("bob"));
    mock.hello(7, "carol");
    assert!(
        mock.welcome()
            .transcript
            .iter()
            .any(|t| t.role == Role::User && t.text == "earlier question")
    );
}

#[test]
fn does_not_broadcast_a_turn_once_stopped() {
    let (host, mock, _) = view_only();
    host.stop("ended");
    mock.clear();
    host.push_user_turn("too late", None);
    assert!(mock.user_turns().is_empty());
}

// --- model_folder_select.test.ts (host half) ---

fn model_host() -> (CollabHost, Mock, Rc<Calls>) {
    start(Setup {
        options: Some(options()),
        ..Setup::default()
    })
}

fn set_model(value: &str) -> GuestFrame {
    GuestFrame::SetModel {
        value: value.into(),
    }
}
fn set_workspace(id: &str) -> GuestFrame {
    GuestFrame::SetWorkspace { id: id.into() }
}

#[test]
fn sends_the_allowlists_to_an_edit_guest_only() {
    let (_host, mock, _) = model_host();
    mock.hello_with(5, "editor", Some(TOKEN_B64), None);
    mock.hello(6, "watcher");
    assert_eq!(mock.options_to(5), [options()]);
    assert!(mock.options_to(6).is_empty());
}

#[test]
fn applies_a_model_or_folder_only_when_it_was_offered() {
    let (_host, mock, calls) = model_host();
    mock.hello_with(5, "editor", Some(TOKEN_B64), None);
    mock.clear();
    mock.guest(5, set_model("claude-opus-4-8"));
    mock.guest(5, set_workspace("w-old"));
    assert!(mock.errors_to(5).is_empty());
    mock.guest(5, set_model("evil/model"));
    mock.guest(5, set_workspace("../etc"));
    assert_eq!(*calls.models.borrow(), ["claude-opus-4-8"]);
    assert_eq!(*calls.workspaces.borrow(), ["w-old"]);
    assert_eq!(mock.errors_to(5).len(), 2);
}

#[test]
fn refuses_a_view_guests_model_and_folder_switch() {
    let (_host, mock, calls) = model_host();
    mock.hello(6, "watcher");
    mock.clear();
    mock.guest(6, set_model("claude-opus-4-8"));
    mock.guest(6, set_workspace("w-old"));
    assert!(calls.models.borrow().is_empty() && calls.workspaces.borrow().is_empty());
    let errors = mock.errors_to(6);
    assert_eq!(errors.len(), 2);
    assert!(errors[0].contains("read-only"));
}

#[test]
fn set_options_broadcasts_state_and_sends_options_to_edit_guests() {
    let (host, mock, _) = model_host();
    mock.hello_with(5, "editor", Some(TOKEN_B64), None);
    mock.hello(6, "watcher");
    mock.clear();
    let next = CollabOptions {
        active_model: "claude-opus-4-8".into(),
        active_workspace_id: Some("w-old".into()),
        ..options()
    };
    host.set_options(Some(next.clone()));
    assert_eq!(mock.state().1, "claude-opus-4-8");
    assert_eq!(mock.options_to(5), [next]);
    assert!(mock.options_to(6).is_empty());
    mock.hello(7, "late");
    assert_eq!(mock.welcome().header.model, "claude-opus-4-8");
}

// --- fleet_remote.test.ts (host half) ---

fn fleet_answer(lane: &str, ask: &str, allow: bool, scope: Option<AnswerScope>) -> GuestFrame {
    GuestFrame::FleetAnswer {
        lane_id: lane.into(),
        ask_id: Some(ask.into()),
        allow,
        scope,
    }
}
fn fleet_prompt(lane: &str, text: &str) -> GuestFrame {
    GuestFrame::FleetPrompt {
        lane_id: lane.into(),
        text: text.into(),
    }
}
fn fleet_stop(lane: &str) -> GuestFrame {
    GuestFrame::FleetStop {
        lane_id: lane.into(),
    }
}
fn interject(target: &str, text: &str) -> GuestFrame {
    GuestFrame::Interject {
        target: target.into(),
        text: text.into(),
    }
}

#[test]
fn routes_an_edit_guests_fleet_frames() {
    let (_host, mock, calls) = editor();
    mock.guest(3, fleet_prompt("l1", "build it"));
    mock.guest(3, fleet_stop("l1"));
    mock.guest(
        3,
        fleet_answer("l1", "ask-1", true, Some(AnswerScope::Session)),
    );
    mock.guest(3, interject("master", "check in please"));
    assert_eq!(
        *calls.fleet_prompts.borrow(),
        [("l1".to_owned(), "build it".to_owned())]
    );
    assert_eq!(*calls.stops.borrow(), ["l1"]);
    assert_eq!(
        *calls.answers.borrow(),
        [(
            "l1".to_owned(),
            "ask-1".to_owned(),
            true,
            Some(AnswerScope::Session)
        )]
    );
    assert_eq!(
        *calls.notes.borrow(),
        [("master".to_owned(), "check in please".to_owned())]
    );
    assert!(mock.errors_to(3).is_empty());
}

#[test]
fn refuses_a_view_guests_fleet_frames() {
    let (_host, mock, calls) = start(Setup::default());
    mock.hello(6, "watcher");
    mock.clear();
    mock.guest(6, fleet_prompt("l1", "build it"));
    mock.guest(6, fleet_stop("l1"));
    mock.guest(
        6,
        fleet_answer("l1", "ask-1", true, Some(AnswerScope::Session)),
    );
    mock.guest(6, interject("master", "steer"));
    assert!(calls.fleet_prompts.borrow().is_empty() && calls.stops.borrow().is_empty());
    assert!(calls.answers.borrow().is_empty() && calls.notes.borrow().is_empty());
    assert_eq!(mock.errors_to(6).len(), 4);
}

#[test]
fn tells_the_guest_and_only_that_guest_why_its_answer_was_refused() {
    let (_host, mock, _) = editor();
    mock.hello(6, "other");
    mock.clear();
    mock.guest(3, fleet_answer("l1", "ask-1", true, None));
    assert!(mock.errors_to(3).is_empty());
    mock.guest(3, fleet_answer("l1", "gone", true, None));
    assert_eq!(mock.errors_to(3), ["changed"]);
    assert!(mock.errors_to(6).is_empty());
}

#[test]
fn junk_scope_and_allow_collapse_and_empty_targets_never_land() {
    let (_host, mock, calls) = editor();
    let junk = Frame::from_json(
        &json!({ "t": "fleet-answer", "laneId": "l1", "askId": ["ask-1"], "allow": "yes", "scope": "forever" }),
    );
    let Some(Frame::Guest(junk)) = junk else {
        unreachable!()
    };
    mock.guest(3, junk);
    assert_eq!(
        *calls.answers.borrow(),
        [("l1".to_owned(), String::new(), false, None)]
    );
    mock.guest(3, fleet_prompt("", "x"));
    mock.guest(3, fleet_prompt("l1", "   "));
    mock.guest(3, fleet_stop(""));
    mock.guest(3, interject("", "x"));
    mock.guest(3, interject("master", " "));
    assert!(calls.fleet_prompts.borrow().is_empty());
    assert!(calls.stops.borrow().is_empty());
    assert!(calls.notes.borrow().is_empty());
}

// --- branches the TS tests do not name ---

#[test]
fn a_lane_event_reaches_its_watchers_only_and_leaving_the_lane_stops_it() {
    let (host, mock, _) = view_only();
    mock.guest(2, watch("lane-1"));
    assert!(
        !host.lane_watched("lane-1"),
        "a stranger subscribes to nothing"
    );
    mock.hello(2, "bob");
    mock.hello(3, "carol");
    mock.guest(2, watch(" lane-1 "));
    assert!(host.lane_watched("lane-1"));
    mock.clear();
    host.push_event(&token("lane words"), Some("lane-1"));
    host.push_event(&token("other"), Some("lane-2"));
    let events = mock.of("event");
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].1, 2);
    mock.hello(4, "dave");
    assert!(
        mock.welcome().transcript.is_empty(),
        "lane events never enter the journal"
    );
    mock.guest(2, watch("master"));
    assert!(!host.lane_watched("lane-1"));
    mock.guest(3, watch("lane-1"));
    mock.control(RelayControlMessage::PeerLeft { peer: 3 });
    assert!(!host.lane_watched("lane-1"));
}

#[test]
fn a_cloud_transcribed_prompt_is_refused_in_a_strict_session() {
    let (_host, mock, calls) = editor();
    let cloud = || GuestFrame::Prompt {
        text: "hi".into(),
        images: None,
        audio: None,
        stt_source: Some(SttSource::DeviceCloud),
    };
    mock.guest(3, cloud());
    assert!(mock.errors_to(3)[0].contains("cloud-transcribed voice message is refused"));
    assert!(calls.prompts.borrow().is_empty());
    for relaxed in [
        Posture {
            cui: false,
            lockdown: true,
        },
        Posture {
            cui: true,
            lockdown: false,
        },
    ] {
        calls.posture.set(Some(relaxed));
        mock.guest(3, cloud());
    }
    assert_eq!(calls.prompts.borrow().len(), 2);
    mock.hello(9, "p");
    assert_eq!(
        mock.welcome().posture,
        Some(Posture {
            cui: true,
            lockdown: false
        })
    );
    calls.posture.set(None);
    mock.hello(10, "p");
    assert_eq!(mock.welcome().posture, Some(Posture::STRICT));
}

#[test]
fn everything_a_guest_sends_is_bounded_in_size() {
    let (_host, mock, calls) = editor();
    let audio = PromptAudio {
        b64: "QUJD".into(),
        mime: "text/html".into(),
    };
    mock.guest(
        3,
        GuestFrame::Prompt {
            text: "a".repeat(MAX_GUEST_TEXT_UNITS + 10),
            images: Some(vec![
                "data:image/png;base64,QQ==".into();
                MAX_GUEST_IMAGES + 3
            ]),
            audio: Some(audio),
            stt_source: None,
        },
    );
    let (got, _) = calls.prompts.borrow()[0].clone();
    assert_eq!(got.text.len(), MAX_GUEST_TEXT_UNITS);
    assert_eq!(got.images.len(), MAX_GUEST_IMAGES);
    assert_eq!(got.audio, None);
    let long = "l".repeat(257);
    mock.guest(3, fleet_prompt(&long, "x"));
    mock.guest(3, fleet_stop(&long));
    mock.guest(3, interject(&long, "x"));
    mock.guest(3, fleet_answer(&long, "ask-1", true, None));
    mock.guest(3, watch(&long));
    assert!(calls.fleet_prompts.borrow().is_empty() && calls.stops.borrow().is_empty());
    assert!(calls.answers.borrow().is_empty() && mock.of("lane-sync").is_empty());
}

#[test]
fn the_roster_is_bounded() {
    let (host, mock, _) = view_only();
    let last = u32::try_from(MAX_GUESTS).expect("small") + 1;
    for peer in 1..=last {
        mock.hello(peer, "g");
        mock.control(RelayControlMessage::PeerJoined { peer });
    }
    assert_eq!(host.participant_count(), MAX_GUESTS);
    assert!(mock.errors_to(last).iter().any(|m| m.contains("full")));
}

#[test]
fn stricter_than_the_original_a_reopened_transport_starts_with_an_empty_roster() {
    let (host, mock, calls) = start(Setup::default());
    mock.open();
    mock.hello_with(1, "editor", Some(TOKEN_B64), None);
    mock.guest(1, watch("lane-1"));
    mock.open();
    assert_eq!(host.participant_count(), 0);
    assert!(!host.lane_watched("lane-1"));
    assert_eq!(
        calls.changes.borrow().last().map(|c| c.0),
        Some(ParticipantChange::Leave)
    );
    assert!(mock.state().0.is_empty());
    assert_eq!(
        mock.host_frames().last(),
        Some(&(HostFrame::Rejoin, 0)),
        "asked everyone to join again, after it forgot them"
    );
    mock.clear();
    mock.prompt(1, "as the editor");
    assert!(calls.prompts.borrow().is_empty());
    assert!(mock.errors_to(1)[0].contains("join again"));
}
