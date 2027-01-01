// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/collab/prefer_p2p.ts`: a transport that carries a peer's frames over a direct data channel
//! while it is up, and over the relay otherwise. It starts on the relay and each frame goes out once, on the path
//! current at that moment.

use std::cell::{Cell, OnceCell, RefCell};
use std::rc::{Rc, Weak};

use crate::frames::Frame;
use crate::support::{CloseHandler, FrameHandler, OpenHandler};

/// The slice of a P2P transport this wrapper drives. The WebRTC data channel itself lives behind it.
pub trait P2PInner {
    /// Sets the handler for the channel opening.
    fn set_on_open(&self, sink: OpenHandler);
    /// Sets the handler for inbound frames.
    fn set_on_frame(&self, sink: FrameHandler);
    /// Sets the handler for the channel closing (reason, will reconnect).
    fn set_on_close(&self, sink: CloseHandler);
    /// Starts the negotiation.
    fn connect(&self);
    /// Sends one frame.
    fn send(&self, frame: &Frame, target_peer: u32);
    /// Tears the channel down.
    fn close(&self);
}

/// The path frames take right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS union")]
pub enum Mode {
    /// Through the relay.
    Relay,
    /// Over the direct channel.
    P2p,
}

type Slot<T> = RefCell<Option<Rc<T>>>;
type RelaySend = Box<dyn Fn(&Frame, u32)>;

struct Inner {
    p2p: RefCell<Rc<dyn P2PInner>>,
    /// Which channel is current; a replaced one's callbacks are ignored.
    generation: Cell<u32>,
    target_peer: u32,
    relay_send: RelaySend,
    room_lost: OnceCell<Box<dyn Fn() -> bool>>,
    mode: Cell<Mode>,
    closed: Cell<bool>,
    open_due: Cell<bool>,
    on_open: Slot<OpenHandler>,
    on_frame: Slot<FrameHandler>,
    on_close: Slot<CloseHandler>,
    on_mode: Slot<dyn Fn(Mode)>,
}

impl Inner {
    fn switch(&self, mode: Mode) {
        if self.closed.get() || self.mode.get() == mode {
            return;
        }
        self.mode.set(mode);
        let handler = self.on_mode.borrow().clone();
        if let Some(handler) = handler {
            handler(mode);
        }
    }

    fn deliver(&self, frame: Frame, from_peer: u32) {
        if self.closed.get() {
            return;
        }
        let handler = self.on_frame.borrow().clone();
        if let Some(handler) = handler {
            handler(frame, from_peer);
        }
    }
}

/// The relay-first transport. A handle: clones share one transport.
#[derive(Clone)]
pub struct PreferP2PTransport {
    inner: Rc<Inner>,
}

impl std::fmt::Debug for PreferP2PTransport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreferP2PTransport")
            .field("target_peer", &self.inner.target_peer)
            .field("mode", &self.inner.mode.get())
            .field("closed", &self.inner.closed.get())
            .finish_non_exhaustive()
    }
}

impl PreferP2PTransport {
    /// A transport to `target_peer` (0 is the host): `p2p` is the direct channel, `relay_send` the fallback.
    pub fn new(
        p2p: Rc<dyn P2PInner>,
        target_peer: u32,
        relay_send: impl Fn(&Frame, u32) + 'static,
    ) -> Self {
        Self {
            inner: Rc::new(Inner {
                p2p: RefCell::new(p2p),
                generation: Cell::new(0),
                target_peer,
                relay_send: Box::new(relay_send),
                room_lost: OnceCell::new(),
                mode: Cell::new(Mode::Relay),
                closed: Cell::new(false),
                open_due: Cell::new(false),
                on_open: RefCell::new(None),
                on_frame: RefCell::new(None),
                on_close: RefCell::new(None),
                on_mode: RefCell::new(None),
            }),
        }
    }

    /// How the transport learns what [`Self::room_lost`] answers.
    pub(crate) fn set_room_lost(&self, ask: impl Fn() -> bool + 'static) {
        let _ = self.inner.room_lost.set(Box::new(ask));
    }

    /// Whether the relay connection says that the room was lost.
    pub(crate) fn room_lost(&self) -> bool {
        self.inner.room_lost.get().is_some_and(|ask| ask())
    }

    /// Sets the handler fired once the transport is usable.
    pub fn set_on_open(&self, handler: impl Fn() + 'static) {
        *self.inner.on_open.borrow_mut() = Some(Rc::new(Box::new(handler)));
    }

    /// Sets the handler for inbound frames from either path.
    pub fn set_on_frame(&self, handler: impl Fn(Frame, u32) + 'static) {
        *self.inner.on_frame.borrow_mut() = Some(Rc::new(Box::new(handler)));
    }

    /// Sets the close handler.
    pub fn set_on_close(&self, handler: impl Fn(&str, bool) + 'static) {
        *self.inner.on_close.borrow_mut() = Some(Rc::new(Box::new(handler)));
    }

    /// Sets the observer of path changes.
    pub fn set_on_mode(&self, handler: impl Fn(Mode) + 'static) {
        *self.inner.on_mode.borrow_mut() = Some(Rc::new(handler));
    }

    /// The path frames take right now.
    #[must_use]
    pub fn mode(&self) -> Mode {
        self.inner.mode.get()
    }

    /// Starts the direct negotiation. The relay is usable at once: the open handler fires on the next
    /// [`PreferP2PTransport::pump`].
    pub fn connect(&self) {
        if self.inner.closed.get() {
            return;
        }
        self.wire();
        self.inner.open_due.set(true);
    }

    /// Swaps in a new channel after the relay gave this side a new identity (no TS counterpart): the old one
    /// is closed, frames go by relay, and the open handler runs at once, ahead of anything the relay socket
    /// still holds.
    pub fn replace_channel(&self, p2p: Rc<dyn P2PInner>) {
        if self.inner.closed.get() {
            return;
        }
        self.inner
            .generation
            .set(self.inner.generation.get().wrapping_add(1));
        self.inner.mode.set(Mode::Relay);
        let old = self.inner.p2p.replace(p2p);
        old.close();
        self.wire();
        self.inner.open_due.set(true);
        self.pump();
    }

    fn channel(&self) -> Rc<dyn P2PInner> {
        Rc::clone(&self.inner.p2p.borrow())
    }

    fn wire(&self) {
        let weak = Rc::downgrade(&self.inner);
        let generation = self.inner.generation.get();
        let current = move |weak: &Weak<Inner>| {
            weak.upgrade()
                .filter(|inner| inner.generation.get() == generation)
        };
        let p2p = self.channel();
        let w = Weak::clone(&weak);
        p2p.set_on_open(Box::new(move || {
            if let Some(inner) = current(&w) {
                inner.switch(Mode::P2p);
            }
        }));
        let w = Weak::clone(&weak);
        p2p.set_on_frame(Box::new(move |frame, _| {
            if let Some(inner) = current(&w) {
                let peer = inner.target_peer;
                inner.deliver(frame, peer);
            }
        }));
        p2p.set_on_close(Box::new(move |_, _| {
            if let Some(inner) = current(&weak) {
                inner.switch(Mode::Relay);
            }
        }));
        p2p.connect();
    }

    /// Fires the pending open notification (the TS microtask queued by `connect`).
    pub fn pump(&self) {
        if !self.inner.open_due.replace(false) || self.inner.closed.get() {
            return;
        }
        let handler = self.inner.on_open.borrow().clone();
        if let Some(handler) = handler {
            handler();
        }
    }

    /// Sends a frame to this transport's peer over the current path; the given target is not used.
    pub fn send(&self, frame: &Frame, _target_peer: u32) {
        if self.inner.closed.get() {
            return;
        }
        match self.inner.mode.get() {
            Mode::P2p => self.channel().send(frame, self.inner.target_peer),
            Mode::Relay => (self.inner.relay_send)(frame, self.inner.target_peer),
        }
    }

    /// A session frame for this peer arrived over the relay socket.
    pub fn relay_deliver(&self, frame: Frame, from_peer: u32) {
        self.inner.deliver(frame, from_peer);
    }

    /// Closes both sides. Idempotent.
    pub fn close(&self) {
        if self.inner.closed.replace(true) {
            return;
        }
        self.channel().close();
        let handler = self.inner.on_close.borrow().clone();
        if let Some(handler) = handler {
            handler("closed", false);
        }
    }
}
