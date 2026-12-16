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
pub const ROUTES: [&str; 30] = [
    "other", "hello", "inbox", "events", "dm", "status", "join", "chat", "leave", "activity", "upkeep", "presence", "save", "console", "tls", "caption", "captions", "room_captions",
    "guest_wait", "guest_events", "guest_chat", "guest_signal", "guest_other", "web_inbox", "web_events", "web_room_captions", "web_join", "web_chat", "web_signal", "web_other",
];
const OTHER: usize = 0;
pub const UPKEEP: usize = 10;
pub const PRESENCE: usize = 11;
pub const SAVE: usize = 12;
/// A TLS handshake (`answered` only).
pub const TLS: usize = 14;

/// Histogram buckets (`bucket`): exact to 8 us, then a quarter of each doubling, to about 67 s.
const BUCKETS: usize = 104;

/// How often the upkeep writes the `lock` and `answered` lines (seconds).
pub const LOCK_REPORT_EVERY: f64 = 10.0;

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
        "/v1/caption" => 15,
        "/v1/captions" => 16,
        "/v1/room/captions" => 17,
        "/g/v1/wait" => 18,
        "/g/v1/events" => 19,
        "/g/v1/chat" => 20,
        "/g/v1/signal" => 21,
        _ if path.starts_with("/g/v1/") => 22,
        "/w/v1/inbox" => 23,
        "/w/v1/events" => 24,
        "/w/v1/room/captions" => 25,
        "/w/v1/join" => 26,
        "/w/v1/chat" => 27,
        "/w/v1/signal" => 28,
        _ if path.starts_with("/w/v1/") => 29,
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

/// The bucket of a time: 0 to 7 for 0 to 7 us, then four per doubling (each a quarter of its octave wide).
fn bucket(d: Duration) -> usize {
    let us = d.as_micros().min(u64::MAX as u128) as u64;
    if us < 8 {
        return us as usize;
    }
    let octave = 63 - us.leading_zeros() as usize;
    (4 * octave + ((us >> (octave - 2)) & 3) as usize).min(BUCKETS - 1)
}

/// The upper edge of bucket `i` in microseconds.
fn edge(i: usize) -> u64 {
    if i < 8 {
        return i as u64 + 1;
    }
    let (octave, quarter) = (i / 4, (i % 4) as u64);
    (5 + quarter) << (octave - 2)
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
            return edge(i);
        }
    }
    edge(BUCKETS - 1)
}

/// SC-1a round 2: how long the relay took per request route, from its first line read (the TLS handshake done) to
/// its answer written, and the TLS handshakes themselves (`tls`): the relay's side of a load test's latencies.
struct Answered {
    hist: [[AtomicU64; BUCKETS]; ROUTES.len()],
}

impl Answered {
    fn new() -> Self {
        Self { hist: std::array::from_fn(|_| std::array::from_fn(|_| AtomicU64::new(0))) }
    }

    fn record(&self, route: usize, took: Duration) {
        self.hist[route.min(ROUTES.len() - 1)][bucket(took)].fetch_add(1, Ordering::Relaxed);
    }
}

static ANSWERED: std::sync::LazyLock<Answered> = std::sync::LazyLock::new(Answered::new);
static ANSWERED_SINCE: Mutex<Option<Instant>> = Mutex::new(None);

/// A request of `route` was answered in `took`.
pub fn answered(route: usize, took: Duration) {
    ANSWERED.record(route, took);
}

/// Keep browser timings separate from mTLS even when the web route dispatches to the same handler.
pub(crate) fn browser_request(path: &str) -> (RouteScope, AnswerTimer) {
    let route = route_of(path);
    (route_scope(route), answer_timer(route))
}

/// Times a request of `route` from now until dropped (`answered`).
pub fn answer_timer(route: usize) -> AnswerTimer {
    AnswerTimer(route, Instant::now())
}

pub struct AnswerTimer(usize, Instant);

impl Drop for AnswerTimer {
    fn drop(&mut self) {
        answered(self.0, self.1.elapsed());
    }
}

/// One `answered` line per route answered since the last report (count, per second, p50, p95 and p99 in ms); the
/// counts start again.
pub fn answered_report() -> Vec<String> {
    let now = Instant::now();
    let span = ANSWERED_SINCE.lock().replace(now).map_or(LOCK_REPORT_EVERY, |t| (now - t).as_secs_f64()).max(1e-3);
    report_answers(&ANSWERED, span)
}

fn report_answers(a: &Answered, span: f64) -> Vec<String> {
    let mut out = Vec::new();
    for (r, name) in ROUTES.iter().enumerate() {
        let hist: [u64; BUCKETS] = std::array::from_fn(|i| a.hist[r][i].swap(0, Ordering::Relaxed));
        // A request crossing the report boundary must count in the same interval as its latency.
        let n: u64 = hist.iter().sum();
        if n == 0 {
            continue;
        }
        let ms = |q: f64| percentile(&hist, q) as f64 / 1000.0;
        out.push(format!("answered route={name} n={n} per_s={:.0} p50_ms={:.1} p95_ms={:.1} p99_ms={:.1}", n as f64 / span, ms(0.5), ms(0.95), ms(0.99)));
    }
    out
}

/// ADR-0353 Phase 4: which relay name each TLS connection asked for (SNI), so the old names retire only once no
/// client dials them. The upkeep logs one `tls.names` line every NAMES_REPORT_EVERY seconds while there was traffic.
pub const NAMES_REPORT_EVERY: f64 = 3600.0;
/// A client chooses its SNI: at most this many distinct names are kept apart, the rest count as `other`.
const NAMES_MAX: usize = 32;
static NAMES: Mutex<std::collections::BTreeMap<String, u64>> = Mutex::new(std::collections::BTreeMap::new());

/// One accepted TLS connection and the name it asked for (`none` without SNI, `other` for anything not a host name).
pub fn dialed(sni: Option<&str>) {
    let name = match sni {
        None => "none".to_string(),
        Some(s) if !s.is_empty() && s.len() <= 253 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-') => s.to_ascii_lowercase(),
        Some(_) => "other".to_string(),
    };
    let mut m = NAMES.lock();
    let key = if m.contains_key(&name) || m.len() < NAMES_MAX { name } else { "other".to_string() };
    *m.entry(key).or_insert(0) += 1;
}

/// The `tls.names` line for the connections since the last one (None when there were none); the counts start again.
pub fn names_report() -> Option<String> {
    let m = std::mem::take(&mut *NAMES.lock());
    (!m.is_empty()).then(|| format!("tls.names {}", m.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(" ")))
}

/// Relay-wide counters, never labeled by peer, message, client, principal or room. An eviction
/// can be normal turnover. A resync means a poll actually asked for a missing event.
#[derive(Default)]
pub(super) struct MediaCounts {
    pub(super) queue_evictions: AtomicU64,
    pub(super) room_resyncs: AtomicU64,
    pub(super) guest_resyncs: AtomicU64,
    pub(super) inbox_resyncs: AtomicU64,
    stored: AtomicU64,
    repeats: AtomicU64,
    late_acks: AtomicU64,
}

pub(super) static MEDIA: std::sync::LazyLock<MediaCounts> = std::sync::LazyLock::new(MediaCounts::default);

impl MediaCounts {
    pub(super) fn caption(&self, repeat: bool, late: bool) {
        let count = if repeat { &self.repeats } else { &self.stored };
        count.fetch_add(1, Ordering::Relaxed);
        if late {
            self.late_acks.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub(super) fn report(&self) -> Option<String> {
        let take = |v: &AtomicU64| v.swap(0, Ordering::Relaxed);
        let (evictions, rooms, inboxes) = (take(&self.queue_evictions), take(&self.room_resyncs), take(&self.inbox_resyncs));
        let guests = take(&self.guest_resyncs);
        let (stored, repeats, late) = (take(&self.stored), take(&self.repeats), take(&self.late_acks));
        (evictions | rooms | inboxes | guests | stored | repeats | late != 0).then(|| {
            format!("media queue_evictions={evictions} room_resyncs={rooms} inbox_resyncs={inboxes} captions_stored={stored} caption_repeats={repeats} caption_late_acks={late} guest_resyncs={guests}")
        })
    }
}

pub(super) type LogLines = Vec<(fn(&str), String)>;

#[derive(Default)]
struct AfterUnlock(LogLines);

impl Drop for AfterUnlock {
    fn drop(&mut self) {
        for (write, line) in &self.0 {
            write(line);
        }
    }
}

/// A lock that counts, per route, how long its takers waited for it and held it.
pub struct TimedLock<T> {
    m: Mutex<T>,
    times: Box<[RouteTimes]>,
    since: Mutex<Instant>,
    take_logs: fn(&mut T) -> LogLines,
}

/// The lock held: the value, and the time it was taken (counted when it is dropped).
pub struct Held<'a, T> {
    // Rust drops fields in declaration order: I/O runs after the guard unlocks, even on an early return.
    g: MutexGuard<'a, T>,
    after: AfterUnlock,
    at: Instant,
    route: usize,
    lock: &'a TimedLock<T>,
}

impl<T> TimedLock<T> {
    pub fn new(v: T) -> TimedLock<T> {
        TimedLock { m: Mutex::new(v), times: (0..ROUTES.len()).map(|_| RouteTimes::new()).collect(), since: Mutex::new(Instant::now()), take_logs: |_| Vec::new() }
    }

    pub(super) fn with_logs(mut self, take_logs: fn(&mut T) -> LogLines) -> Self {
        self.take_logs = take_logs;
        self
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
        Held { g, after: AfterUnlock::default(), at, route, lock: self }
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
    /// p50, p95, p99 and max, waited p50 and p99 and the mean wait (microseconds); the counts start again.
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
                "lock route={} takes={takes} per_s={:.0} held_share={:.1}% held_p50_us={} held_p99_us={} held_max_us={} wait_p50_us={} wait_p99_us={} wait_mean_us={} held_p95_us={}",
                ROUTES[route],
                takes as f64 / span,
                held_ns as f64 / 1e7 / span,
                percentile(&held, 0.5),
                percentile(&held, 0.99),
                max / 1000,
                percentile(&waited, 0.5),
                percentile(&waited, 0.99),
                waited_ns / 1000 / takes,
                percentile(&held, 0.95),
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
        self.after.0 = (self.lock.take_logs)(&mut self.g);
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
    fn caption_lock_costs_and_media_counters_are_separate_and_reset_each_interval() {
        let lock = TimedLock::new(0usize);
        for path in ["/v1/caption", "/v1/captions", "/v1/room/captions"] {
            let _route = route_scope(route_of(path));
            *lock.lock() += 1;
        }
        let report = lock.report();
        for name in ["caption", "captions", "room_captions"] {
            assert!(report.iter().any(|line| line.starts_with(&format!("lock route={name} takes=1 ")) && line.contains(" held_p95_us=")));
        }
        let counts = MediaCounts::default();
        counts.queue_evictions.fetch_add(4, Ordering::Relaxed);
        counts.room_resyncs.fetch_add(1, Ordering::Relaxed);
        counts.caption(false, false);
        counts.caption(true, true);
        assert_eq!(counts.report().as_deref(), Some("media queue_evictions=4 room_resyncs=1 inbox_resyncs=0 captions_stored=1 caption_repeats=1 caption_late_acks=1 guest_resyncs=0"));
        counts.guest_resyncs.fetch_add(2, Ordering::Relaxed);
        let line = counts.report().unwrap();
        assert!(line.contains("queue_evictions=0 room_resyncs=0") && line.ends_with("guest_resyncs=2"));
        assert!(counts.report().is_none());
    }

    #[test]
    fn browser_poll_latency_does_not_blend_with_native_or_other_routes() {
        let times = Answered::new();
        let start = Instant::now();
        for (path, ms) in [("/g/v1/events", 1), ("/w/v1/events", 10_000), ("/v1/events", 2), ("/w/v1/private", 3)] {
            let end = start + Duration::from_millis(ms);
            times.record(route_of(path), end - start);
        }
        let lines = report_answers(&times, 10.0);
        let p95 = |name: &str| -> f64 {
            let line = lines.iter().find(|l| l.starts_with(&format!("answered route={name} n=1 "))).unwrap();
            line.split_once("p95_ms=").unwrap().1.split_whitespace().next().unwrap().parse().unwrap()
        };
        assert!(p95("guest_events") < p95("events"));
        assert!(p95("web_events") >= 10_000.0 && p95("web_other") < 5.0);
        assert!(!lines.iter().any(|l| l.contains("private")));
        assert!(report_answers(&times, 10.0).is_empty());
    }

    #[test]
    fn deferred_writes_see_the_lock_available_and_preserve_order() {
        thread_local! {
            static LOCK: TimedLock<LogLines> = TimedLock::new(Vec::new()).with_logs(std::mem::take);
            static NEXT: Cell<usize> = const { Cell::new(1) };
        }
        fn write(line: &str) {
            LOCK.with(|lock| assert!(lock.m.try_lock().is_some(), "a slow writer must not block hub requests"));
            NEXT.with(|n| {
                assert_eq!(line, n.get().to_string());
                n.set(n.get() + 1);
            });
        }
        LOCK.with(|lock| {
            let mut held = lock.lock();
            held.push((write, "1".into()));
            held.push((write, "2".into()));
        });
        NEXT.with(|n| assert_eq!(n.get(), 3));
    }

    #[test]
    fn sc1a_lock_percentile_buckets() {
        assert_eq!(bucket(Duration::from_nanos(10)), 0);
        assert_eq!(bucket(Duration::from_micros(3)), 3);
        assert_eq!(bucket(Duration::from_secs(100)), BUCKETS - 1);
        // every time is below its bucket's upper edge and at or above the one before
        for us in [8u64, 9, 10, 11, 15, 16, 1000, 1500, 1_000_000, 3_999_999] {
            let b = bucket(Duration::from_micros(us));
            assert!(us < edge(b) && (b == 12 || us >= edge(b - 1)), "{us} in {b}");
        }
        let mut h = [0u64; BUCKETS];
        h[2] = 99;
        h[bucket(Duration::from_millis(3))] = 1;
        assert_eq!(percentile(&h, 0.5), 3);
        assert_eq!(percentile(&h, 0.999), 3072);
    }

    #[test]
    fn sc1a_answered_lines_per_route() {
        answered(route_of("/v1/dm"), Duration::from_millis(12));
        answered(TLS, Duration::from_millis(3));
        let lines = answered_report();
        // other tests may answer requests meanwhile (the counts are the process's): each route has its line
        assert!(lines.iter().any(|l| l.starts_with("answered route=dm n=") && l.contains(" p95_ms=")), "{lines:?}");
        assert!(lines.iter().any(|l| l.starts_with("answered route=tls n=")), "{lines:?}");
    }

    /// The names clients dial are counted per name (case folded); a name a client made up is `other`, never logged
    /// as sent. Other tests dial at the same time, so only these names are checked.
    #[test]
    fn dialed_names_are_counted_and_unsafe_ones_folded_into_other() {
        dialed(Some("Relay1.LucidMeetingHub.com"));
        dialed(Some("relay1.lucidmeetinghub.com"));
        dialed(Some("names-check.example.test"));
        dialed(Some("evil\u{1b}[31m name"));
        let line = names_report().expect("a line");
        assert!(line.starts_with("tls.names ") && line.contains(" relay1.lucidmeetinghub.com=2") && line.contains(" names-check.example.test=1"), "{line}");
        assert!(line.contains(" other=") && !line.contains("evil"), "{line}");
    }
}
