//! WebRTC signaling message types and two channels: an in-memory loopback hub and a relay-routed one.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SdpDescription {
    /// TS `type`: "offer" or "answer".
    pub kind: String,
    pub sdp: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct IceCandidate {
    pub candidate: String,
    pub sdp_mid: Option<String>,
    pub sdp_m_line_index: Option<i64>,
    pub username_fragment: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignalMessage {
    Sdp(SdpDescription),
    Ice(IceCandidate),
    Bye,
}

pub fn is_sdp(m: &SignalMessage) -> bool {
    matches!(m, SignalMessage::Sdp(_))
}

pub fn is_ice(m: &SignalMessage) -> bool {
    matches!(m, SignalMessage::Ice(_))
}

pub trait SignalingChannel {
    fn send(&mut self, msg: SignalMessage);
    fn on_message(&mut self, cb: Box<dyn FnMut(SignalMessage)>);
    fn close(&mut self);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    A,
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

impl LoopbackSignaling {
    pub fn new() -> Self {
        Self::default()
    }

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
