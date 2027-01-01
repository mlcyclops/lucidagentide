// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What a share does when its relay connection drops, a room goes away or a relay sends without end.

#[expect(
    dead_code,
    reason = "ts_relay_client uses the rest of the socket double"
)]
mod common;
#[expect(dead_code, reason = "ts_relay_client changes the policy")]
mod hosting;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use base64::Engine as _;
use common::{ManualClock, MockWs, Sockets, envelope, factory, share_key, unseal};
use hosting::host_url;
use lucid_relay_client::crypto::{RoomKey, unpack_envelope};
use lucid_relay_client::frames::{Access, Frame, GuestFrame, Participant, SessionHeader};
use lucid_relay_client::guest::{CollabGuest, GuestHooks, GuestStartOpts};
use lucid_relay_client::host::{CollabHost, GuestPrompt, HostHooks, HostStartOpts};
use lucid_relay_client::relay_client::{
    CollabSocket, CollabSocketOptions, FLOOD_MESSAGES, FLOOD_REASON, FLOOD_SECONDS, HOST_RETURN_MS,
    MAX_EVENTS_PER_PUMP,
};
use lucid_relay_client::relay_policy::{RelayPolicy, RelayUrl};
use serde_json::{Value, json};

const TOKEN: [u8; 16] = [9; 16];

fn token() -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(TOKEN)
}

#[derive(Default)]
struct Seen {
    prompts: RefCell<Vec<String>>,
    redials: Cell<usize>,
    watching_only: Cell<usize>,
    ended: RefCell<Option<String>>,
}

impl HostHooks for Seen {
    fn guest_prompt(&self, prompt: GuestPrompt, _: &Participant) {
        self.prompts.borrow_mut().push(prompt.text);
    }
}

impl GuestHooks for Seen {
    fn reconnecting(&self, _: &str) {
        self.redials.set(self.redials.get() + 1);
    }
    fn watching_only(&self, _: &str) {
        self.watching_only.set(self.watching_only.get() + 1);
    }
    fn end(&self, reason: &str) {
        *self.ended.borrow_mut() = Some(reason.to_owned());
    }
}

/// One end of a share over sockets the test drives.
struct Wire {
    socket: CollabSocket,
    sockets: Sockets,
    key: RoomKey,
    clock: ManualClock,
    seen: Rc<Seen>,
}

impl Wire {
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
    /// The connection closes with `code`, and the next one is dialed.
    fn redial(&self, code: u16) {
        self.ws().emit_close(code, "");
        self.pump();
        self.socket.reconnect_now();
        self.pump();
    }
    fn text(&self, text: &str) {
        self.ws().emit_text(text);
        self.pump();
    }
    fn frame(&self, peer: u32, frame: &Value) {
        let frame = Frame::from_json(frame).expect("a known frame");
        self.ws().emit_binary(envelope(&self.key, peer, &frame));
        self.pump();
    }
    /// What the connection of now has sent.
    fn sent(&self) -> Vec<(Frame, u32)> {
        let all = self.ws().binaries.borrow().clone();
        all.iter()
            .map(|wire| {
                (
                    unseal(&self.key, wire),
                    unpack_envelope(wire).expect("envelope").0,
                )
            })
            .collect()
    }
}

fn options<K>(opts: &mut CollabSocketOptions<K>, clock: &ManualClock) {
    opts.clock = Some(clock.clock());
    // No wait before a retry, and no keepalives of its own.
    opts.jitter = Some(Box::new(|| -1.5));
    opts.keepalive_ms = Some(0);
    opts.max_connection_ms = Some(0);
}

fn host() -> (Wire, CollabHost) {
    let (share, key) = share_key();
    let sockets = Sockets::default();
    let clock = ManualClock::new();
    let mut opts =
        CollabSocketOptions::new(host_url("wss://r.test", "x").0, share, factory(&sockets));
    options(&mut opts, &clock);
    let socket = CollabSocket::new(opts);
    let seen = Rc::new(Seen::default());
    let mut share = HostStartOpts::new(SessionHeader {
        session_id: "s".into(),
        title: "t".into(),
        model: "m".into(),
        host_name: "h".into(),
        started_at: 0.0,
    });
    share.write_token = Some(TOKEN.to_vec());
    share.allow_guest_write = true;
    let hooks: Rc<dyn HostHooks> = Rc::<Seen>::clone(&seen);
    share.hooks = hooks;
    let host = CollabHost::new(socket.clone(), share);
    host.start();
    let wire = Wire {
        socket,
        sockets,
        key,
        clock,
        seen,
    };
    wire.open();
    (wire, host)
}

fn guest() -> (Wire, CollabGuest) {
    let (_, key) = share_key();
    let sockets = Sockets::default();
    let clock = ManualClock::new();
    let url = RelayUrl::authorize("wss://r.test/r/x", &RelayPolicy::Open).expect("open");
    let mut opts = CollabSocketOptions::new(url, key.clone(), factory(&sockets));
    options(&mut opts, &clock);
    let socket = CollabSocket::new(opts);
    let seen = Rc::new(Seen::default());
    let join = GuestStartOpts {
        name: "g".into(),
        write_token: Some(TOKEN.to_vec()),
    };
    let guest = CollabGuest::new(socket.clone(), join, Rc::<Seen>::clone(&seen));
    guest.start();
    let wire = Wire {
        socket,
        sockets,
        key,
        clock,
        seen,
    };
    wire.open();
    (wire, guest)
}

fn welcome() -> Value {
    json!({
        "t": "welcome", "protocol": 1, "readOnly": false, "transcript": [], "participants": [],
        "header": { "sessionId": "s", "title": "t", "model": "m", "hostName": "h", "startedAt": 0 },
    })
}

fn hello_token(wire: &Wire) -> Vec<bool> {
    wire.sent()
        .into_iter()
        .filter_map(|(frame, _)| match frame {
            Frame::Guest(GuestFrame::Hello { write_token, .. }) => Some(write_token.is_some()),
            _ => None,
        })
        .collect()
}

fn rights(host: &CollabHost) -> Vec<(u32, Access)> {
    host.participants()
        .iter()
        .filter(|p| p.peer_id != 0)
        .map(|p| (p.peer_id, p.access))
        .collect()
}

/// Loud seconds in a row, each with more messages than a share needs.
fn flood(wire: &Wire, seconds: u32) {
    for _ in 0..seconds {
        let ws = wire.ws();
        for _ in 0..=FLOOD_MESSAGES {
            ws.emit_text(r#"{"t":"pong"}"#);
        }
        for _ in 0..=FLOOD_MESSAGES / MAX_EVENTS_PER_PUMP {
            wire.socket.pump();
        }
        wire.clock.advance(1_000);
    }
    wire.socket.pump();
}

#[test]
fn a_relay_that_sends_far_too_much_for_long_ends_the_connection() {
    let (wire, _host) = host();
    flood(&wire, FLOOD_SECONDS - 1);
    // A quiet second starts the count anew.
    wire.clock.advance(1_000);
    wire.pump();
    wire.clock.advance(1_000);
    flood(&wire, FLOOD_SECONDS - 1);
    assert!(!wire.socket.is_closed());
    let reason = Rc::new(RefCell::new(String::new()));
    let heard = Rc::clone(&reason);
    wire.socket.set_on_close(Box::new(move |why: &str, _| {
        *heard.borrow_mut() = why.to_owned();
    }));
    flood(&wire, 2);
    assert!(wire.socket.is_closed());
    assert_eq!(*reason.borrow(), FLOOD_REASON);
}

#[test]
fn a_guest_kept_over_the_hosts_reconnect_keeps_its_place_and_right_without_a_new_hello() {
    let (wire, host) = host();
    wire.text(r#"{"t":"peer-joined","peer":1}"#);
    wire.frame(
        1,
        &json!({ "t": "hello", "protocol": 1, "name": "e", "writeToken": token() }),
    );
    wire.text(r#"{"t":"peer-joined","peer":2}"#);
    wire.frame(2, &json!({ "t": "hello", "protocol": 1, "name": "v" }));
    wire.frame(2, &json!({ "t": "watch", "target": "l" }));
    wire.redial(1006);
    wire.open();
    // The relay names the guests it kept, then answers the ping sent when the socket opened.
    wire.text(r#"{"t":"peer-joined","peer":1}"#);
    wire.text(r#"{"t":"peer-joined","peer":2}"#);
    wire.text(r#"{"t":"pong"}"#);
    assert_eq!(rights(&host), [(1, Access::Edit), (2, Access::View)]);
    assert_eq!(host.watched_lanes(), ["l"]);
    wire.frame(1, &json!({ "t": "prompt", "text": "go" }));
    assert_eq!(*wire.seen.prompts.borrow(), ["go"]);
}

#[test]
fn a_guest_the_relay_does_not_name_again_is_gone_and_its_number_proves_nothing_later() {
    let (wire, host) = host();
    wire.text(r#"{"t":"peer-joined","peer":1}"#);
    wire.frame(
        1,
        &json!({ "t": "hello", "protocol": 1, "name": "e", "writeToken": token() }),
    );
    // A new room: the relay names nobody before it answers the ping.
    wire.redial(1006);
    wire.open();
    wire.text(r#"{"t":"pong"}"#);
    wire.text(r#"{"t":"peer-joined","peer":1}"#);
    assert_eq!(rights(&host), []);
    wire.frame(1, &json!({ "t": "prompt", "text": "go" }));
    assert!(wire.seen.prompts.borrow().is_empty());
}

#[test]
fn each_hello_says_anew_what_a_guest_may_do() {
    let (wire, host) = host();
    wire.text(r#"{"t":"peer-joined","peer":1}"#);
    wire.frame(
        1,
        &json!({ "t": "hello", "protocol": 1, "name": "e", "writeToken": token() }),
    );
    assert_eq!(rights(&host), [(1, Access::Edit)]);
    wire.frame(1, &json!({ "t": "hello", "protocol": 1, "name": "e" }));
    assert_eq!(rights(&host), [(1, Access::View)]);
}

#[test]
fn a_join_says_its_write_token_no_more_once_the_room_was_lost() {
    let (wire, guest) = guest();
    assert_eq!(hello_token(&wire), [true]);
    wire.frame(0, &welcome());
    wire.redial(4001);
    assert_eq!(wire.seen.redials.get(), 1);
    wire.open();
    assert_eq!(hello_token(&wire), [false]);
    // The window hears of it with the welcome.
    wire.frame(0, &welcome());
    assert_eq!(wire.seen.watching_only.get(), 1);
    // A host heard again does not bring the token back.
    wire.redial(1006);
    wire.open();
    assert_eq!(hello_token(&wire), [false]);
    drop(guest);
}

#[test]
fn a_dropped_connection_keeps_the_token() {
    let (wire, _guest) = guest();
    wire.frame(0, &welcome());
    wire.redial(1006);
    wire.open();
    assert_eq!(hello_token(&wire), [true]);
    assert_eq!(wire.seen.watching_only.get(), 0);
}

#[test]
fn the_wait_for_a_host_to_return_holds_over_every_dial() {
    let (wire, _guest) = guest();
    wire.frame(0, &welcome());
    wire.redial(4001);
    for _ in 0..8 {
        // Each dial opens before the relay says that there is no room.
        wire.clock.advance(HOST_RETURN_MS / 4);
        if wire.socket.is_closed() {
            break;
        }
        wire.open();
        wire.redial(4004);
    }
    assert!(wire.socket.is_closed());
    assert_eq!(wire.seen.ended.borrow().as_deref(), Some("no such room"));
}
