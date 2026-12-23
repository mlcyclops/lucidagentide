// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The agent under a `lucid-holder` that owns its process (ADR-0534), so a turn survives an engine
//! restart. The link to the holder (`desktop/lane_holder.ts`) implements [`HeldIo`].

use std::ffi::OsString;
use std::fmt;
use std::path::Path;
use std::sync::Arc;
use std::sync::Weak;
use std::thread;
use std::time::Duration;

use super::process::now_iso;
use super::{AcpClient, AcpSpawn, Inner, Queued, locked, pipe};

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
    /// Send bytes to the agent's stdin. Like [`trim`](Self::trim) and
    /// [`keep_for`](Self::keep_for), it must not deliver to the sink before returning.
    fn write(&self, data: &str);
    /// The holder may forget stdout before `offset`.
    fn trim(&self, offset: u64);
    /// How long the holder keeps the agent with no engine attached.
    fn keep_for(&self, keep: Duration);
    /// Tell the holder to end the agent's tree and itself. It must not wait for the answer.
    fn send_kill(&self);
    /// Wait for the end [`send_kill`](Self::send_kill) asked for; true once confirmed. Bounded by
    /// the link. A link that was already closed asks again on a new connection here.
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
    /// Stdout bytes, and the holder's offset after them.
    pub fn stdout(&self, chunk: &[u8], end_offset: u64) {
        let Some(client) = self.client.upgrade() else {
            return;
        };
        client.started();
        {
            let mut state = client.state();
            state.held_end = end_offset;
            state.held_lines.push(chunk);
        }
        loop {
            // One line at a time: what is still buffered is what has not been handled.
            let line = {
                let mut state = client.state();
                let before = state.held_lines.pending();
                let line = state.held_lines.next();
                state.handling = before - state.held_lines.pending();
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
    }

    /// Stderr bytes.
    pub fn stderr(&self, chunk: &[u8]) {
        if let Some(client) = self.client.upgrade() {
            client.stderr(chunk);
        }
    }

    /// The agent exited.
    pub fn exit(&self, code: i32) {
        if let Some(client) = self.client.upgrade() {
            client.exited(Some(code), &code.to_string());
        }
    }

    /// The holder closed the connection while nobody here let go of it. It drops a client that
    /// fell too far behind, and the agent runs on: attach again from the last handled line. A
    /// reconnect that fails, or a connection that closes again with nothing new handled, ends the
    /// client.
    pub fn closed(&self) {
        let (Some(client), Some(io)) = (self.client.upgrade(), self.io.upgrade()) else {
            return;
        };
        let (from, close) = {
            let mut state = client.state();
            if state.dead.is_some() || !state.held.as_ref().is_some_and(|h| Arc::ptr_eq(h, &io)) {
                return;
            }
            let from = consumed_offset(&state);
            if state.reconnected_from == Some(from) {
                drop(state);
                client.die("acp: the lane holder closed the connection", None);
                return;
            }
            state.reconnected_from = Some(from);
            state.reconnecting.get_or_insert_default();
            state.closes += 1;
            (from, state.closes)
        };
        thread::spawn(move || reconnect(&client, &io, from, close));
    }
}

fn consumed_offset(state: &super::State) -> u64 {
    state.held_end.saturating_sub(
        u64::try_from(state.held_lines.pending() + state.handling).unwrap_or(u64::MAX),
    )
}

fn reconnect(client: &Arc<Inner>, io: &Arc<dyn HeldIo>, from: u64, close: u64) {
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
        if state.dead.is_some() || !state.held.as_ref().is_some_and(|h| Arc::ptr_eq(h, io)) {
            state.reconnecting = None;
            drop(state);
            next.detach();
            return;
        }
        // From here a stop or a detach acts on the new link.
        state.hold(&next, offset);
    }
    // Sends made during the replay still queue, behind the ones already waiting.
    client.resume(&next);
    let _order = locked(&client.send_order);
    let queued = {
        let mut state = client.state();
        // The new link already closed again: its own reconnect sends what waits.
        if state.closes != close {
            return;
        }
        state.reconnecting.take().unwrap_or_default()
    };
    send(next.as_ref(), queued);
}

fn send(io: &dyn HeldIo, items: Vec<Queued>) {
    for item in items {
        match item {
            Queued::Write(data) => io.write(&data),
            Queued::Trim(offset) => io.trim(offset),
            Queued::KeepFor(keep) => io.keep_for(keep),
        }
    }
}

impl super::State {
    /// Speak through `io` from now on. Its replay starts at a line start, so a partial line goes.
    fn hold(&mut self, io: &Arc<dyn HeldIo>, offset: u64) {
        self.held = Some(Arc::clone(io));
        self.held_end = offset;
        self.held_lines = pipe::Lines::default();
        self.handling = 0;
    }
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
        send(io.as_ref(), items);
        true
    }

    fn attach(self: &Arc<Self>, io: &Arc<dyn HeldIo>) {
        let offset = io.offset();
        let stopped = {
            let mut state = self.state();
            if state.dead.is_none() {
                state.hold(io, offset);
                None
            } else {
                Some(state.stopped)
            }
        };
        match stopped {
            None => self.resume(io),
            // The stop() that ended this client could not know of the agent.
            Some(true) => {
                io.send_kill();
                io.confirm_kill();
            }
            Some(false) => io.detach(),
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
    /// [`adopt`](Self::adopt) must be registered before this. A client that was stopped ends the
    /// agent instead; one that ended otherwise lets go of it and leaves it running.
    pub fn attach_held(&self, io: &Arc<dyn HeldIo>) {
        self.inner.attach(io);
    }

    /// Start the agent under a holder: `launch` gets exactly what [`start`](Self::start) would
    /// spawn, with the full child environment. A client that ended launches nothing, and one that
    /// is stopped during `launch` ends the agent before this returns.
    ///
    /// # Errors
    /// Whatever `launch` fails with.
    pub fn start_held<E>(
        &self,
        launch: impl FnOnce(&AcpSpawn, Vec<(OsString, OsString)>) -> Result<Arc<dyn HeldIo>, E>,
    ) -> Result<(), E> {
        if self.is_dead() {
            return Ok(());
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
        let io = launch(&spawn, env)?;
        self.inner.attach(&io);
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
            // After the send in progress; a later one finds the client ended.
            let _order = locked(&self.inner.send_order);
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
