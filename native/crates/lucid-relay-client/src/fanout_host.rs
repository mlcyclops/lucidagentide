// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/collab/fanout_host.ts` (P-COLLAB.16, ADR-0201): one host fanned out to a pipe per guest.
//! A broadcast (target 0) reaches every pipe, a unicast only its peer's.
//!
//! The fan-out never reads a frame, and `collab/frames.ts` is not ported, so the frame type is a parameter.
//! Every method takes `&self` and holds no borrow while it calls out, so a handler may call back in (the
//! host answers `hello` from inside its frame handler).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::signaling::SignalMessage;

/// The relay's peer join and leave control frames (`RelayControlMessage` of `pi-wire`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "the control frames the relay sends a client"
)]
pub enum RelayControlMessage {
    /// A guest joined the room.
    PeerJoined {
        /// Its peer id.
        peer: u32,
    },
    /// A guest left.
    PeerLeft {
        /// Its peer id.
        peer: u32,
    },
    /// The room is gone (guests only; the fan-out ignores it).
    RoomClosed,
}

/// One guest's pipe: its transport, plus the two ways the relay feeds it.
pub trait GuestLink<F> {
    /// Register where frames arriving on this pipe go, with the sender's peer id (0 when unknown).
    fn set_on_frame(&self, sink: Box<dyn Fn(F, u32)>);
    /// Start the pipe (the host is the offerer).
    fn connect(&self);
    /// Send a frame to this guest.
    fn send(&self, frame: &F);
    /// Tear the pipe down.
    fn close(&self);
    /// A session frame that arrived over the relay fallback.
    fn deliver_relay(&self, frame: F, from_peer: u32);
    /// A WebRTC signal that arrived over the relay.
    fn deliver_signal(&self, msg: SignalMessage);
}

type FrameSink<F> = Rc<dyn Fn(F, u32)>;
type ControlSink = Rc<dyn Fn(RelayControlMessage)>;
type CloseSink = Rc<dyn Fn(&str, bool)>;

/// What a pipe's frame sink needs; it holds this weakly, so a pipe never keeps the fan-out alive.
struct Inbound<F> {
    closed: Cell<bool>,
    on_frame: RefCell<Option<FrameSink<F>>>,
}

/// The fan-out. Guests are created on first sight and torn down on `PeerLeft`.
pub struct FanoutHostTransport<F, L> {
    make_guest: Box<dyn Fn(u32) -> L>,
    /// In join order, which is broadcast order.
    guests: RefCell<Vec<(u32, Rc<L>)>>,
    inbound: Rc<Inbound<F>>,
    on_control: RefCell<Option<ControlSink>>,
    on_close: RefCell<Option<CloseSink>>,
}

impl<F, L> std::fmt::Debug for FanoutHostTransport<F, L> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FanoutHostTransport")
            .field("guests", &self.guests.borrow().len())
            .field("closed", &self.inbound.closed.get())
            .finish_non_exhaustive()
    }
}

impl<F: 'static, L: GuestLink<F>> FanoutHostTransport<F, L> {
    /// A fan-out that builds each guest's pipe with `make_guest`.
    pub fn new(make_guest: impl Fn(u32) -> L + 'static) -> Self {
        Self {
            make_guest: Box::new(make_guest),
            guests: RefCell::new(Vec::new()),
            inbound: Rc::new(Inbound {
                closed: Cell::new(false),
                on_frame: RefCell::new(None),
            }),
            on_control: RefCell::new(None),
            on_close: RefCell::new(None),
        }
    }

    /// Where guest frames go, tagged with the guest's peer id.
    pub fn set_on_frame(&self, handler: impl Fn(F, u32) + 'static) {
        *self.inbound.on_frame.borrow_mut() = Some(Rc::new(handler));
    }

    /// Where `PeerLeft` goes after its pipe is torn down.
    pub fn set_on_control(&self, handler: impl Fn(RelayControlMessage) + 'static) {
        *self.on_control.borrow_mut() = Some(Rc::new(handler));
    }

    /// Called once by [`close`](Self::close) with the reason and whether a reconnect follows.
    pub fn set_on_close(&self, handler: impl Fn(&str, bool) + 'static) {
        *self.on_close.borrow_mut() = Some(Rc::new(handler));
    }

    /// How many pipes are up.
    #[must_use]
    pub fn guest_count(&self) -> usize {
        self.guests.borrow().len()
    }

    /// Send to `target_peer`, or to every guest for 0. Nothing is sent after [`close`](Self::close).
    pub fn send(&self, frame: &F, target_peer: u32) {
        if self.inbound.closed.get() {
            return;
        }
        if target_peer != 0 {
            self.ensure(target_peer).send(frame);
            return;
        }
        let all: Vec<Rc<L>> = self
            .guests
            .borrow()
            .iter()
            .map(|(_, g)| Rc::clone(g))
            .collect();
        for guest in all {
            if self.inbound.closed.get() {
                break;
            }
            guest.send(frame);
        }
    }

    /// Tear every pipe down.
    pub fn close(&self) {
        if self.inbound.closed.replace(true) {
            return;
        }
        for (_, guest) in self.guests.take() {
            guest.close();
        }
        let handler = self.on_close.borrow().clone();
        if let Some(handler) = handler {
            handler("closed", false);
        }
    }

    /// A relay control frame: a join prepares the pipe, a leave tears it down and is passed on.
    pub fn on_relay_control(&self, msg: RelayControlMessage) {
        if self.inbound.closed.get() {
            return;
        }
        match msg {
            RelayControlMessage::PeerJoined { peer } => {
                self.ensure(peer);
            }
            RelayControlMessage::PeerLeft { peer } => {
                if let Some(guest) = self.find(peer) {
                    guest.close();
                    self.guests.borrow_mut().retain(|(p, _)| *p != peer);
                }
                let handler = self.on_control.borrow().clone();
                if let Some(handler) = handler {
                    handler(msg);
                }
            }
            RelayControlMessage::RoomClosed => {}
        }
    }

    /// A session frame that came over the relay from a guest.
    pub fn on_relay_session(&self, frame: F, from_peer: u32) {
        if !self.inbound.closed.get() && from_peer != 0 {
            self.ensure(from_peer).deliver_relay(frame, from_peer);
        }
    }

    /// A WebRTC signal that came over the relay from a guest.
    pub fn on_relay_signal(&self, msg: SignalMessage, from_peer: u32) {
        if !self.inbound.closed.get() && from_peer != 0 {
            self.ensure(from_peer).deliver_signal(msg);
        }
    }

    fn find(&self, peer: u32) -> Option<Rc<L>> {
        self.guests
            .borrow()
            .iter()
            .find(|(p, _)| *p == peer)
            .map(|(_, g)| Rc::clone(g))
    }

    fn ensure(&self, peer: u32) -> Rc<L> {
        if let Some(guest) = self.find(peer) {
            return guest;
        }
        let guest = Rc::new((self.make_guest)(peer));
        let inbound = Rc::downgrade(&self.inbound);
        guest.set_on_frame(Box::new(move |frame, from| {
            let Some(inbound) = inbound.upgrade().filter(|i| !i.closed.get()) else {
                return;
            };
            let handler = inbound.on_frame.borrow().clone();
            if let Some(handler) = handler {
                handler(frame, if from == 0 { peer } else { from });
            }
        }));
        self.guests.borrow_mut().push((peer, Rc::clone(&guest)));
        guest.connect();
        guest
    }
}
