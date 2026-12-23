// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/collab/webrtc_coordinator.ts`: the wiring of a peer-to-peer share. One relay socket
//! carries the signaling, the relay control messages and the fallback session frames; each peer gets a
//! [`PreferP2PTransport`] that moves to the data channel when it opens. The data channel (the TS
//! `WebRtcTransport`) is the caller's [`WebRtcPeer`]; no WebRTC library is linked here.
//!
//! The host's demux takes traffic from [`MAX_GUESTS`] peers at once and a bounded rate of signals from each.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use crate::crypto::RoomKey;
use crate::fanout_host::{FanoutHostTransport, GuestLink, RelayControlMessage};
use crate::frames::Frame;
use crate::guest::{CollabGuest, GuestHooks, GuestStartOpts};
use crate::host::{CollabHost, HostStartOpts, MAX_GUESTS};
use crate::prefer_p2p::{Mode, P2PInner, PreferP2PTransport};
use crate::relay_client::{CollabSocket, CollabSocketOptions, Role, WeakCollabSocket};
use crate::signaling::{RelaySignaling, SignalMessage};
use crate::support::{Bucket, Clock, Take, system_clock};

/// The host on the relay is always peer 0.
const HOST_PEER: u32 = 0;
const SIGNAL_BURST: f64 = 100.0;
const SIGNALS_PER_SECOND: f64 = 20.0;

/// A direct data channel to one peer. Its frames are to be sealed with the room key and every inbound message
/// bounded as [`crate::relay_client::MAX_ENVELOPE_BYTES`] bounds the relay's.
pub trait WebRtcPeer: P2PInner {
    /// SDP or ICE from the other side. It arrives unordered with respect to [`P2PInner::connect`].
    fn deliver_signal(&self, msg: SignalMessage);
    /// Delivers what the channel has received.
    fn pump(&self) {}
}

/// What a data channel is made from.
#[derive(Debug)]
#[expect(clippy::exhaustive_structs, reason = "the TS constructor options")]
pub struct PeerSetup {
    /// The host offers, the guest answers.
    pub role: Role,
    /// The relay peer id at the other end (0: the host).
    pub peer: u32,
    /// The room key.
    pub key: RoomKey,
    /// Carries this peer's SDP and ICE over the relay.
    pub signaling: RelaySignaling,
}

/// Makes a data channel. STUN and TURN settings are the factory's.
pub type PeerFactory = Rc<dyn Fn(PeerSetup) -> Rc<dyn WebRtcPeer>>;

fn signaling(socket: &CollabSocket, target: u32) -> RelaySignaling {
    let socket = socket.downgrade();
    RelaySignaling::new(
        Box::new(move |msg, peer| {
            if let Some(socket) = socket.upgrade() {
                socket.send(&Frame::Signal(msg.clone()), peer);
            }
        }),
        target,
    )
}

/// One guest's pipe on the host side.
struct Pipe {
    transport: PreferP2PTransport,
    peer: Rc<dyn WebRtcPeer>,
    signals: RefCell<Bucket>,
    clock: Clock,
}

/// The fan-out's handle on one guest's pipe.
pub struct PeerLink(Rc<Pipe>);

impl std::fmt::Debug for PeerLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("PeerLink").field(&self.0.transport).finish()
    }
}

impl GuestLink<Frame> for PeerLink {
    fn set_on_frame(&self, sink: Box<dyn Fn(Frame, u32)>) {
        self.0.transport.set_on_frame(sink);
    }
    fn connect(&self) {
        self.0.transport.connect();
    }
    fn send(&self, frame: &Frame) {
        self.0.transport.send(frame, 0);
    }
    fn close(&self) {
        self.0.transport.close();
    }
    fn deliver_relay(&self, frame: Frame, from_peer: u32) {
        self.0.transport.relay_deliver(frame, from_peer);
    }
    fn deliver_signal(&self, msg: SignalMessage) {
        let now = (self.0.clock)();
        if self.0.signals.borrow_mut().take(1.0, now) == Take::Granted {
            self.0.peer.deliver_signal(msg);
        }
    }
}

type Pipes = Rc<RefCell<Vec<(u32, Weak<Pipe>)>>>;

/// Whether traffic from `peer` may have a pipe.
fn has_room(pipes: &Pipes, peer: u32) -> bool {
    let mut pipes = pipes.borrow_mut();
    pipes.retain(|(_, pipe)| pipe.strong_count() > 0);
    pipes.len() < MAX_GUESTS || pipes.iter().any(|(p, _)| *p == peer)
}

/// The host side of a share.
pub struct WebRtcHostCoordinator {
    /// The share.
    pub host: CollabHost,
    /// The relay socket.
    pub socket: CollabSocket,
    /// The per-guest fan-out.
    pub fanout: Rc<FanoutHostTransport<Frame, PeerLink>>,
    pipes: Pipes,
    reconnects: Rc<Cell<u64>>,
}

impl std::fmt::Debug for WebRtcHostCoordinator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebRtcHostCoordinator")
            .field("host", &self.host)
            .field("socket", &self.socket)
            .finish_non_exhaustive()
    }
}

impl WebRtcHostCoordinator {
    /// Delivers what the relay and the data channels have received and fires due timers.
    pub fn pump(&self) {
        self.socket.pump();
        let pipes: Vec<Rc<Pipe>> = self
            .pipes
            .borrow()
            .iter()
            .filter_map(|(_, p)| p.upgrade())
            .collect();
        for pipe in pipes {
            pipe.transport.pump();
            pipe.peer.pump();
        }
    }

    /// How often the relay socket has reconnected so far: closes that will be retried, and opens after the first.
    #[must_use]
    pub fn reconnects(&self) -> u64 {
        self.reconnects.get()
    }

    /// Stops the share and closes the socket.
    pub fn close(&self) {
        self.host.stop("closed");
        self.socket.close();
    }
}

/// One `CollabHost` fanned out to a transport per guest, over a relay socket demuxed into signaling, control
/// and fallback frames.
#[must_use]
pub fn webrtc_host_coordinator(
    mut socket: CollabSocketOptions,
    peers: PeerFactory,
    host: HostStartOpts,
) -> WebRtcHostCoordinator {
    socket.role = Role::Host;
    let key = socket.key.clone();
    let clock = socket.clock.clone().unwrap_or_else(system_clock);
    let socket = CollabSocket::new(socket);
    let pipes = Pipes::default();

    let make = {
        let socket = socket.downgrade();
        let pipes = Rc::clone(&pipes);
        move |peer: u32| {
            // The socket owns the fan-out that calls this, so it is alive.
            let socket = socket.upgrade();
            let signaling = socket.as_ref().map_or_else(
                || RelaySignaling::new(Box::new(|_, _| {}), peer),
                |s| signaling(s, peer),
            );
            let channel = peers(PeerSetup {
                role: Role::Host,
                peer,
                key: key.clone(),
                signaling,
            });
            let relay = socket.map(|s| s.downgrade());
            let inner: Rc<dyn P2PInner> = Rc::<dyn WebRtcPeer>::clone(&channel);
            let transport = PreferP2PTransport::new(inner, peer, move |frame, target| {
                if let Some(socket) = relay.as_ref().and_then(WeakCollabSocket::upgrade) {
                    socket.send(frame, target);
                }
            });
            let pipe = Rc::new(Pipe {
                transport,
                peer: channel,
                signals: RefCell::new(Bucket::new(SIGNAL_BURST, SIGNALS_PER_SECOND, clock())),
                clock: Clock::clone(&clock),
            });
            pipes.borrow_mut().push((peer, Rc::downgrade(&pipe)));
            PeerLink(pipe)
        }
    };
    let fanout = Rc::new(FanoutHostTransport::new(make));
    let host = CollabHost::new(Rc::clone(&fanout), host);
    host.start();

    // Every (re)opened socket starts with new pipes; there is none to drop on the first.
    let reconnects = Rc::new(Cell::new(0));
    let (fan, count, opened) = (Rc::clone(&fanout), Rc::clone(&reconnects), Cell::new(false));
    socket.set_on_open(move || {
        if opened.replace(true) {
            count.set(count.get() + 1);
        }
        fan.reconcile(&[]);
    });
    let (fan, seen) = (Rc::clone(&fanout), Rc::clone(&pipes));
    socket.set_on_control(move |msg| {
        if let RelayControlMessage::PeerJoined { peer } = msg
            && !has_room(&seen, peer)
        {
            return;
        }
        fan.on_relay_control(msg);
    });
    let (fan, seen) = (Rc::clone(&fanout), Rc::clone(&pipes));
    socket.set_on_frame(move |frame, from| {
        if !has_room(&seen, from) {
            return;
        }
        match frame {
            Frame::Signal(msg) => fan.on_relay_signal(msg, from),
            frame => fan.on_relay_session(frame, from),
        }
    });
    let (share, count) = (host.clone(), Rc::clone(&reconnects));
    socket.set_on_close(move |reason, will_reconnect| {
        if will_reconnect {
            count.set(count.get() + 1);
        } else {
            share.stop(&format!("relay closed: {reason}"));
        }
    });
    socket.connect();

    WebRtcHostCoordinator {
        host,
        socket,
        fanout,
        pipes,
        reconnects,
    }
}

/// The guest side of a share.
pub struct WebRtcGuestCoordinator {
    /// The join.
    pub guest: CollabGuest,
    /// The relay socket.
    pub socket: CollabSocket,
    /// The transport to the host.
    pub transport: PreferP2PTransport,
    peer: Rc<RefCell<Rc<dyn WebRtcPeer>>>,
}

impl std::fmt::Debug for WebRtcGuestCoordinator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebRtcGuestCoordinator")
            .field("guest", &self.guest)
            .field("socket", &self.socket)
            .finish_non_exhaustive()
    }
}

impl WebRtcGuestCoordinator {
    /// Delivers what the relay and the data channel have received and fires due timers.
    pub fn pump(&self) {
        self.socket.pump();
        self.transport.pump();
        let peer = Rc::clone(&self.peer.borrow());
        peer.pump();
    }

    /// Leaves and closes the socket.
    pub fn close(&self) {
        self.guest.leave("closed");
        self.socket.close();
    }
}

/// One `CollabGuest` over a transport to the host.
#[must_use]
pub fn webrtc_guest_coordinator(
    mut socket: CollabSocketOptions,
    peers: &PeerFactory,
    guest: GuestStartOpts,
    hooks: Rc<dyn GuestHooks>,
) -> WebRtcGuestCoordinator {
    socket.role = Role::Guest;
    let key = socket.key.clone();
    let socket = CollabSocket::new(socket);

    let channel = {
        let (peers, socket) = (Rc::clone(peers), socket.downgrade());
        move || {
            // Only called while the socket lives: from here, or from its own open handler.
            let signaling = socket.upgrade().map_or_else(
                || RelaySignaling::new(Box::new(|_, _| {}), HOST_PEER),
                |s| signaling(&s, HOST_PEER),
            );
            peers(PeerSetup {
                role: Role::Guest,
                peer: HOST_PEER,
                key: key.clone(),
                signaling,
            })
        }
    };
    let first = channel();
    let relay = socket.downgrade();
    let inner: Rc<dyn P2PInner> = Rc::<dyn WebRtcPeer>::clone(&first);
    let transport = PreferP2PTransport::new(inner, HOST_PEER, move |frame, _| {
        if let Some(socket) = relay.upgrade() {
            socket.send(frame, HOST_PEER);
        }
    });
    let peer = Rc::new(RefCell::new(first));
    let guest = CollabGuest::new(transport.clone(), guest, hooks);
    guest.start();
    // When the channel drops, the host may have torn this peer's pipe down: say hello again over the relay.
    let hello = guest.hello_again();
    transport.set_on_mode(move |mode| {
        if mode == Mode::Relay {
            hello();
        }
    });

    // A replaced relay socket is a new peer to the relay: a new channel, and hello again (the original's guest
    // says it once).
    let (current, swap, opened) = (Rc::clone(&peer), transport.clone(), Cell::new(false));
    socket.set_on_open(move || {
        if !opened.replace(true) {
            return;
        }
        let next = channel();
        let inner: Rc<dyn P2PInner> = Rc::<dyn WebRtcPeer>::clone(&next);
        *current.borrow_mut() = next;
        swap.replace_channel(inner);
    });

    let (current, fallback) = (Rc::clone(&peer), transport.clone());
    socket.set_on_frame(move |frame, from| match frame {
        Frame::Signal(msg) => {
            let peer = Rc::clone(&current.borrow());
            peer.deliver_signal(msg);
        }
        frame => fallback.relay_deliver(frame, from),
    });
    // A closed room is a terminal socket close: the share ended.
    let join = guest.clone();
    socket.set_on_close(move |reason, will_reconnect| {
        if !will_reconnect {
            join.leave(&format!("relay closed: {reason}"));
        }
    });
    socket.connect();

    WebRtcGuestCoordinator {
        guest,
        socket,
        transport,
        peer,
    }
}
