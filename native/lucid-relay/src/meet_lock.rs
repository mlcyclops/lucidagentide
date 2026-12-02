// SC-1a round 2: the hub's lock with its own clock. Every take of the hub lock is timed: how long the caller waited
// for it and how long it held it, counted per route (the request's path, or the relay thread that took it). The
// upkeep logs one `lock` line per route every LOCK_REPORT_EVERY seconds while there was traffic, so a load test shows
// which requests the lock serializes and for how long (docs/sizing-sc1a.md).

use parking_lot::{Condvar, Mutex, MutexGuard, WaitTimeoutResult};
use std::cell::Cell;
use std::ops::{Deref, DerefMut};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// The routes the lock's times are counted under: the busy client routes by name, the relay's own threads, and the
/// rest together.
pub const ROUTES: [&str; 14] = ["other", "hello", "inbox", "events", "dm", "status", "join", "chat", "leave", "activity", "upkeep", "presence", "save", "console"];
const OTHER: usize = 0;
pub const UPKEEP: usize = 10;
pub const PRESENCE: usize = 11;
pub const SAVE: usize = 12;

/// Histogram buckets: bucket i counts times from 2^i to 2^(i+1) microseconds (the first also below 1 us, the last
/// also above), so 0 to about 16 s.
const BUCKETS: usize = 25;

/// How often the upkeep writes the `lock` lines (seconds).
pub const LOCK_REPORT_EVERY: f64 = 30.0;

thread_local! {
    static ROUTE: Cell<usize> = const { Cell::new(OTHER) };
}

/// The route of a request path (dispatch sets it for the request's thread before the route runs).
pub fn route_of(path: &str) -> usize {
    match path {
        "/v1/hello" => 1,
        "/v1/inbox" => 2,
        "/v1/events" => 3,
        "/v1/dm" => 4,
        "/v1/status" => 5,
        "/v1/join" => 6,
        "/v1/chat" => 7,
        "/v1/leave" => 8,
        "/v1/activity" => 9,
        _ if path.starts_with("/v1/admin/") || path.starts_with("/console") => 13,
        _ => OTHER,
    }
}

/// Count this thread's takes of the lock under `route` until the returned value is dropped (then the one before).
pub fn route_scope(route: usize) -> RouteScope {
    RouteScope(ROUTE.with(|r| r.replace(route.min(ROUTES.len() - 1))))
}

pub struct RouteScope(usize);

impl Drop for RouteScope {
    fn drop(&mut self) {
        ROUTE.with(|r| r.set(self.0));
    }
}

fn bucket(d: Duration) -> usize {
    let us = d.as_micros() as u64;
    if us == 0 {
        0
    } else {
        (63 - us.leading_zeros() as usize).min(BUCKETS - 1)
    }
}

/// One route's times since the last report.
struct RouteTimes {
    takes: AtomicU64,
    held_ns: AtomicU64,
    held_max_ns: AtomicU64,
    waited_ns: AtomicU64,
    held: [AtomicU64; BUCKETS],
    waited: [AtomicU64; BUCKETS],
}

impl RouteTimes {
    fn new() -> RouteTimes {
        RouteTimes {
            takes: AtomicU64::new(0),
            held_ns: AtomicU64::new(0),
            held_max_ns: AtomicU64::new(0),
            waited_ns: AtomicU64::new(0),
            held: std::array::from_fn(|_| AtomicU64::new(0)),
            waited: std::array::from_fn(|_| AtomicU64::new(0)),
        }
    }
}

/// The percentile `q` (0 to 1) of a histogram, as the upper edge of its bucket in microseconds.
fn percentile(counts: &[u64; BUCKETS], q: f64) -> u64 {
    let total: u64 = counts.iter().sum();
    if total == 0 {
        return 0;
    }
    let want = ((total as f64) * q).ceil().max(1.0) as u64;
    let mut seen = 0;
    for (i, n) in counts.iter().enumerate() {
        seen += n;
        if seen >= want {
            return 1u64 << (i + 1);
        }
    }
    1u64 << BUCKETS
}

/// A lock that counts, per route, how long its takers waited for it and held it.
pub struct TimedLock<T> {
    m: Mutex<T>,
    times: Box<[RouteTimes]>,
    since: Mutex<Instant>,
}

/// The lock held: the value, and the time it was taken (counted when it is dropped).
pub struct Held<'a, T> {
    g: MutexGuard<'a, T>,
    at: Instant,
    route: usize,
    lock: &'a TimedLock<T>,
}

impl<T> TimedLock<T> {
    pub fn new(v: T) -> TimedLock<T> {
        TimedLock { m: Mutex::new(v), times: (0..ROUTES.len()).map(|_| RouteTimes::new()).collect(), since: Mutex::new(Instant::now()) }
    }

    pub fn lock(&self) -> Held<'_, T> {
        let asked = Instant::now();
        let g = self.m.lock();
        let at = Instant::now();
        let route = ROUTE.with(Cell::get);
        let t = &self.times[route];
        let waited = at - asked;
        t.waited_ns.fetch_add(waited.as_nanos() as u64, Ordering::Relaxed);
        t.waited[bucket(waited)].fetch_add(1, Ordering::Relaxed);
        Held { g, at, route, lock: self }
    }

    fn count_held(&self, route: usize, held: Duration) {
        let t = &self.times[route];
        let ns = held.as_nanos() as u64;
        t.takes.fetch_add(1, Ordering::Relaxed);
        t.held_ns.fetch_add(ns, Ordering::Relaxed);
        t.held_max_ns.fetch_max(ns, Ordering::Relaxed);
        t.held[bucket(held)].fetch_add(1, Ordering::Relaxed);
    }

    /// One line per route taken since the last report: takes, the share of the time the route held the lock, held
    /// p50, p99 and max, waited p50 and p99 and the mean wait (microseconds); the counts start again.
    pub fn report(&self) -> Vec<String> {
        let now = Instant::now();
        let span = {
            let mut since = self.since.lock();
            let span = now - *since;
            *since = now;
            span.as_secs_f64().max(1e-3)
        };
        let mut out = Vec::new();
        for (route, t) in self.times.iter().enumerate() {
            let takes = t.takes.swap(0, Ordering::Relaxed);
            let held_ns = t.held_ns.swap(0, Ordering::Relaxed);
            let max = t.held_max_ns.swap(0, Ordering::Relaxed);
            let waited_ns = t.waited_ns.swap(0, Ordering::Relaxed);
            let held: [u64; BUCKETS] = std::array::from_fn(|i| t.held[i].swap(0, Ordering::Relaxed));
            let waited: [u64; BUCKETS] = std::array::from_fn(|i| t.waited[i].swap(0, Ordering::Relaxed));
            if takes == 0 {
                continue;
            }
            out.push(format!(
                "lock route={} takes={takes} per_s={:.0} held_share={:.1}% held_p50_us={} held_p99_us={} held_max_us={} wait_p50_us={} wait_p99_us={} wait_mean_us={}",
                ROUTES[route],
                takes as f64 / span,
                held_ns as f64 / 1e7 / span,
                percentile(&held, 0.5),
                percentile(&held, 0.99),
                max / 1000,
                percentile(&waited, 0.5),
                percentile(&waited, 0.99),
                waited_ns / 1000 / takes,
            ));
        }
        out
    }
}

impl<T> Held<'_, T> {
    /// Wait on `cv`, letting go of the lock meanwhile (the time waited is not counted as held).
    pub fn wait_for(&mut self, cv: &Condvar, timeout: Duration) -> WaitTimeoutResult {
        self.lock.count_held(self.route, self.at.elapsed());
        let r = cv.wait_for(&mut self.g, timeout);
        self.at = Instant::now();
        r
    }
}

impl<T> Deref for Held<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.g
    }
}

impl<T> DerefMut for Held<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.g
    }
}

impl<T> Drop for Held<'_, T> {
    fn drop(&mut self) {
        self.lock.count_held(self.route, self.at.elapsed());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sc1a_lock_times_per_route() {
        let lock = TimedLock::new(0u32);
        {
            let _scope = route_scope(route_of("/v1/dm"));
            *lock.lock() += 1;
            let mut held = lock.lock();
            *held += 1;
            let cv = Condvar::new();
            held.wait_for(&cv, Duration::from_millis(5));
        }
        *lock.lock() += 1;
        assert_eq!(*lock.lock(), 3);
        let lines = lock.report();
        let dm = lines.iter().find(|l| l.contains("route=dm ")).expect("dm line");
        assert!(dm.contains("takes=3 "), "{dm}");
        let other = lines.iter().find(|l| l.contains("route=other ")).expect("other line");
        assert!(other.contains("takes=2 "), "{other}");
        // the counts start again after a report
        assert!(lock.report().is_empty());
    }

    #[test]
    fn sc1a_lock_percentile_buckets() {
        assert_eq!(bucket(Duration::from_nanos(10)), 0);
        assert_eq!(bucket(Duration::from_micros(3)), 1);
        assert_eq!(bucket(Duration::from_secs(100)), BUCKETS - 1);
        let mut h = [0u64; BUCKETS];
        h[2] = 99;
        h[10] = 1;
        assert_eq!(percentile(&h, 0.5), 8);
        assert_eq!(percentile(&h, 0.999), 2048);
    }
}
