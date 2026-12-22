// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/chat_gate.ts`: lets background work yield to a live chat turn.
use std::sync::{Condvar, Mutex};

/// Tracks whether a chat turn is live.
#[derive(Default, Debug)]
pub struct ChatGate {
    active: Mutex<bool>,
    idle: Condvar,
}

impl ChatGate {
    /// Creates an idle gate.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
    /// Whether a chat turn is active.
    ///
    /// # Panics
    /// Panics if the lock is poisoned.
    #[must_use]
    pub fn active(&self) -> bool {
        *self.active.lock().expect("chat gate lock poisoned")
    }
    /// Marks a chat turn active.
    ///
    /// # Panics
    /// Panics if the lock is poisoned.
    pub fn begin(&self) {
        *self.active.lock().expect("chat gate lock poisoned") = true;
    }
    /// Marks the chat turn done and wakes waiters.
    ///
    /// # Panics
    /// Panics if the lock is poisoned.
    pub fn end(&self) {
        let mut a = self.active.lock().expect("chat gate lock poisoned");
        if !*a {
            return;
        }
        *a = false;
        self.idle.notify_all();
    }
    /// Blocks until no chat turn is active.
    ///
    /// # Panics
    /// Panics if the lock is poisoned.
    pub fn when_idle(&self) {
        let mut a = self.active.lock().expect("chat gate lock poisoned");
        while *a {
            a = self.idle.wait(a).expect("chat gate lock poisoned");
        }
    }
}
