// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/collab/fanout_host.test.ts` (5 tests): mock guest links, no network. The fan-out
//! never looks inside a frame, so a frame here is a string.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use lucid_relay_client::fanout_host::{FanoutHostTransport, GuestLink, RelayControlMessage};
use lucid_relay_client::signaling::{IceCandidate, SignalMessage};

type Sink = Rc<dyn Fn(String, u32)>;

#[derive(Default)]
struct Pipe {
    sent: RefCell<Vec<String>>,
    signals: RefCell<Vec<SignalMessage>>,
    relayed: RefCell<Vec<String>>,
    connected: Cell<bool>,
    closed: Cell<bool>,
    sink: RefCell<Option<Sink>>,
}

impl Pipe {
    /// A guest frame arriving on this pipe (P2P or relay).
    fn emit(&self, frame: &str, from: u32) {
        let sink = self.sink.borrow().clone().expect("sink registered");
        sink(frame.to_owned(), from);
    }
}

struct Link(Rc<Pipe>);

impl GuestLink<String> for Link {
    fn set_on_frame(&self, sink: Box<dyn Fn(String, u32)>) {
        *self.0.sink.borrow_mut() = Some(Rc::from(sink));
    }
    fn connect(&self) {
        self.0.connected.set(true);
    }
    fn send(&self, frame: &String) {
        self.0.sent.borrow_mut().push(frame.clone());
    }
    fn close(&self) {
        self.0.closed.set(true);
    }
    fn deliver_relay(&self, frame: String, from_peer: u32) {
        self.0.relayed.borrow_mut().push(frame.clone());
        if frame == "echo" {
            self.0.emit("echoed", from_peer);
        }
    }
    fn deliver_signal(&self, msg: SignalMessage) {
        self.0.signals.borrow_mut().push(msg);
    }
}

type Pipes = Rc<RefCell<HashMap<u32, Rc<Pipe>>>>;

fn fanout() -> (Rc<FanoutHostTransport<String, Link>>, Pipes) {
    let pipes = Pipes::default();
    let made = Rc::clone(&pipes);
    let fan = FanoutHostTransport::new(move |peer| {
        let pipe = Rc::new(Pipe::default());
        made.borrow_mut().insert(peer, Rc::clone(&pipe));
        Link(pipe)
    });
    (Rc::new(fan), pipes)
}

fn pipe(pipes: &Pipes, peer: u32) -> Rc<Pipe> {
    Rc::clone(&pipes.borrow()[&peer])
}

fn join(peer: u32) -> RelayControlMessage {
    RelayControlMessage::PeerJoined { peer }
}

fn ice(candidate: &str) -> SignalMessage {
    SignalMessage::Ice(IceCandidate {
        candidate: candidate.into(),
        ..IceCandidate::default()
    })
}

#[test]
fn ts_fanout_host_broadcasts_to_every_guest_and_unicasts_to_one() {
    let (fan, pipes) = fanout();
    fan.on_relay_control(join(3));
    fan.on_relay_control(join(4));
    assert_eq!(fan.guest_count(), 2);
    assert!(pipe(&pipes, 3).connected.get());
    fan.send(&"broadcast".into(), 0);
    assert_eq!(*pipe(&pipes, 3).sent.borrow(), ["broadcast"]);
    assert_eq!(*pipe(&pipes, 4).sent.borrow(), ["broadcast"]);
    fan.send(&"just-3".into(), 3);
    assert_eq!(*pipe(&pipes, 3).sent.borrow(), ["broadcast", "just-3"]);
    assert_eq!(*pipe(&pipes, 4).sent.borrow(), ["broadcast"]);
}

type Got = Rc<RefCell<Vec<(String, u32)>>>;

fn record(fan: &FanoutHostTransport<String, Link>) -> Got {
    let got = Got::default();
    let into = Rc::clone(&got);
    fan.set_on_frame(move |frame, from| into.borrow_mut().push((frame, from)));
    got
}

#[test]
fn ts_fanout_host_tags_guest_frames_with_the_pipes_peer_id() {
    let (fan, pipes) = fanout();
    let got = record(&fan);
    fan.on_relay_control(join(7));
    pipe(&pipes, 7).emit("hello", 0);
    pipe(&pipes, 7).emit("hello", 7);
    assert_eq!(*got.borrow(), [("hello".into(), 7), ("hello".into(), 7)]);
}

#[test]
fn ts_fanout_host_routes_signal_and_fallback_frames_creating_the_pipe() {
    let (fan, pipes) = fanout();
    fan.on_relay_signal(ice("x"), 9);
    assert_eq!(fan.guest_count(), 1);
    assert_eq!(pipe(&pipes, 9).signals.borrow().len(), 1);
    fan.on_relay_session("hello".into(), 9);
    assert_eq!(*pipe(&pipes, 9).relayed.borrow(), ["hello"]);
    fan.on_relay_signal(ice("y"), 0);
    fan.on_relay_session("hello".into(), 0);
    assert_eq!(fan.guest_count(), 1);
}

#[test]
fn ts_fanout_host_tears_a_pipe_down_on_peer_left_and_forwards_it() {
    let (fan, pipes) = fanout();
    let control = Rc::new(RefCell::new(Vec::new()));
    let into = Rc::clone(&control);
    fan.set_on_control(move |m| into.borrow_mut().push(m));
    fan.on_relay_control(join(5));
    fan.on_relay_control(RelayControlMessage::PeerLeft { peer: 5 });
    assert!(pipe(&pipes, 5).closed.get());
    assert_eq!(fan.guest_count(), 0);
    assert_eq!(
        *control.borrow(),
        [RelayControlMessage::PeerLeft { peer: 5 }]
    );
}

#[test]
fn ts_fanout_host_close_tears_down_every_pipe_and_is_inert_afterward() {
    let (fan, pipes) = fanout();
    let got = record(&fan);
    let closes = Rc::new(RefCell::new(Vec::new()));
    let into = Rc::clone(&closes);
    fan.set_on_close(move |reason, again| into.borrow_mut().push((reason.to_owned(), again)));
    fan.on_relay_control(join(1));
    fan.on_relay_control(join(2));
    fan.close();
    fan.close();
    assert!(pipe(&pipes, 1).closed.get());
    assert!(pipe(&pipes, 2).closed.get());
    assert_eq!(fan.guest_count(), 0);
    assert_eq!(*closes.borrow(), [("closed".into(), false)]);
    fan.send(&"late".into(), 0);
    fan.send(&"late".into(), 1);
    fan.on_relay_session("hello".into(), 1);
    fan.on_relay_signal(ice("x"), 1);
    fan.on_relay_control(join(6));
    pipe(&pipes, 1).emit("late", 0);
    assert!(pipe(&pipes, 1).sent.borrow().is_empty());
    assert!(got.borrow().is_empty());
    assert_eq!(fan.guest_count(), 0);
}

// Not in the TS file: the host answers a frame from inside its handler, as CollabHost does on `hello`.
#[test]
fn a_frame_handler_may_send_and_close_reentrantly() {
    let (fan, pipes) = fanout();
    let weak = Rc::downgrade(&fan);
    fan.set_on_frame(move |_, from| {
        let fan = weak.upgrade().expect("alive");
        fan.send(&"welcome".into(), from);
        fan.send(&"state".into(), 0);
        fan.close();
    });
    fan.on_relay_session("echo".into(), 4);
    assert_eq!(*pipe(&pipes, 4).sent.borrow(), ["welcome", "state"]);
    assert!(pipe(&pipes, 4).closed.get());
    assert_eq!(fan.guest_count(), 0);
}
