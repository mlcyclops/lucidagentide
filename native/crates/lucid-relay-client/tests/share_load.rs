// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A share under load and over many reconnects: who gets in, what counts, and that nothing counts twice.

#[expect(
    dead_code,
    reason = "ts_relay_client uses the rest of the socket double"
)]
mod common;
#[expect(dead_code, reason = "ts_relay_client changes the policy")]
mod hosting;
#[expect(dead_code, reason = "the coordinator tests use the rest of the relay")]
mod memory_relay;

use std::cell::Cell;
use std::rc::Rc;

use base64::Engine as _;
use common::{ManualClock, MockWs, Sockets, envelope, factory, share_key, unseal};
use hosting::host_url;
use lucid_relay_client::crypto::{RoomKey, pack_envelope, unpack_envelope};
use lucid_relay_client::frames::{Access, AnswerScope, Frame, Participant, SessionHeader};
use lucid_relay_client::guest::{CollabGuest, GuestHooks, GuestStartOpts};
use lucid_relay_client::host::{CollabHost, GuestPrompt, HostHooks, HostStartOpts};
use lucid_relay_client::relay_client::{CollabSocket, CollabSocketOptions};
use lucid_relay_client::relay_policy::{RelayPolicy, RelayUrl};
use memory_relay::MemoryRelay;
use serde_json::{Value, json};

const TOKEN: [u8; 16] = [9; 16];

#[derive(Default)]
struct App {
    prompts: Cell<usize>,
    stops: Cell<usize>,
    answers: Cell<usize>,
}

impl HostHooks for App {
    fn guest_prompt(&self, _: GuestPrompt, _: &Participant) {
        self.prompts.set(self.prompts.get() + 1);
    }
    fn guest_abort(&self, _: &Participant) {
        self.stops.set(self.stops.get() + 1);
    }
    fn guest_fleet_answer(
        &self,
        _: &str,
        _: &str,
        _: bool,
        _: Option<AnswerScope>,
        _: &Participant,
    ) -> Option<String> {
        self.answers.set(self.answers.get() + 1);
        None
    }
}

struct Quiet;
impl GuestHooks for Quiet {}

fn host_opts(app: &Rc<App>) -> HostStartOpts {
    let mut opts = HostStartOpts::new(SessionHeader {
        session_id: "s".into(),
        title: "t".into(),
        model: "m".into(),
        host_name: "h".into(),
        started_at: 0.0,
    });
    opts.write_token = Some(TOKEN.to_vec());
    opts.allow_guest_write = true;
    let hooks: Rc<dyn HostHooks> = Rc::<App>::clone(app);
    opts.hooks = hooks;
    opts
}

fn guest_opts() -> GuestStartOpts {
    GuestStartOpts {
        name: "g".into(),
        write_token: Some(TOKEN.to_vec()),
    }
}

fn url() -> RelayUrl {
    RelayUrl::authorize("wss://r.test/r/x", &RelayPolicy::Open).expect("open")
}

struct Rig {
    socket: CollabSocket,
    host: CollabHost,
    sockets: Sockets,
    key: RoomKey,
    app: Rc<App>,
    clock: ManualClock,
}

fn rig() -> Rig {
    let (share, key) = share_key();
    let sockets = Sockets::default();
    let clock = ManualClock::new();
    let mut opts =
        CollabSocketOptions::new(host_url("wss://r.test", "x").0, share, factory(&sockets));
    opts.clock = Some(clock.clock());
    opts.jitter = Some(Box::new(|| -1.5));
    opts.keepalive_ms = Some(0);
    let socket = CollabSocket::new(opts);
    let app = Rc::new(App::default());
    let host = CollabHost::new(socket.clone(), host_opts(&app));
    host.start();
    let rig = Rig {
        socket,
        host,
        sockets,
        key,
        app,
        clock,
    };
    rig.open();
    rig
}

impl Rig {
    fn ws(&self) -> Rc<MockWs> {
        Rc::clone(self.sockets.borrow().last().expect("dialed"))
    }
    fn pump(&self) {
        for _ in 0..4 {
            self.socket.pump();
        }
    }
    fn open(&self) {
        self.ws().open();
        self.pump();
    }
    fn reconnect(&self) {
        self.ws().emit_close(1006, "");
        self.pump();
        self.open();
    }
    fn from(&self, peer: u32, frame: &Value) -> Vec<u8> {
        let frame = Frame::from_json(frame).expect("a known frame");
        let wire = envelope(&self.key, peer, &frame);
        self.ws().emit_binary(wire.clone());
        wire
    }
    fn left(&self, peer: u32) {
        self.ws()
            .emit_text(&json!({ "t": "peer-left", "peer": peer }).to_string());
    }
    fn may_edit(&self, peer: u32) -> bool {
        let guests = self.host.participants();
        guests
            .iter()
            .any(|p| p.peer_id == peer && p.access == Access::Edit)
    }
}

fn edit_hello() -> Value {
    let token = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(TOKEN);
    json!({ "t": "hello", "protocol": 1, "name": "e", "writeToken": token })
}

fn view_hello() -> Value {
    json!({ "t": "hello", "protocol": 1, "name": "v" })
}

fn abort() -> Value {
    json!({ "t": "abort" })
}

fn answer() -> Value {
    json!({ "t": "fleet-answer", "laneId": "l", "allow": true, "scope": "session" })
}

fn renumbered(wire: &[u8], peer: u32) -> Vec<u8> {
    let (_, sealed) = unpack_envelope(wire).expect("envelope");
    pack_envelope(peer, sealed)
}

#[test]
fn a_message_counts_once_however_many_came_after_it() {
    let r = rig();
    r.from(1, &edit_hello());
    r.pump();
    let mut sent = Vec::new();
    for _ in 0..2_000 {
        r.clock.advance(1_000);
        sent.push(r.from(1, &answer()));
        r.socket.pump();
    }
    assert_eq!(r.app.answers.get(), 2_000);
    r.reconnect();
    r.from(7, &edit_hello());
    for wire in &sent {
        r.clock.advance(1_000);
        r.ws().emit_binary(renumbered(wire, 7));
        r.socket.pump();
    }
    assert!(r.may_edit(7));
    assert_eq!(r.app.answers.get(), 2_000);
}

#[test]
fn edit_guests_get_in_and_stop_a_turn_while_viewers_send_at_their_limit() {
    let r = rig();
    r.from(50, &edit_hello());
    r.pump();
    for round in 0..60 {
        r.clock.advance(1_000);
        for viewer in 1..=15 {
            for _ in 0..5 {
                r.from(viewer, &abort());
            }
        }
        let newcomer = 200 + round;
        r.from(newcomer, &edit_hello());
        r.from(50, &abort());
        r.pump();
        assert!(r.may_edit(newcomer), "round {round}");
        r.left(newcomer);
    }
    assert_eq!(r.app.stops.get(), 60);
}

#[test]
fn edit_guests_get_in_and_stop_a_turn_while_others_keep_reconnecting() {
    let r = rig();
    r.from(50, &edit_hello());
    r.pump();
    let mut number = 1_000;
    for round in 0..60 {
        r.clock.advance(1_000);
        for _ in 0..25 {
            number += 1;
            for _ in 0..20 {
                r.from(number, &abort());
            }
            r.left(number);
        }
        let newcomer = 200 + round;
        r.from(newcomer, &edit_hello());
        r.from(50, &abort());
        r.pump();
        assert!(r.may_edit(newcomer), "round {round}");
        r.left(newcomer);
    }
    assert_eq!(r.app.stops.get(), 60);
}

#[test]
fn free_first_frames_are_500_at_once_and_500_a_second() {
    let r = rig();
    // Spends the shared limit, so only a free frame gets through.
    let hello = r.from(1, &edit_hello());
    for _ in 0..500 {
        r.ws().emit_binary(hello.clone());
    }
    r.pump();
    let mut number = 1;
    let mut join = |count: usize| {
        let before = r.ws().binaries.borrow().len();
        for _ in 0..count {
            number += 1;
            r.from(number, &view_hello());
            r.left(number);
            r.socket.pump();
        }
        let ws = r.ws();
        let sent = ws.binaries.borrow();
        let welcomes = sent.iter().skip(before);
        welcomes
            .filter(|w| unseal(&r.key, w).kind() == "welcome")
            .count()
    };
    assert_eq!(join(510), 499, "and the edit guest's own");
    r.clock.advance(10);
    // One of the shared 100 a second came back too, which does not pay for a hello.
    assert_eq!(join(10), 5);
}

#[test]
fn a_number_has_exactly_the_rights_its_hellos_prove() {
    fn orders(steps: &mut Vec<u8>, from: usize, all: &mut Vec<Vec<u8>>) {
        if from == steps.len() {
            all.push(steps.clone());
        }
        for i in from..steps.len() {
            steps.swap(from, i);
            orders(steps, from + 1, all);
            steps.swap(from, i);
        }
    }
    let mut all = Vec::new();
    orders(&mut vec![0, 1, 2, 2, 3, 4], 0, &mut all);
    for order in all {
        let r = rig();
        let (mut may_write, mut want) = (false, 0);
        for step in &order {
            match step {
                // Each hello says anew what the number may do.
                0 => {
                    r.from(1, &view_hello());
                    may_write = false;
                }
                1 => {
                    r.from(1, &edit_hello());
                    may_write = true;
                }
                2 => {
                    r.from(1, &answer());
                    want += usize::from(may_write);
                }
                3 => {
                    r.reconnect();
                    may_write = false;
                }
                _ => {
                    r.left(1);
                    may_write = false;
                }
            }
            r.pump();
        }
        assert_eq!(r.app.answers.get(), want, "{order:?}");
    }
}

/// Both ends of a share over an in-memory relay that keeps the room.
struct Pair {
    relay: MemoryRelay,
    ends: [CollabSocket; 2],
    clock: ManualClock,
    app: Rc<App>,
    host: CollabHost,
    guest: CollabGuest,
}

fn pair() -> Pair {
    let relay = MemoryRelay::new();
    let (share, key) = share_key();
    let clock = ManualClock::new();
    let mut opts =
        CollabSocketOptions::new(host_url("wss://r.test", "x").0, share, relay.factory());
    opts.clock = Some(clock.clock());
    let host_socket = CollabSocket::new(opts);
    let mut opts = CollabSocketOptions::new(url(), key, relay.factory());
    opts.clock = Some(clock.clock());
    let guest_socket = CollabSocket::new(opts);
    let app = Rc::new(App::default());
    let host = CollabHost::new(host_socket.clone(), host_opts(&app));
    let guest = CollabGuest::new(guest_socket.clone(), guest_opts(), Rc::new(Quiet));
    host.start();
    guest.start();
    let pair = Pair {
        relay,
        ends: [host_socket, guest_socket],
        clock,
        app,
        host,
        guest,
    };
    pair.settle();
    pair
}

impl Pair {
    fn settle(&self) {
        for _ in 0..10 {
            for end in &self.ends {
                end.pump();
            }
        }
    }
    fn redial(&self) {
        for end in &self.ends {
            end.pump();
            end.reconnect_now();
        }
        self.settle();
    }
}

#[test]
fn every_prompt_arrives_over_reconnects_of_either_end_or_both() {
    let p = pair();
    for round in 0..12 {
        if round % 3 != 0 {
            p.relay.cut_guests();
        }
        if round % 3 != 1 {
            p.relay.cut_host();
        }
        p.redial();
        assert!(p.guest.send_prompt("go", &[], None, None));
        p.settle();
        assert_eq!(p.app.prompts.get(), round + 1);
    }
    assert_eq!(p.host.participant_count(), 1);
}

#[test]
fn a_prompt_sent_before_the_guest_heard_of_the_hosts_reconnect_arrives_once() {
    let p = pair();
    p.relay.cut_host();
    p.ends[0].pump();
    p.ends[0].reconnect_now();
    // On its way before the `rejoin`.
    assert!(p.guest.send_prompt("go", &[], None, None));
    p.settle();
    p.clock.advance(20_000);
    p.settle();
    assert_eq!(p.app.prompts.get(), 1);
    assert_eq!(p.guest.view().note, None);
}
