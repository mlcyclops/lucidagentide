// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Where a share's sealed messages come in, over the relay and over a direct channel alike (no TS original).
//! One [`Intake`] serves the whole share: it takes each message that can change something once, counts a guest's
//! frames and bytes before it decrypts them, and keeps count of what does not decrypt.
//!
//! The numbers here and the cases in `diff/share_cases.json` are the contract with the TypeScript end.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use crate::crypto::{CryptoError, ENVELOPE_HEADER_LENGTH, EndKey, IV_LENGTH, RoomKey, open, seal};
use crate::frames::{Access, Frame, GuestFrame, HostFrame, read_frame};
use crate::relay_client::{MAX_ENVELOPE_BYTES, Role};
use crate::support::Clock;

/// Messages one end remembers, by their IV. It is what a hash table of 2^21 places holds at 7/8 full, 13 bytes a
/// place.
pub const MAX_SEEN_MESSAGES: usize = 1_835_008;

/// The frame that does not decrypt at which the host treats its number as left.
pub const MAX_FAILED_FRAMES: u32 = 8;

/// Numbers with limits of their own; a frame from one more is dropped.
pub const MAX_NUMBERS: usize = 128;

/// The largest sealed message, without its number, that is free as the first one of a new number.
pub const FIRST_FRAME_BYTES: usize = 4 * 1024;

const KIB: f64 = 1024.0;
const MIB: f64 = 1024.0 * KIB;

/// Free first frames of all new numbers together.
pub const FIRST_FRAMES: Rate = Rate::new(500.0, 500.0);
/// A number that has not joined, or watches: a `hello`, a `watch` and ten signals at once.
pub const GUEST_FRAMES: Rate = Rate::new(20.0, 5.0);
/// Its bytes.
pub const GUEST_BYTES: Rate = Rate::new(256.0 * KIB, 32.0 * KIB);
/// An edit guest: two of the largest messages at once.
pub const EDITOR_FRAMES: Rate = Rate::new(40.0, 5.0);
/// Its bytes.
pub const EDITOR_BYTES: Rate = Rate::new(16.0 * MIB, MIB);
/// Everyone but the edit guests together.
pub const SHARED_FRAMES: Rate = Rate::new(400.0, 100.0);
/// Their bytes.
pub const SHARED_BYTES: Rate = Rate::new(4.0 * MIB, MIB);
/// What a frame that makes the host send a replay costs.
pub const REPLAY_FRAMES: f64 = 5.0;

/// A limit: what may come at once, and what comes back each second.
#[derive(Debug, Clone, Copy, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "two numbers")]
pub struct Rate {
    /// At once.
    pub burst: f64,
    /// Each second.
    pub per_second: f64,
}

impl Rate {
    const fn new(burst: f64, per_second: f64) -> Self {
        Self { burst, per_second }
    }
}

struct Bucket {
    left: f64,
    rate: Rate,
    at_ms: i64,
}

impl Bucket {
    fn new(rate: Rate, now_ms: i64) -> Self {
        Self {
            left: rate.burst,
            rate,
            at_ms: now_ms,
        }
    }
    fn refill(&mut self, now_ms: i64) {
        #[expect(
            clippy::as_conversions,
            clippy::cast_precision_loss,
            reason = "an elapsed time loses nothing that matters to a rate limit"
        )]
        let seconds = now_ms.saturating_sub(self.at_ms).max(0) as f64 / 1000.0;
        self.at_ms = now_ms;
        self.left = (self.left + seconds * self.rate.per_second).min(self.rate.burst);
    }
    fn take(&mut self, amount: f64, now_ms: i64) -> bool {
        self.refill(now_ms);
        let granted = self.left >= amount;
        if granted {
            self.left -= amount;
        }
        granted
    }
    /// Raises the rate, with the difference in hand. It never goes down.
    fn raise(&mut self, rate: Rate) {
        if rate.burst > self.rate.burst {
            self.left += rate.burst - self.rate.burst;
            self.rate = rate;
        }
    }
}

struct Limit {
    frames: Bucket,
    bytes: Bucket,
}

impl Limit {
    fn new(frames: Rate, bytes: Rate, now_ms: i64) -> Self {
        Self {
            frames: Bucket::new(frames, now_ms),
            bytes: Bucket::new(bytes, now_ms),
        }
    }

    /// Takes both or neither.
    fn take(&mut self, frames: f64, bytes: f64, now_ms: i64) -> bool {
        self.bytes.refill(now_ms);
        self.bytes.left >= bytes
            && self.frames.take(frames, now_ms)
            && self.bytes.take(bytes, now_ms)
    }
}

/// What the host keeps for one number until the relay says it left or the relay connection is replaced.
struct Number {
    limit: Limit,
    /// `None` until it joins.
    access: Option<Access>,
    failed: u32,
    told: bool,
    /// The frame being handled is its free first one.
    free: bool,
}

impl Number {
    fn new(now_ms: i64) -> Self {
        Self {
            limit: Limit::new(GUEST_FRAMES, GUEST_BYTES, now_ms),
            access: None,
            failed: 0,
            told: false,
            free: false,
        }
    }
}

/// Something the socket has to do for the intake.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Notice {
    /// Tell this number that it was over its limit, once until it is served again.
    TooMany { peer: u32, joined: bool },
    /// Treat this number as left.
    Left { peer: u32 },
}

struct State {
    seen: HashSet<[u8; IV_LENGTH]>,
    /// A message came that could not be remembered.
    full: bool,
    numbers: HashMap<u32, Number>,
    shared: Limit,
    first: Bucket,
    notices: Vec<Notice>,
    /// The host: what a hello has to present to write.
    write_token: Option<String>,
    /// Relay connections that replaced another one.
    room: u64,
    opened: bool,
    /// The guest: the host has welcomed it, and has not said goodbye.
    hosted: bool,
}

impl State {
    /// Charges a number, and with it everyone's limit unless it is an edit guest.
    fn admit(&mut self, peer: u32, frames: f64, bytes: f64, now_ms: i64) -> bool {
        let number = self
            .numbers
            .entry(peer)
            .or_insert_with(|| Number::new(now_ms));
        number.free = false;
        let granted = number.limit.take(frames, bytes, now_ms)
            && (number.access == Some(Access::Edit) || self.shared.take(frames, bytes, now_ms));
        if !granted && !number.told {
            self.notices.push(Notice::TooMany {
                peer,
                joined: number.access.is_some(),
            });
        }
        number.told = !granted;
        granted
    }

    /// Charges a message from the wire. The first one of a new number is free when it is small.
    fn admit_message(&mut self, peer: u32, size: usize, now_ms: i64) -> bool {
        let new = !self.numbers.contains_key(&peer);
        if new && self.numbers.len() >= MAX_NUMBERS {
            return false;
        }
        if new && size <= FIRST_FRAME_BYTES && self.first.take(1.0, now_ms) {
            self.admit(peer, 0.0, 0.0, now_ms);
            if let Some(number) = self.numbers.get_mut(&peer) {
                number.free = true;
            }
            return true;
        }
        self.admit(peer, 1.0, float(size), now_ms)
    }
}

struct Inner {
    role: Role,
    key: RoomKey,
    clock: Clock,
    max_seen: usize,
    state: RefCell<State>,
}

/// A message that does not open under the room key, on the guest's side: the end of that path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a marker")]
pub struct Unreadable;

/// One end's intake. A handle: clones share it.
#[derive(Clone)]
pub struct Intake {
    inner: Rc<Inner>,
}

impl std::fmt::Debug for Intake {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = self.inner.state.borrow();
        f.debug_struct("Intake")
            .field("role", &self.inner.role)
            .field("seen", &s.seen.len())
            .field("full", &s.full)
            .finish_non_exhaustive()
    }
}

fn float(bytes: usize) -> f64 {
    f64::from(u32::try_from(bytes).unwrap_or(u32::MAX))
}

impl Intake {
    /// The intake of a share that starts now, or of a guest, by the kind of its key. It remembers
    /// [`MAX_SEEN_MESSAGES`].
    #[must_use]
    pub fn new<K: EndKey>(key: K, clock: Clock) -> Self {
        Self::with_max_seen(K::ROLE, key.into_room_key(), clock, MAX_SEEN_MESSAGES)
    }

    /// An intake that remembers `max_seen` messages, at most [`MAX_SEEN_MESSAGES`].
    pub(crate) fn with_max_seen(role: Role, key: RoomKey, clock: Clock, max_seen: usize) -> Self {
        let now = clock();
        Self {
            inner: Rc::new(Inner {
                role,
                key,
                clock,
                max_seen: max_seen.min(MAX_SEEN_MESSAGES),
                state: RefCell::new(State {
                    seen: HashSet::new(),
                    full: false,
                    numbers: HashMap::new(),
                    shared: Limit::new(SHARED_FRAMES, SHARED_BYTES, now),
                    first: Bucket::new(FIRST_FRAMES, now),
                    notices: Vec::new(),
                    write_token: None,
                    room: 0,
                    opened: false,
                    hosted: false,
                }),
            }),
        }
    }

    /// What a hello has to present to write; `None`: nobody writes.
    pub(crate) fn set_write_token(&self, token: Option<String>) {
        self.inner.state.borrow_mut().write_token = token;
    }

    /// Whether `presented` is the write token.
    pub(crate) fn token_matches(&self, presented: Option<&str>) -> bool {
        match (&self.inner.state.borrow().write_token, presented) {
            (Some(want), Some(got)) if want.len() == got.len() => {
                want.bytes()
                    .zip(got.bytes())
                    .fold(0, |diff, (a, b)| diff | (a ^ b))
                    == 0
            }
            _ => false,
        }
    }

    /// Seals a frame for sending.
    ///
    /// # Errors
    ///
    /// As [`crate::crypto::seal`], and [`CryptoError::TooLong`] for a message the other end would not read.
    pub(crate) fn seal(&self, frame: &Frame) -> Result<Vec<u8>, CryptoError> {
        let sealed = seal(&self.inner.key, frame)?;
        if sealed.len() > MAX_ENVELOPE_BYTES - ENVELOPE_HEADER_LENGTH {
            return Err(CryptoError::TooLong);
        }
        Ok(sealed)
    }

    /// Reads one sealed message from number `from`. `Ok(None)`: there is nothing to act on.
    ///
    /// # Errors
    ///
    /// [`Unreadable`] for a guest when the message does not open or is not JSON. The host drops and counts it.
    pub(crate) fn open(&self, from: u32, sealed: &[u8]) -> Result<Option<Frame>, Unreadable> {
        let host = self.inner.role == Role::Host;
        // 0 is the host itself, and "everyone" when sending.
        if (host && from == 0) || sealed.len() > MAX_ENVELOPE_BYTES - ENVELOPE_HEADER_LENGTH {
            return Ok(None);
        }
        let iv = sealed.first_chunk::<IV_LENGTH>();
        {
            let now = (self.inner.clock)();
            let mut s = self.inner.state.borrow_mut();
            if iv.is_some_and(|iv| s.seen.contains(iv)) {
                if host {
                    s.shared.take(1.0, float(sealed.len()), now);
                }
                return Ok(None);
            }
            if host && !s.admit_message(from, sealed.len(), now) {
                return Ok(None);
            }
        }
        let (Some(iv), Ok(plain)) = (iv, open(&self.inner.key, sealed)) else {
            return self.failed(from);
        };
        match read_frame(&plain) {
            Ok(Some(frame)) if host => Ok(self.take_from_guest(from, *iv, frame)),
            Ok(Some(frame)) => Ok(self.take_from_host(*iv, frame)),
            Ok(None) => Ok(None),
            Err(_) => self.failed(from),
        }
    }

    /// The host's side: remembers what a repeat could do something with. What it cannot remember loses its `wid`,
    /// so the guest is not asked to send it again.
    fn take_from_guest(&self, from: u32, iv: [u8; IV_LENGTH], frame: Frame) -> Option<Frame> {
        let max = self.inner.max_seen;
        let room = match &frame {
            Frame::Guest(GuestFrame::Hello { write_token, .. }) => {
                if !self.token_matches(write_token.as_deref()) {
                    return Some(frame);
                }
                // A hello with the token finds a place in a full set too.
                2 * MAX_SEEN_MESSAGES
            }
            Frame::Guest(GuestFrame::Watch { .. }) | Frame::Signal(_) | Frame::Host(_) => {
                return Some(frame);
            }
            Frame::Guest(_) | Frame::Write { .. } => {
                let s = self.inner.state.borrow();
                let number = s.numbers.get(&from);
                if number.is_some_and(|n| n.access == Some(Access::Edit)) {
                    max
                } else {
                    max / 2
                }
            }
        };
        let mut s = self.inner.state.borrow_mut();
        if s.seen.len() < room {
            return s.seen.insert(iv).then_some(frame);
        }
        match frame {
            Frame::Guest(GuestFrame::Hello { .. }) => None,
            frame => {
                s.full |= room == max;
                Some(match frame {
                    Frame::Write { frame, .. } => Frame::Guest(frame),
                    frame => frame,
                })
            }
        }
    }

    fn take_from_host(&self, iv: [u8; IV_LENGTH], frame: Frame) -> Option<Frame> {
        let mut s = self.inner.state.borrow_mut();
        if s.seen.len() >= self.inner.max_seen {
            s.full = true;
            return None;
        }
        if !s.seen.insert(iv) {
            return None;
        }
        match &frame {
            Frame::Host(HostFrame::Welcome(_)) => s.hosted = true,
            Frame::Host(HostFrame::Bye { .. }) => s.hosted = false,
            _ => {}
        }
        Some(frame)
    }

    /// The guest: the host has welcomed it, and has not said goodbye.
    pub(crate) fn has_host(&self) -> bool {
        self.inner.state.borrow().hosted
    }

    fn failed(&self, from: u32) -> Result<Option<Frame>, Unreadable> {
        if self.inner.role == Role::Guest {
            return Err(Unreadable);
        }
        let mut s = self.inner.state.borrow_mut();
        if let Some(number) = s.numbers.get_mut(&from) {
            number.failed += 1;
            if number.failed >= MAX_FAILED_FRAMES {
                // Its limits stay as they are: they start afresh only when the relay says it left.
                number.failed = 0;
                number.access = None;
                s.notices.push(Notice::Left { peer: from });
            }
        }
        Ok(None)
    }

    /// Whether a message came that could not be remembered.
    #[must_use]
    pub fn is_full(&self) -> bool {
        self.inner.state.borrow().full
    }

    /// Charges what a replay costs on top of the frame that asked for it.
    pub(crate) fn admit_replay(&self, peer: u32) -> bool {
        let now = (self.inner.clock)();
        let mut s = self.inner.state.borrow_mut();
        s.numbers.get(&peer).is_some_and(|n| n.free) || s.admit(peer, REPLAY_FRAMES - 1.0, 0.0, now)
    }

    /// A number has joined, or is back with the guest it had.
    pub(crate) fn joined(&self, peer: u32, access: Access) {
        let now = (self.inner.clock)();
        let mut s = self.inner.state.borrow_mut();
        let number = s.numbers.entry(peer).or_insert_with(|| Number::new(now));
        number.access = Some(access);
        if access == Access::Edit {
            number.limit.frames.raise(EDITOR_FRAMES);
            number.limit.bytes.raise(EDITOR_BYTES);
        }
    }

    /// The relay says a number left.
    pub(crate) fn left(&self, peer: u32) {
        self.inner.state.borrow_mut().numbers.remove(&peer);
    }

    /// A new relay connection: numbers start again, and the direct channels of the one before are over. A guest
    /// whose set was full starts a new one here; the host never does.
    pub(crate) fn reconnected(&self) {
        let mut s = self.inner.state.borrow_mut();
        if std::mem::replace(&mut s.opened, true) {
            s.room += 1;
        }
        s.numbers.clear();
        s.notices.clear();
        if self.inner.role == Role::Guest && s.full {
            s.seen = HashSet::new();
            s.full = false;
        }
    }

    pub(crate) fn take_notices(&self) -> Vec<Notice> {
        std::mem::take(&mut self.inner.state.borrow_mut().notices)
    }
}

/// One end of a direct channel's way through the share's [`Intake`]. The channel never holds the room key.
#[derive(Debug, Clone)]
pub struct PeerSeal {
    intake: Intake,
    peer: u32,
    /// The relay connection the channel was made on.
    room: u64,
}

impl PeerSeal {
    pub(crate) fn new(intake: Intake, peer: u32) -> Self {
        let room = intake.inner.state.borrow().room;
        Self { intake, peer, room }
    }

    /// Seals a frame for the channel.
    ///
    /// # Errors
    ///
    /// As [`crate::crypto::seal`], and [`CryptoError::TooLong`] for a message the other end would not read.
    pub fn seal(&self, frame: &Frame) -> Result<Vec<u8>, CryptoError> {
        self.intake.seal(frame)
    }

    /// Reads one message from the channel. `Ok(None)`: there is nothing to act on, as for everything that comes
    /// after the relay connection was replaced.
    ///
    /// # Errors
    ///
    /// [`Unreadable`] on a guest: close the channel, the session goes on over the relay.
    pub fn open(&self, sealed: &[u8]) -> Result<Option<Frame>, Unreadable> {
        if self.intake.inner.state.borrow().room != self.room {
            return Ok(None);
        }
        self.intake.open(self.peer, sealed)
    }
}
