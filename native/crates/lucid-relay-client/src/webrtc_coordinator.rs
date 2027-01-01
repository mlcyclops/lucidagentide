// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/collab/webrtc_coordinator.ts`: the wiring of a peer-to-peer share. One relay socket
//! carries the signaling, the relay control messages and the fallback session frames; each peer gets a
//! [`PreferP2PTransport`] that moves to the data channel when it opens. The data channel (the TS
//! `WebRtcTransport`) is the caller's [`WebRtcPeer`]; no WebRTC library is linked here.
//!
//! The host's demux takes traffic from [`MAX_GUESTS`] peers at once; both paths pass one [`Intake`].

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use crate::crypto::{RoomKey, ShareKey};
use crate::fanout_host::{FanoutHostTransport, GuestLink, RelayControlMessage};
use crate::frames::{Frame, HostFrame};
use crate::guest::{CollabGuest, GuestHooks, GuestStartOpts};
use crate::host::{CollabHost, HostStartOpts, HostTransport, MAX_GUESTS};
use crate::intake::{Intake, PeerSeal};
use crate::prefer_p2p::{Mode, P2PInner, PreferP2PTransport};
use crate::relay_client::{CollabSocket, CollabSocketOptions, Role, WeakCollabSocket};
use crate::signaling::{RelaySignaling, SignalMessage};
use crate::support::{ControlHandler, FrameHandler, OpenHandler};

/// The host on the relay is always peer 0.
const HOST_PEER: u32 = 0;

/// A direct data channel to one peer. Every message goes through [`PeerSetup::seal`], and no inbound one is
/// buffered past [`crate::relay_client::MAX_ENVELOPE_BYTES`].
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
    /// Seals and opens this channel's messages.
    pub seal: PeerSeal,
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
        self.0.peer.deliver_signal(msg);
    }
}

/// The fan-out as the host's transport. It has no connection of its own: the socket's open handler calls
/// [`FanoutHostTransport::reconcile`], which reports each dropped guest as gone.
struct FanoutTransport {
    fanout: Rc<FanoutHostTransport<Frame, PeerLink>>,
    intake: Intake,
}

impl HostTransport for FanoutTransport {
    fn intake(&self) -> Intake {
        self.intake.clone()
    }
    fn set_on_open(&self, _: OpenHandler) {}
    fn set_on_frame(&self, sink: FrameHandler) {
        self.fanout.set_on_frame(sink);
    }
    fn set_on_control(&self, sink: ControlHandler) {
        self.fanout.set_on_control(sink);
    }
    fn connect(&self) {}
    fn send(&self, frame: &Frame, target_peer: u32) {
        self.fanout.send(frame, target_peer);
    }
    fn close(&self) {
        self.fanout.close();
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

    /// How often the relay socket has reconnected so far: closes that will be retried, and opens after one of them or
    /// after the first.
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
    socket: CollabSocketOptions<ShareKey>,
    peers: PeerFactory,
    host: HostStartOpts,
) -> WebRtcHostCoordinator {
    let socket = CollabSocket::new(socket);
    let intake = socket.intake();
    let pipes = Pipes::default();

    let make = {
        let socket = socket.downgrade();
        let (pipes, intake) = (Rc::clone(&pipes), intake.clone());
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
                seal: PeerSeal::new(intake.clone(), peer),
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
            });
            pipes.borrow_mut().push((peer, Rc::downgrade(&pipe)));
            PeerLink(pipe)
        }
    };
    let fanout = Rc::new(FanoutHostTransport::new(make));
    let transport = FanoutTransport {
        fanout: Rc::clone(&fanout),
        intake,
    };
    let host = CollabHost::new(transport, host);
    host.start();

    // Every (re)opened socket starts with no pipe and no guest, and asks whoever is in the room to join again.
    let reconnects = Rc::new(Cell::new(0));
    let opened = Rc::new(Cell::new(false));
    let (count, before) = (Rc::clone(&reconnects), Rc::clone(&opened));
    let (fan, relay) = (Rc::clone(&fanout), socket.downgrade());
    socket.set_on_open(move || {
        if before.replace(true) {
            count.set(count.get() + 1);
        }
        fan.reconcile(&[]);
        if let Some(socket) = relay.upgrade() {
            socket.send(&Frame::Host(HostFrame::Rejoin), 0);
        }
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
            // The next open is a reconnect, also when the first dial never opened.
            opened.set(true);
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
    socket: CollabSocketOptions<RoomKey>,
    peers: &PeerFactory,
    guest: GuestStartOpts,
    hooks: Rc<dyn GuestHooks>,
) -> WebRtcGuestCoordinator {
    let socket = CollabSocket::new(socket);
    let intake = socket.intake();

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
                seal: PeerSeal::new(intake.clone(), HOST_PEER),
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
    let lost = socket.downgrade();
    transport.set_room_lost(move || lost.upgrade().is_some_and(|socket| socket.room_lost()));
    let peer = Rc::new(RefCell::new(first));
    let guest = CollabGuest::new(transport.clone(), guest, hooks);
    guest.start();
    socket.set_on_tick(guest.ticker());
    // When the channel drops, the host may have torn this peer's pipe down: say hello again over the relay.
    let hello = guest.hello_again();
    transport.set_on_mode(move |mode| {
        if mode == Mode::Relay {
            hello();
        }
    });

    // After either end has a new relay connection the host has a new channel for this guest: take one here too,
    // which says hello again.
    let (current, swap) = (Rc::clone(&peer), transport.clone());
    let renew = Rc::new(move || {
        let next = channel();
        let inner: Rc<dyn P2PInner> = Rc::<dyn WebRtcPeer>::clone(&next);
        *current.borrow_mut() = next;
        swap.replace_channel(inner);
    });
    let (reopened, opened) = (Rc::clone(&renew), Cell::new(false));
    socket.set_on_open(move || {
        if opened.replace(true) {
            reopened();
        }
    });

    let (current, fallback) = (Rc::clone(&peer), transport.clone());
    socket.set_on_frame(move |frame, from| match frame {
        Frame::Host(HostFrame::Rejoin) => renew(),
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
