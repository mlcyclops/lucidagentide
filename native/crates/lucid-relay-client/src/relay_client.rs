// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/collab/relay_client.ts`: the relay room client. It seals every outbound frame, opens every
//! inbound one, reconnects on transient drops with backoff, detects half-open sockets and replaces its socket
//! before the hosted relay's cap, make-before-break where the relay admits a second socket.
//!
//! The socket itself is behind [`WebSocket`]; no network code lives here. Nothing runs on its own: the owner
//! calls [`CollabSocket::pump`], which delivers socket events and fires due timers.
//!
//! An implementation of [`WebSocket`] must bound a message while reading it at [`MAX_ENVELOPE_BYTES`] and hold a
//! bounded event queue. It does not follow a redirect: the address it is given is the one that was checked.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Instant;

use serde_json::{Value, json};

use crate::crypto::{EndKey, RoomKey, pack_envelope, unpack_envelope};
use crate::fanout_host::RelayControlMessage;
use crate::frames::{Frame, HostFrame};
use crate::host::JOIN_AGAIN;
use crate::intake::{Intake, MAX_SEEN_MESSAGES, Notice};
use crate::relay_policy::{AskDial, DialAddress as _, DialAnswer, DialQuestion};
use crate::support::{Clock, LogSink, Tick, system_clock, utf16_prefix};

/// The close reason of a signed-in, unentitled user (the PWA offers Subscribe on it).
pub const RELAY_NOT_ENTITLED_REASON: &str = "signed in but not entitled to remote access";

/// Most sealed envelopes held while no socket is ready.
pub const MAX_PENDING_SENDS: usize = 256;

/// Most bytes those envelopes may hold together.
pub const MAX_PENDING_BYTES: usize = 16 * 1024 * 1024;

/// Bytes one [`CollabSocket::pump`] reads before it stops, the message that passes the limit included.
pub const MAX_BYTES_PER_PUMP: usize = 8 * 1024 * 1024;

/// Largest inbound envelope read. A voice clip is the biggest legitimate frame.
pub const MAX_ENVELOPE_BYTES: usize = 8 * 1024 * 1024;

/// Largest control message read.
pub const MAX_CONTROL_BYTES: usize = 64 * 1024;
/// Control messages kept from before `auth-ok`: a relay lists a room's guests there.
pub const MAX_EARLY_CONTROLS: usize = 128;
/// Socket events one [`CollabSocket::pump`] reads at most.
pub const MAX_EVENTS_PER_PUMP: usize = 256;
/// How long a guest that has met the host goes on dialing a room that is closed or gone, while the host has not said
/// goodbye.
pub const HOST_RETURN_MS: i64 = 10 * 60_000;
/// More messages than this in one second, or more bytes than [`FLOOD_BYTES`], is far more than a share needs.
pub const FLOOD_MESSAGES: usize = 5_000;
/// The bytes of one second that are too many.
pub const FLOOD_BYTES: usize = 32 * 1024 * 1024;
/// Seconds in a row with too much, after which the connection ends.
pub const FLOOD_SECONDS: u32 = 30;
/// Why a flooded connection ended.
pub const FLOOD_REASON: &str = "the relay sent far more than a share needs";
const BACKOFF_BASE_MS: f64 = 1_000.0;
const BACKOFF_MAX_MS: f64 = 30_000.0;
const KEEPALIVE_MS: u64 = 45_000;
const KEEPALIVE_FRAME: &str = r#"{"t":"ping"}"#;
const LIVENESS_GRACE_MS: i64 = 5_000;
const MAX_CONNECTION_MS: u64 = 55 * 60_000;
const MAX_CONNECTION_JITTER_MS: u64 = 2 * 60_000;
const ROTATE_TIMEOUT_MS: u64 = 15_000;
const PROBE_MS: u64 = 4_000;
const SUSPEND_ROTATE_MS: u64 = 30_000;

/// Relay close codes after which reconnecting would loop.
fn fatal_close_reason(code: u16) -> Option<&'static str> {
    Some(match code {
        4001 => "room closed",
        4004 => "no such room",
        4009 => "a host is already connected for this room",
        4029 => "room is full",
        4401 => "relay refused authentication (sign in again)",
        4403 => RELAY_NOT_ENTITLED_REASON,
        4429 => "relay per-user quota exceeded",
        _ => return None,
    })
}

/// What a socket reports.
#[derive(Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the four WebSocket callbacks")]
pub enum SocketEvent {
    /// The handshake finished.
    Open,
    /// A text message.
    Text(String),
    /// A binary message.
    Binary(Vec<u8>),
    /// The socket is gone.
    Close {
        /// Close code.
        code: u16,
        /// Close reason.
        reason: String,
    },
}

impl std::fmt::Debug for SocketEvent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Open => f.write_str("Open"),
            Self::Text(t) => write!(f, "Text(<{} bytes>)", t.len()),
            Self::Binary(b) => write!(f, "Binary(<{} bytes>)", b.len()),
            Self::Close { code, .. } => write!(f, "Close({code})"),
        }
    }
}

/// A message could not be handed to the socket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a marker")]
pub struct SendError;

/// The WebSocket the client drives. A dial that fails reports [`SocketEvent::Close`].
pub trait WebSocket {
    /// `readyState === OPEN`.
    fn is_open(&self) -> bool;
    /// Sends a text message.
    ///
    /// # Errors
    ///
    /// [`SendError`] when the socket refuses it.
    fn send_text(&self, data: &str) -> Result<(), SendError>;
    /// Sends a binary message.
    ///
    /// # Errors
    ///
    /// [`SendError`] when the socket refuses it.
    fn send_binary(&self, data: &[u8]) -> Result<(), SendError>;
    /// Closes with `code`. No further event is read after this.
    fn close(&self, code: u16);
    /// The next pending event, without blocking.
    fn poll(&self) -> Option<SocketEvent>;
}

/// Dials a URL.
pub type WebSocketFactory = Rc<dyn Fn(&str) -> Rc<dyn WebSocket>>;

/// Which side of the room this socket is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS union")]
pub enum Role {
    /// The sharing side.
    Host,
    /// A joined guest.
    Guest,
}

impl Role {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Host => "host",
            Self::Guest => "guest",
        }
    }
}

/// `CollabSocketOptions` and the test knobs. `None` takes the TS default. The kind of the key says which end it is.
pub struct CollabSocketOptions<K = RoomKey> {
    url: String,
    /// Asked before every dial.
    ask: Option<AskDial>,
    key: K,
    /// Dials sockets.
    pub factory: WebSocketFactory,
    /// Token provider of an identity-gated relay, asked on every connect. `None` from it is terminal.
    pub auth_token: Option<Box<dyn Fn() -> Option<String>>>,
    /// Keepalive cadence; 0 disables.
    pub keepalive_ms: Option<u64>,
    /// Planned replacement age; 0 disables.
    pub max_connection_ms: Option<u64>,
    /// Debug sink. It never receives a token, a key or frame text.
    pub on_log: Option<LogSink>,
    /// Spreads retry backoff and the rotation moment, nominally 0..1.
    pub jitter: Option<Box<dyn Fn() -> f64>>,
    /// Milliseconds for timers and liveness. The default is monotonic for timers and wall time for liveness.
    pub clock: Option<Clock>,
    /// How long a replacement may take to become ready.
    pub rotate_timeout_ms: Option<u64>,
    /// How long a resume probe waits.
    pub probe_ms: Option<u64>,
    /// How many messages to remember; at most [`MAX_SEEN_MESSAGES`], the default.
    pub max_seen: Option<usize>,
}

impl<K: EndKey> std::fmt::Debug for CollabSocketOptions<K> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CollabSocketOptions")
            .field("role", &K::ROLE)
            .field("gated", &self.auth_token.is_some())
            .finish_non_exhaustive()
    }
}

impl<K: EndKey> CollabSocketOptions<K> {
    /// The required options, the rest at their defaults.
    #[must_use]
    pub fn new(address: K::Address, key: K, factory: WebSocketFactory) -> Self {
        let (url, ask) = address.into_parts();
        Self {
            url,
            ask,
            key,
            factory,
            auth_token: None,
            keepalive_ms: None,
            max_connection_ms: None,
            on_log: None,
            jitter: None,
            clock: None,
            rotate_timeout_ms: None,
            probe_ms: None,
            max_seen: None,
        }
    }

    fn split(self) -> (K, CollabSocketOptions<()>) {
        let rest = CollabSocketOptions {
            url: self.url,
            ask: self.ask,
            key: (),
            factory: self.factory,
            auth_token: self.auth_token,
            keepalive_ms: self.keepalive_ms,
            max_connection_ms: self.max_connection_ms,
            on_log: self.on_log,
            jitter: self.jitter,
            clock: self.clock,
            rotate_timeout_ms: self.rotate_timeout_ms,
            probe_ms: self.probe_ms,
            max_seen: self.max_seen,
        };
        (self.key, rest)
    }
}

struct Conn {
    id: u64,
    ws: Rc<dyn WebSocket>,
    awaiting_auth: bool,
    ready: bool,
    early: Vec<RelayControlMessage>,
}

struct Rotation {
    conn: Conn,
    deadline: i64,
    reason: String,
}

/// What an approved question goes on with.
enum Next {
    /// The first dial or a retry.
    Dial,
    /// A replacement for the live socket, for this reason.
    Rotate(String),
    /// The sign-in token on this socket.
    Token(u64),
}

struct Asking {
    question: DialQuestion,
    next: Next,
}

#[derive(Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each says one thing of the connection"
)]
struct State {
    /// A question without its answer.
    asking: Option<Asking>,
    ws: Option<Conn>,
    rotation: Option<Rotation>,
    retry_at: Option<i64>,
    attempt: u32,
    closed: bool,
    pending: Vec<Vec<u8>>,
    pending_bytes: usize,
    ready: bool,
    /// (socket, next tick, period)
    keepalive: Option<(u64, i64, i64)>,
    rotation_at: Option<(u64, i64)>,
    probe_at: Option<(u64, i64)>,
    last_inbound: i64,
    pong_capable: bool,
    rotate_retry: Option<String>,
    /// When the room was first closed or gone, while the guest waits for its host.
    room_gone_at: Option<i64>,
    /// The host: the relay may still be naming the guests it kept.
    listing: bool,
    inbound: Inbound,
    next_id: u64,
}

/// What came in during the second that runs, and how many loud seconds stand before it.
#[derive(Default)]
struct Inbound {
    since: i64,
    messages: usize,
    bytes: usize,
    loud: u32,
}

impl State {
    fn conn(&mut self, id: u64) -> Option<&mut Conn> {
        if self.ws.as_ref().is_some_and(|c| c.id == id) {
            return self.ws.as_mut();
        }
        self.rotation
            .as_mut()
            .map(|r| &mut r.conn)
            .filter(|c| c.id == id)
    }

    /// Connected, connecting or about to.
    fn busy(&self) -> bool {
        self.ws.is_some() || self.rotation.is_some() || self.asking.is_some()
    }

    fn is_live(&self, id: u64) -> bool {
        self.ws.as_ref().is_some_and(|c| c.id == id)
    }

    /// The live socket, when it can take traffic.
    fn writable(&self) -> Option<Rc<dyn WebSocket>> {
        self.ws
            .as_ref()
            .filter(|c| self.ready && c.ws.is_open())
            .map(|c| Rc::clone(&c.ws))
    }

    /// The replacement is ready and waits for the old socket to be drained.
    fn swap_due(&self) -> bool {
        self.rotation.as_ref().is_some_and(|r| r.conn.ready)
    }

    fn stop_timers(&mut self) {
        self.keepalive = None;
        self.rotation_at = None;
        self.probe_at = None;
    }

    fn drop_pending(&mut self) {
        self.pending.clear();
        self.pending_bytes = 0;
    }
}

type OpenSink = Rc<dyn Fn()>;
type FrameSink = Rc<dyn Fn(Frame, u32)>;
type ControlSink = Rc<dyn Fn(RelayControlMessage)>;
type CloseSink = Rc<dyn Fn(&str, bool)>;
type TickSink = Rc<dyn Fn(Tick)>;

struct Inner {
    role: Role,
    opts: CollabSocketOptions<()>,
    started: Instant,
    wall: Clock,
    intake: Intake,
    state: RefCell<State>,
    pumping: Cell<bool>,
    /// A socket has been ready before.
    opened: Cell<bool>,
    on_open: RefCell<Option<OpenSink>>,
    on_frame: RefCell<Option<FrameSink>>,
    on_control: RefCell<Option<ControlSink>>,
    on_close: RefCell<Option<CloseSink>>,
    on_tick: RefCell<Option<TickSink>>,
}

/// One relay-room connection. A handle: clones share it. Handlers run with no internal borrow held, so they
/// may call back into the socket.
#[derive(Clone)]
pub struct CollabSocket {
    inner: Rc<Inner>,
}

/// A handle that does not keep the socket alive, for closures the socket itself owns.
#[derive(Clone, Debug)]
pub struct WeakCollabSocket(Weak<Inner>);

impl WeakCollabSocket {
    /// The socket, while some handle to it lives.
    #[must_use]
    pub fn upgrade(&self) -> Option<CollabSocket> {
        self.0.upgrade().map(|inner| CollabSocket { inner })
    }
}

impl std::fmt::Debug for Inner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Inner")
            .field("role", &self.role)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for CollabSocket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let state = self.inner.state.borrow();
        f.debug_struct("CollabSocket")
            .field("role", &self.inner.role)
            .field("open", &state.ws.as_ref().is_some_and(|c| c.ws.is_open()))
            .field("closed", &state.closed)
            .field("pending", &state.pending.len())
            .finish_non_exhaustive()
    }
}

fn millis(ms: u64) -> i64 {
    i64::try_from(ms).unwrap_or(i64::MAX)
}

/// A float delay as whole milliseconds; a negative or non-number delay is now.
fn delay_ms(ms: f64) -> i64 {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "a float cast saturates, and NaN becomes 0"
    )]
    let whole = ms as i64;
    whole.max(0)
}

impl CollabSocket {
    /// A socket that has not connected yet.
    #[must_use]
    pub fn new<K: EndKey>(opts: CollabSocketOptions<K>) -> Self {
        let (key, opts) = opts.split();
        let wall = opts.clock.clone().unwrap_or_else(system_clock);
        let intake = Intake::with_max_seen(
            K::ROLE,
            key.into_room_key(),
            Clock::clone(&wall),
            opts.max_seen.unwrap_or(MAX_SEEN_MESSAGES),
        );
        Self {
            inner: Rc::new(Inner {
                role: K::ROLE,
                opts,
                intake,
                started: Instant::now(),
                wall,
                state: RefCell::new(State::default()),
                pumping: Cell::new(false),
                opened: Cell::new(false),
                on_open: RefCell::new(None),
                on_frame: RefCell::new(None),
                on_control: RefCell::new(None),
                on_close: RefCell::new(None),
                on_tick: RefCell::new(None),
            }),
        }
    }

    /// What every message of this share passes through, on whatever path it comes.
    #[must_use]
    pub fn intake(&self) -> Intake {
        self.inner.intake.clone()
    }

    /// A handle that does not keep the socket alive.
    #[must_use]
    pub fn downgrade(&self) -> WeakCollabSocket {
        WeakCollabSocket(Rc::downgrade(&self.inner))
    }

    /// Fires after every successful (re)connect, a rotation included: callers say hello again here.
    pub fn set_on_open(&self, handler: impl Fn() + 'static) {
        *self.inner.on_open.borrow_mut() = Some(Rc::new(handler));
    }

    /// A frame arrived, with the relay-assigned sender id.
    pub fn set_on_frame(&self, handler: impl Fn(Frame, u32) + 'static) {
        *self.inner.on_frame.borrow_mut() = Some(Rc::new(handler));
    }

    /// A relay control message arrived. The keepalive pong is not one.
    pub fn set_on_control(&self, handler: impl Fn(RelayControlMessage) + 'static) {
        *self.inner.on_control.borrow_mut() = Some(Rc::new(handler));
    }

    /// A close; the flag says whether a retry is coming.
    pub fn set_on_close(&self, handler: impl Fn(&str, bool) + 'static) {
        *self.inner.on_close.borrow_mut() = Some(Rc::new(handler));
    }

    /// Runs at the end of every [`CollabSocket::pump`], with the time of its timers.
    pub(crate) fn set_on_tick(&self, handler: impl Fn(Tick) + 'static) {
        *self.inner.on_tick.borrow_mut() = Some(Rc::new(handler));
    }

    /// Whether the live socket is open.
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.inner
            .state
            .borrow()
            .ws
            .as_ref()
            .is_some_and(|c| c.ws.is_open())
    }

    /// True once a terminal failure or [`CollabSocket::close`] has stopped the client.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.inner.state.borrow().closed
    }

    /// Opens the connection. No-op while one exists or is scheduled.
    pub fn connect(&self) {
        {
            let mut s = self.inner.state.borrow_mut();
            if s.busy() || s.retry_at.is_some() {
                return;
            }
            s.closed = false;
            s.attempt = 0;
        }
        self.open_socket();
    }

    /// Skips the backoff wait and dials now, unless closed or already connecting.
    pub fn reconnect_now(&self) {
        {
            let mut s = self.inner.state.borrow_mut();
            if s.closed || s.busy() {
                return;
            }
            s.retry_at = None;
            s.attempt = 0;
        }
        self.open_socket();
    }

    /// The app came back after `hidden_ms`: reconnect, rotate or probe as the absence warrants.
    pub fn resume(&self, hidden_ms: u64) {
        let (connected, ready) = {
            let s = self.inner.state.borrow();
            if s.closed || s.rotation.is_some() {
                return;
            }
            (s.ws.is_some(), s.ready)
        };
        if !connected {
            self.reconnect_now();
        } else if !ready {
            // A handshake is in flight; its own deadline or close decides.
        } else if hidden_ms >= SUSPEND_ROTATE_MS {
            self.rotate("resumed after suspend");
        } else {
            self.probe();
        }
    }

    /// Seals and sends a frame; `target_peer` 0 broadcasts. While no socket is ready it is held.
    pub fn send(&self, frame: &Frame, target_peer: u32) {
        if self.is_closed() {
            return;
        }
        let sealed = match self.inner.intake.seal(frame) {
            Ok(sealed) => sealed,
            Err(e) => {
                self.log(&format!("collab: send failed: {e}"));
                return;
            }
        };
        let envelope = pack_envelope(target_peer, &sealed);
        let ws = self.inner.state.borrow().writable();
        if let Some(ws) = ws {
            if ws.send_binary(&envelope).is_err() {
                self.log("collab: send failed");
            }
            return;
        }
        {
            let mut s = self.inner.state.borrow_mut();
            if s.pending.len() < MAX_PENDING_SENDS
                && s.pending_bytes.saturating_add(envelope.len()) <= MAX_PENDING_BYTES
            {
                s.pending_bytes += envelope.len();
                s.pending.push(envelope);
                return;
            }
        }
        self.log(&format!(
            "collab: dropping frame, reconnect buffer full ({})",
            frame.kind()
        ));
    }

    /// Closes on purpose: no retry, and what is not yet on a socket is dropped. A later `connect` starts fresh.
    pub fn close(&self) {
        let (report, live, rotation) = {
            let mut s = self.inner.state.borrow_mut();
            let had_activity = s.busy() || s.retry_at.is_some();
            s.asking = None;
            let report = had_activity && !s.closed;
            s.closed = true;
            s.ready = false;
            s.retry_at = None;
            s.stop_timers();
            s.drop_pending();
            (report, s.ws.take(), s.rotation.take())
        };
        if let Some(rotation) = rotation {
            rotation.conn.ws.close(1000);
        }
        if let Some(conn) = live {
            conn.ws.close(1000);
        }
        if report {
            self.emit_close("closed", false);
        }
    }

    /// Whether the guest is dialing again because the room was closed or gone, with no word from a host since.
    pub(crate) fn room_lost(&self) -> bool {
        self.inner.state.borrow().room_gone_at.is_some()
    }

    /// Whether a number the relay names now is one it kept over the host's reconnect. The relay names them when it
    /// takes the host back, before it carries anything else: before its answer to the first ping and before any
    /// guest's message.
    pub(crate) fn listing(&self) -> bool {
        self.inner.state.borrow().listing
    }

    /// Delivers pending socket events and fires due timers, up to [`MAX_BYTES_PER_PUMP`]: what is left waits for
    /// the next call. A call from inside a handler does nothing.
    pub fn pump(&self) {
        if self.inner.pumping.replace(true) {
            return;
        }
        let (mut events, mut bytes) = (0, 0);
        // A replacement that was ready before this call has given the old socket a whole budget to drain.
        let overdue = self.inner.state.borrow().swap_due();
        while events < MAX_EVENTS_PER_PUMP && bytes < MAX_BYTES_PER_PUMP {
            let mut idle = true;
            // One event per socket per turn, so a busy live socket cannot starve its replacement.
            for replacement in [false, true] {
                let next = {
                    let s = self.inner.state.borrow();
                    let conn = if replacement {
                        s.rotation.as_ref().map(|r| &r.conn).filter(|c| !c.ready)
                    } else {
                        s.ws.as_ref()
                    };
                    conn.map(|c| (c.id, Rc::clone(&c.ws)))
                };
                if let Some((id, ws)) = next
                    && let Some(event) = ws.poll()
                {
                    idle = false;
                    events += 1;
                    bytes += match &event {
                        SocketEvent::Text(text) => text.len(),
                        SocketEvent::Binary(envelope) => envelope.len(),
                        SocketEvent::Open | SocketEvent::Close { .. } => 0,
                    };
                    self.on_event(id, event);
                }
            }
            if idle && self.inner.state.borrow().swap_due() {
                self.finish_rotation();
            } else if idle {
                break;
            }
        }
        if overdue && self.inner.state.borrow().swap_due() {
            self.finish_rotation();
        }
        if self.flooded(events, bytes) {
            self.fail_fatal(FLOOD_REASON);
        }
        self.run_notices();
        self.run_timers();
        self.inner.pumping.set(false);
    }

    // --- internals ---

    /// Counts what came in, and says whether it has been too much for [`FLOOD_SECONDS`].
    fn flooded(&self, messages: usize, bytes: usize) -> bool {
        let now = self.timer_now();
        let mut s = self.inner.state.borrow_mut();
        let inbound = &mut s.inbound;
        let past = now.saturating_sub(inbound.since);
        if past >= 1_000 {
            let loud = inbound.messages > FLOOD_MESSAGES || inbound.bytes > FLOOD_BYTES;
            // A whole second without a count ends the run.
            let loud = match (loud, past < 2_000) {
                (false, _) => 0,
                (true, true) => inbound.loud + 1,
                (true, false) => 1,
            };
            *inbound = Inbound {
                since: now,
                loud,
                ..Inbound::default()
            };
        }
        inbound.messages += messages;
        inbound.bytes += bytes;
        inbound.loud >= FLOOD_SECONDS
    }

    fn timer_now(&self) -> i64 {
        match &self.inner.opts.clock {
            Some(clock) => clock(),
            None => {
                millis(u64::try_from(self.inner.started.elapsed().as_millis()).unwrap_or(u64::MAX))
            }
        }
    }

    fn jitter(&self) -> f64 {
        self.inner.opts.jitter.as_ref().map_or(1.0, |j| j())
    }

    fn log(&self, message: &str) {
        if let Some(log) = &self.inner.opts.on_log {
            log(message);
        }
    }

    #[expect(clippy::fn_params_excessive_bools, reason = "the TS onClose signature")]
    fn emit_close(&self, reason: &str, will_reconnect: bool) {
        let handler = self.inner.on_close.borrow().clone();
        if let Some(handler) = handler {
            handler(reason, will_reconnect);
        }
    }

    fn dial(&self) -> Conn {
        let opts = &self.inner.opts;
        let url = format!("{}?role={}", opts.url, self.inner.role.as_str());
        let ws = (opts.factory)(&url);
        let mut s = self.inner.state.borrow_mut();
        s.next_id += 1;
        Conn {
            id: s.next_id,
            ws,
            awaiting_auth: false,
            ready: false,
            early: Vec::new(),
        }
    }

    fn open_socket(&self) {
        self.ask(Next::Dial);
    }

    /// Goes on with `next` once the address may be dialed; a refusal is the end.
    fn ask(&self, next: Next) {
        match &self.inner.opts.ask {
            Some(ask) => {
                let question = ask();
                self.answer(Asking { question, next });
            }
            None => self.go_on(next),
        }
    }

    fn answer(&self, mut asking: Asking) {
        let answer = (asking.question)();
        // The app may have closed the socket from inside the question.
        if self.is_closed() {
            return;
        }
        match answer {
            Some(DialAnswer::Approved) => self.go_on(asking.next),
            Some(DialAnswer::Refused(why)) => self.fail_fatal(&why),
            None => self.inner.state.borrow_mut().asking = Some(asking),
        }
    }

    fn go_on(&self, next: Next) {
        match next {
            Next::Dial => {
                let conn = self.dial();
                self.inner.state.borrow_mut().ws = Some(conn);
            }
            Next::Rotate(reason) => self.replace_socket(reason),
            Next::Token(id) => self.present_token(id),
        }
    }

    fn on_event(&self, id: u64, event: SocketEvent) {
        if self.inner.state.borrow_mut().conn(id).is_none() {
            return;
        }
        match event {
            SocketEvent::Open => self.on_socket_open(id),
            SocketEvent::Text(text) => {
                let (ready, awaiting) = match self.inner.state.borrow_mut().conn(id) {
                    Some(c) => (c.ready, c.awaiting_auth),
                    None => return,
                };
                if ready {
                    self.on_text(&text);
                } else if awaiting && is_auth_ok(&text) {
                    if let Some(c) = self.inner.state.borrow_mut().conn(id) {
                        c.awaiting_auth = false;
                    }
                    self.settle(id);
                } else if awaiting
                    && let Some(control) = control_json(&text).as_ref().and_then(control_message)
                    && let Some(c) = self.inner.state.borrow_mut().conn(id)
                    && c.early.len() < MAX_EARLY_CONTROLS
                {
                    c.early.push(control);
                }
            }
            SocketEvent::Binary(bytes) => {
                let ready = self
                    .inner
                    .state
                    .borrow_mut()
                    .conn(id)
                    .is_some_and(|c| c.ready);
                if ready {
                    self.on_binary(&bytes);
                }
            }
            SocketEvent::Close { code, reason } => self.on_socket_close(id, code, &reason),
        }
    }

    fn on_socket_open(&self, id: u64) {
        if self.inner.opts.auth_token.is_some() {
            self.ask(Next::Token(id));
        } else {
            self.settle(id);
        }
    }

    fn present_token(&self, id: u64) {
        let Some(provider) = &self.inner.opts.auth_token else {
            return;
        };
        let token = provider().filter(|t| !t.is_empty());
        let ws = match self.inner.state.borrow_mut().conn(id) {
            Some(c) => {
                c.awaiting_auth = token.is_some();
                Rc::clone(&c.ws)
            }
            None => return,
        };
        match token {
            Some(token) => {
                // A refused send is followed by the socket's close event.
                let _ = ws.send_text(&json!({ "t": "auth", "token": token }).to_string());
            }
            None => self.on_no_token(id),
        }
    }

    fn settle(&self, id: u64) {
        let live = {
            let mut s = self.inner.state.borrow_mut();
            let Some(c) = s.conn(id) else { return };
            c.ready = true;
            s.is_live(id)
        };
        // A ready replacement waits until `pump` has drained the socket it replaces.
        if live {
            self.become_open(id);
        }
    }

    fn on_no_token(&self, id: u64) {
        if self.inner.state.borrow().is_live(id) {
            self.fail_fatal("the relay requires sign-in but no token is available");
        } else {
            self.fail_rotation("no token");
        }
    }

    fn on_socket_close(&self, id: u64, code: u16, reason: &str) {
        let (live, rotating) = {
            let mut s = self.inner.state.borrow_mut();
            let live = s.is_live(id);
            if live {
                s.stop_timers();
                s.ready = false;
                s.ws = None;
                s.asking = None;
            }
            (live, s.rotation.is_some())
        };
        if !live {
            self.fail_rotation(&format!("closed before ready (code {code})"));
        } else if rotating {
            // A gated host sees this: the relay closes the old socket when the new one claims the room.
            self.log(&format!(
                "collab: live socket closed mid-rotation, waiting for the replacement (code {code})"
            ));
        } else {
            self.handle_close(code, reason);
        }
    }

    fn become_open(&self, id: u64) {
        let (early, reopened) = {
            let now = (self.inner.wall)();
            let mut s = self.inner.state.borrow_mut();
            // A guest that waits for its host keeps its backoff and its limit: a relay opens a socket before it says
            // that there is no room.
            if s.room_gone_at.is_none() {
                s.attempt = 0;
            }
            s.ready = true;
            s.rotate_retry = None;
            s.last_inbound = now;
            // A host carries nothing to a new relay connection. Guests join again
            // and get what they missed with the welcome.
            let reopened = self.inner.opened.replace(true) && self.inner.role == Role::Host;
            if reopened {
                s.drop_pending();
            }
            s.listing = reopened;
            let early = s
                .conn(id)
                .map(|c| std::mem::take(&mut c.early))
                .unwrap_or_default();
            (early, reopened.then(|| s.writable()).flatten())
        };
        self.inner.intake.reconnected();
        self.start_keepalive(id);
        self.arm_rotation(id);
        let handler = self.inner.on_open.borrow().clone();
        if let Some(handler) = handler {
            handler();
        }
        // Its answer closes the list of kept guests.
        if let Some(ws) = reopened {
            let _ = ws.send_text(KEEPALIVE_FRAME);
        }
        for control in early {
            self.emit_control(control);
        }
        self.flush_pending(id);
    }

    /// Held frames go out behind whatever the open handler sent (the guest's hello).
    fn flush_pending(&self, id: u64) {
        let (ws, batch) = {
            let mut s = self.inner.state.borrow_mut();
            if s.closed || !s.is_live(id) {
                return;
            }
            let Some(ws) = s.writable() else { return };
            s.pending_bytes = 0;
            (ws, std::mem::take(&mut s.pending))
        };
        for envelope in batch {
            if ws.send_binary(&envelope).is_err() {
                self.log("collab: flush failed");
                return;
            }
        }
    }

    fn start_keepalive(&self, id: u64) {
        let every = millis(self.inner.opts.keepalive_ms.unwrap_or(KEEPALIVE_MS));
        let next = self.timer_now().saturating_add(every);
        self.inner.state.borrow_mut().keepalive = (every > 0).then_some((id, next, every));
    }

    fn keepalive_tick(&self, id: u64, every: i64) {
        let ws = {
            let s = self.inner.state.borrow();
            match &s.ws {
                Some(c) if c.id == id && c.ws.is_open() => Rc::clone(&c.ws),
                _ => return,
            }
        };
        let _ = ws.send_text(KEEPALIVE_FRAME);
        let reason = {
            let now = (self.inner.wall)();
            let mut s = self.inner.state.borrow_mut();
            if s.rotation.is_some() {
                return;
            }
            let silent = every.saturating_mul(2).saturating_add(LIVENESS_GRACE_MS);
            s.rotate_retry.take().or_else(|| {
                (s.pong_capable && now.saturating_sub(s.last_inbound) > silent)
                    .then(|| "keepalive timeout".to_owned())
            })
        };
        if let Some(reason) = reason {
            self.rotate(&reason);
        }
    }

    /// A guest is a fresh peer either way and a gated host replaces its own socket at the relay; an anonymous
    /// second host would be refused.
    fn can_make_before_break(&self) -> bool {
        self.inner.role == Role::Guest || self.inner.opts.auth_token.is_some()
    }

    fn arm_rotation(&self, id: u64) {
        let max = self
            .inner
            .opts
            .max_connection_ms
            .unwrap_or(MAX_CONNECTION_MS);
        let at = (max > 0 && self.can_make_before_break()).then(|| {
            let spread = millis(MAX_CONNECTION_JITTER_MS.min(max / 2));
            let j = self.jitter().clamp(0.0, 1.0);
            #[expect(
                clippy::as_conversions,
                clippy::cast_precision_loss,
                reason = "spread is at most two minutes of milliseconds"
            )]
            let offset = (j - 0.5) * 2.0 * spread as f64;
            #[expect(
                clippy::as_conversions,
                clippy::cast_possible_truncation,
                reason = "a float cast saturates, and NaN becomes 0"
            )]
            let delay = millis(max).saturating_add(offset.round() as i64).max(1);
            (id, self.timer_now().saturating_add(delay))
        });
        self.inner.state.borrow_mut().rotation_at = at;
    }

    /// A cheap check for a socket that may have died while the app was hidden.
    fn probe(&self) {
        let (id, ws) = {
            let s = self.inner.state.borrow();
            match &s.ws {
                Some(c) if s.probe_at.is_none() => (c.id, Rc::clone(&c.ws)),
                _ => return,
            }
        };
        if ws.send_text(KEEPALIVE_FRAME).is_err() {
            self.rotate("probe send failed");
            return;
        }
        let at = self
            .timer_now()
            .saturating_add(millis(self.inner.opts.probe_ms.unwrap_or(PROBE_MS)));
        let mut s = self.inner.state.borrow_mut();
        if s.pong_capable {
            s.probe_at = Some((id, at));
        }
    }

    fn rotate(&self, reason: &str) {
        {
            let mut s = self.inner.state.borrow_mut();
            if s.closed || s.asking.is_some() || s.rotation.is_some() || !s.ready {
                return;
            }
            s.probe_at = None;
        }
        self.log(&format!("collab: rotating socket ({reason})"));
        if !self.can_make_before_break() {
            let old = {
                let mut s = self.inner.state.borrow_mut();
                s.stop_timers();
                s.ready = false;
                s.ws.take()
            };
            if let Some(old) = old {
                old.ws.close(1000);
            }
            self.handle_close(1000, reason);
            return;
        }
        self.ask(Next::Rotate(reason.to_owned()));
    }

    fn replace_socket(&self, reason: String) {
        // Sends are held until the replacement (or the survivor) is confirmed.
        self.inner.state.borrow_mut().ready = false;
        let conn = self.dial();
        let wait = self
            .inner
            .opts
            .rotate_timeout_ms
            .unwrap_or(ROTATE_TIMEOUT_MS);
        let deadline = self.timer_now().saturating_add(millis(wait));
        self.inner.state.borrow_mut().rotation = Some(Rotation {
            conn,
            deadline,
            reason,
        });
    }

    fn finish_rotation(&self) {
        let (next, reason, old, closed) = {
            let mut s = self.inner.state.borrow_mut();
            let Some(rotation) = s.rotation.take() else {
                return;
            };
            let closed = s.closed;
            let old = if closed { None } else { s.ws.take() };
            (rotation.conn, rotation.reason, old, closed)
        };
        if closed {
            next.ws.close(1000);
            return;
        }
        if let Some(old) = old {
            old.ws.close(1000);
        }
        let id = next.id;
        {
            let mut s = self.inner.state.borrow_mut();
            s.stop_timers();
            s.ws = Some(next);
        }
        self.log(&format!("collab: socket rotated ({reason})"));
        self.become_open(id);
    }

    fn fail_rotation(&self, why: &str) {
        let (rotation, closed, survivor) = {
            let mut s = self.inner.state.borrow_mut();
            let Some(rotation) = s.rotation.take() else {
                return;
            };
            (rotation, s.closed, s.ws.as_ref().map(|c| c.id))
        };
        rotation.conn.ws.close(1000);
        if closed {
            return;
        }
        if let Some(id) = survivor {
            self.log(&format!(
                "collab: rotation failed, keeping the current socket ({why})"
            ));
            {
                let mut s = self.inner.state.borrow_mut();
                s.rotate_retry = Some(rotation.reason);
                s.ready = true;
            }
            self.flush_pending(id);
            return;
        }
        self.log(&format!(
            "collab: rotation failed with no live socket, reconnecting ({why})"
        ));
        self.emit_close(&format!("connection lost, replacement {why}"), true);
        self.schedule_retry();
    }

    fn emit_control(&self, control: RelayControlMessage) {
        if self.inner.role == Role::Host {
            match control {
                // No guest has the number 0.
                RelayControlMessage::PeerJoined { peer: 0 }
                | RelayControlMessage::PeerLeft { peer: 0 } => return,
                RelayControlMessage::PeerLeft { peer } => self.inner.intake.left(peer),
                _ => {}
            }
        }
        self.pass_control(control);
    }

    fn pass_control(&self, control: RelayControlMessage) {
        let handler = self.inner.on_control.borrow().clone();
        if let Some(handler) = handler {
            handler(control);
        }
    }

    fn on_text(&self, data: &str) {
        self.note_inbound();
        let Some(msg) = control_json(data) else {
            self.log("collab: ignoring malformed control message");
            return;
        };
        if msg.get("t").and_then(Value::as_str) == Some("pong") {
            let mut s = self.inner.state.borrow_mut();
            s.pong_capable = true;
            s.listing = false;
        } else if let Some(control) = control_message(&msg) {
            self.emit_control(control);
        }
    }

    fn on_binary(&self, bytes: &[u8]) {
        self.note_inbound();
        let Some((peer, sealed)) = unpack_envelope(bytes) else {
            return;
        };
        if self.is_closed() {
            return;
        }
        self.inner.state.borrow_mut().listing = false;
        let Ok(frame) = self.inner.intake.open(peer, sealed) else {
            self.fail_fatal("bad key or corrupted frame");
            return;
        };
        // The host is there.
        if self.inner.role == Role::Guest && matches!(frame, Some(Frame::Host(_))) {
            let mut s = self.inner.state.borrow_mut();
            if s.room_gone_at.take().is_some() {
                s.attempt = 0;
            }
        }
        self.run_notices();
        let handler = self.inner.on_frame.borrow().clone();
        if let (Some(handler), Some(frame)) = (handler, frame) {
            handler(frame, peer);
        }
    }

    /// Does what the intake asked for.
    fn run_notices(&self) {
        for notice in self.inner.intake.take_notices() {
            match notice {
                Notice::TooMany { peer, joined } => {
                    let message = if joined {
                        "too many messages, slow down"
                    } else {
                        "too many messages for someone who has not joined: slow down, then join again"
                    };
                    self.send_error(message, peer);
                }
                Notice::Left { peer } => {
                    self.log("collab: a guest's messages do not decrypt, treating it as left");
                    self.pass_control(RelayControlMessage::PeerLeft { peer });
                    self.send_error(JOIN_AGAIN, peer);
                    self.send(&Frame::Host(HostFrame::Rejoin), peer);
                }
            }
        }
    }

    fn send_error(&self, message: &str, peer: u32) {
        let error = HostFrame::Error {
            message: message.to_owned(),
            wid: None,
        };
        self.send(&Frame::Host(error), peer);
    }

    /// A guest whose set is full joins again over a new connection.
    fn join_again(&self) {
        let old = {
            let mut s = self.inner.state.borrow_mut();
            if !s.ready || s.rotation.is_some() {
                return;
            }
            s.stop_timers();
            s.ready = false;
            s.ws.take()
        };
        if let Some(old) = old {
            old.ws.close(1000);
            self.handle_close(1000, "joining again");
        }
    }

    /// Any inbound message is proof of life: it feeds liveness and settles a probe.
    fn note_inbound(&self) {
        let now = (self.inner.wall)();
        let mut s = self.inner.state.borrow_mut();
        s.last_inbound = now;
        s.probe_at = None;
    }

    fn handle_close(&self, code: u16, reason: &str) {
        if self.is_closed() {
            return;
        }
        if let Some(fatal) = fatal_close_reason(code)
            && !self.host_may_return(code)
        {
            {
                let mut s = self.inner.state.borrow_mut();
                s.closed = true;
                s.drop_pending();
            }
            self.emit_close(fatal, false);
            return;
        }
        if reason.is_empty() {
            self.emit_close(&format!("connection lost (code {code})"), true);
        } else {
            self.emit_close(&utf16_prefix(reason, 200), true);
        }
        self.schedule_retry();
    }

    /// Whether a guest that has met the host waits for it: the room is closed or gone without the host's goodbye.
    fn host_may_return(&self, code: u16) -> bool {
        if !matches!(code, 4001 | 4004) || !self.inner.intake.has_host() {
            return false;
        }
        let now = self.timer_now();
        let mut s = self.inner.state.borrow_mut();
        let since = *s.room_gone_at.get_or_insert(now);
        now.saturating_sub(since) < HOST_RETURN_MS
    }

    /// Wrong key or corrupted frame: never reconnect.
    fn fail_fatal(&self, reason: &str) {
        let (live, rotation) = {
            let mut s = self.inner.state.borrow_mut();
            if s.closed {
                return;
            }
            s.closed = true;
            s.ready = false;
            s.retry_at = None;
            s.asking = None;
            s.stop_timers();
            s.drop_pending();
            (s.ws.take(), s.rotation.take())
        };
        if let Some(rotation) = rotation {
            rotation.conn.ws.close(1000);
        }
        if let Some(conn) = live {
            conn.ws.close(1000);
        }
        self.emit_close(reason, false);
    }

    fn schedule_retry(&self) {
        let jitter = self.jitter();
        let now = self.timer_now();
        let mut s = self.inner.state.borrow_mut();
        // A close handler may have closed the client or dialed already.
        if s.closed || s.ws.is_some() {
            return;
        }
        let doubling = i32::try_from(s.attempt.min(30)).unwrap_or(30);
        let base = (BACKOFF_BASE_MS * 2f64.powi(doubling)).min(BACKOFF_MAX_MS);
        s.attempt = s.attempt.saturating_add(1);
        s.retry_at = Some(now.saturating_add(delay_ms(base * (0.75 + jitter * 0.5))));
    }

    fn run_timers(&self) {
        if self.inner.role == Role::Guest && self.inner.intake.is_full() {
            self.join_again();
        }
        let asking = self.inner.state.borrow_mut().asking.take();
        if let Some(asking) = asking {
            self.answer(asking);
        }
        let now = self.timer_now();
        let due = |at: &(u64, i64)| at.1 <= now;
        let retry = {
            let mut s = self.inner.state.borrow_mut();
            let due = s.retry_at.is_some_and(|at| at <= now);
            if due {
                s.retry_at = None;
            }
            due && !s.closed
        };
        if retry {
            self.open_socket();
        }
        let tick = {
            let mut s = self.inner.state.borrow_mut();
            match &mut s.keepalive {
                Some((id, next, every)) if *next <= now => {
                    *next = now.saturating_add(*every);
                    Some((*id, *every))
                }
                _ => None,
            }
        };
        if let Some((id, every)) = tick {
            self.keepalive_tick(id, every);
        }
        let planned = {
            let mut s = self.inner.state.borrow_mut();
            let fire = s.rotation_at.as_ref().filter(|at| due(at)).map(|at| at.0);
            if fire.is_some() {
                s.rotation_at = None;
            }
            fire.filter(|id| s.is_live(*id) && s.ready)
        };
        if planned.is_some() {
            self.rotate("planned reconnect before relay cap");
        }
        let probe = {
            let mut s = self.inner.state.borrow_mut();
            let fire = s.probe_at.as_ref().filter(|at| due(at)).map(|at| at.0);
            if fire.is_some() {
                s.probe_at = None;
            }
            fire.filter(|id| s.is_live(*id) && s.ready)
        };
        if probe.is_some() {
            self.rotate("probe timeout");
        }
        let late = self
            .inner
            .state
            .borrow()
            .rotation
            .as_ref()
            .is_some_and(|r| !r.conn.ready && r.deadline <= now);
        if late {
            self.fail_rotation("timed out");
        }
        self.tick();
    }

    fn tick(&self) {
        let tick = Tick {
            now_ms: self.timer_now(),
            ready: self.inner.state.borrow().ready,
        };
        let handler = self.inner.on_tick.borrow().clone();
        if let Some(handler) = handler {
            handler(tick);
        }
    }
}

/// A text message as a relay control object; `None` when over the size limit or not JSON.
fn control_json(data: &str) -> Option<Value> {
    (data.len() <= MAX_CONTROL_BYTES)
        .then(|| serde_json::from_str::<Value>(data).ok())
        .flatten()
        .filter(|v| !v.is_null())
}

fn control_message(msg: &Value) -> Option<RelayControlMessage> {
    let peer = || {
        msg.get("peer")
            .and_then(Value::as_u64)
            .and_then(|p| u32::try_from(p).ok())
    };
    match msg.get("t").and_then(Value::as_str)? {
        "peer-joined" => peer().map(|peer| RelayControlMessage::PeerJoined { peer }),
        "peer-left" => peer().map(|peer| RelayControlMessage::PeerLeft { peer }),
        "room-closed" => Some(RelayControlMessage::RoomClosed),
        _ => None,
    }
}

fn is_auth_ok(data: &str) -> bool {
    control_json(data).is_some_and(|v| v.get("t").and_then(Value::as_str) == Some("auth-ok"))
}
