// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `desktop/collab/webrtc_coordinator.ts` has no test file. Here both ends run in one process over the
//! in-memory relay: the session over the relay, the upgrade to a direct channel through the signaling route,
//! the ends of a share, and the demux bounds.

#![expect(
    clippy::fn_params_excessive_bools,
    reason = "one session script, run on either path"
)]
#![expect(
    clippy::missing_assert_message,
    reason = "the session script is a test body in a helper"
)]

#[expect(
    dead_code,
    reason = "ts_relay_client uses the rest of the socket double"
)]
mod common;
#[expect(dead_code, reason = "ts_relay_client changes the policy")]
mod hosting;
#[expect(dead_code, reason = "other tests cut connections")]
mod memory_relay;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

use common::{ManualClock, Sockets, envelope, factory, new_key, share_key};
use hosting::host_url;
use lucid_relay_client::crypto::{RoomKey, ShareKey};
use lucid_relay_client::frames::{Frame, GuestFrame, HostFrame, Participant, SessionHeader};
use lucid_relay_client::guest::{CollabGuest, GuestHooks, GuestPhase, GuestStartOpts};
use lucid_relay_client::host::{CollabHost, GuestPrompt, HostHooks, HostStartOpts, MAX_GUESTS};
use lucid_relay_client::prefer_p2p::{Mode, P2PInner};
use lucid_relay_client::relay_client::{CollabSocket, CollabSocketOptions, Role, WebSocketFactory};
use lucid_relay_client::relay_policy::{RelayPolicy, RelayUrl};
use lucid_relay_client::signaling::{SdpDescription, SignalMessage, SignalingChannel};
use lucid_relay_client::support::{CloseHandler, FrameHandler, OpenHandler};
use lucid_relay_client::webrtc_coordinator::{
    PeerFactory, PeerSetup, WebRtcPeer, webrtc_guest_coordinator, webrtc_host_coordinator,
};
use memory_relay::MemoryRelay;
use serde_json::{Value, json};

#[derive(Default)]
struct App {
    prompts: RefCell<Vec<String>>,
    events: RefCell<Vec<Value>>,
    ends: RefCell<Vec<String>>,
}

impl HostHooks for App {
    fn guest_prompt(&self, prompt: GuestPrompt, guest: &Participant) {
        self.prompts
            .borrow_mut()
            .push(format!("{}: {}", guest.name, prompt.text));
    }
}

impl GuestHooks for App {
    fn event(&self, event: &Value, _: Option<u64>) {
        self.events.borrow_mut().push(event.clone());
    }
    fn end(&self, reason: &str) {
        self.ends.borrow_mut().push(reason.to_owned());
    }
}

const TOKEN: [u8; 16] = [9; 16];

fn host_opts(app: &Rc<App>) -> HostStartOpts {
    let mut opts = HostStartOpts::new(SessionHeader {
        session_id: "s".into(),
        title: "t".into(),
        model: "m".into(),
        host_name: "alice".into(),
        started_at: 1.0,
    });
    opts.write_token = Some(TOKEN.to_vec());
    opts.allow_guest_write = true;
    let hooks: Rc<dyn HostHooks> = Rc::<App>::clone(app);
    opts.hooks = hooks;
    opts
}

fn guest_opts() -> GuestStartOpts {
    GuestStartOpts {
        name: "bob".into(),
        write_token: Some(TOKEN.to_vec()),
    }
}

fn hooks(app: &Rc<App>) -> Rc<dyn GuestHooks> {
    Rc::<App>::clone(app)
}

fn host_socket(key: ShareKey, factory: WebSocketFactory) -> CollabSocketOptions<ShareKey> {
    CollabSocketOptions::new(host_url("wss://relay.test", "room").0, key, factory)
}

fn socket_opts(key: RoomKey, factory: WebSocketFactory) -> CollabSocketOptions {
    let url = RelayUrl::authorize("wss://relay.test/r/room", &RelayPolicy::Open).expect("open");
    CollabSocketOptions::new(url, key, factory)
}

// --- a data channel double ---

/// Frames in flight between two fake peers, by channel name.
#[derive(Default)]
struct Net {
    inboxes: RefCell<HashMap<String, VecDeque<Frame>>>,
    /// Whether an offer is answered; off, the channel never opens.
    up: Cell<bool>,
    direct: Cell<usize>,
}

struct Peer {
    role: Role,
    id: u32,
    net: Rc<Net>,
    signaling: RefCell<lucid_relay_client::signaling::RelaySignaling>,
    inbound_signals: Rc<RefCell<VecDeque<SignalMessage>>>,
    signals_taken: Cell<usize>,
    channel: RefCell<Option<String>>,
    on_open: RefCell<Option<Rc<OpenHandler>>>,
    on_frame: RefCell<Option<Rc<FrameHandler>>>,
    on_close: RefCell<Option<Rc<CloseHandler>>>,
}

impl Peer {
    fn offer(&self, kind: &str, sdp: &str) {
        self.signaling
            .borrow_mut()
            .send(SignalMessage::Sdp(SdpDescription {
                kind: kind.into(),
                sdp: sdp.into(),
            }));
    }
    fn open(&self, channel: String) {
        *self.channel.borrow_mut() = Some(channel);
        let sink = self.on_open.borrow().clone().expect("wired");
        sink();
    }
    /// The inbox `owner` reads on this channel.
    fn inbox(&self, owner: Role) -> Option<String> {
        let channel = self.channel.borrow().clone()?;
        Some(format!("{channel}/{owner:?}"))
    }
    fn other(&self) -> Role {
        if self.role == Role::Host {
            Role::Guest
        } else {
            Role::Host
        }
    }
}

impl P2PInner for Peer {
    fn set_on_open(&self, sink: OpenHandler) {
        *self.on_open.borrow_mut() = Some(Rc::new(sink));
    }
    fn set_on_frame(&self, sink: FrameHandler) {
        *self.on_frame.borrow_mut() = Some(Rc::new(sink));
    }
    fn set_on_close(&self, sink: CloseHandler) {
        *self.on_close.borrow_mut() = Some(Rc::new(sink));
    }
    fn connect(&self) {
        let queue = Rc::clone(&self.inbound_signals);
        self.signaling
            .borrow_mut()
            .on_message(Box::new(move |m| queue.borrow_mut().push_back(m)));
        if self.role == Role::Host {
            self.offer("offer", &format!("chan-{}", self.id));
        }
    }
    fn send(&self, frame: &Frame, _: u32) {
        self.net.direct.set(self.net.direct.get() + 1);
        let theirs = self.inbox(self.other()).expect("open");
        self.net
            .inboxes
            .borrow_mut()
            .entry(theirs)
            .or_default()
            .push_back(frame.clone());
    }
    fn close(&self) {
        self.signaling.borrow_mut().close();
    }
}

impl WebRtcPeer for Peer {
    fn deliver_signal(&self, msg: SignalMessage) {
        self.signals_taken.set(self.signals_taken.get() + 1);
        self.signaling.borrow_mut().deliver(msg);
    }
    fn pump(&self) {
        loop {
            let next = self.inbound_signals.borrow_mut().pop_front();
            let Some(SignalMessage::Sdp(d)) = next else {
                break;
            };
            if d.kind == "offer" && self.net.up.get() {
                self.offer("answer", &d.sdp);
                self.open(d.sdp);
            } else if d.kind == "answer" {
                self.open(d.sdp);
            }
        }
        while let Some(mine) = self.inbox(self.role) {
            let next = self
                .net
                .inboxes
                .borrow_mut()
                .get_mut(&mine)
                .and_then(VecDeque::pop_front);
            let Some(frame) = next else { break };
            let sink = self.on_frame.borrow().clone().expect("wired");
            sink(frame, 0);
        }
    }
}

type Peers = Rc<RefCell<Vec<Rc<Peer>>>>;

fn peer_factory(net: &Rc<Net>, peers: &Peers) -> PeerFactory {
    let (net, peers) = (Rc::clone(net), Rc::clone(peers));
    Rc::new(move |setup: PeerSetup| {
        let peer = Rc::new(Peer {
            role: setup.role,
            id: setup.peer,
            net: Rc::clone(&net),
            signaling: RefCell::new(setup.signaling),
            inbound_signals: Rc::default(),
            signals_taken: Cell::new(0),
            channel: RefCell::new(None),
            on_open: RefCell::new(None),
            on_frame: RefCell::new(None),
            on_close: RefCell::new(None),
        });
        peers.borrow_mut().push(Rc::clone(&peer));
        let peer: Rc<dyn WebRtcPeer> = peer;
        peer
    })
}

fn settle(pumps: &[&dyn Fn()]) {
    for _ in 0..12 {
        for pump in pumps {
            pump();
        }
    }
}

fn token_event(text: &str) -> Value {
    json!({ "type": "token", "text": text })
}

/// A full session: join, host event, guest prompt, on whatever path `up` allows.
fn session(up: bool) {
    let relay = MemoryRelay::new();
    let (share, key) = share_key();
    let net = Rc::new(Net::default());
    net.up.set(up);
    let peers: Peers = Rc::default();
    let (host_app, guest_app) = (Rc::new(App::default()), Rc::new(App::default()));

    let host = webrtc_host_coordinator(
        host_socket(share, relay.factory()),
        peer_factory(&net, &peers),
        host_opts(&host_app),
    );
    let guest = webrtc_guest_coordinator(
        socket_opts(key, relay.factory()),
        &peer_factory(&net, &peers),
        guest_opts(),
        hooks(&guest_app),
    );
    let pumps: [&dyn Fn(); 2] = [&|| host.pump(), &|| guest.pump()];
    settle(&pumps);
    assert_eq!(guest.guest.view().phase, GuestPhase::Live);
    assert!(!guest.guest.read_only());
    assert_eq!(host.host.participant_count(), 1);
    let mode = if up { Mode::P2p } else { Mode::Relay };
    assert_eq!(guest.transport.mode(), mode);

    host.host.push_event(&token_event("from host"), None);
    assert!(guest.guest.send_prompt("from guest", &[], None, None));
    settle(&pumps);
    assert_eq!(*guest_app.events.borrow(), [token_event("from host")]);
    assert_eq!(*host_app.prompts.borrow(), ["bob: from guest"]);
    assert_eq!(net.direct.get() > 0, up, "direct frames");

    // The bye and the relay's room-closed travel on different paths; let the bye land first.
    host.host.stop("closed");
    settle(&pumps);
    host.close();
    settle(&pumps);
    assert_eq!(*guest_app.ends.borrow(), ["closed"]);
    guest.close();
}

#[test]
fn a_session_runs_over_the_relay_while_no_data_channel_opens() {
    session(false);
}

#[test]
fn a_session_upgrades_to_the_data_channel_signaled_over_the_relay() {
    session(true);
}

#[test]
fn both_ends_run_over_the_relay_socket_alone() {
    let relay = MemoryRelay::new();
    let (share, key) = share_key();
    let (host_app, guest_app) = (Rc::new(App::default()), Rc::new(App::default()));
    let host_socket = CollabSocket::new(host_socket(share, relay.factory()));
    let guest_socket = CollabSocket::new(socket_opts(key, relay.factory()));
    let host = CollabHost::new(host_socket.clone(), host_opts(&host_app));
    let guest = CollabGuest::new(guest_socket.clone(), guest_opts(), hooks(&guest_app));
    host.start();
    host.push_user_turn("before the join", None);
    host_socket.pump();
    guest.start();
    let pumps: [&dyn Fn(); 2] = [&|| host_socket.pump(), &|| guest_socket.pump()];
    settle(&pumps);
    assert_eq!(guest.view().transcript[0].text, "before the join");
    assert_eq!(guest.since(), 1);
    assert!(guest.send_prompt("go", &[], None, None));
    host.push_event(&json!({ "type": "done", "text": "went" }), None);
    settle(&pumps);
    assert_eq!(*host_app.prompts.borrow(), ["bob: go"]);
    assert_eq!(guest.view().transcript.last().expect("turn").text, "went");
    assert_eq!(guest.since(), 2);
    guest.leave("done");
    settle(&pumps);
    assert_eq!(host.participant_count(), 0, "peer-left reached the host");
}

#[test]
fn a_second_host_is_refused_by_the_relay_and_stops() {
    let relay = MemoryRelay::new();
    let net = Rc::new(Net::default());
    let peers: Peers = Rc::default();
    let app = Rc::new(App::default());
    let make = || {
        webrtc_host_coordinator(
            host_socket(share_key().0, relay.factory()),
            peer_factory(&net, &peers),
            host_opts(&app),
        )
    };
    let first = make();
    let second = make();
    settle(&[&|| first.pump(), &|| second.pump()]);
    assert!(second.socket.is_closed());
    assert!(!first.socket.is_closed());
    second.host.push_user_turn("after", None);
    assert!(format!("{:?}", second.host).contains("stopped: true"));
}

#[test]
fn the_demux_bounds_pipes_and_signals() {
    let (share, key) = share_key();
    let sockets: Sockets = Rc::default();
    let net = Rc::new(Net::default());
    let peers: Peers = Rc::default();
    let app = Rc::new(App::default());
    let clock = ManualClock::new();
    let mut opts = host_socket(share, factory(&sockets));
    opts.clock = Some(clock.clock());
    let host = webrtc_host_coordinator(opts, peer_factory(&net, &peers), host_opts(&app));
    let ws = Rc::clone(&sockets.borrow()[0]);
    ws.open();
    let abort = Frame::Guest(GuestFrame::Abort);
    for peer in 1..=u32::try_from(MAX_GUESTS).expect("small") + 20 {
        ws.emit_binary(envelope(&key, peer, &abort));
        ws.emit_text(&format!(r#"{{"t":"peer-joined","peer":{peer}}}"#));
    }
    settle(&[&|| host.pump()]);
    assert_eq!(host.fanout.guest_count(), MAX_GUESTS);
    for _ in 0..500 {
        ws.emit_binary(envelope(&key, 1, &Frame::Signal(SignalMessage::Bye)));
    }
    settle(&[&|| host.pump()]);
    let taken = peers.borrow()[0].signals_taken.get();
    assert_eq!(taken, 20, "the number's burst: its first frame was free");
    ws.emit_text(r#"{"t":"peer-left","peer":1}"#);
    ws.emit_binary(envelope(&key, 500, &abort));
    settle(&[&|| host.pump()]);
    assert_eq!(
        host.fanout.guest_count(),
        MAX_GUESTS,
        "a freed place is reused"
    );
}

/// Sends `frame` to the coordinator's socket as relay peer `peer`.
fn from_peer(ws: &common::MockWs, key: &RoomKey, peer: u32, frame: &Frame) {
    ws.emit_binary(envelope(key, peer, frame));
}

fn hello(protocol: u32) -> Frame {
    Frame::from_json(
        &json!({ "t": "hello", "protocol": protocol, "name": "editor",
                              "writeToken": "CQkJCQkJCQkJCQkJCQkJCQ" }),
    )
    .expect("hello")
}

fn prompt(text: &str) -> Frame {
    Frame::from_json(&json!({ "t": "prompt", "text": text })).expect("prompt")
}

#[test]
fn a_relay_reconnect_gives_every_guest_a_new_pipe_and_empties_the_roster() {
    let (share, key) = share_key();
    let sockets: Sockets = Rc::default();
    let net = Rc::new(Net::default());
    let peers: Peers = Rc::default();
    let app = Rc::new(App::default());
    let mut opts = host_socket(share, factory(&sockets));
    opts.jitter = Some(Box::new(|| -1.5));
    opts.auth_token = Some(Box::new(|| Some("id-token".to_owned())));
    let host = webrtc_host_coordinator(opts, peer_factory(&net, &peers), host_opts(&app));
    let first = Rc::clone(&sockets.borrow()[0]);
    first.open();
    first.emit_text(r#"{"t":"auth-ok"}"#);
    from_peer(&first, &key, 1, &hello(1));
    settle(&[&|| host.pump()]);
    assert_eq!(host.host.participant_count(), 1);
    assert_eq!(peers.borrow().len(), 1);

    first.emit_close(1006, "");
    settle(&[&|| host.pump()]);
    let second = Rc::clone(&sockets.borrow()[1]);
    second.open();
    // Both relays list the room's guests before `auth-ok`.
    second.emit_text(r#"{"t":"peer-joined","peer":1}"#);
    second.emit_text(r#"{"t":"auth-ok"}"#);
    settle(&[&|| host.pump()]);
    assert_eq!(host.host.participant_count(), 0);
    assert_eq!(host.fanout.guest_count(), 1);
    assert_eq!(
        peers.borrow().len(),
        2,
        "a new channel for the listed guest"
    );
    from_peer(&second, &key, 1, &prompt("as before"));
    settle(&[&|| host.pump()]);
    assert!(app.prompts.borrow().is_empty());
}

#[test]
fn both_ends_get_back_together_after_the_host_has_a_new_relay_connection() {
    let relay = MemoryRelay::new();
    let (share, key) = share_key();
    let net = Rc::new(Net::default());
    net.up.set(true);
    let peers: Peers = Rc::default();
    let (host_app, guest_app) = (Rc::new(App::default()), Rc::new(App::default()));
    let host = webrtc_host_coordinator(
        host_socket(share, relay.factory()),
        peer_factory(&net, &peers),
        host_opts(&host_app),
    );
    let guest = webrtc_guest_coordinator(
        socket_opts(key, relay.factory()),
        &peer_factory(&net, &peers),
        guest_opts(),
        hooks(&guest_app),
    );
    let pumps: [&dyn Fn(); 2] = [&|| host.pump(), &|| guest.pump()];
    settle(&pumps);
    assert_eq!(guest.transport.mode(), Mode::P2p);
    // What the open handler does, on a relay that keeps the room.
    host.fanout.reconcile(&[]);
    host.socket.send(&Frame::Host(HostFrame::Rejoin), 0);
    guest.pump();
    assert_eq!(
        guest.transport.mode(),
        Mode::Relay,
        "the old channel is gone"
    );
    settle(&pumps);
    assert_eq!(host.host.participant_count(), 1);
    assert_eq!(guest.transport.mode(), Mode::P2p, "and a new one is up");
    assert!(guest.guest.send_prompt("again", &[], None, None));
    settle(&pumps);
    assert_eq!(*host_app.prompts.borrow(), ["bob: again"]);
}

#[test]
fn a_guest_says_hello_again_on_a_new_channel_after_its_relay_socket_is_replaced() {
    let key = new_key();
    let sockets: Sockets = Rc::default();
    let net = Rc::new(Net::default());
    let peers: Peers = Rc::default();
    let app = Rc::new(App::default());
    let mut opts = socket_opts(key.clone(), factory(&sockets));
    opts.jitter = Some(Box::new(|| -1.5));
    let guest =
        webrtc_guest_coordinator(opts, &peer_factory(&net, &peers), guest_opts(), hooks(&app));
    let first = Rc::clone(&sockets.borrow()[0]);
    first.open();
    settle(&[&|| guest.pump()]);
    assert_eq!(
        first.binaries.borrow().len(),
        1,
        "one hello on the first connect"
    );
    assert_eq!(peers.borrow().len(), 1);

    first.emit_close(1006, "");
    settle(&[&|| guest.pump()]);
    let second = Rc::clone(&sockets.borrow()[1]);
    guest.socket.send(&prompt("held"), 0);
    second.open();
    settle(&[&|| guest.pump()]);
    assert_eq!(peers.borrow().len(), 2);
    let sent: Vec<&str> = second
        .binaries
        .borrow()
        .iter()
        .map(|b| common::unseal(&key, b).kind())
        .collect();
    assert_eq!(
        sent,
        ["hello", "prompt"],
        "the hello goes ahead of what was held"
    );
    assert_eq!(peers.borrow()[1].signals_taken.get(), 0);
    from_peer(&second, &key, 0, &Frame::Signal(SignalMessage::Bye));
    settle(&[&|| guest.pump()]);
    assert_eq!(
        peers.borrow()[1].signals_taken.get(),
        1,
        "signals reach the new channel"
    );
}

#[test]
fn a_guest_says_hello_again_over_the_relay_when_the_data_channel_drops() {
    let relay = MemoryRelay::new();
    let (share, key) = share_key();
    let net = Rc::new(Net::default());
    net.up.set(true);
    let peers: Peers = Rc::default();
    let (host_app, guest_app) = (Rc::new(App::default()), Rc::new(App::default()));
    let host = webrtc_host_coordinator(
        host_socket(share, relay.factory()),
        peer_factory(&net, &peers),
        host_opts(&host_app),
    );
    let guest = webrtc_guest_coordinator(
        socket_opts(key, relay.factory()),
        &peer_factory(&net, &peers),
        guest_opts(),
        hooks(&guest_app),
    );
    let pumps: [&dyn Fn(); 2] = [&|| host.pump(), &|| guest.pump()];
    settle(&pumps);
    assert_eq!(guest.transport.mode(), Mode::P2p);
    // The host forgets the guest, as after its own reconnect.
    host.fanout.reconcile(&[]);
    assert_eq!(host.host.participant_count(), 0);
    let mine = peers
        .borrow()
        .iter()
        .rfind(|p| p.role == Role::Guest)
        .cloned();
    let mine = mine.expect("the guest's channel");
    let down = mine.on_close.borrow().clone().expect("wired");
    down("gone", false);
    settle(&pumps);
    assert_eq!(host.host.participant_count(), 1);
}

#[test]
fn dropping_a_coordinator_frees_the_apps_side() {
    let relay = MemoryRelay::new();
    let (share, key) = share_key();
    let net = Rc::new(Net::default());
    let peers: Peers = Rc::default();
    let (host_app, guest_app) = (Rc::new(App::default()), Rc::new(App::default()));
    {
        let host = webrtc_host_coordinator(
            host_socket(share, relay.factory()),
            peer_factory(&net, &peers),
            host_opts(&host_app),
        );
        let guest = webrtc_guest_coordinator(
            socket_opts(key, relay.factory()),
            &peer_factory(&net, &peers),
            guest_opts(),
            hooks(&guest_app),
        );
        settle(&[&|| host.pump(), &|| guest.pump()]);
    }
    assert_eq!(Rc::strong_count(&host_app), 1, "host side");
    assert_eq!(Rc::strong_count(&guest_app), 1, "guest side");
}
