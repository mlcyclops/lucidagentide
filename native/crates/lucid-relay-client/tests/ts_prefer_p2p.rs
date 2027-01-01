// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/collab/prefer_p2p.test.ts` (5 tests): a hand-driven P2P double, no relay.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use lucid_relay_client::frames::{Frame, HostFrame};
use lucid_relay_client::prefer_p2p::{Mode, P2PInner, PreferP2PTransport};
use serde_json::json;

type OpenSink = Rc<dyn Fn()>;
type FrameSink = Rc<dyn Fn(Frame, u32)>;
type CloseSink = Rc<dyn Fn(&str, bool)>;

#[derive(Default)]
struct MockP2p {
    sent: RefCell<Vec<Frame>>,
    connected: Cell<bool>,
    closed: Cell<bool>,
    on_open: RefCell<Option<OpenSink>>,
    on_frame: RefCell<Option<FrameSink>>,
    on_close: RefCell<Option<CloseSink>>,
}

impl MockP2p {
    fn open(&self) {
        let sink = self.on_open.borrow().clone().expect("onOpen wired");
        sink();
    }
    fn deliver(&self, frame: Frame) {
        let sink = self.on_frame.borrow().clone().expect("onFrame wired");
        sink(frame, 0);
    }
    fn drop_channel(&self) {
        let sink = self.on_close.borrow().clone().expect("onClose wired");
        sink("gone", false);
    }
}

struct Inner(Rc<MockP2p>);

impl P2PInner for Inner {
    fn set_on_open(&self, sink: Box<dyn Fn()>) {
        *self.0.on_open.borrow_mut() = Some(Rc::from(sink));
    }
    fn set_on_frame(&self, sink: Box<dyn Fn(Frame, u32)>) {
        *self.0.on_frame.borrow_mut() = Some(Rc::from(sink));
    }
    fn set_on_close(&self, sink: Box<dyn Fn(&str, bool)>) {
        *self.0.on_close.borrow_mut() = Some(Rc::from(sink));
    }
    fn connect(&self) {
        self.0.connected.set(true);
    }
    fn send(&self, frame: &Frame, _target_peer: u32) {
        self.0.sent.borrow_mut().push(frame.clone());
    }
    fn close(&self) {
        self.0.closed.set(true);
    }
}

fn frame(text: &str) -> Frame {
    Frame::Host(HostFrame::Event {
        event: json!({ "type": "token", "text": text }),
        lane: None,
        seq: None,
    })
}

type Relayed = Rc<RefCell<Vec<(Frame, u32)>>>;

fn rig(
    peer: u32,
) -> (
    PreferP2PTransport,
    Rc<MockP2p>,
    Relayed,
    Rc<RefCell<Vec<Mode>>>,
) {
    let p2p = Rc::new(MockP2p::default());
    let relayed: Relayed = Rc::default();
    let modes: Rc<RefCell<Vec<Mode>>> = Rc::default();
    let (r, m) = (Rc::clone(&relayed), Rc::clone(&modes));
    let t = PreferP2PTransport::new(Rc::new(Inner(Rc::clone(&p2p))), peer, move |f, p| {
        r.borrow_mut().push((f.clone(), p));
    });
    t.set_on_mode(move |mode| m.borrow_mut().push(mode));
    (t, p2p, relayed, modes)
}

#[test]
fn starts_on_the_relay_and_fires_on_open_without_waiting_for_webrtc() {
    let (t, p2p, relayed, _) = rig(7);
    let opened = Rc::new(Cell::new(false));
    let o = Rc::clone(&opened);
    t.set_on_open(move || o.set(true));

    t.connect();
    assert!(p2p.connected.get());
    assert_eq!(t.mode(), Mode::Relay);
    assert!(!opened.get());
    t.pump();
    assert!(opened.get());

    t.send(&frame("a"), 0);
    assert_eq!(*relayed.borrow(), vec![(frame("a"), 7)]);
    assert!(p2p.sent.borrow().is_empty());
}

#[test]
fn upgrades_to_p2p_when_the_data_channel_opens_then_sends_peer_to_peer() {
    let (t, p2p, relayed, modes) = rig(3);
    t.connect();
    t.pump();

    t.send(&frame("relay-1"), 0);
    p2p.open();
    assert_eq!(t.mode(), Mode::P2p);
    assert_eq!(*modes.borrow(), vec![Mode::P2p]);
    t.send(&frame("p2p-1"), 0);

    assert_eq!(*relayed.borrow(), vec![(frame("relay-1"), 3)]);
    assert_eq!(*p2p.sent.borrow(), vec![frame("p2p-1")]);
}

#[test]
fn delivers_inbound_frames_from_both_the_relay_and_the_p2p_channel_tagged_with_the_peer() {
    let (t, p2p, _, _) = rig(9);
    let got: Rc<RefCell<Vec<(Frame, u32)>>> = Rc::default();
    let g = Rc::clone(&got);
    t.set_on_frame(move |f, from| g.borrow_mut().push((f, from)));
    t.connect();
    t.pump();

    t.relay_deliver(frame("via-relay"), 9);
    p2p.open();
    p2p.deliver(frame("via-p2p"));
    assert_eq!(
        *got.borrow(),
        vec![(frame("via-relay"), 9), (frame("via-p2p"), 9)]
    );
}

#[test]
fn downgrades_back_to_the_relay_if_the_data_channel_drops_mid_session() {
    let (t, p2p, relayed, modes) = rig(1);
    t.connect();
    t.pump();
    p2p.open();
    t.send(&frame("p2p"), 0);
    p2p.drop_channel();
    assert_eq!(t.mode(), Mode::Relay);
    assert_eq!(*modes.borrow(), vec![Mode::P2p, Mode::Relay]);
    t.send(&frame("relay-again"), 0);
    assert_eq!(*p2p.sent.borrow(), vec![frame("p2p")]);
    assert_eq!(*relayed.borrow(), vec![(frame("relay-again"), 1)]);
}

#[test]
fn is_inert_after_close_no_sends_no_deliveries_closes_the_p2p_side() {
    let (t, p2p, relayed, _) = rig(2);
    let got: Rc<RefCell<Vec<Frame>>> = Rc::default();
    let reason: Rc<RefCell<String>> = Rc::default();
    let (g, r) = (Rc::clone(&got), Rc::clone(&reason));
    t.set_on_frame(move |f, _| g.borrow_mut().push(f));
    t.set_on_close(move |why, _| *r.borrow_mut() = why.to_owned());
    t.connect();
    t.pump();

    t.close();
    assert!(p2p.closed.get());
    assert_eq!(*reason.borrow(), "closed");
    t.send(&frame("late"), 0);
    t.relay_deliver(frame("late-in"), 2);
    assert!(relayed.borrow().is_empty());
    assert!(got.borrow().is_empty());
}
