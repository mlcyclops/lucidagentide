// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! One Meet service per process. Count connections for capacity but requests for
//! shutdown: an idle keep-alive must neither delay a stop nor admit another POST.
use super::{log_warn, ConnGate, ConnSlot};
use parking_lot::{Condvar, Mutex};
use std::io;
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

// The main port leaves 1,024 descriptors unused. At most half of that reserve
// goes to extra inbound workers. Keep a separate console allowance within it.
const EXTRA: usize = 512;
const ADMIN: usize = 32;
static POOL: OnceLock<Pool> = OnceLock::new();
struct Pool {
    regular: Arc<ConnGate>,
    console: Arc<ConnGate>,
}

impl Pool {
    fn new(main: usize) -> Self {
        Self { regular: ConnGate::new(main + EXTRA - ADMIN), console: ConnGate::new(ADMIN) }
    }

    fn take(&self, admin: bool) -> Option<ConnSlot> {
        if admin {
            if let Some(slot) = self.console.enter() { return Some(slot); }
        }
        self.regular.enter()
    }
}

pub(super) fn configure(main: usize) {
    POOL.get_or_init(|| Pool::new(main));
    super::log_info(&format!("inbound workers: shared {}, reserved console {ADMIN}", main + EXTRA - ADMIN));
}

// All admission and the stop bit share one atomic word. Once closed no new
// holder can appear between observing zero and the final state snapshot.
const CLOSED: usize = 1 << (usize::BITS - 1);
pub(crate) struct Requests {
    state: AtomicUsize,
    lock: Mutex<()>,
    empty: Condvar,
}

pub(crate) struct Active<'a>(&'a Requests);

impl Requests {
    pub(crate) const fn new() -> Self {
        Self { state: AtomicUsize::new(0), lock: Mutex::new(()), empty: Condvar::new() }
    }

    pub(crate) fn enter(&self) -> Option<Active<'_>> {
        self.state.fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| (n < CLOSED).then_some(n + 1)).ok()?;
        Some(Active(self))
    }

    pub(crate) fn close(&self) {
        self.state.fetch_or(CLOSED, Ordering::AcqRel);
    }

    pub(crate) fn drain(&self, until: Instant) -> Result<(), String> {
        let mut lock = self.lock.lock();
        while self.state.load(Ordering::Acquire) != CLOSED {
            if self.empty.wait_until(&mut lock, until).timed_out() && self.state.load(Ordering::Acquire) != CLOSED {
                return Err("active requests did not drain before the stop deadline".into());
            }
        }
        Ok(())
    }
}

impl Drop for Active<'_> {
    fn drop(&mut self) {
        if self.0.state.fetch_sub(1, Ordering::AcqRel) == CLOSED + 1 {
            let _lock = self.0.lock.lock();
            self.0.empty.notify_all();
        }
    }
}

pub(super) static REQUESTS: Requests = Requests::new();

pub(crate) fn admit(w: &mut impl io::Write) -> io::Result<Option<Active<'static>>> {
    if let Some(active) = REQUESTS.enter() { return Ok(Some(active)); }
    super::write_response(w, 503, "application/json", br#"{"error":"relay stopping; try again shortly"}"#, "Retry-After: 2\r\nConnection: close\r\n")?;
    Ok(None)
}

// Listener-local counters. Back off only on operating system failure, not on
// normal per-client rejection. Never include a peer or request in this log.
#[derive(Default)]
pub(crate) struct Listener {
    failures: u64,
    last: Option<Instant>,
    delay: Duration,
}

impl Listener {
    fn failed(&mut self, reason: &str) {
        self.failures = self.failures.saturating_add(1);
        if self.last.is_none_or(|t| t.elapsed() >= Duration::from_secs(60)) {
            log_warn(&format!("inbound worker: {reason}; {} refusals so far", self.failures));
            self.last = Some(Instant::now());
        }
    }

    fn backoff(&mut self, reason: &str) {
        self.failed(reason);
        self.delay = (self.delay * 2).clamp(Duration::from_millis(20), Duration::from_secs(1));
        std::thread::sleep(self.delay);
    }

    pub(crate) fn accept(&mut self, listener: &TcpListener) -> Option<TcpStream> {
        while REQUESTS.state.load(Ordering::Acquire) < CLOSED {
            match listener.accept() {
                Ok((tcp, _)) => return Some(tcp),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => self.backoff("accept failed"),
            }
        }
        None
    }

    pub(crate) fn slot(&mut self, admin: bool) -> Option<ConnSlot> {
        let slot = POOL.get_or_init(|| Pool::new(super::MAX_CONNECTIONS)).take(admin);
        if slot.is_none() { self.failed("shared capacity reached"); }
        slot
    }

    pub(crate) fn spawn(&mut self, name: &'static str, slot: ConnSlot, work: impl FnOnce() + Send + 'static) {
        self.spawn_with(slot, work, |worker, run| {
            std::thread::Builder::new().name(name.into()).spawn(move || {
                let _worker = worker;
                run();
            }).map(drop)
        });
    }

    fn spawn_with<F: FnOnce()>(&mut self, slot: ConnSlot, work: F, start: impl FnOnce(ConnSlot, F) -> io::Result<()>) {
        if start(slot, work).is_err() {
            self.backoff("thread creation failed");
        } else {
            self.delay = Duration::ZERO;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stop_rejects_new_work_but_waits_for_accepted_work() {
        let requests = Requests::new();
        let active = requests.enter().unwrap();
        requests.close();
        assert!(requests.enter().is_none());
        assert!(requests.drain(Instant::now()).is_err());
        drop(active);
        requests.drain(Instant::now()).unwrap();
        assert!(requests.enter().is_none());
    }

    #[test]
    fn saturation_preserves_admin_capacity_and_failed_spawn_releases_both_slots() {
        let pool = Pool::new(64);
        let slots: Vec<_> = (0..64 + EXTRA - ADMIN).map(|_| pool.take(false).unwrap()).collect();
        assert!(pool.take(false).is_none());
        let local = ConnGate::new(1);
        let slot = local.enter().unwrap();
        let mut listener = Listener::default();
        listener.spawn_with(pool.take(true).unwrap(), move || drop(slot), |_, _| Err(io::ErrorKind::WouldBlock.into()));
        assert_eq!(pool.console.open(), 0);
        assert_eq!(local.open(), 0);
        assert_eq!(listener.delay, Duration::from_millis(20));
        assert_eq!(listener.failures, 1);
        drop(slots);
        assert!(pool.take(false).is_some());
    }
}
