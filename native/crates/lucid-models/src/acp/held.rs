// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The agent under a `lucid-holder` that owns its process (ADR-0534), so a turn survives an engine
//! restart. The link to the holder (`desktop/lane_holder.ts`) implements [`HeldIo`].
//!
//! # Threads
//!
//! | thread | may call |
//! | --- | --- |
//! | the link's reader, one per link | [`HeldSink`], in wire order, `closed` last |
//! | the reconnect thread, one per close | [`HeldIo::reconnect`], `resume` of the new link, the sends that waited |
//! | any other, also a handler | every [`AcpClient`] method |
//!
//! The client makes the replay part of the reader's work: `resume` may call the sink before it
//! returns. A `closed` that comes from another thread than the reader is taken note of at once (the
//! link says nothing more, sends wait) and acted on when the running handler returned.
//!
//! # Locks
//!
//! | lock | guards |
//! | --- | --- |
//! | `state` | who is spoken to, what was handled, what waits, whether the client ended |
//! | `send_order` | the order of sends: held across the calls of [`HeldIo`] that send |
//! | `child` | this process's child, from the check that one may start until it is stored |
//! | `stopping` | whose `stop()` runs |
//!
//! `send_order` or `child` is taken before `state`, never after it and never both. No handler, no
//! `launch` and no [`HeldIo`] call runs under `state`. From that follows:
//!
//! - A link decides alone whether it accepts a send or is closed; the client cannot know it earlier.
//!   What it refuses waits for the next link, in order.
//! - A link speaks for the agent only while it is `held` and not `link_closed`, and `held` changes
//!   only when no line of the old link is being handled. So no line is handled twice.
//! - One agent per client: `State::agent` is claimed under `state` before anything is launched.
//! - Every link handed to a client is in `unended` until its end is confirmed, and `stop()` goes by
//!   that list, not by what it answered before.

use std::ffi::OsString;
use std::fmt;
use std::path::Path;
use std::sync::Arc;
use std::sync::Weak;
use std::thread;
use std::time::Duration;

use super::process::{HandlerGuard, now_iso};
use super::{AcpClient, AcpSpawn, Agent, Inner, Queued, locked, pipe};

/// A connection to a holder. Frames wait until [`resume`](Self::resume), so the client is wired
/// before the replay arrives.
pub trait HeldIo: Send + Sync {
    /// The agent's pid.
    fn child_pid(&self) -> u32;
    /// Offset one past the last stdout byte delivered.
    fn offset(&self) -> u64;
    /// Deliver the frames to `sink`. It may come after [`detach`](Self::detach) or
    /// [`send_kill`](Self::send_kill) from another thread, and must not undo them.
    fn resume(&self, sink: HeldSink);
    /// Send bytes to the agent's stdin. False: refused, nothing was sent, because this link is
    /// closed or let go of. A link that closed also calls [`HeldSink::closed`], before or after
    /// refusing; what it refused waits for that.
    ///
    /// This, [`trim`](Self::trim) and [`keep_for`](Self::keep_for) queue and return at once: a
    /// request's timeout runs only once its write returned. They must not call the sink.
    #[must_use = "a refused send is lost unless it is kept"]
    fn write(&self, data: &str) -> bool;
    /// The holder may forget stdout before `offset`. False as for [`write`](Self::write).
    #[must_use = "a refused send is lost unless it is kept"]
    fn trim(&self, offset: u64) -> bool;
    /// How long the holder keeps the agent with no engine attached. False as for
    /// [`write`](Self::write).
    #[must_use = "a refused send is lost unless it is kept"]
    fn keep_for(&self, keep: Duration) -> bool;
    /// Tell the holder to end the agent's tree and itself. It must not wait for the answer.
    fn send_kill(&self);
    /// Wait for the end [`send_kill`](Self::send_kill) asked for; true once confirmed. Bounded by
    /// the link. A link that was already closed or let go of asks again on a new connection here.
    /// Both may be called again after a failure.
    fn confirm_kill(&self) -> bool;
    /// Let go and leave the agent running.
    fn detach(&self);
    /// A new connection to the same holder, replaying stdout from `from`. Bounded by the link.
    ///
    /// # Errors
    /// Why the holder could not be reached again.
    fn reconnect(&self, from: u64) -> Result<Arc<dyn HeldIo>, String>;
}

/// Where a [`HeldIo`] delivers what the holder sends. It holds no reference that keeps the client
/// alive.
#[derive(Clone)]
pub struct HeldSink {
    client: Weak<Inner>,
    io: Weak<dyn HeldIo>,
}

impl fmt::Debug for HeldSink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HeldSink").finish_non_exhaustive()
    }
}

impl HeldSink {
    /// The client and the link, while either exists.
    fn ends(&self) -> Option<(Arc<Inner>, Arc<dyn HeldIo>)> {
        Some((self.client.upgrade()?, self.io.upgrade()?))
    }

    /// Stdout bytes, and the holder's offset after them.
    pub fn stdout(&self, chunk: &[u8], end_offset: u64) {
        let Some((client, io)) = self.ends() else {
            return;
        };
        {
            let mut state = client.state();
            if !state.hears(&io) {
                return;
            }
            state.held_end = end_offset;
            state.held_lines.push(chunk);
            // The call that is handling lines goes on with these.
            if state.handling.is_some() {
                return;
            }
            state.handling = Some(0);
        }
        let _guard = HandlerGuard(&client);
        client.started();
        loop {
            // One line at a time: what is still buffered is what has not been handled.
            let line = {
                let mut state = client.state();
                let before = state.held_lines.pending();
                let line = state.held_lines.next();
                state.handling = Some(before - state.held_lines.pending());
                if let Ok(None) = line {
                    state.handling = None;
                    if state.link_closed {
                        break;
                    }
                }
                line
            };
            match line {
                Ok(Some(line)) => client.handle(&line),
                Ok(None) => return,
                Err(pipe::TooLong) => {
                    client.die("acp: the agent sent a message over 64 MiB", None);
                    return;
                }
            }
        }
        // It closed during a handler.
        client.replace_link(&io);
    }

    /// Stderr bytes.
    pub fn stderr(&self, chunk: &[u8]) {
        if let Some((client, io)) = self.ends()
            && client.state().hears(&io)
        {
            let _guard = HandlerGuard(&client);
            client.stderr(chunk);
        }
    }

    /// The agent exited.
    pub fn exit(&self, code: i32) {
        if let Some((client, io)) = self.ends()
            && client.state().hears(&io)
        {
            client.exited(Some(code), &code.to_string());
        }
    }

    /// The holder closed the connection while nobody here let go of it. It drops a client that
    /// fell too far behind, and the agent runs on: attach again from the last handled line. A
    /// reconnect that fails, or a connection that closes again with nothing new handled, ends the
    /// client.
    pub fn closed(&self) {
        let Some((client, io)) = self.ends() else {
            return;
        };
        {
            let mut state = client.state();
            if state.dead.is_some() || !state.hears(&io) {
                return;
            }
            state.link_closed = true;
            state.reconnecting.get_or_insert_default();
            // The replay would bring the line in hand again; `stdout` goes on once it is handled.
            if state.handling.is_some() {
                return;
            }
        }
        client.replace_link(&io);
    }
}

fn consumed_offset(state: &super::State) -> u64 {
    state.held_end.saturating_sub(
        u64::try_from(state.held_lines.pending() + state.handling.unwrap_or(0)).unwrap_or(u64::MAX),
    )
}

fn reconnect(client: &Arc<Inner>, io: &Arc<dyn HeldIo>, from: u64) {
    let _guard = HandlerGuard(client);
    let next = match io.reconnect(from) {
        Ok(next) => next,
        Err(error) => {
            client.die(
                &format!(
                    "acp: the lane holder closed the connection and did not take it back ({error})"
                ),
                None,
            );
            return;
        }
    };
    let offset = next.offset();
    {
        let mut state = client.state();
        // Stopped, detached or ended meanwhile: whoever did that acts on the agent.
        if state.dead.is_some() {
            drop(state);
            next.detach();
            return;
        }
        // From here a stop or a detach acts on the new link, which reaches the same agent.
        state.unended.retain(|known| !Arc::ptr_eq(known, io));
        state.unended.push(Arc::clone(&next));
        state.hold(&next, offset);
    }
    // Sends made during the replay still queue, behind the ones already waiting.
    client.resume(&next);
    let _order = locked(&client.send_order);
    let queued = {
        let mut state = client.state();
        // The new link already closed again: its own reconnect sends what waits.
        if !state.hears(&next) {
            return;
        }
        state.reconnecting.take().unwrap_or_default()
    };
    client.send(next.as_ref(), queued);
}

impl super::State {
    /// Whether `io` is the link that speaks for the agent.
    fn hears(&self, io: &Arc<dyn HeldIo>) -> bool {
        !self.link_closed && self.held.as_ref().is_some_and(|h| Arc::ptr_eq(h, io))
    }

    /// Speak through `io` from now on. Its replay starts at a line start, so a partial line goes.
    fn hold(&mut self, io: &Arc<dyn HeldIo>, offset: u64) {
        self.held = Some(Arc::clone(io));
        self.link_closed = false;
        self.held_end = offset;
        self.held_lines = pipe::Lines::default();
        self.handling = None;
    }
}

/// What to do with a link the client was handed.
enum Handed {
    Speak,
    LetGo,
    End,
}

impl Inner {
    /// Hand `items` to the holder connection now, or to the next one while it is being made. False
    /// when the client has ended.
    pub(super) fn to_held(&self, items: Vec<Queued>) -> bool {
        let _order = locked(&self.send_order);
        let io = {
            let mut state = self.state();
            if state.dead.is_some() {
                return false;
            }
            match &mut state.reconnecting {
                Some(queue) => {
                    queue.extend(items);
                    return true;
                }
                None => state.held.clone(),
            }
        };
        let Some(io) = io else { return false };
        self.send(io.as_ref(), items)
    }

    /// Send `items` in order. From the first one `io` refuses on, they wait for the next link.
    /// False when they cannot, because the client has ended. The caller holds `send_order`.
    fn send(&self, io: &dyn HeldIo, items: Vec<Queued>) -> bool {
        let mut items = items.into_iter();
        while let Some(item) = items.next() {
            let accepted = match &item {
                Queued::Write(data) => io.write(data),
                Queued::Trim(offset) => io.trim(*offset),
                Queued::KeepFor(keep) => io.keep_for(*keep),
            };
            if accepted {
                continue;
            }
            let mut state = self.state();
            if state.dead.is_some() {
                return false;
            }
            // Nothing waits yet: whoever adds to the queue holds `send_order`.
            let queue = state.reconnecting.get_or_insert_default();
            queue.push(item);
            queue.extend(items);
            return true;
        }
        true
    }

    /// Connect to the holder again, in place of `io`, which closed.
    fn replace_link(self: &Arc<Self>, io: &Arc<dyn HeldIo>) {
        let from = {
            let mut state = self.state();
            if state.dead.is_some() {
                return;
            }
            let from = consumed_offset(&state);
            if state.reconnected_from == Some(from) {
                drop(state);
                self.die("acp: the lane holder closed the connection", None);
                return;
            }
            state.reconnected_from = Some(from);
            from
        };
        let (client, io) = (Arc::clone(self), Arc::clone(io));
        thread::spawn(move || reconnect(&client, &io, from));
    }

    /// Take `io`; true when the client speaks through it, which takes `state.agent` to be `at`:
    /// [`Agent::Launching`] for the one who claimed that, [`Agent::None`] for anybody.
    fn attach(self: &Arc<Self>, io: &Arc<dyn HeldIo>, at: Agent) -> bool {
        let offset = io.offset();
        let handed = {
            let mut state = self.state();
            if state.unended.iter().any(|known| Arc::ptr_eq(known, io)) {
                return state.held.as_ref().is_some_and(|h| Arc::ptr_eq(h, io));
            }
            // Under the lock that marks a stop: it finds the link here, or this finds the stop.
            state.unended.push(Arc::clone(io));
            let free = state.agent == at;
            if free {
                state.agent = Agent::Taken;
            }
            if state.dead.is_some() {
                if state.stopped {
                    Handed::End
                } else {
                    Handed::LetGo
                }
            } else if free {
                state.hold(io, offset);
                Handed::Speak
            } else {
                Handed::LetGo
            }
        };
        match handed {
            Handed::Speak => {
                self.resume(io);
                return true;
            }
            Handed::LetGo => io.detach(),
            // The stop() that ended this client could not know of the agent. Not confirmed: the
            // next stop() asks again.
            Handed::End => {
                io.send_kill();
                self.confirm_end(io);
            }
        }
        false
    }

    /// Wait for the end of `io`'s agent, and stop asking for it once confirmed.
    pub(super) fn confirm_end(&self, io: &Arc<dyn HeldIo>) {
        if io.confirm_kill() {
            self.state().unended.retain(|known| !Arc::ptr_eq(known, io));
        }
    }

    fn resume(self: &Arc<Self>, io: &Arc<dyn HeldIo>) {
        io.resume(HeldSink {
            client: Arc::downgrade(self),
            io: Arc::downgrade(io),
        });
    }
}

impl AcpClient {
    /// Speak to an agent a holder already runs. The replay arrives first, so any
    /// [`adopt`](Self::adopt) must be registered before this. True when the client speaks through
    /// `io`.
    ///
    /// False: a client that was stopped has ended the agent instead; one that ended otherwise, or
    /// that has its agent, has let go of the link and left the agent running. In every case a
    /// later [`stop`](Self::stop) ends the agent and answers for it.
    pub fn attach_held(&self, io: &Arc<dyn HeldIo>) -> bool {
        self.inner.attach(io, Agent::None)
    }

    /// Start the agent under a holder: `launch` gets exactly what [`start`](Self::start) would
    /// spawn, with the full child environment. A client that ended, or that has its agent,
    /// launches nothing. One that is stopped during `launch` asks for the agent's end before this
    /// returns; whether that was confirmed is what the next [`stop`](Self::stop) answers.
    ///
    /// # Errors
    /// Whatever `launch` fails with.
    pub fn start_held<E>(
        &self,
        launch: impl FnOnce(&AcpSpawn, Vec<(OsString, OsString)>) -> Result<Arc<dyn HeldIo>, E>,
    ) -> Result<(), E> {
        {
            let mut state = self.inner.state();
            if state.dead.is_some() || state.agent != Agent::None {
                return Ok(());
            }
            state.agent = Agent::Launching;
        }
        let spawn = locked(&self.inner.spawn).clone();
        let header = format!(
            "\n[acp held spawn {} cmd={} cwd={}]\n",
            now_iso(),
            spawn.cmd,
            Path::display(&spawn.cwd)
        );
        self.inner.log(header.as_bytes());
        let env = spawn.full_env();
        let io = launch(&spawn, env).inspect_err(|_| self.inner.state().agent = Agent::None)?;
        self.inner.attach(&io, Agent::Launching);
        Ok(())
    }

    /// Every held stdout byte before this offset was handled (a partial line is not).
    pub fn consumed_offset(&self) -> u64 {
        consumed_offset(&self.inner.state())
    }

    /// Tell the holder how long to keep the agent if this engine goes away, and, with `trim`, that
    /// everything handled so far may be forgotten. Nothing for a child of this process.
    pub fn hold_for(&self, keep: Duration, trim: Trim) {
        if !self.is_held() {
            return;
        }
        let mut items = Vec::new();
        if trim == Trim::Handled {
            items.push(Queued::Trim(self.consumed_offset()));
        }
        items.push(Queued::KeepFor(keep));
        self.inner.to_held(items);
    }

    /// Let go of a held agent and leave it running (the next engine reattaches). `on_exit` is not
    /// called, and waiting requests end with a "detached" error.
    pub fn detach(&self) {
        let (io, ended) = {
            // A send in progress is accepted by the link before it is let go of, or refused; a later
            // one finds the client ended.
            let mut state = self.inner.state();
            if state.dead.is_some() {
                return;
            }
            let Some(io) = state.held.clone() else { return };
            state.detached = true;
            (io, state.end("acp: detached from the lane holder"))
        };
        io.detach();
        self.inner.tell(ended, None);
    }
}

/// Whether [`AcpClient::hold_for`] also lets the holder forget what was handled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the TS boolean")]
pub enum Trim {
    /// Keep the spool.
    Keep,
    /// Forget the handled bytes (at a turn's end).
    Handled,
}
