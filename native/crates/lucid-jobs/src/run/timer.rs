// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! One timer for every scheduled job.
//!
//! One thread sleeps until the earliest job of all sources is due, runs it, and sleeps again.
//! Nothing is read while it sleeps: the sources are asked when the timer starts, after a run, and
//! when [`Timer::changed`] says a list changed. Without a due job it sleeps without an end. What a
//! job needs (omp) is started by its source when it runs, not before.
//!
//! A sleep is never longer than [`SLICE`]: the clock a sleep runs on stands still while the
//! machine sleeps, so the wall clock is looked at again after that long. A job that came due while
//! the machine slept runs at most that much late.

use std::fmt;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use jiff::Zoned;

/// The longest single sleep, and how long a source that was busy is left alone.
pub const SLICE: Duration = Duration::from_mins(5);

/// The next job of a source.
#[derive(Debug, Clone, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "a source builds it")]
pub struct Due {
    /// When, in milliseconds since 1970; in the past when it is due already.
    pub at_ms: f64,
    /// Which.
    pub id: String,
}

/// What became of a job that was due.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Ran {
    /// It ran, or turned out not to be due any more.
    Done,
    /// Something else runs where it would: ask again later.
    Busy,
}

/// Jobs of one kind.
pub trait Source: Send + Sync {
    /// The job that is due first.
    fn next(&self, now: &Zoned) -> Option<Due>;
    /// Run the job `id` and return when it is over. It must make sure itself that the job is
    /// still due and runs nowhere else.
    fn run(&self, id: &str, now: &Zoned) -> Ran;
}

#[derive(Default)]
struct State {
    changed: bool,
    stopped: bool,
}

struct Shared {
    state: Mutex<State>,
    wake: Condvar,
}

/// The timer. Dropping it ends its thread, after the job that runs.
pub struct Timer {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl fmt::Debug for Timer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Timer").finish_non_exhaustive()
    }
}

fn ms(at: &Zoned) -> f64 {
    format!("{}", at.timestamp().as_millisecond())
        .parse()
        .unwrap_or(f64::NAN)
}

impl Timer {
    /// Start it. `clock` gives the time, with the time zone daily jobs are meant in.
    ///
    /// # Errors
    /// The thread could not be started.
    pub fn start(
        sources: Vec<Arc<dyn Source>>,
        clock: Box<dyn Fn() -> Zoned + Send>,
    ) -> std::io::Result<Self> {
        let shared = Arc::new(Shared {
            state: Mutex::new(State::default()),
            wake: Condvar::new(),
        });
        let theirs = Arc::clone(&shared);
        let thread = thread::Builder::new()
            .name("lucid-jobs-timer".into())
            .spawn(move || run(&theirs, &sources, &*clock))?;
        Ok(Self {
            shared,
            thread: Some(thread),
        })
    }

    /// A list changed, a run of this engine ended, or the clock was set: look again.
    pub fn changed(&self) {
        let mut state = self
            .shared
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        state.changed = true;
        self.shared.wake.notify_all();
    }
}

impl Drop for Timer {
    fn drop(&mut self) {
        self.shared
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .stopped = true;
        self.shared.wake.notify_all();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn run(shared: &Shared, sources: &[Arc<dyn Source>], clock: &dyn Fn() -> Zoned) {
    // Per source: not asked again before this moment, after it was busy.
    let mut resting: Vec<Option<f64>> = vec![None; sources.len()];
    loop {
        let now = clock();
        let now_ms = ms(&now);
        let mut first: Option<(f64, usize, String)> = None;
        for (i, source) in sources.iter().enumerate() {
            let Some(due) = source.next(&now) else {
                continue;
            };
            let at = resting[i].map_or(due.at_ms, |rest| due.at_ms.max(rest));
            if first.as_ref().is_none_or(|(best, ..)| at < *best) {
                first = Some((at, i, due.id));
            }
        }
        if let Some((at, i, id)) = first.as_ref().filter(|(at, ..)| *at <= now_ms) {
            let _ = at;
            resting[*i] = match sources[*i].run(id, &now) {
                Ran::Done => None,
                Ran::Busy => Some(ms(&clock()) + SLICE.as_secs_f64() * 1000.0),
            };
            if shared
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .stopped
            {
                return;
            }
            continue;
        }
        // Sleep until the job is due, a change, or the end; in slices, see the module text.
        let mut state = shared.state.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if state.stopped {
                return;
            }
            if std::mem::take(&mut state.changed) {
                break;
            }
            let Some((at, ..)) = first else {
                state = shared
                    .wake
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner);
                continue;
            };
            let left = at - ms(&clock());
            if left <= 0.0 {
                break;
            }
            // Cut before it is a duration: a moment too far off for one would panic here.
            let sleep = Duration::from_secs_f64((left / 1000.0).min(SLICE.as_secs_f64()));
            state = shared
                .wake
                .wait_timeout(state, sleep)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}
