//! WebRTC signaling message types and two channels: an in-memory loopback hub and a relay-routed one.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::fmt;
use std::rc::Rc;

/// An SDP description, the plain-data shape of `RTCSessionDescriptionInit`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SdpDescription {
    /// TS `type`: "offer" or "answer".
    pub kind: String,
    /// The opaque SDP blob.
    pub sdp: String,
}

/// One ICE candidate, trickled as gathered; the plain-data subset of `RTCIceCandidateInit`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct IceCandidate {
    /// The `candidate:` attribute line.
    pub candidate: String,
    /// Media stream identification tag the candidate belongs to, when known.
    pub sdp_mid: Option<String>,
    /// Index of the `m=` line the candidate belongs to, when known.
    pub sdp_m_line_index: Option<i64>,
    /// ICE username fragment that scopes the candidate to one ICE session.
    pub username_fragment: Option<String>,
}

/// A message the two peers exchange over the untrusted signaling channel.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirroring the TypeScript union"
)]
pub enum SignalMessage {
    /// An offer or answer.
    Sdp(SdpDescription),
    /// A trickled ICE candidate.
    Ice(IceCandidate),
    /// The sender is leaving; the peer tears the connection down.
    Bye,
}

/// Whether `m` carries an SDP offer or answer.
pub fn is_sdp(m: &SignalMessage) -> bool {
    matches!(m, SignalMessage::Sdp(_))
}

/// Whether `m` carries an ICE candidate.
pub fn is_ice(m: &SignalMessage) -> bool {
    matches!(m, SignalMessage::Ice(_))
}

/// The transport-agnostic channel the WebRTC transport drives: the relay in production, a loopback in tests.
pub trait SignalingChannel {
    /// Send `msg` to the peer; a no-op after [`close`](Self::close).
    fn send(&mut self, msg: SignalMessage);
    /// Register the handler for messages from the peer, replacing any earlier one.
    fn on_message(&mut self, cb: Box<dyn FnMut(SignalMessage)>);
    /// Stop sending and delivering for good.
    fn close(&mut self);
}

/// Which end of a [`LoopbackSignaling`] hub an endpoint is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirroring the TypeScript union"
)]
pub enum Side {
    /// The first endpoint; its messages go to `B`.
    A,
    /// The second endpoint; its messages go to `A`.
    B,
}

type Callback = Rc<RefCell<dyn FnMut(SignalMessage)>>;
type SendSignal = Box<dyn FnMut(&SignalMessage, u32)>;

#[derive(Default)]
struct Hub {
    a: Option<Callback>,
    b: Option<Callback>,
    closed: bool,
    queue: VecDeque<(Callback, SignalMessage)>,
}

impl Hub {
    fn slot(&mut self, side: Side) -> &mut Option<Callback> {
        match side {
            Side::A => &mut self.a,
            Side::B => &mut self.b,
        }
    }
}

/// In-memory hub for loopback tests: two endpoints deliver each other's messages on `pump()`.
#[derive(Clone, Default)]
pub struct LoopbackSignaling {
    hub: Rc<RefCell<Hub>>,
}

impl fmt::Debug for LoopbackSignaling {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let h = self.hub.borrow();
        f.debug_struct("LoopbackSignaling")
            .field("closed", &h.closed)
            .field("queued", &h.queue.len())
            .finish_non_exhaustive()
    }
}

impl LoopbackSignaling {
    /// An open hub with no handlers and nothing queued.
    pub fn new() -> Self {
        Self::default()
    }

    /// The endpoint for `side`; endpoints share this hub, so closing one closes both.
    pub fn endpoint(&self, side: Side) -> LoopbackEndpoint {
        LoopbackEndpoint {
            hub: self.clone(),
            side,
        }
    }

    /// Deliver queued messages in FIFO order (the TS microtasks), including those queued by callbacks,
    /// dropping any that were queued before a close. Returns how many were delivered.
    pub fn pump(&self) -> usize {
        let mut delivered = 0;
        loop {
            let next = {
                let mut h = self.hub.borrow_mut();
                if h.closed {
                    h.queue.clear();
                    return delivered;
                }
                h.queue.pop_front()
            };
            let Some((cb, msg)) = next else {
                return delivered;
            };
            // The callback was captured at send time, as in the TS closure.
            (cb.borrow_mut())(msg);
            delivered += 1;
        }
    }
}

/// One end of a [`LoopbackSignaling`] hub.
#[derive(Debug)]
pub struct LoopbackEndpoint {
    hub: LoopbackSignaling,
    side: Side,
}

impl SignalingChannel for LoopbackEndpoint {
    fn send(&mut self, msg: SignalMessage) {
        let mut h = self.hub.hub.borrow_mut();
        if h.closed {
            return;
        }
        let peer = match self.side {
            Side::A => Side::B,
            Side::B => Side::A,
        };
        if let Some(cb) = h.slot(peer).clone() {
            h.queue.push_back((cb, msg));
        }
    }

    fn on_message(&mut self, cb: Box<dyn FnMut(SignalMessage)>) {
        *self.hub.hub.borrow_mut().slot(self.side) = Some(Rc::new(RefCell::new(cb)));
    }

    fn close(&mut self) {
        self.hub.hub.borrow_mut().closed = true;
    }
}

/// A channel that rides the collab relay: the caller wraps and unwraps `signal` frames.
pub struct RelaySignaling {
    target_peer: u32,
    send_signal: SendSignal,
    cb: Option<Box<dyn FnMut(SignalMessage)>>,
    closed: bool,
}

impl fmt::Debug for RelaySignaling {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RelaySignaling")
            .field("target_peer", &self.target_peer)
            .field("has_handler", &self.cb.is_some())
            .field("closed", &self.closed)
            .finish_non_exhaustive()
    }
}

impl RelaySignaling {
    /// `send_signal` puts a signal on the wire to `target_peer` (host = 0).
    pub fn new(send_signal: SendSignal, target_peer: u32) -> Self {
        Self {
            target_peer,
            send_signal,
            cb: None,
            closed: false,
        }
    }

    /// The relay peer id this channel sends to (host = 0).
    pub fn peer(&self) -> u32 {
        self.target_peer
    }

    /// The demux calls this when a `signal` frame from this peer arrives.
    pub fn deliver(&mut self, msg: SignalMessage) {
        if !self.closed
            && let Some(cb) = self.cb.as_mut()
        {
            cb(msg);
        }
    }
}

impl SignalingChannel for RelaySignaling {
    fn send(&mut self, msg: SignalMessage) {
        if !self.closed {
            (self.send_signal)(&msg, self.target_peer);
        }
    }

    fn on_message(&mut self, cb: Box<dyn FnMut(SignalMessage)>) {
        self.cb = Some(cb);
    }

    fn close(&mut self) {
        self.closed = true;
        self.cb = None;
    }
}
