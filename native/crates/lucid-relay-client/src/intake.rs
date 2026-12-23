// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Where a share's sealed messages come in, over the relay and over a direct channel alike (no TS original).
//! One [`Intake`] serves the whole share: it takes each message once, counts a guest's frames and bytes before
//! it decrypts them, and keeps count of what does not decrypt.
//!
//! The numbers here and the cases in `diff/share_cases.json` are the contract with the TypeScript end.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use crate::crypto::{CryptoError, ENVELOPE_HEADER_LENGTH, IV_LENGTH, RoomKey, open, seal};
use crate::frames::{Access, Frame, read_frame};
use crate::relay_client::{MAX_ENVELOPE_BYTES, Role};
use crate::support::Clock;

/// Messages one end remembers, by their IV: 40 a second without a pause for 12 hours are 1728000. It is what a
/// hash table of 2^21 places holds at 7/8 full, 13 bytes a place: 26 MiB at most, and less until then.
pub const MAX_SEEN_MESSAGES: usize = 1_835_008;

/// The frame that does not decrypt at which the host treats its number as left.
pub const MAX_FAILED_FRAMES: u32 = 8;

/// Numbers with limits of their own; a frame from one more is dropped.
pub const MAX_NUMBERS: usize = 128;

const KIB: f64 = 1024.0;
const MIB: f64 = 1024.0 * KIB;

/// A number that has not joined, or watches: a `hello`, a `watch` and ten signals at once.
const GUEST_FRAMES: Rate = Rate::new(20.0, 5.0);
const GUEST_BYTES: Rate = Rate::new(256.0 * KIB, 32.0 * KIB);
/// An edit guest: two of the largest messages at once.
const EDITOR_FRAMES: Rate = Rate::new(40.0, 5.0);
const EDITOR_BYTES: Rate = Rate::new(16.0 * MIB, MIB);
/// Everyone but the edit guests together: a room of 16 (the relay's default) joining at once fits.
const SHARED_FRAMES: Rate = Rate::new(400.0, 100.0);
const SHARED_BYTES: Rate = Rate::new(4.0 * MIB, MIB);
/// What a frame that makes the host send a replay costs on top of the 1 every frame costs.
const REPLAY_EXTRA: f64 = 4.0;

#[derive(Clone, Copy)]
struct Rate {
    burst: f64,
    per_second: f64,
}

impl Rate {
    const fn new(burst: f64, per_second: f64) -> Self {
        Self { burst, per_second }
    }
}

struct Bucket {
    left: f64,
    rate: Rate,
}

impl Bucket {
    fn new(rate: Rate) -> Self {
        Self {
            left: rate.burst,
            rate,
        }
    }
    fn refill(&mut self, seconds: f64) {
        self.left = (self.left + seconds * self.rate.per_second).min(self.rate.burst);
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
    at_ms: i64,
}

impl Limit {
    fn new(frames: Rate, bytes: Rate, now_ms: i64) -> Self {
        Self {
            frames: Bucket::new(frames),
            bytes: Bucket::new(bytes),
            at_ms: now_ms,
        }
    }

    /// Takes both or neither.
    fn take(&mut self, frames: f64, bytes: f64, now_ms: i64) -> bool {
        #[expect(
            clippy::as_conversions,
            clippy::cast_precision_loss,
            reason = "an elapsed time loses nothing that matters to a rate limit"
        )]
        let seconds = now_ms.saturating_sub(self.at_ms).max(0) as f64 / 1000.0;
        self.at_ms = now_ms;
        self.frames.refill(seconds);
        self.bytes.refill(seconds);
        let granted = self.frames.left >= frames && self.bytes.left >= bytes;
        if granted {
            self.frames.left -= frames;
            self.bytes.left -= bytes;
        }
        granted
    }
}

/// What the host keeps for one number until the relay says it left or the relay connection is replaced.
struct Number {
    limit: Limit,
    /// `None` until it joins.
    access: Option<Access>,
    failed: u32,
    told: bool,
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
    notices: Vec<Notice>,
}

impl State {
    /// False when `seen` is full: nothing leaves it to make room.
    fn remember(&mut self, iv: [u8; IV_LENGTH], max: usize) -> bool {
        if self.seen.len() >= max {
            self.full = true;
            return false;
        }
        self.seen.insert(iv);
        true
    }

    /// Charges a number, and with it everyone's limit unless it is an edit guest.
    fn admit(&mut self, peer: u32, frames: f64, bytes: f64, now_ms: i64) -> bool {
        if self.numbers.len() >= MAX_NUMBERS && !self.numbers.contains_key(&peer) {
            return false;
        }
        let number = self.numbers.entry(peer).or_insert_with(|| Number {
            limit: Limit::new(GUEST_FRAMES, GUEST_BYTES, now_ms),
            access: None,
            failed: 0,
            told: false,
        });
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

fn size(bytes: usize) -> f64 {
    f64::from(u32::try_from(bytes).unwrap_or(u32::MAX))
}

impl Intake {
    /// An intake that remembers [`MAX_SEEN_MESSAGES`].
    #[must_use]
    pub fn new(role: Role, key: RoomKey, clock: Clock) -> Self {
        Self::with_max_seen(role, key, clock, MAX_SEEN_MESSAGES)
    }

    /// An intake that remembers `max_seen` messages, at most [`MAX_SEEN_MESSAGES`].
    #[must_use]
    pub fn with_max_seen(role: Role, key: RoomKey, clock: Clock, max_seen: usize) -> Self {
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
                    notices: Vec::new(),
                }),
            }),
        }
    }

    /// Seals a frame for sending.
    ///
    /// # Errors
    ///
    /// As [`crate::crypto::seal`].
    pub(crate) fn seal(&self, frame: &Frame) -> Result<Vec<u8>, CryptoError> {
        seal(&self.inner.key, frame)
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
                    s.shared.take(1.0, size(sealed.len()), now);
                }
                return Ok(None);
            }
            if host && !s.admit(from, 1.0, size(sealed.len()), now) {
                return Ok(None);
            }
        }
        let (Some(iv), Ok(plain)) = (iv, open(&self.inner.key, sealed)) else {
            return self.failed(from);
        };
        let remembered = self
            .inner
            .state
            .borrow_mut()
            .remember(*iv, self.inner.max_seen);
        // The host goes on for its viewers and refuses writes; a guest joins again.
        if !remembered && !host {
            return Ok(None);
        }
        read_frame(&plain).or_else(|_| self.failed(from))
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
        self.inner
            .state
            .borrow_mut()
            .admit(peer, REPLAY_EXTRA, 0.0, now)
    }

    /// A number has joined.
    pub(crate) fn joined(&self, peer: u32, access: Access) {
        if let Some(number) = self.inner.state.borrow_mut().numbers.get_mut(&peer) {
            number.access = Some(access);
            if access == Access::Edit {
                number.limit.frames.raise(EDITOR_FRAMES);
                number.limit.bytes.raise(EDITOR_BYTES);
            }
        }
    }

    /// The relay says a number left.
    pub(crate) fn left(&self, peer: u32) {
        self.inner.state.borrow_mut().numbers.remove(&peer);
    }

    /// A new relay connection: numbers start again, what was seen stays. A guest whose memory was full has just
    /// joined again.
    pub(crate) fn reconnected(&self) {
        let mut s = self.inner.state.borrow_mut();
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
}

impl PeerSeal {
    pub(crate) fn new(intake: Intake, peer: u32) -> Self {
        Self { intake, peer }
    }

    /// Seals a frame for the channel.
    ///
    /// # Errors
    ///
    /// As [`crate::crypto::seal`].
    pub fn seal(&self, frame: &Frame) -> Result<Vec<u8>, CryptoError> {
        self.intake.seal(frame)
    }

    /// Reads one message from the channel. `Ok(None)`: there is nothing to act on.
    ///
    /// # Errors
    ///
    /// [`Unreadable`] on a guest: close the channel, the session goes on over the relay.
    pub fn open(&self, sealed: &[u8]) -> Result<Option<Frame>, Unreadable> {
        self.intake.open(self.peer, sealed)
    }
}
