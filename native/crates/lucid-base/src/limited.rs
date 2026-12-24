// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A time limit for a call into the system that has none of its own.

use std::io;
use std::sync::{Arc, Condvar, Mutex, PoisonError, mpsc};
use std::time::{Duration, Instant};

/// Runs one job at a time, each on a thread of its own, so that at most one thread ever waits for the
/// system.
#[derive(Debug, Default)]
pub(crate) struct Slot {
    /// Until when the job that runs now may take.
    busy: Mutex<Option<Instant>>,
    free: Condvar,
}

/// Held by the job; frees the slot when it is over, also by a panic or when it never started.
struct Turn(Arc<Slot>);

impl Drop for Turn {
    fn drop(&mut self) {
        let mut busy = self.0.busy.lock().unwrap_or_else(PoisonError::into_inner);
        *busy = None;
        self.0.free.notify_one();
    }
}

impl Slot {
    /// The answer of `job`, which waits its turn and runs for `limit` at most, both together.
    ///
    /// # Errors
    ///
    /// Those of `job`, and `TimedOut` when the limit is over: the job goes on alone and its answer is
    /// dropped. `TimedOut` at once while such a job has not ended. No thread could be started.
    pub(crate) fn run<T: Send + 'static>(
        self: &Arc<Self>,
        limit: Duration,
        job: impl FnOnce() -> io::Result<T> + Send + 'static,
    ) -> io::Result<T> {
        let end = Instant::now() + limit;
        let mut busy = self.busy.lock().unwrap_or_else(PoisonError::into_inner);
        while let Some(until) = *busy {
            let wait = until.min(end).saturating_duration_since(Instant::now());
            if wait.is_zero() {
                return Err(io::ErrorKind::TimedOut.into());
            }
            let woken = self.free.wait_timeout(busy, wait);
            busy = woken.unwrap_or_else(PoisonError::into_inner).0;
        }
        *busy = Some(end);
        drop(busy);
        let turn = Turn(Arc::clone(self));
        let (tell, told) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("limited".to_owned())
            .spawn(move || {
                let answer = job();
                // First, so that the next call of whoever gets the answer finds the slot free.
                drop(turn);
                let _ = tell.send(answer);
            })?;
        told.recv_timeout(end.saturating_duration_since(Instant::now()))
            .unwrap_or_else(|e| {
                Err(match e {
                    mpsc::RecvTimeoutError::Timeout => io::ErrorKind::TimedOut.into(),
                    mpsc::RecvTimeoutError::Disconnected => {
                        io::Error::other("the job ended without an answer")
                    }
                })
            })
    }
}

#[cfg(test)]
mod tests {
    use std::io::ErrorKind;
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    const LONG: Duration = Duration::from_secs(20);

    #[test]
    fn a_job_that_does_not_answer_costs_its_limit_once_and_one_thread() {
        let slot = Arc::new(Slot::default());
        let (end, ended) = mpsc::channel::<()>();
        let from = Instant::now();
        let limit = Duration::from_millis(200);
        let late = slot.run(limit, move || {
            let _ = ended.recv();
            Ok(())
        });
        assert_eq!(late.expect_err("late").kind(), ErrorKind::TimedOut);
        assert!(from.elapsed() >= limit, "{:?}", from.elapsed());

        // While it still waits: at once, and nothing else starts.
        let started = Arc::new(AtomicU32::new(0));
        let from = Instant::now();
        for _ in 0..100 {
            let started = Arc::clone(&started);
            let next = slot.run(LONG, move || {
                started.fetch_add(1, Ordering::SeqCst);
                Ok(())
            });
            assert_eq!(next.expect_err("late").kind(), ErrorKind::TimedOut);
        }
        assert!(from.elapsed() < LONG / 4, "{:?}", from.elapsed());
        assert_eq!(started.load(Ordering::SeqCst), 0);

        // It ends: the next one runs again.
        drop(end);
        let from = Instant::now();
        while slot.run(LONG, || Ok(())).is_err() {
            assert!(from.elapsed() < LONG, "never free again");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn jobs_within_their_limit_wait_for_each_other() {
        let slot = Arc::new(Slot::default());
        let running = Arc::new(AtomicU32::new(0));
        std::thread::scope(|scope| {
            for n in 0..16 {
                let (slot, running) = (&slot, Arc::clone(&running));
                scope.spawn(move || {
                    let got = slot.run(LONG, move || {
                        assert_eq!(running.fetch_add(1, Ordering::SeqCst), 0, "two at once");
                        std::thread::sleep(Duration::from_millis(2));
                        running.fetch_sub(1, Ordering::SeqCst);
                        Ok(n)
                    });
                    assert_eq!(got.expect("its answer"), n);
                });
            }
        });
    }

    #[test]
    fn a_failure_and_a_panic_leave_the_slot_free() {
        let slot = Arc::new(Slot::default());
        let failed = slot.run(LONG, || Err::<(), _>(ErrorKind::PermissionDenied.into()));
        assert_eq!(
            failed.expect_err("fails").kind(),
            ErrorKind::PermissionDenied
        );
        let panicked = slot.run::<()>(LONG, || panic!("on purpose"));
        assert_eq!(panicked.expect_err("panics").kind(), ErrorKind::Other);
        assert_eq!(slot.run(LONG, || Ok(7)).expect("free"), 7);
    }
}
