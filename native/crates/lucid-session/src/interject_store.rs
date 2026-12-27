// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/interject_store.ts` (P-INTERJECT.1, ADR-0414, P-OWN.1): notes typed while a turn
//! is running wait here until the target's omp child polls at its next tool result, or until the
//! target's next prompt carries them. Peer notes (agent to agent) use a second queue. No I/O: the
//! HTTP surface belongs to the caller, which holds one [`InterjectStore`] and may share it between
//! threads.

use crate::util::{js_trim, len_utf16};
use lucid_base::health_watch::HEALTH_PROBE_NOTE;
use std::collections::HashMap;
use std::fmt;
use std::sync::{Mutex, MutexGuard, mpsc};
use std::time::Duration;

const MAX_NOTES_PER_TARGET: usize = 8;
/// In UTF-16 code units, as TS `length`.
const MAX_NOTE_UNITS: usize = 4000;

/// The marker a carried note opens with. It says when the note was written, so the model does not
/// read an older note as part of the request that follows. Session titles and search text strip it.
pub const CARRIED_MARKER: &str = "[LUCID OPERATOR NOTE - sent while no tool step was running, so it is delivered with this prompt; weigh it, then handle the request below]";

/// Why an operator note was not queued. [`InterjectRefusal::code`] is the wire code the renderer
/// maps; `Display` is the human-readable reason.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum InterjectRefusal {
    /// The target id is blank.
    NoTarget,
    /// The note is blank.
    Empty,
    /// The trimmed note has this many UTF-16 units, over the cap.
    TooLong(usize),
    /// No such session.
    UnknownTarget,
    /// A live push with no turn running: the caller sends the text as the next prompt instead.
    Idle,
    /// The target's queue is full.
    Cap,
}

impl InterjectRefusal {
    /// The TS `code` string.
    pub fn code(self) -> &'static str {
        match self {
            Self::NoTarget => "no-target",
            Self::Empty => "empty",
            Self::TooLong(_) => "too-long",
            Self::UnknownTarget => "unknown-target",
            Self::Idle => "idle",
            Self::Cap => "cap",
        }
    }
}

impl fmt::Display for InterjectRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoTarget => f.write_str("target required"),
            Self::Empty => f.write_str("empty note refused"),
            Self::TooLong(n) => write!(f, "note too long ({n} chars; max {MAX_NOTE_UNITS})"),
            Self::UnknownTarget => f.write_str("that session is no longer running"),
            Self::Idle => f.write_str("the turn had already ended"),
            Self::Cap => write!(
                f,
                "{MAX_NOTES_PER_TARGET} earlier notes are still waiting for the agent's next tool step"
            ),
        }
    }
}

impl std::error::Error for InterjectRefusal {}

/// Why a peer note was not queued.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PeerRefusal {
    /// The sender or the recipient is blank.
    MissingEnds,
    /// Sender and recipient are the same session.
    SelfNote,
    /// The note is blank.
    Empty,
    /// The trimmed note has this many UTF-16 units, over the cap.
    TooLong(usize),
    /// The queue of this recipient is full.
    Cap(String),
}

impl fmt::Display for PeerRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingEnds => f.write_str("from and to required"),
            Self::SelfNote => f.write_str("a session cannot check in with itself"),
            Self::Empty => f.write_str("empty note refused"),
            Self::TooLong(n) => write!(f, "note too long ({n} chars; max {MAX_NOTE_UNITS})"),
            Self::Cap(to) => write!(
                f,
                "too many pending peer notes for \"{to}\" (cap {MAX_NOTES_PER_TARGET}) - wait for the agent's next tool result to drain them"
            ),
        }
    }
}

impl std::error::Error for PeerRefusal {}

/// The caller's view of an operator note's target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TargetState {
    /// `None` means no such session; `Some(false)` means no turn is running.
    pub running: Option<bool>,
    /// The user's own push, which is refused when no turn is running. A harness note (attach,
    /// release, probe) is not live and waits for the next tool result or prompt.
    pub live: bool,
}

/// A note from one session to another. `Debug` does not print the text.
#[derive(Clone, PartialEq, Eq)]
pub struct PeerNote {
    /// Sender id.
    pub from: String,
    /// Sender display name, the id when blank.
    pub name: String,
    /// The note.
    pub text: String,
}

impl fmt::Debug for PeerNote {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PeerNote")
            .field("from", &self.from)
            .field("name", &self.name)
            .field("text_bytes", &self.text.len())
            .finish()
    }
}

/// A peer note and its place in send order.
type Queued = (u64, PeerNote);

struct Waiter {
    id: u64,
    from: String,
    tx: mpsc::Sender<Queued>,
}

#[derive(Default)]
struct Inner {
    queues: HashMap<String, Vec<String>>,
    /// Each queue in send order.
    peer_queues: HashMap<String, Vec<Queued>>,
    /// Per recipient, in registration order.
    waiters: HashMap<String, Vec<Waiter>>,
    next_waiter: u64,
    next_note: u64,
}

impl Inner {
    fn remove_waiter(&mut self, target: &str, pick: impl Fn(&Waiter) -> bool) -> Option<Waiter> {
        let list = self.waiters.get_mut(target)?;
        let i = list.iter().position(pick)?;
        let waiter = list.remove(i);
        if list.is_empty() {
            self.waiters.remove(target);
        }
        Some(waiter)
    }
}

/// The operator-note and peer-note queues, one FIFO per target ("master" or a lane id).
#[derive(Default)]
pub struct InterjectStore {
    inner: Mutex<Inner>,
}

impl fmt::Debug for InterjectStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let inner = self.lock();
        f.debug_struct("InterjectStore")
            .field("targets", &inner.queues.len())
            .field("peer_targets", &inner.peer_queues.len())
            .field("waiting", &inner.waiters.len())
            .finish()
    }
}

impl InterjectStore {
    /// An empty store.
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().expect("lock poisoned")
    }

    /// Queue one operator note for `target`.
    ///
    /// # Errors
    ///
    /// The note is not queued: blank target or note, over 4000 UTF-16 units, unknown session, a live
    /// push while idle, or 8 notes already waiting.
    pub fn add_interject(
        &self,
        target: &str,
        text: &str,
        state: Option<TargetState>,
    ) -> Result<(), InterjectRefusal> {
        let target = js_trim(target);
        if target.is_empty() {
            return Err(InterjectRefusal::NoTarget);
        }
        let note = js_trim(text);
        if note.is_empty() {
            return Err(InterjectRefusal::Empty);
        }
        let units = len_utf16(note);
        if units > MAX_NOTE_UNITS {
            return Err(InterjectRefusal::TooLong(units));
        }
        match state {
            Some(TargetState { running: None, .. }) => {
                return Err(InterjectRefusal::UnknownTarget);
            }
            Some(TargetState {
                running: Some(false),
                live: true,
            }) => return Err(InterjectRefusal::Idle),
            _ => {}
        }
        let mut inner = self.lock();
        if inner
            .queues
            .get(target)
            .is_some_and(|q| q.len() >= MAX_NOTES_PER_TARGET)
        {
            return Err(InterjectRefusal::Cap);
        }
        inner
            .queues
            .entry(target.to_owned())
            .or_default()
            .push(note.to_owned());
        Ok(())
    }

    /// The block that opens `target`'s next prompt: every waiting note behind [`CARRIED_MARKER`],
    /// drained, or `""`. A health probe is dropped: the turn it asked about is over.
    pub fn carry_pending_notes(&self, target: &str) -> String {
        let mut out = String::new();
        for note in self.drain_interjects(target) {
            if note == HEALTH_PROBE_NOTE {
                continue;
            }
            if !out.is_empty() {
                out.push_str("\n\n");
            }
            out.push_str(CARRIED_MARKER);
            out.push('\n');
            out.push_str(&note);
        }
        out
    }

    /// Return and clear every pending operator note for `target`, oldest first.
    pub fn drain_interjects(&self, target: &str) -> Vec<String> {
        self.lock()
            .queues
            .remove(js_trim(target))
            .unwrap_or_default()
    }

    /// How many operator notes wait for `target`. Does not consume them.
    pub fn pending_interject_count(&self, target: &str) -> usize {
        self.lock().queues.get(js_trim(target)).map_or(0, Vec::len)
    }

    /// Queue one peer note for `to` from `from`. A session waiting for exactly this peer takes it
    /// directly.
    ///
    /// # Errors
    ///
    /// The note is not queued: a blank end, a note to oneself, a blank or over-long note, or 8 peer
    /// notes already waiting.
    pub fn add_peer_note(
        &self,
        to: &str,
        from: &str,
        name: &str,
        text: &str,
    ) -> Result<(), PeerRefusal> {
        let (to, from) = (js_trim(to), js_trim(from));
        if to.is_empty() || from.is_empty() {
            return Err(PeerRefusal::MissingEnds);
        }
        if to == from {
            return Err(PeerRefusal::SelfNote);
        }
        let note = js_trim(text);
        if note.is_empty() {
            return Err(PeerRefusal::Empty);
        }
        let units = len_utf16(note);
        if units > MAX_NOTE_UNITS {
            return Err(PeerRefusal::TooLong(units));
        }
        let name = js_trim(name);
        let entry = PeerNote {
            from: from.to_owned(),
            name: if name.is_empty() { from } else { name }.to_owned(),
            text: note.to_owned(),
        };
        let mut inner = self.lock();
        let entry = (inner.next_note, entry);
        inner.next_note += 1;
        let entry = match inner.remove_waiter(to, |w| w.from == from) {
            // A send cannot fail while `PeerReply` unregisters under this lock before dropping the
            // receiver; if it ever does, the note is queued rather than lost.
            Some(waiter) => match waiter.tx.send(entry) {
                Ok(()) => return Ok(()),
                Err(mpsc::SendError(entry)) => entry,
            },
            None => entry,
        };
        if inner
            .peer_queues
            .get(to)
            .is_some_and(|q| q.len() >= MAX_NOTES_PER_TARGET)
        {
            return Err(PeerRefusal::Cap(to.to_owned()));
        }
        inner
            .peer_queues
            .entry(to.to_owned())
            .or_default()
            .push(entry);
        Ok(())
    }

    /// Return and clear every pending peer note for `target`, oldest first.
    pub fn drain_peer_notes(&self, target: &str) -> Vec<PeerNote> {
        self.lock()
            .peer_queues
            .remove(js_trim(target))
            .map(|queue| queue.into_iter().map(|(_, note)| note).collect())
            .unwrap_or_default()
    }

    /// Ask for the next note to `target` from `from`. A queued one is taken at once; otherwise the
    /// wait is registered now, so a note added before [`PeerReply::wait`] is not missed. Blank ends
    /// answer `None`.
    pub fn await_peer_reply(&self, target: &str, from: &str) -> PeerReply<'_> {
        let (target, from) = (js_trim(target), js_trim(from));
        let reply = |state| PeerReply { store: self, state };
        if target.is_empty() || from.is_empty() {
            return reply(Reply::Done);
        }
        let mut inner = self.lock();
        if let Some(queue) = inner.peer_queues.get_mut(target)
            && let Some(i) = queue.iter().position(|(_, n)| n.from == from)
        {
            let note = queue.remove(i);
            if queue.is_empty() {
                inner.peer_queues.remove(target);
            }
            return reply(Reply::Ready {
                target: target.to_owned(),
                note,
            });
        }
        let (tx, rx) = mpsc::channel();
        let id = inner.next_waiter;
        inner.next_waiter += 1;
        inner
            .waiters
            .entry(target.to_owned())
            .or_default()
            .push(Waiter {
                id,
                from: from.to_owned(),
                tx,
            });
        PeerReply {
            store: self,
            state: Reply::Waiting {
                target: target.to_owned(),
                id,
                rx,
            },
        }
    }
}

enum Reply {
    /// Nothing to hand out.
    Done,
    /// A note taken from `target`'s queue, not yet handed out.
    Ready { target: String, note: Queued },
    Waiting {
        target: String,
        id: u64,
        rx: mpsc::Receiver<Queued>,
    },
}

/// A pending [`InterjectStore::await_peer_reply`]. Dropping it cancels the wait; a note it holds
/// and never handed out goes back to its place in the queue.
pub struct PeerReply<'a> {
    store: &'a InterjectStore,
    state: Reply,
}

impl fmt::Debug for PeerReply<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PeerReply")
            .field("waiting", &matches!(self.state, Reply::Waiting { .. }))
            .finish()
    }
}

impl PeerReply<'_> {
    /// Block for up to `timeout` for the note; `None` when none came.
    pub fn wait(mut self, timeout: Duration) -> Option<PeerNote> {
        match std::mem::replace(&mut self.state, Reply::Done) {
            Reply::Done => None,
            Reply::Ready {
                note: (_, note), ..
            } => Some(note),
            Reply::Waiting { target, id, rx } => rx
                .recv_timeout(timeout)
                .ok()
                .or_else(|| {
                    self.store.lock().remove_waiter(&target, |w| w.id == id);
                    // A note sent between the timeout and the unregistration is still delivered.
                    rx.try_recv().ok()
                })
                .map(|(_, note)| note),
        }
    }
}

impl Drop for PeerReply<'_> {
    fn drop(&mut self) {
        let state = std::mem::replace(&mut self.state, Reply::Done);
        if matches!(state, Reply::Done) {
            return;
        }
        // A poisoned lock means another thread already panicked; a destructor must not.
        let Ok(mut inner) = self.store.inner.lock() else {
            return;
        };
        let (target, note) = match state {
            Reply::Done => return,
            Reply::Ready { target, note } => (target, note),
            Reply::Waiting { target, id, rx } => {
                // Sends happen under this lock, so after this none is coming.
                inner.remove_waiter(&target, |w| w.id == id);
                let Ok(note) = rx.try_recv() else {
                    return;
                };
                (target, note)
            }
        };
        // Past the cap if need be: the sender was told the note is queued.
        let queue = inner.peer_queues.entry(target).or_default();
        let at = queue.partition_point(|(sent, _)| *sent < note.0);
        queue.insert(at, note);
    }
}
