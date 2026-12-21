// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of desktop/chat_gate.ts: lets background work yield to a live chat turn.
use std::sync::{Condvar, Mutex};

#[derive(Default)]
pub struct ChatGate {
    active: Mutex<bool>,
    idle: Condvar,
}

impl ChatGate {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn active(&self) -> bool {
        *self.active.lock().unwrap()
    }
    pub fn begin(&self) {
        *self.active.lock().unwrap() = true;
    }
    pub fn end(&self) {
        let mut a = self.active.lock().unwrap();
        if !*a {
            return;
        }
        *a = false;
        self.idle.notify_all();
    }
    /// Blocks until no chat turn is active.
    pub fn when_idle(&self) {
        let mut a = self.active.lock().unwrap();
        while *a {
            a = self.idle.wait(a).unwrap();
        }
    }
}
