// Relay counting and the over-limit clock (contract MR-2 6, decision D5; plan MR-2a section 7).
//
// "Used" is the nodes of the held v2 directory heard in the last 24 hours, the counting node itself included. "Heard"
// is any authenticated mesh call with that node, in either direction, refused ones too, so a refused node that keeps
// trying stays counted and refused. Every node keeps its own `mesh-heard.json` (never replicated); the coordinator
// merges the `heard` maps of the nodes it probes (the maximum per node) and alone decides. Its result is the relay
// book `meet-relay-book.json`, replicated as a change log `doc`:
//   {v: 1, used, licensed (null with no license in force), nodes: {node: {firstSeen, lastHeard}},
//    clock: null or {startedAt, startElapsed, notices: [{day, at}]}, refused: [node]}
// The clock is the seat clock's shape and runs on the seat clock of meet_time.rs (paused while no license is in
// force). In pair mode (MR-1) the count is reported only: no book, no clock, no refusal (7.5).
//
// Pure bookkeeping like meet_seats.rs: the caller (meet_license.rs) writes the book, then audits and mails.

use crate::meet_seats::{Clock, NOTICE_DAYS, UNSEAT_DAY};
use parking_lot::Mutex;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

pub const BOOK_FILE: &str = "meet-relay-book.json";
pub const HEARD_FILE: &str = "mesh-heard.json";
/// A node counts while it was heard within this window (24 hours).
pub const WINDOW_MS: i64 = 86_400_000;
/// `mesh-heard.json` is written at most this often; notes in between stay in memory.
const HEARD_WRITE: Duration = Duration::from_secs(60);
/// A `lastHeard` alone rewrites the book only when it moved this far (the book is a replicated doc).
const LAST_HEARD_STEP_MS: i64 = 3_600_000;
/// The heard map holds at most this many nodes (the oldest go first).
const HEARD_MAX: usize = 2 * crate::meet_relays::NODES_MAX;
const KEYS: [&str; 6] = ["v", "used", "licensed", "nodes", "clock", "refused"];

// ── heard ────────────────────────────────────────────────────────────────────────────────────────────────────

#[derive(Default)]
struct Heard {
    map: BTreeMap<String, i64>,
    loaded: bool,
    dirty: bool,
    written: Option<Instant>,
}

static HEARD: LazyLock<Mutex<HashMap<PathBuf, Heard>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn read_heard(state_dir: &Path) -> BTreeMap<String, i64> {
    // a per-node cache: an unreadable file starts empty (the nodes are heard again within seconds)
    let Ok(raw) = std::fs::read(state_dir.join(HEARD_FILE)) else { return BTreeMap::new() };
    let Ok(v) = serde_json::from_slice::<Value>(&raw) else { return BTreeMap::new() };
    v.get("heard").and_then(Value::as_object).map(|o| o.iter().filter_map(|(k, at)| Some((k.clone(), at.as_i64()?))).filter(|(k, _)| crate::meet_cluster::word_ok(k)).collect()).unwrap_or_default()
}

fn with_heard<R>(state_dir: &Path, f: impl FnOnce(&mut Heard) -> R) -> R {
    let mut all = HEARD.lock();
    let h = all.entry(state_dir.to_path_buf()).or_default();
    if !h.loaded {
        h.map = read_heard(state_dir);
        h.loaded = true;
    }
    f(h)
}

fn note(h: &mut Heard, node: &str, at_ms: i64) {
    if !crate::meet_cluster::word_ok(node) {
        return;
    }
    let cur = h.map.entry(node.to_owned()).or_insert(i64::MIN);
    if at_ms > *cur {
        *cur = at_ms;
        h.dirty = true;
    }
    while h.map.len() > HEARD_MAX {
        let Some(oldest) = h.map.iter().min_by_key(|(_, at)| **at).map(|(k, _)| k.clone()) else { break };
        h.map.remove(&oldest);
    }
}

fn flush(state_dir: &Path, h: &mut Heard) {
    if !h.dirty || h.written.is_some_and(|w| w.elapsed() < HEARD_WRITE) {
        return;
    }
    let body = json!({"v": 1, "heard": h.map});
    match crate::store::write_private(&state_dir.join(HEARD_FILE), format!("{body}\n").as_bytes()) {
        Ok(()) => {
            h.dirty = false;
            h.written = Some(Instant::now());
        }
        Err(e) => crate::meet::log_error(&format!("{HEARD_FILE} cannot be written: {e}")),
    }
}

/// One authenticated mesh call with `node` (either direction, refused ones too) at `at_ms`. Kept in memory, written at
/// most every 60 seconds.
pub fn note_heard(state_dir: &Path, node: &str, at_ms: i64) {
    with_heard(state_dir, |h| {
        note(h, node, at_ms);
        flush(state_dir, h);
    })
}

/// The coordinator's merge of a probed node's `heard` map: the maximum per node.
pub fn merge_heard(state_dir: &Path, reported: &BTreeMap<String, i64>) {
    with_heard(state_dir, |h| {
        for (node, at) in reported {
            note(h, node, *at);
        }
        flush(state_dir, h);
    })
}

/// When each node was last heard (ms), this node's own notes and merges.
pub fn heard(state_dir: &Path) -> BTreeMap<String, i64> {
    with_heard(state_dir, |h| h.map.clone())
}

/// The nodes the relay book refuses; empty without a book or with one that does not read.
pub fn refused(state_dir: &Path) -> Vec<String> {
    Book::read(state_dir).ok().flatten().map(|b| b.refused).unwrap_or_default()
}

/// The nodes of `directory` counted at `t`: heard within 24 hours, `me` always.
pub fn used_of(directory: &[String], heard: &BTreeMap<String, i64>, me: &str, t: i64) -> i64 {
    directory.iter().filter(|n| n.as_str() == me || heard.get(*n).is_some_and(|at| *at > t - WINDOW_MS)).count() as i64
}

/// MR-2a 7.5: pair mode reports 2 when the cluster status shows the peer heard in the last 24 hours, else 1.
pub fn pair_used(status: &Value) -> i64 {
    let lag = status.get("lagS").and_then(Value::as_f64).filter(|l| l.is_finite() && *l >= 0.0);
    if lag.is_some_and(|l| l <= (WINDOW_MS / 1000) as f64) {
        2
    } else {
        1
    }
}

// ── the relay book ───────────────────────────────────────────────────────────────────────────────────────────

/// What a reconcile did, in order; each is audited with actor `relay` (`meet.relays.*`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    ClockStart,
    ClockClear,
    Notice { day: i64 },
    Refuse { node: String },
    Rejoin { node: String },
}

/// The coordinator's view one reconcile needs.
pub struct Now<'a> {
    /// Effective time (ms).
    pub t: i64,
    pub seat_elapsed: i64,
    pub day_ms: i64,
    /// `clock-uncertain`: notices and the day-14 refusal wait.
    pub uncertain: bool,
    /// The license's `relays` while one is in force (`on` or `grace`); None: no rule runs.
    pub licensed: Option<i64>,
    /// This node, the coordinator: always counted, never refused.
    pub coordinator: &'a str,
    /// The node ids of the held v2 directory.
    pub directory: &'a [String],
    pub heard: &'a BTreeMap<String, i64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Book {
    pub used: i64,
    pub licensed: Option<i64>,
    /// node: (firstSeen, lastHeard), ms.
    pub nodes: BTreeMap<String, (i64, i64)>,
    pub clock: Option<Clock>,
    pub refused: Vec<String>,
}

fn bad() -> String {
    format!("{BOOK_FILE} is not valid; relay counting waits until it is fixed or restored")
}

fn int(v: Option<&Value>) -> Result<i64, String> {
    v.and_then(Value::as_i64).ok_or_else(bad)
}

impl Book {
    /// Read the book, fail closed: Ok(None) without one, Err for one that does not read.
    pub fn read(state_dir: &Path) -> Result<Option<Book>, String> {
        let Some(o) = crate::meet_time::read_object(&state_dir.join(BOOK_FILE))? else { return Ok(None) };
        if o.len() != KEYS.len() || !KEYS.iter().all(|k| o.contains_key(*k)) || o.get("v").and_then(Value::as_i64) != Some(1) {
            return Err(bad());
        }
        let mut b = Book { used: int(o.get("used"))?, ..Default::default() };
        b.licensed = match o.get("licensed") {
            Some(Value::Null) => None,
            v => Some(int(v)?),
        };
        for (node, n) in o.get("nodes").and_then(Value::as_object).ok_or_else(bad)? {
            b.nodes.insert(node.clone(), (int(n.get("firstSeen"))?, int(n.get("lastHeard"))?));
        }
        b.clock = match o.get("clock") {
            Some(Value::Null) => None,
            Some(Value::Object(c)) => {
                let mut notices = Vec::new();
                for n in c.get("notices").and_then(Value::as_array).ok_or_else(bad)? {
                    notices.push((int(n.get("day"))?, int(n.get("at"))?));
                }
                Some(Clock { started_at: int(c.get("startedAt"))?, start_elapsed: int(c.get("startElapsed"))?, notices })
            }
            _ => return Err(bad()),
        };
        for r in o.get("refused").and_then(Value::as_array).ok_or_else(bad)? {
            b.refused.push(r.as_str().filter(|s| !s.is_empty()).ok_or_else(bad)?.to_owned());
        }
        Ok(Some(b))
    }

    pub fn to_value(&self) -> Value {
        let clock = match &self.clock {
            None => Value::Null,
            Some(c) => json!({"startedAt": c.started_at, "startElapsed": c.start_elapsed, "notices": c.notices.iter().map(|(d, at)| json!({"day": d, "at": at})).collect::<Vec<_>>()}),
        };
        let nodes: Map<String, Value> = self.nodes.iter().map(|(k, (first, last))| (k.clone(), json!({"firstSeen": first, "lastHeard": last}))).collect();
        json!({"v": 1, "used": self.used, "licensed": self.licensed, "nodes": nodes, "clock": clock, "refused": self.refused})
    }

    pub fn save(&self, state_dir: &Path) -> Result<(), String> {
        crate::store::write_private(&state_dir.join(BOOK_FILE), format!("{}\n", self.to_value()).as_bytes()).map_err(|e| format!("{BOOK_FILE} cannot be written: {e}"))
    }

    /// The whole days of `seatElapsed` since the clock started.
    pub fn day(&self, seat_elapsed: i64, day_ms: i64) -> Option<i64> {
        self.clock.as_ref().map(|c| (seat_elapsed - c.start_elapsed).max(0) / day_ms.max(1))
    }

    /// The day-14 date (ISO), "" without a clock.
    pub fn refuse_date(&self) -> String {
        self.clock.as_ref().map(|c| crate::meet_json::iso_date((c.started_at + UNSEAT_DAY * crate::meet_time::DAY_MS) / 1000)).unwrap_or_default()
    }

    /// Whether the change since `before` is worth a write: anything but a `lastHeard` that moved less than an hour.
    fn differs(&self, before: &Book) -> bool {
        if self.used != before.used || self.licensed != before.licensed || self.clock != before.clock || self.refused != before.refused {
            return true;
        }
        if self.nodes.len() != before.nodes.len() {
            return true;
        }
        self.nodes.iter().any(|(k, (first, last))| match before.nodes.get(k) {
            None => true,
            Some((f, l)) => f != first || (last - l).abs() >= LAST_HEARD_STEP_MS,
        })
    }

    /// The day-14 order: the newest nodes first (by `firstSeen`, then id, a larger id counts as newer), never the
    /// coordinator.
    fn refuse_order(&self, coordinator: &str) -> Vec<String> {
        let mut rest: Vec<(&String, i64)> = self.nodes.iter().filter(|(k, _)| k.as_str() != coordinator).map(|(k, (first, _))| (k, *first)).collect();
        rest.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.0.as_bytes().cmp(a.0.as_bytes())));
        rest.into_iter().map(|(k, _)| k.clone()).collect()
    }

    /// Bring the book up to date: the nodes heard within 24 hours, `used`, `licensed`, and the clock (start, notices
    /// on days 0, 7 and 13, the day-14 refusal of the newest nodes over the license, clear and rejoin). The caller
    /// saves the book when the result says so.
    pub fn reconcile(&mut self, now: &Now) -> (bool, Vec<Event>) {
        let before = self.clone();
        let mut events = Vec::new();
        let t = now.t;
        // the nodes counted: listed in the directory and heard within the window (the coordinator always)
        self.nodes.retain(|k, _| now.directory.contains(k));
        for node in now.directory {
            let at = if node == now.coordinator { Some(t) } else { now.heard.get(node).copied() };
            match at.filter(|at| *at > t - WINDOW_MS) {
                Some(at) => {
                    let e = self.nodes.entry(node.clone()).or_insert((at.min(t), at));
                    e.1 = e.1.max(at);
                }
                None => {
                    self.nodes.remove(node);
                }
            }
        }
        self.used = self.nodes.len() as i64;
        self.licensed = now.licensed;
        // a refused node no longer counted has nothing left to refuse
        let gone: Vec<String> = self.refused.iter().filter(|r| !self.nodes.contains_key(*r)).cloned().collect();
        for node in gone {
            self.refused.retain(|r| *r != node);
            events.push(Event::Rejoin { node });
        }
        // R42-1: no rule runs without a license in force; the clock waits (its seat clock is paused)
        let Some(licensed) = now.licensed else {
            let changed = !events.is_empty() || self.differs(&before);
            return (changed, events);
        };
        let over = self.used > licensed;
        if over {
            if self.clock.is_none() {
                self.clock = Some(Clock { started_at: t, start_elapsed: now.seat_elapsed, notices: Vec::new() });
                events.push(Event::ClockStart);
            }
            if !now.uncertain {
                let day = self.day(now.seat_elapsed, now.day_ms).unwrap_or(0);
                if let Some(c) = self.clock.as_mut() {
                    for d in NOTICE_DAYS {
                        if day >= d && !c.notices.iter().any(|(n, _)| *n == d) {
                            c.notices.push((d, t));
                            events.push(Event::Notice { day: d });
                        }
                    }
                }
                if day >= UNSEAT_DAY {
                    let overage = (self.used - licensed) as usize;
                    let target: Vec<String> = self.refuse_order(now.coordinator).into_iter().take(overage).collect();
                    let rejoin: Vec<String> = self.refused.iter().filter(|r| !target.contains(r)).cloned().collect();
                    for node in rejoin {
                        self.refused.retain(|r| *r != node);
                        events.push(Event::Rejoin { node });
                    }
                    for node in target {
                        if !self.refused.contains(&node) {
                            self.refused.push(node.clone());
                            events.push(Event::Refuse { node });
                        }
                    }
                }
            }
        } else {
            if self.clock.take().is_some() {
                events.push(Event::ClockClear);
            }
            for node in std::mem::take(&mut self.refused) {
                events.push(Event::Rejoin { node });
            }
        }
        let changed = !events.is_empty() || self.differs(&before);
        (changed, events)
    }

    /// The fleet report's state: `refused` while any node is refused, `over` while more nodes run than the license
    /// covers, else `ok`.
    pub fn state(&self) -> &'static str {
        if !self.refused.is_empty() {
            "refused"
        } else if self.licensed.is_some_and(|l| self.used > l) {
            "over"
        } else {
            "ok"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: i64 = 1_800_000_000_000;
    const DAY: i64 = 86_400_000;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("lucid-relay-count-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn ids(n: &[&str]) -> Vec<String> {
        n.iter().map(|s| s.to_string()).collect()
    }

    /// `a` the coordinator; b, c, d heard at T0 + 1, 2, 3 (so d is the newest).
    fn heard_all(t: i64) -> BTreeMap<String, i64> {
        [("b", t - 3), ("c", t - 2), ("d", t - 1)].iter().map(|(k, v)| (k.to_string(), *v)).collect()
    }

    fn now<'a>(t: i64, elapsed: i64, licensed: Option<i64>, directory: &'a [String], heard: &'a BTreeMap<String, i64>) -> Now<'a> {
        Now { t, seat_elapsed: elapsed, day_ms: DAY, uncertain: false, licensed, coordinator: "a", directory, heard }
    }

    #[test]
    fn the_clock_starts_notices_on_days_0_7_13_and_day_14_refuses_the_newest_never_the_coordinator() {
        let d = ids(&["a", "b", "c", "d"]);
        let mut b = Book::default();
        let h = heard_all(T0);
        let (changed, ev) = b.reconcile(&now(T0, 0, Some(2), &d, &h));
        assert!(changed);
        assert_eq!(ev, vec![Event::ClockStart, Event::Notice { day: 0 }]);
        assert_eq!((b.used, b.licensed, b.state()), (4, Some(2), "over"));
        let h = heard_all(T0 + DAY);
        let (_, ev) = b.reconcile(&now(T0 + DAY, DAY, Some(2), &d, &h));
        assert!(ev.is_empty(), "day 0 notice once");
        let h = heard_all(T0 + 7 * DAY);
        assert_eq!(b.reconcile(&now(T0 + 7 * DAY, 7 * DAY, Some(2), &d, &h)).1, vec![Event::Notice { day: 7 }]);
        let h = heard_all(T0 + 13 * DAY);
        assert_eq!(b.reconcile(&now(T0 + 13 * DAY, 13 * DAY, Some(2), &d, &h)).1, vec![Event::Notice { day: 13 }]);
        let h = heard_all(T0 + 14 * DAY);
        let (_, ev) = b.reconcile(&now(T0 + 14 * DAY, 14 * DAY, Some(2), &d, &h));
        assert_eq!(ev, vec![Event::Refuse { node: "d".into() }, Event::Refuse { node: "c".into() }], "exactly the overage, newest first");
        assert_eq!(b.state(), "refused");
        assert!(!b.refused.contains(&"a".to_string()));
        // refused nodes keep trying: still counted, still refused, nothing flaps
        let h = heard_all(T0 + 15 * DAY);
        let (_, ev) = b.reconcile(&now(T0 + 15 * DAY, 15 * DAY, Some(2), &d, &h));
        assert!(ev.is_empty(), "{ev:?}");
        assert_eq!(b.used, 4);
    }

    #[test]
    fn the_coordinator_is_never_refused_even_when_it_is_the_newest() {
        let d = ids(&["a", "b"]);
        let h: BTreeMap<String, i64> = [("b".to_string(), T0 - 5)].into_iter().collect();
        let mut b = Book::default();
        b.reconcile(&now(T0, 0, Some(1), &d, &h));
        // the coordinator is the newest node of the book
        b.nodes.insert("a".into(), (T0 + 100, T0 + 100));
        let h: BTreeMap<String, i64> = [("b".to_string(), T0 + 14 * DAY)].into_iter().collect();
        let (_, ev) = b.reconcile(&now(T0 + 14 * DAY, 14 * DAY, Some(1), &d, &h));
        assert_eq!(ev, vec![Event::Notice { day: 7 }, Event::Notice { day: 13 }, Event::Refuse { node: "b".into() }]);
    }

    #[test]
    fn a_raised_license_or_a_removed_or_silent_node_clears_the_clock_and_rejoins() {
        let d = ids(&["a", "b", "c", "d"]);
        let mut b = Book::default();
        let h = heard_all(T0);
        b.reconcile(&now(T0, 0, Some(2), &d, &h));
        let h = heard_all(T0 + 14 * DAY);
        b.reconcile(&now(T0 + 14 * DAY, 14 * DAY, Some(2), &d, &h));
        assert_eq!(b.refused.len(), 2);
        // the license rises
        let mut raised = b.clone();
        let (_, ev) = raised.reconcile(&now(T0 + 14 * DAY, 14 * DAY, Some(4), &d, &h));
        assert_eq!(ev, vec![Event::ClockClear, Event::Rejoin { node: "d".into() }, Event::Rejoin { node: "c".into() }]);
        assert_eq!((raised.clock.as_ref(), raised.refused.len(), raised.state()), (None, 0, "ok"));
        // a node removed from the directory and one silent for 24 hours
        let fewer = ids(&["a", "b", "c"]);
        let mut h2 = heard_all(T0 + 16 * DAY);
        h2.insert("c".into(), T0 + 14 * DAY);
        let (_, ev) = b.reconcile(&now(T0 + 16 * DAY, 16 * DAY, Some(2), &fewer, &h2));
        assert_eq!(b.used, 2);
        assert!(ev.contains(&Event::ClockClear), "{ev:?}");
        assert!(ev.contains(&Event::Rejoin { node: "d".into() }) && ev.contains(&Event::Rejoin { node: "c".into() }), "{ev:?}");
        assert!(b.refused.is_empty() && b.clock.is_none());
    }

    #[test]
    fn no_rule_without_a_license_in_force_and_the_clock_waits_while_paused_or_uncertain() {
        let d = ids(&["a", "b", "c"]);
        let h = heard_all(T0);
        let mut b = Book::default();
        let (_, ev) = b.reconcile(&now(T0, 0, None, &d, &h));
        assert!(ev.is_empty() && b.clock.is_none());
        assert_eq!((b.used, b.licensed), (3, None));
        b.reconcile(&now(T0, 0, Some(2), &d, &h));
        assert!(b.clock.is_some());
        // stopped for 20 days: the seat clock is paused (its elapsed does not move) and no rule runs
        let h = heard_all(T0 + 20 * DAY);
        let (_, ev) = b.reconcile(&now(T0 + 20 * DAY, 0, None, &d, &h));
        assert!(ev.is_empty() && b.refused.is_empty() && b.clock.is_some());
        // back in force at elapsed 1 day: nothing refused yet
        let h = heard_all(T0 + 21 * DAY);
        let (_, ev) = b.reconcile(&now(T0 + 21 * DAY, DAY, Some(2), &d, &h));
        assert!(ev.is_empty(), "{ev:?}");
        // uncertain time: notices and the refusal wait
        let h = heard_all(T0 + 40 * DAY);
        let mut n = now(T0 + 40 * DAY, 15 * DAY, Some(2), &d, &h);
        n.uncertain = true;
        let (_, ev) = b.reconcile(&n);
        assert!(ev.is_empty() && b.refused.is_empty(), "{ev:?}");
        n.uncertain = false;
        let (_, ev) = b.reconcile(&n);
        assert_eq!(ev, vec![Event::Notice { day: 7 }, Event::Notice { day: 13 }, Event::Refuse { node: "c".into() }]);
    }

    #[test]
    fn a_last_heard_alone_rewrites_the_book_only_hourly() {
        let d = ids(&["a", "b"]);
        let mut b = Book::default();
        let h: BTreeMap<String, i64> = [("b".to_string(), T0)].into_iter().collect();
        assert!(b.reconcile(&now(T0, 0, Some(2), &d, &h)).0);
        let h: BTreeMap<String, i64> = [("b".to_string(), T0 + 60_000)].into_iter().collect();
        assert!(!b.reconcile(&now(T0 + 60_000, 0, Some(2), &d, &h)).0);
        let h: BTreeMap<String, i64> = [("b".to_string(), T0 + 2 * 3_600_000)].into_iter().collect();
        assert!(b.reconcile(&now(T0 + 2 * 3_600_000, 0, Some(2), &d, &h)).0);
    }

    #[test]
    fn the_book_round_trips_and_reads_fail_closed() {
        let dd = dir("book");
        assert_eq!(Book::read(&dd), Ok(None));
        assert!(refused(&dd).is_empty());
        let d = ids(&["a", "b", "c"]);
        let h = heard_all(T0 + 14 * DAY);
        let mut b = Book::default();
        b.reconcile(&now(T0, 0, Some(2), &d, &heard_all(T0)));
        b.reconcile(&now(T0 + 14 * DAY, 14 * DAY, Some(2), &d, &h));
        b.save(&dd).unwrap();
        assert_eq!(Book::read(&dd).unwrap(), Some(b.clone()));
        assert_eq!(refused(&dd), vec!["c".to_string()]);
        for broken in ["{", "[]", r#"{"v": 1}"#, r#"{"v": 2, "used": 1, "licensed": null, "nodes": {}, "clock": null, "refused": []}"#, r#"{"v": 1, "used": 1, "licensed": null, "nodes": {}, "clock": 3, "refused": []}"#, r#"{"v": 1, "used": 1, "licensed": null, "nodes": {}, "clock": null, "refused": [], "x": 1}"#] {
            std::fs::write(dd.join(BOOK_FILE), broken).unwrap();
            assert!(Book::read(&dd).is_err(), "{broken}");
            assert!(refused(&dd).is_empty(), "{broken}");
        }
    }

    #[test]
    fn heard_merge_keeps_the_maximum_and_persists() {
        let dd = dir("heard");
        note_heard(&dd, "b", T0);
        note_heard(&dd, "b", T0 - 10);
        merge_heard(&dd, &[("b".to_string(), T0 - 5), ("c".to_string(), T0 + 7), ("Not A Node".to_string(), T0)].into_iter().collect());
        let h = heard(&dd);
        assert_eq!(h.get("b"), Some(&T0));
        assert_eq!(h.get("c"), Some(&(T0 + 7)));
        assert!(!h.contains_key("Not A Node"));
        // the first note was written at once
        let on_disk = read_heard(&dd);
        assert_eq!(on_disk.get("b"), Some(&T0));
    }

    #[test]
    fn used_counts_the_directory_heard_within_24_hours_and_self() {
        let d = ids(&["a", "b", "c", "x"]);
        let h: BTreeMap<String, i64> = [("b".to_string(), T0 - 1000), ("c".to_string(), T0 - DAY), ("z".to_string(), T0)].into_iter().collect();
        assert_eq!(used_of(&d, &h, "a", T0), 2);
    }

    #[test]
    fn pair_mode_reports_two_or_one_and_never_starts_a_clock() {
        assert_eq!(pair_used(&json!({"mode": "pair", "lagS": 3})), 2);
        assert_eq!(pair_used(&json!({"mode": "pair", "lagS": 86_400})), 2);
        assert_eq!(pair_used(&json!({"mode": "pair", "lagS": 86_401})), 1);
        assert_eq!(pair_used(&json!({"mode": "pair", "lagS": null})), 1);
        assert_eq!(pair_used(&json!({})), 1);
    }
}
