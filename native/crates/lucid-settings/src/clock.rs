// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The two clocks of the protocol: the wall clock both programs share, and one that only runs forward.

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Time, as the protocol uses it.
pub trait Clock: Send + Sync {
    /// Milliseconds since 1970. Someone may set this clock while a change is on its way.
    fn wall_ms(&self) -> i64;
    /// Time since a fixed point; never goes back.
    fn monotonic(&self) -> Duration;
    /// Waits.
    fn sleep(&self, time: Duration);
}

/// The clocks of the machine.
#[derive(Debug, Clone, Copy)]
pub struct SystemClock(Instant);

impl Default for SystemClock {
    fn default() -> Self {
        Self(Instant::now())
    }
}

impl Clock for SystemClock {
    fn wall_ms(&self) -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
    }

    fn monotonic(&self) -> Duration {
        self.0.elapsed()
    }

    fn sleep(&self, time: Duration) {
        std::thread::sleep(time);
    }
}
