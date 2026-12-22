// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Queue and waiter core that lets the agent's preview tool read the live preview via the renderer.

use std::collections::{HashMap, VecDeque};
use std::sync::mpsc::{Receiver, Sender, channel};

/// A bounded preview command: a read (`what`, `selector`) or a structured action.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct InspectCommand {
    /// CSS selector.
    pub selector: Option<String>,
    /// What to read.
    pub what: Option<String>,
    /// Action to perform.
    pub action: Option<String>,
    /// Value for the action.
    pub value: Option<String>,
}

/// A command waiting for the renderer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueuedInspect {
    /// Command id.
    pub id: String,
    /// The command.
    pub command: InspectCommand,
}

/// Queue depth and waiter count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RelayStats {
    /// Commands waiting for the page to poll.
    pub queued: usize,
    /// Callers waiting for a result.
    pub waiting: usize,
}

/// The relay; `R` is the result type the renderer posts back.
#[derive(Debug)]
pub struct InspectRelay<R> {
    queue: VecDeque<QueuedInspect>,
    waiters: HashMap<String, Sender<R>>,
    seq: u64,
}

impl<R> Default for InspectRelay<R> {
    fn default() -> Self {
        Self::new()
    }
}

/// JS `slice(0, n)` in UTF-16 units; a cut inside a surrogate pair drops the whole pair.
fn clip(s: Option<&str>, n: usize) -> Option<String> {
    let s = s?;
    let mut units = 0;
    let end = s
        .char_indices()
        .find(|(_, c)| {
            units += c.len_utf16();
            units > n
        })
        .map_or(s.len(), |(i, _)| i);
    Some(s[..end].to_string())
}

impl<R> InspectRelay<R> {
    /// An empty relay.
    pub fn new() -> Self {
        Self {
            queue: VecDeque::new(),
            waiters: HashMap::new(),
            seq: 0,
        }
    }

    /// Queue a command; the receiver gets the result, or the abandon result on timeout.
    pub fn enqueue(&mut self, command: &InspectCommand) -> (String, Receiver<R>) {
        self.seq += 1;
        let id = format!("insp_{}", self.seq);
        let clean = InspectCommand {
            selector: clip(command.selector.as_deref(), 400),
            what: clip(command.what.as_deref(), 40),
            action: clip(command.action.as_deref(), 20),
            value: clip(command.value.as_deref(), 2000),
        };
        let (tx, rx) = channel();
        self.waiters.insert(id.clone(), tx);
        self.queue.push_back(QueuedInspect {
            id: id.clone(),
            command: clean,
        });
        (id, rx)
    }

    /// The oldest undispatched command.
    #[expect(
        clippy::should_implement_trait,
        reason = "mirrors the TS relay API; not an iterator"
    )]
    pub fn next(&mut self) -> Option<QueuedInspect> {
        self.queue.pop_front()
    }

    /// Deliver a result; false when the id is unknown or already answered.
    pub fn resolve(&mut self, id: &str, result: R) -> bool {
        match self.waiters.remove(id) {
            Some(tx) => {
                // A dropped receiver means the tool gave up; the id was still known.
                let _ = tx.send(result);
                true
            }
            None => false,
        }
    }

    /// Give up on a command: drop it from the queue and answer its waiter with `result`.
    pub fn abandon(&mut self, id: &str, result: R) {
        self.queue.retain(|q| q.id != id);
        if let Some(tx) = self.waiters.remove(id) {
            let _ = tx.send(result);
        }
    }

    /// Counts of queued and waiting entries.
    pub fn stats(&self) -> RelayStats {
        RelayStats {
            queued: self.queue.len(),
            waiting: self.waiters.len(),
        }
    }
}
