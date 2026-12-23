// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! One question at a time, in the order they came (`utilLock`).

use std::collections::VecDeque;
use std::sync::{Condvar, Mutex};
use std::time::Duration;

use super::locked;

/// How often a waiting question looks whether it is still wanted.
const POLL: Duration = Duration::from_millis(20);

#[derive(Default)]
pub(super) struct Queue {
    state: Mutex<State>,
    moved: Condvar,
}

#[derive(Default)]
struct State {
    next: u64,
    /// The first one has its turn.
    places: VecDeque<u64>,
}

/// A place in the queue, given up when dropped, also by a panic.
pub(super) struct Place<'a> {
    queue: &'a Queue,
    number: u64,
}

impl Queue {
    pub(super) fn enter(&self) -> Place<'_> {
        let mut state = locked(&self.state);
        let number = state.next;
        state.next += 1;
        state.places.push_back(number);
        Place {
            queue: self,
            number,
        }
    }
}

impl Place<'_> {
    pub(super) fn has_turn(&self) -> bool {
        locked(&self.queue.state).places.front() == Some(&self.number)
    }

    /// Wait for the turn; false when `wanted` answered false first.
    pub(super) fn wait(&self, wanted: impl Fn() -> bool) -> bool {
        let mut state = locked(&self.queue.state);
        while state.places.front() != Some(&self.number) {
            if !wanted() {
                return false;
            }
            state = match self.queue.moved.wait_timeout(state, POLL) {
                Ok((state, _)) => state,
                Err(poisoned) => poisoned.into_inner().0,
            };
        }
        true
    }
}

impl Drop for Place<'_> {
    fn drop(&mut self) {
        locked(&self.queue.state)
            .places
            .retain(|n| *n != self.number);
        self.queue.moved.notify_all();
    }
}
