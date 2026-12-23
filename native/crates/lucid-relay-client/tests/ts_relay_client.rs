// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/collab/relay_client.test.ts` (18 tests) and `relay_client_auth.test.ts` (6 tests). The TS
//! sleeps on real timers; here the clock is manual and `pump` stands for the event loop.

#![expect(
    clippy::assert_is_empty,
    reason = "the message would print the empty side only"
)]

mod common;
mod hosting;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use common::{
    ManualClock, MockWs, Sockets, envelope, error_frame, factory, new_key, share_key, unseal,
};
use hosting::{Facts, host_url};
use lucid_relay_client::crypto::{EndKey, RoomKey, ShareKey, unpack_envelope};
use lucid_relay_client::fanout_host::RelayControlMessage;
use lucid_relay_client::frames::{Frame, HostFrame};
use lucid_relay_client::relay_client::{
    CollabSocket, CollabSocketOptions, MAX_ENVELOPE_BYTES, MAX_PENDING_SENDS, Role,
};
use lucid_relay_client::relay_policy::{RelayPolicy, RelayUrl};
use serde_json::json;

const PING: &str = r#"{"t":"ping"}"#;
const PONG: &str = r#"{"t":"pong"}"#;
const AUTH_OK: &str = r#"{"t":"auth-ok"}"#;

#[derive(Default)]
struct Events {
    opens: Cell<usize>,
    closes: RefCell<Vec<(String, bool)>>,
    control: RefCell<Vec<RelayControlMessage>>,
    frames: RefCell<Vec<(Frame, u32)>>,
    log: RefCell<Vec<String>>,
}

impl Events {
    fn logged(&self, needle: &str) -> usize {
        self.log
            .borrow()
            .iter()
            .filter(|m| m.contains(needle))
            .count()
    }
}

#[derive(Clone)]
struct Opts {
    role: Role,
    /// `None`: anonymous. Otherwise the tokens handed out, in order.
    tokens: Option<Vec<Option<String>>>,
    keepalive_ms: u64,
    max_connection_ms: u64,
    jitter: f64,
}

impl Default for Opts {
    fn default() -> Self {
        Self {
            role: Role::Guest,
            tokens: None,
            keepalive_ms: 0,
            max_connection_ms: 0,
            jitter: 0.5,
        }
    }
}

struct Rig {
    sock: CollabSocket,
    sockets: Sockets,
    events: Rc<Events>,
    clock: ManualClock,
    key: RoomKey,
    token_calls: Rc<Cell<usize>>,
    /// The policy of a host.
    facts: Rc<Facts>,
}

impl Rig {
    fn ws(&self, i: usize) -> Rc<MockWs> {
        Rc::clone(&self.sockets.borrow()[i])
    }
    fn dials(&self) -> usize {
        self.sockets.borrow().len()
    }
    fn pump(&self) {
        self.sock.pump();
    }
    fn pass(&self, ms: i64) {
        self.clock.advance(ms);
        self.sock.pump();
    }
    /// Connects and opens the first socket.
    fn up(&self) -> Rc<MockWs> {
        self.sock.connect();
        let ws = self.ws(0);
        ws.open();
        self.pump();
        ws
    }
}

fn rig(o: Opts) -> Rig {
    let (share, key) = share_key();
    let (host, facts) = host_url("wss://relay.example", "room1");
    if o.role == Role::Host {
        rig_with(o, (host, share), key, facts)
    } else {
        let url = RelayUrl::authorize("wss://relay.example/r/room1", &RelayPolicy::Open)
            .expect("open policy");
        rig_with(o, (url, key.clone()), key, facts)
    }
}

fn rig_with<K: EndKey>(o: Opts, end: (K::Address, K), key: RoomKey, facts: Rc<Facts>) -> Rig {
    let sockets: Sockets = Rc::default();
    let events: Rc<Events> = Rc::default();
    let clock = ManualClock::new();
    let token_calls = Rc::new(Cell::new(0));
    let mut options = CollabSocketOptions::new(end.0, end.1, factory(&sockets));
    options.keepalive_ms = Some(o.keepalive_ms);
    options.max_connection_ms = Some(o.max_connection_ms);
    let jitter = o.jitter;
    options.jitter = Some(Box::new(move || jitter));
    options.clock = Some(clock.clock());
    options.rotate_timeout_ms = Some(100);
    options.probe_ms = Some(20);
    if let Some(tokens) = o.tokens {
        let calls = Rc::clone(&token_calls);
        options.auth_token = Some(Box::new(move || {
            let i = calls.get();
            calls.set(i + 1);
            tokens.get(i).cloned().flatten()
        }));
    }
    let ev = Rc::clone(&events);
    options.on_log = Some(Box::new(move |m| ev.log.borrow_mut().push(m.to_owned())));
    let sock = CollabSocket::new(options);
    let ev = Rc::clone(&events);
    sock.set_on_open(move || ev.opens.set(ev.opens.get() + 1));
    let ev = Rc::clone(&events);
    sock.set_on_close(move |reason, again| ev.closes.borrow_mut().push((reason.to_owned(), again)));
    let ev = Rc::clone(&events);
    sock.set_on_control(move |m| ev.control.borrow_mut().push(m));
    let ev = Rc::clone(&events);
    sock.set_on_frame(move |f, peer| ev.frames.borrow_mut().push((f, peer)));
    Rig {
        sock,
        sockets,
        events,
        clock,
        key,
        token_calls,
        facts,
    }
}

fn tokens(list: &[&str]) -> Vec<Option<String>> {
    list.iter().map(|t| Some((*t).to_owned())).collect()
}

fn closes(r: &Rig) -> Vec<(String, bool)> {
    r.events.closes.borrow().clone()
}

// --- P-COLLAB.2 ---

#[test]
fn connects_with_the_role_query() {
    let r = rig(Opts {
        role: Role::Host,
        ..Opts::default()
    });
    r.sock.connect();
    assert_eq!(r.ws(0).url, "wss://relay.example/r/room1?role=host");
}

#[test]
fn seals_and_sends_a_frame_as_a_peer_and_sealed_envelope_once_open() {
    let r = rig(Opts {
        role: Role::Host,
        ..Opts::default()
    });
    let ws = r.up();
    r.sock.send(
        &Frame::Host(HostFrame::Bye {
            reason: "done".into(),
        }),
        0,
    );
    assert_eq!(ws.binaries.borrow().len(), 1);
    assert!(ws.binaries.borrow()[0].len() > 4 + 12);
}

#[test]
fn buffers_sends_made_before_open_and_flushes_them_on_connect() {
    let r = rig(Opts {
        role: Role::Host,
        ..Opts::default()
    });
    r.sock.connect();
    r.sock.send(&error_frame("queued"), 0);
    let ws = r.ws(0);
    assert!(ws.binaries.borrow().is_empty());
    ws.open();
    r.pump();
    assert_eq!(ws.binaries.borrow().len(), 1);
}

#[test]
fn opens_an_inbound_envelope_and_delivers_the_frame_with_its_sender_peer_id() {
    let r = rig(Opts::default());
    let ws = r.up();
    ws.emit_binary(envelope(&r.key, 42, &error_frame("hi")));
    r.pump();
    assert_eq!(*r.events.frames.borrow(), vec![(error_frame("hi"), 42)]);
}

#[test]
fn parses_a_string_message_as_a_json_relay_control_frame() {
    let r = rig(Opts {
        role: Role::Host,
        ..Opts::default()
    });
    let ws = r.up();
    ws.emit_text(r#"{"t":"peer-left","peer":7}"#);
    r.pump();
    assert_eq!(
        *r.events.control.borrow(),
        vec![RelayControlMessage::PeerLeft { peer: 7 }]
    );
}

#[test]
fn fails_closed_on_a_bad_key_frame_terminal_close_no_reconnect() {
    let r = rig(Opts::default());
    let ws = r.up();
    ws.emit_binary(envelope(&new_key(), 1, &error_frame("x")));
    r.pump();
    assert_eq!(
        closes(&r),
        vec![("bad key or corrupted frame".to_owned(), false)]
    );
    assert_eq!(ws.closed_with.get(), Some(1000));
    assert!(r.sock.is_closed());
    r.pass(120_000);
    assert_eq!(r.dials(), 1);
}

#[test]
fn marks_a_fatal_relay_close_code_as_terminal() {
    let r = rig(Opts::default());
    let ws = r.up();
    ws.emit_close(4009, "");
    r.pump();
    assert_eq!(
        closes(&r),
        vec![(
            "a host is already connected for this room".to_owned(),
            false
        )]
    );
    r.pass(120_000);
    assert_eq!(r.dials(), 1);
}

// --- P-REMOTE.16: liveness, rotation, resume ---

#[test]
fn consumes_the_relays_pong_and_never_surfaces_it_as_a_control_message() {
    let r = rig(Opts::default());
    let ws = r.up();
    ws.emit_text(PONG);
    ws.emit_text(r#"{"t":"peer-left","peer":7}"#);
    r.pump();
    assert_eq!(
        *r.events.control.borrow(),
        vec![RelayControlMessage::PeerLeft { peer: 7 }]
    );
}

#[test]
fn rotates_a_silent_socket_only_once_the_relay_has_proven_it_answers_pings() {
    let r = rig(Opts {
        keepalive_ms: 10,
        ..Opts::default()
    });
    let ws = r.up();
    r.pass(100_000);
    r.pass(10);
    r.pass(10);
    assert!(ws.texts.borrow().len() >= 3);
    assert_eq!(r.dials(), 1);
    ws.emit_text(PONG);
    r.pump();
    let pings = ws.texts.borrow().len();
    r.pass(10);
    assert!(ws.texts.borrow().len() > pings);
    assert_eq!(r.dials(), 1);
    r.pass(100_000);
    assert_eq!(r.dials(), 2);
    assert_eq!(r.events.logged("keepalive timeout"), 1);
    assert_eq!(ws.closed_with.get(), None);
    assert_eq!(r.events.opens.get(), 1);
    r.ws(1).open();
    r.pump();
    assert_eq!(ws.closed_with.get(), Some(1000));
    assert_eq!(r.events.opens.get(), 2);
    assert!(closes(&r).is_empty());
}

#[test]
fn planned_rotation_holds_sends_swaps_make_before_break_and_opens_once() {
    let r = rig(Opts {
        max_connection_ms: 30,
        ..Opts::default()
    });
    let old = r.up();
    assert_eq!(r.events.opens.get(), 1);
    r.pass(31);
    assert_eq!(r.dials(), 2);
    assert_eq!(r.events.logged("planned reconnect before relay cap"), 1);
    assert_eq!(old.closed_with.get(), None);
    let new = r.ws(1);
    r.sock.send(&error_frame("mid-rotation"), 0);
    assert!(old.binaries.borrow().is_empty());
    assert!(new.binaries.borrow().is_empty() && new.texts.borrow().is_empty());
    new.open();
    r.pump();
    assert_eq!(old.closed_with.get(), Some(1000));
    assert_eq!(r.events.opens.get(), 2);
    // The retired socket's late close and traffic are inert.
    old.emit_close(1006, "");
    old.emit_text(r#"{"t":"peer-left","peer":1}"#);
    r.pump();
    assert!(closes(&r).is_empty());
    assert!(r.events.control.borrow().is_empty());
    assert_eq!(new.binaries.borrow().len(), 1);
    assert_eq!(
        unseal(&r.key, &new.binaries.borrow()[0]),
        error_frame("mid-rotation")
    );
}

#[test]
fn a_replacement_that_never_becomes_ready_is_dropped_and_the_live_socket_kept() {
    let r = rig(Opts::default());
    let live = r.up();
    r.sock.resume(30_000);
    assert_eq!(r.dials(), 2);
    r.ws(1).emit_close(1006, "");
    r.pump();
    assert_eq!(r.ws(1).closed_with.get(), Some(1000));
    assert_eq!(live.closed_with.get(), None);
    assert_eq!(r.events.opens.get(), 1);
    assert!(closes(&r).is_empty());
    r.sock.send(&error_frame("after the failed rotation"), 0);
    assert_eq!(live.binaries.borrow().len(), 1);
    r.sock.resume(30_000);
    assert_eq!(r.dials(), 3);
    r.pass(101);
    assert_eq!(r.ws(2).closed_with.get(), Some(1000));
    assert_eq!(live.closed_with.get(), None);
    assert_eq!(
        r.events
            .logged("rotation failed, keeping the current socket"),
        2
    );
}

#[test]
fn resume_probes_after_a_short_absence_and_rotates_only_when_unanswered() {
    let r = rig(Opts::default());
    let ws = r.up();
    ws.emit_text(PONG);
    r.pump();
    r.sock.resume(1_000);
    assert_eq!(*ws.texts.borrow(), vec![PING.to_owned()]);
    ws.emit_text(PONG);
    r.pump();
    r.pass(40);
    assert_eq!(r.dials(), 1);
    r.sock.resume(1_000);
    assert_eq!(ws.texts.borrow().len(), 2);
    r.pass(21);
    assert_eq!(r.dials(), 2);
    assert_eq!(r.events.logged("probe timeout"), 1);
    assert_eq!(ws.closed_with.get(), None);
    r.ws(1).open();
    r.pump();
    assert_eq!(ws.closed_with.get(), Some(1000));
    assert_eq!(r.events.opens.get(), 2);
}

#[test]
fn a_relay_that_never_answered_a_ping_is_pinged_but_never_probed_into_a_rotation() {
    let r = rig(Opts::default());
    let ws = r.up();
    r.sock.resume(1_000);
    assert_eq!(*ws.texts.borrow(), vec![PING.to_owned()]);
    r.pass(40);
    assert_eq!(r.dials(), 1);
}

#[test]
fn resume_reconnects_when_disconnected_and_is_a_no_op_mid_handshake() {
    let r = rig(Opts::default());
    let ws = r.up();
    ws.emit_close(1006, "");
    r.pump();
    assert_eq!(
        closes(&r),
        vec![("connection lost (code 1006)".to_owned(), true)]
    );
    r.sock.resume(0);
    assert_eq!(r.dials(), 2);
    r.sock.resume(60_000);
    assert_eq!(r.dials(), 2);
    assert!(r.ws(1).texts.borrow().is_empty() && r.ws(1).binaries.borrow().is_empty());
}

#[test]
fn an_anonymous_host_rotates_break_before_make_and_never_arms_a_planned_rotation() {
    let r = rig(Opts {
        role: Role::Host,
        jitter: -1.5,
        max_connection_ms: 20,
        ..Opts::default()
    });
    let ws = r.up();
    r.pass(50);
    assert_eq!(r.dials(), 1);
    r.sock.resume(30_000);
    assert_eq!(ws.closed_with.get(), Some(1000));
    assert_eq!(closes(&r), vec![("resumed after suspend".to_owned(), true)]);
    r.pump();
    assert_eq!(r.dials(), 2);
    r.ws(1).open();
    r.pump();
    assert_eq!(r.events.opens.get(), 2);
}

#[test]
fn a_gated_hosts_rotation_survives_the_relays_4009_on_the_old_socket() {
    let r = rig(Opts {
        role: Role::Host,
        tokens: Some(tokens(&["tok-1", "tok-2"])),
        ..Opts::default()
    });
    let old = r.up();
    assert_eq!(old.texts.borrow().len(), 1);
    old.emit_text(AUTH_OK);
    r.pump();
    assert_eq!(r.events.opens.get(), 1);
    r.sock.resume(30_000);
    assert_eq!(r.dials(), 2);
    let new = r.ws(1);
    new.open();
    r.pump();
    assert_eq!(new.text(0), json!({ "t": "auth", "token": "tok-2" }));
    old.emit_close(4009, "replaced by a newer connection from the same account");
    r.pump();
    assert!(!r.sock.is_closed());
    assert!(closes(&r).is_empty());
    new.emit_text(AUTH_OK);
    r.pump();
    assert_eq!(r.events.opens.get(), 2);
    r.sock.send(&error_frame("on the new socket"), 0);
    assert_eq!(new.binaries.borrow().len(), 1);
    assert!(old.binaries.borrow().is_empty());
}

#[test]
fn a_gated_host_whose_old_socket_died_and_replacement_failed_takes_the_retry_path() {
    let r = rig(Opts {
        role: Role::Host,
        tokens: Some(tokens(&["a", "b", "c"])),
        jitter: -1.5,
        ..Opts::default()
    });
    let old = r.up();
    old.emit_text(AUTH_OK);
    r.pump();
    r.sock.resume(30_000);
    old.emit_close(4009, "replaced");
    r.pump();
    assert!(closes(&r).is_empty());
    r.ws(1).emit_close(1006, "");
    r.pump();
    assert_eq!(
        closes(&r),
        vec![(
            "connection lost, replacement closed before ready (code 1006)".to_owned(),
            true
        )]
    );
    r.pump();
    assert_eq!(r.dials(), 3);
}

#[test]
fn frames_buffered_across_a_gap_flush_behind_what_the_caller_sends_from_on_open() {
    let r = rig(Opts::default());
    let sock = r.sock.clone();
    r.sock
        .set_on_open(move || sock.send(&error_frame("from onOpen"), 0));
    r.sock.send(&error_frame("queued while down"), 0);
    let ws = r.up();
    let sent: Vec<Frame> = ws
        .binaries
        .borrow()
        .iter()
        .map(|b| unseal(&r.key, b))
        .collect();
    assert_eq!(
        sent,
        vec![error_frame("from onOpen"), error_frame("queued while down")]
    );
}

// --- relay_client_auth.test.ts ---

#[test]
fn auth_sends_the_auth_frame_first_and_holds_all_traffic_until_auth_ok() {
    let r = rig(Opts {
        role: Role::Host,
        tokens: Some(tokens(&["tok-1"])),
        ..Opts::default()
    });
    r.sock.send(&error_frame("queued before connect"), 0);
    let ws = r.up();
    assert_eq!(*ws.order.borrow(), vec![true]);
    assert_eq!(ws.text(0), json!({ "t": "auth", "token": "tok-1" }));
    assert!(ws.binaries.borrow().is_empty());
    assert_eq!(r.events.opens.get(), 0);
    ws.emit_text(AUTH_OK);
    r.pump();
    assert_eq!(ws.binaries.borrow().len(), 1);
    assert_eq!(r.events.opens.get(), 1);
}

#[test]
fn auth_fetches_a_fresh_token_on_every_reconnect() {
    let r = rig(Opts {
        role: Role::Host,
        tokens: Some(tokens(&["t1", "t2"])),
        jitter: -1.5,
        ..Opts::default()
    });
    let ws = r.up();
    ws.emit_text(AUTH_OK);
    ws.emit_close(1006, "");
    r.pump();
    r.pump();
    assert_eq!(r.dials(), 2);
    r.ws(1).open();
    r.pump();
    assert_eq!(r.ws(1).text(0), json!({ "t": "auth", "token": "t2" }));
    assert_eq!(r.token_calls.get(), 2);
}

#[test]
fn auth_a_null_token_is_terminal_never_an_unauthenticated_retry_loop() {
    let r = rig(Opts {
        role: Role::Host,
        tokens: Some(vec![None]),
        ..Opts::default()
    });
    let ws = r.up();
    assert_eq!(
        closes(&r),
        vec![(
            "the relay requires sign-in but no token is available".to_owned(),
            false
        )]
    );
    assert!(ws.texts.borrow().is_empty());
    r.pass(120_000);
    assert_eq!(r.dials(), 1);
}

#[test]
fn auth_treats_4401_4403_4429_as_fatal() {
    for code in [4401, 4403, 4429] {
        let r = rig(Opts {
            role: Role::Host,
            tokens: Some(tokens(&["tok"])),
            ..Opts::default()
        });
        let ws = r.up();
        assert_eq!(ws.texts.borrow().len(), 1);
        ws.emit_close(code, "");
        r.pump();
        assert_eq!(closes(&r).len(), 1, "close for {code}");
        assert!(!closes(&r)[0].1);
        r.pass(120_000);
        assert_eq!(r.dials(), 1);
    }
}

#[test]
fn auth_keepalive_pings_ride_as_strings_and_stop_on_close() {
    let r = rig(Opts {
        role: Role::Host,
        keepalive_ms: 10,
        ..Opts::default()
    });
    let ws = r.up();
    r.pass(10);
    r.pass(10);
    assert_eq!(*ws.texts.borrow(), vec![PING.to_owned(); 2]);
    r.sock.close();
    assert!(!ws.is_open_now());
    r.pass(35);
    assert_eq!(ws.texts.borrow().len(), 2);
}

#[test]
fn auth_anonymous_mode_opens_at_once_and_the_first_wire_bytes_are_the_envelope() {
    let r = rig(Opts {
        role: Role::Host,
        ..Opts::default()
    });
    r.sock.send(&error_frame("queued"), 0);
    let ws = r.up();
    assert_eq!(r.events.opens.get(), 1);
    assert_eq!(*ws.order.borrow(), vec![false]);
}

// --- branches the TS tests do not name ---

trait OpenNow {
    fn is_open_now(&self) -> bool;
}
impl OpenNow for MockWs {
    fn is_open_now(&self) -> bool {
        lucid_relay_client::relay_client::WebSocket::is_open(self)
    }
}

#[test]
fn close_reports_once_and_drops_what_was_not_yet_sent() {
    let r = rig(Opts::default());
    r.sock.close();
    assert!(closes(&r).is_empty(), "nothing was ever started");
    r.sock.connect();
    r.sock.send(&error_frame("never ready"), 0);
    r.sock.close();
    r.sock.close();
    assert_eq!(closes(&r), vec![("closed".to_owned(), false)]);
    assert_eq!(r.ws(0).closed_with.get(), Some(1000));
    r.sock.send(&error_frame("after close"), 0);
    r.sock.connect();
    r.ws(1).open();
    r.pump();
    assert!(r.ws(1).binaries.borrow().is_empty());
}

#[test]
fn retry_delays_double_up_to_the_cap() {
    let r = rig(Opts::default());
    r.sock.connect();
    // jitter 0.5 -> factor 1.0
    for (i, wait) in [1_000, 2_000, 4_000, 8_000, 16_000, 30_000, 30_000]
        .into_iter()
        .enumerate()
    {
        r.ws(i).emit_close(1006, "");
        r.pump();
        r.pass(wait - 1);
        assert_eq!(r.dials(), i + 1, "not before {wait}");
        r.pass(1);
        assert_eq!(r.dials(), i + 2, "at {wait}");
    }
}

#[test]
fn the_reconnect_buffer_is_bounded() {
    let r = rig(Opts::default());
    for i in 0..MAX_PENDING_SENDS + 5 {
        r.sock.send(&error_frame(&i.to_string()), 0);
    }
    assert_eq!(r.events.logged("reconnect buffer full"), 5);
    let ws = r.up();
    assert_eq!(ws.binaries.borrow().len(), MAX_PENDING_SENDS);
}

#[test]
fn an_oversized_runt_or_unknown_inbound_message_is_dropped_and_the_socket_stays() {
    let r = rig(Opts::default());
    let ws = r.up();
    ws.emit_binary(vec![0; MAX_ENVELOPE_BYTES + 1]);
    ws.emit_binary(vec![0; 3]);
    ws.emit_text("not json");
    ws.emit_text(r#"{"t":"later-control"}"#);
    ws.emit_text("null");
    ws.emit_binary(envelope(&r.key, 2, &error_frame("still here")));
    // The oversized one is all that one call reads.
    r.pump();
    r.pump();
    assert!(closes(&r).is_empty());
    assert!(r.events.control.borrow().is_empty());
    assert_eq!(r.events.frames.borrow().len(), 1);
}

#[test]
fn an_authentic_frame_the_reader_will_not_take_is_dropped_not_fatal() {
    let share = ShareKey::generate().expect("rng");
    let raw = *share.link_bytes();
    let seal_raw =
        |text: &str| lucid_relay_client::crypto::pack_envelope(3, &common::seal_text(&raw, text));
    let sockets: Sockets = Rc::default();
    let (url, _) = host_url("ws://relay.test", "x");
    let sock = CollabSocket::new(CollabSocketOptions::new(url, share, factory(&sockets)));
    let frames: Rc<RefCell<Vec<Frame>>> = Rc::default();
    let got = Rc::clone(&frames);
    sock.set_on_frame(move |f, _| got.borrow_mut().push(f));
    sock.connect();
    let ws = Rc::clone(&sockets.borrow()[0]);
    ws.open();
    let deep = format!("{}{}", "[".repeat(5_000), "]".repeat(5_000));
    ws.emit_binary(seal_raw(&format!(r#"{{"t":"abort","x":{deep}}}"#)));
    let many = vec!["0"; 300_000].join(",");
    ws.emit_binary(seal_raw(&format!(r#"{{"t":"abort","x":[{many}]}}"#)));
    ws.emit_binary(seal_raw(r#"{"t":"abort","x":1e999}"#));
    ws.emit_binary(seal_raw("42"));
    // A lone surrogate, as `JSON.stringify` writes it, does not lose the frame.
    ws.emit_binary(seal_raw(r#"{"t":"error","message":"a\ud800b"}"#));
    sock.pump();
    assert!(!sock.is_closed());
    assert_eq!(*frames.borrow(), vec![error_frame("a\u{fffd}b")]);
}

#[test]
fn debug_of_the_socket_and_its_parts_hides_the_url_key_and_frames() {
    let r = rig(Opts::default());
    let ws = r.up();
    r.sock.send(&error_frame("secret text"), 0);
    let shown = format!(
        "{:?} {:?} {:?}",
        r.sock,
        r.key,
        lucid_relay_client::relay_client::SocketEvent::Text("secret text".into())
    );
    assert!(
        !shown.contains("room1") && !shown.contains("secret text"),
        "{shown}"
    );
    let (peer, _) = unpack_envelope(&ws.binaries.borrow()[0]).expect("envelope");
    assert_eq!(peer, 0);
}

#[test]
fn control_messages_before_auth_ok_arrive_after_on_open_ahead_of_held_frames() {
    let r = rig(Opts {
        role: Role::Host,
        tokens: Some(tokens(&["t"])),
        ..Opts::default()
    });
    let order: Rc<RefCell<Vec<&'static str>>> = Rc::default();
    let (o, sock) = (Rc::clone(&order), r.sock.clone());
    r.sock.set_on_open(move || o.borrow_mut().push("open"));
    let o = Rc::clone(&order);
    r.sock.set_on_control(move |m| {
        assert_eq!(m, RelayControlMessage::PeerJoined { peer: 4 });
        o.borrow_mut().push("joined");
        sock.send(&error_frame("from control"), 0);
    });
    r.sock.send(&error_frame("held"), 0);
    let ws = r.up();
    ws.emit_text(r#"{"t":"peer-joined","peer":4}"#);
    r.pump();
    assert!(order.borrow().is_empty());
    ws.emit_text(AUTH_OK);
    r.pump();
    assert_eq!(*order.borrow(), ["open", "joined"]);
    let sent: Vec<Frame> = ws
        .binaries
        .borrow()
        .iter()
        .map(|b| unseal(&r.key, b))
        .collect();
    assert_eq!(sent, [error_frame("from control"), error_frame("held")]);
}

#[test]
fn stricter_than_the_original_a_host_carries_nothing_held_to_a_new_connection() {
    let r = rig(Opts {
        role: Role::Host,
        jitter: -1.5,
        ..Opts::default()
    });
    let ws = r.up();
    ws.emit_close(1006, "");
    r.pump();
    r.sock.send(&error_frame("for peer 1"), 1);
    r.sock.send(&error_frame("for all"), 0);
    r.pump();
    let next = r.ws(1);
    next.open();
    r.pump();
    assert!(next.binaries.borrow().is_empty());

    let gated = gated_host();
    let live = gated.ws(0);
    gated.sock.resume(30_000);
    gated.sock.send(&error_frame("for peer 1"), 1);
    gated.ws(1).emit_close(1006, "");
    gated.pump();
    assert_eq!(
        live.binaries.borrow().len(),
        1,
        "the survivor is the same room"
    );
}

/// A gated host whose first socket is ready.
fn gated_host() -> Rig {
    let r = rig(Opts {
        role: Role::Host,
        tokens: Some(tokens(&["a", "b"])),
        ..Opts::default()
    });
    r.up().emit_text(AUTH_OK);
    r.pump();
    r
}

fn number(i: usize) -> u32 {
    u32::try_from(i).expect("small")
}

#[test]
fn the_old_socket_is_drained_before_its_replacement_takes_over() {
    let r = gated_host();
    r.sock.resume(30_000);
    let (old, new) = (r.ws(0), r.ws(1));
    new.open();
    r.pump();
    new.emit_text(AUTH_OK);
    new.emit_text(r#"{"t":"peer-joined","peer":9}"#);
    // More than one call reads; each number stays within its own limit.
    for i in 0..300 {
        old.emit_binary(envelope(&r.key, number(1 + i / 10), &error_frame("x")));
    }
    r.pump();
    assert_eq!(r.events.opens.get(), 1, "the old socket still has messages");
    assert_eq!(old.closed_with.get(), None);
    r.pump();
    assert_eq!(r.events.frames.borrow().len(), 300);
    assert_eq!(r.events.opens.get(), 2);
    assert_eq!(old.closed_with.get(), Some(1000));
    assert_eq!(r.events.control.borrow().len(), 1);
}

#[test]
fn an_old_socket_that_never_falls_silent_is_closed_after_a_whole_budget() {
    let r = gated_host();
    r.sock.resume(30_000);
    let (old, new) = (r.ws(0), r.ws(1));
    new.open();
    r.pump();
    new.emit_text(AUTH_OK);
    for _ in 0..1_000 {
        old.emit_text(PONG);
    }
    r.pump();
    assert_eq!(r.events.opens.get(), 1);
    r.pass(1_000);
    assert_eq!(r.events.opens.get(), 2, "ready, so not late either");
    assert_eq!(old.closed_with.get(), Some(1000));
}

#[test]
fn one_pump_reads_a_bounded_number_of_bytes() {
    let r = rig(Opts::default());
    let ws = r.up();
    let big = error_frame(&"x".repeat(1024 * 1024));
    for _ in 0..20 {
        ws.emit_binary(envelope(&r.key, 0, &big));
    }
    r.pump();
    assert_eq!(r.events.frames.borrow().len(), 8);
    r.pump();
    assert_eq!(r.events.frames.borrow().len(), 16);
}

#[test]
fn held_messages_are_bounded_in_bytes() {
    let r = rig(Opts::default());
    for _ in 0..6 {
        r.sock.send(&error_frame(&"x".repeat(3 * 1024 * 1024)), 0);
    }
    assert_eq!(r.events.logged("reconnect buffer full"), 1);
    assert_eq!(r.up().binaries.borrow().len(), 5);
}

#[test]
fn a_control_message_over_64_kib_is_dropped() {
    let r = rig(Opts::default());
    let ws = r.up();
    let joined = |pad: usize| {
        let message = json!({ "t": "peer-joined", "peer": 4, "pad": "x".repeat(pad) });
        message.to_string()
    };
    let empty = joined(0).len();
    ws.emit_text(&joined(64 * 1024 - empty));
    ws.emit_text(&joined(64 * 1024 - empty + 1));
    r.pump();
    assert_eq!(r.events.control.borrow().len(), 1);
}

#[test]
fn control_messages_kept_before_auth_ok_are_bounded() {
    let r = rig(Opts {
        role: Role::Host,
        tokens: Some(tokens(&["t"])),
        ..Opts::default()
    });
    let ws = r.up();
    for peer in 1..=200 {
        ws.emit_text(&json!({ "t": "peer-joined", "peer": peer }).to_string());
    }
    ws.emit_text(AUTH_OK);
    r.pump();
    let got = r.events.control.borrow();
    assert_eq!(got.len(), 128);
    assert_eq!(got[127], RelayControlMessage::PeerJoined { peer: 128 });
}

#[test]
fn a_host_keeps_limits_for_128_numbers_and_starts_over_on_a_new_connection() {
    let r = rig(Opts {
        role: Role::Host,
        jitter: -1.5,
        ..Opts::default()
    });
    let ws = r.up();
    for peer in 1..=129 {
        ws.emit_binary(envelope(&r.key, peer, &error_frame("x")));
    }
    r.pump();
    assert_eq!(r.events.frames.borrow().len(), 128);
    ws.emit_text(r#"{"t":"peer-left","peer":1}"#);
    ws.emit_binary(envelope(&r.key, 129, &error_frame("x")));
    ws.emit_binary(envelope(&r.key, 130, &error_frame("x")));
    r.pump();
    assert_eq!(r.events.frames.borrow().len(), 129, "a freed place is used");
    ws.emit_close(1006, "");
    r.pump();
    r.pump();
    r.ws(1).open();
    r.ws(1)
        .emit_binary(envelope(&r.key, 130, &error_frame("x")));
    r.pump();
    assert_eq!(r.events.frames.borrow().len(), 130);
}

#[test]
fn a_message_the_other_end_would_not_read_is_not_sent() {
    let r = rig(Opts::default());
    let ws = r.up();
    r.sock
        .send(&error_frame(&"x".repeat(MAX_ENVELOPE_BYTES)), 0);
    assert!(ws.binaries.borrow().is_empty());
    assert_eq!(r.events.logged("message too large to send"), 1);
}

// --- desktop/collab/hosting_relay_dial.test.ts, and the rotation and the token ---

const REFUSED: &str = "relay relay.example is not in the approved relay list (Acme)";

fn refuse(r: &Rig) {
    let policy = r#"{ "orgName": "Acme", "collab": { "allowedRelays": ["relay.corp.example"] } }"#;
    let policy = lucid_policy::json::Value::parse(policy).expect("json");
    *r.facts.policy.borrow_mut() =
        lucid_relay_client::relay_policy::HostingPolicy::from_config(&policy);
}

fn host() -> Rig {
    rig(Opts {
        role: Role::Host,
        tokens: Some(tokens(&["t1", "t2"])),
        ..Opts::default()
    })
}

#[test]
fn a_refused_first_dial_opens_no_socket_and_ends_with_the_reason() {
    let r = host();
    refuse(&r);
    r.sock.connect();
    assert_eq!(r.dials(), 0);
    assert_eq!(closes(&r), [(REFUSED.to_owned(), false)]);
    assert!(r.sock.is_closed());
}

#[test]
fn a_retry_is_not_dialed_once_the_relay_is_refused_and_no_token_is_sent() {
    let r = host();
    r.sock.connect();
    r.ws(0).emit_close(1006, "dropped");
    r.pump();
    refuse(&r);
    r.pass(60_000);
    r.pass(60_000);
    assert_eq!(r.dials(), 1);
    assert_eq!(r.token_calls.get(), 0);
    assert_eq!(closes(&r).last(), Some(&(REFUSED.to_owned(), false)));
}

#[test]
fn a_rotation_is_not_dialed_once_the_relay_is_refused() {
    let r = host();
    let ws = r.up();
    ws.emit_text(AUTH_OK);
    r.pump();
    refuse(&r);
    r.sock.resume(30_000);
    assert_eq!(r.dials(), 1);
    assert_eq!(ws.closed_with.get(), Some(1000));
    assert_eq!(closes(&r), [(REFUSED.to_owned(), false)]);
}

#[test]
fn a_relay_refused_between_the_dial_and_its_open_gets_no_token() {
    let r = host();
    r.sock.connect();
    refuse(&r);
    r.ws(0).open();
    r.pump();
    assert!(r.ws(0).texts.borrow().is_empty());
    assert_eq!(r.token_calls.get(), 0);
    assert_eq!(closes(&r), [(REFUSED.to_owned(), false)]);
}

#[test]
fn every_dial_reads_the_policy_anew() {
    let r = host();
    let start = r.facts.asked.get();
    r.up().emit_text(AUTH_OK);
    r.pump();
    assert_eq!(r.facts.asked.get(), start + 2, "the dial and the token");
    r.ws(0).emit_close(1006, "");
    r.pump();
    r.pass(60_000);
    assert_eq!(r.dials(), 2);
    assert_eq!(r.facts.asked.get(), start + 3);
}
