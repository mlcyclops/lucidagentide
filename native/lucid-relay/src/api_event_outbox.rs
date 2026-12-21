//! API-1 revision 4 7.1: the hub raises call events in memory under its lock. A single worker
//! persists them outside that lock before offering them to the event chains. Delivery is at least
//! once: a crash after an append but before the outbox replacement can replay a record.

use crate::codec::{b64u, exact_keys, parse_json, stringify};
use crate::fleet_local::write_durable;
use serde_json::{json, Value};
use std::collections::{HashSet, VecDeque};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

pub const FILE: &str = "api-events-outbox.jsonl";
const REJECTED: &str = "api-events-rejected.jsonl";
pub const MAX_PENDING: usize = 10_000;
// Never rotate away unresolved evidence. A full quarantine requires operator intervention.
const REJECTED_BYTES: u64 = (MAX_PENDING * crate::api_events::EVENT_MAX) as u64;
const SAVE_FAILED: &str = "the event outbox could not be saved";
const REJECT_FAILED: &str = "the event quarantine could not be saved";

/// One pending event: `(org, type, data)`.
type Pending = (String, String, Value);

pub struct Outbox {
    path: PathBuf,
    pending: VecDeque<Pending>,
    dirty: bool,
    quarantined: usize,
    stopping: Arc<AtomicBool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    /// Appended, or outside the organizations this relay serves.
    Settled,
    /// Keep this event and the later events of its org for the next round.
    Retry,
    /// A permanent schema refusal. Retire only after preserving the record locally.
    Rejected,
}

fn decode(line: &[u8]) -> Option<Pending> {
    let mut v = parse_json(std::str::from_utf8(line).ok()?)?;
    let o = v.as_object_mut()?;
    if !exact_keys(o, &["org", "type", "data"], &["org", "type"]) {
        return None;
    }
    let org = o.get("org")?.as_str()?;
    if !crate::api_audit::org_ok(org) {
        return None;
    }
    let org = org.to_owned();
    let kind = o.get("type")?.as_str()?.to_owned();
    Some((org, kind, o.remove("data").unwrap_or(Value::Null)))
}

fn reject(out: &mut String, reason: &str, (org, kind, data): &Pending) {
    out.push_str(&stringify(&json!({"reason": reason, "org": org, "type": kind, "data": data})));
    out.push('\n');
}

impl Outbox {
    /// Do not mistake an unreadable outbox for an empty one. Preserve even undecodable lines
    /// byte for byte in the owner-only quarantine before replacing the active file.
    fn open(dir: &Path) -> Result<Outbox, String> {
        let path = dir.join(FILE);
        let text = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == ErrorKind::NotFound => Vec::new(),
            Err(_) => return Err("the event outbox could not be read".into()),
        };
        let mut outbox = Outbox { path, pending: VecDeque::new(), dirty: false, quarantined: 0, stopping: Arc::new(AtomicBool::new(false)) };
        let mut rejected = String::new();
        for line in text.split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
            if let Some(event) = decode(line) {
                outbox.pending.push_back(event);
            } else {
                rejected.push_str(&stringify(&json!({"reason": "malformed", "raw": b64u(line)})));
                rejected.push('\n');
            }
        }
        if !rejected.is_empty() {
            outbox.quarantine(&rejected)?;
            outbox.dirty = true;
            outbox.flush()?;
        }
        Ok(outbox)
    }

    /// Never append past a partial write. The active records remain retryable on any error.
    fn quarantine(&mut self, records: &str) -> Result<(), String> {
        let path = self.path.with_file_name(REJECTED);
        let bytes = records.as_bytes();
        if bytes.len() as u64 > REJECTED_BYTES {
            return Err(REJECT_FAILED.into());
        }
        match std::fs::OpenOptions::new().read(true).append(true).open(&path) {
            Ok(mut f) => {
                let size = f.metadata().map_err(|_| REJECT_FAILED)?.len();
                if size > REJECTED_BYTES - bytes.len() as u64 {
                    return Err(REJECT_FAILED.into());
                }
                if size > 0 {
                    let mut end = [0];
                    f.seek(SeekFrom::End(-1)).and_then(|_| f.read_exact(&mut end)).map_err(|_| REJECT_FAILED)?;
                    if end != [b'\n'] {
                        return Err(REJECT_FAILED.into());
                    }
                }
                f.write_all(bytes).and_then(|_| f.sync_all()).map_err(|_| REJECT_FAILED)?;
            }
            Err(e) if e.kind() == ErrorKind::NotFound => write_durable(&path, bytes).map_err(|_| REJECT_FAILED)?,
            Err(_) => return Err(REJECT_FAILED.into()),
        }
        self.quarantined += records.lines().count();
        Ok(())
    }

    fn push(&mut self, taken: impl IntoIterator<Item = Pending>) -> Result<(), String> {
        let before = self.pending.len();
        self.pending.extend(taken);
        self.dirty |= self.pending.len() != before;
        self.flush()
    }

    /// Even an empty subsequent hub batch must retry a failed push or removal. Never offer a
    /// record from an uncommitted push to the chains. Bound the active queue, preserving overflow.
    fn flush(&mut self) -> Result<(), String> {
        if !self.dirty {
            return Ok(());
        }
        let over = self.pending.len().saturating_sub(MAX_PENDING);
        if over != 0 {
            let mut records = String::new();
            for event in self.pending.iter().take(over) {
                reject(&mut records, "capacity", event);
            }
            self.quarantine(&records)?;
            self.pending.drain(..over);
        }
        if self.pending.is_empty() {
            match std::fs::remove_file(&self.path) {
                Err(e) if e.kind() != ErrorKind::NotFound => return Err(SAVE_FAILED.into()),
                _ => {}
            }
        } else {
            let mut out = String::new();
            for (org, kind, data) in &self.pending {
                out.push_str(&stringify(&json!({"org": org, "type": kind, "data": data})));
                out.push('\n');
            }
            write_durable(&self.path, out.as_bytes()).map_err(|_| SAVE_FAILED)?;
        }
        self.dirty = false;
        Ok(())
    }

    /// Retry blocks only its own org. Invalid records are not barriers: even if quarantine fails,
    /// keep them in the active file and retire the successful appends in their original order.
    pub(crate) fn deliver(&mut self, mut send: impl FnMut(&str, &str, &Value) -> Delivery) -> Result<usize, String> {
        self.flush()?;
        let mut held = HashSet::new();
        let mut outcomes = Vec::with_capacity(self.pending.len());
        let mut records = String::new();
        for event @ (org, kind, data) in &self.pending {
            // Do not spend the shutdown budget appending an entire old backlog to the chains.
            if self.stopping.load(Ordering::Relaxed) {
                break;
            }
            let outcome = if held.contains(org) { Delivery::Retry } else { send(org, kind, data) };
            match outcome {
                Delivery::Settled => {}
                Delivery::Retry => { held.insert(org); }
                Delivery::Rejected => reject(&mut records, "schema", event),
            }
            outcomes.push(outcome);
        }
        let retrying = held.len();
        let archive = if records.is_empty() { Ok(()) } else { self.quarantine(&records) };
        let before = self.pending.len();
        let mut outcomes = outcomes.into_iter();
        self.pending.retain(|_| match outcomes.next().unwrap_or(Delivery::Retry) {
            Delivery::Settled => false,
            Delivery::Retry => true,
            Delivery::Rejected => archive.is_err(),
        });
        self.dirty = before != self.pending.len();
        self.flush()?;
        archive?;
        Ok(retrying)
    }
}

/// One owner for both the periodic drain and the final local flush. The hub holds only these
/// channels, never a lock the worker needs for filesystem I/O or chain delivery.
pub(crate) struct Pump {
    stopping: Arc<AtomicBool>,
    stop: mpsc::SyncSender<()>,
    done: mpsc::Receiver<Result<(), String>>,
}

impl Pump {
    pub(crate) fn start(
        dir: &Path,
        take: impl Fn() -> Vec<(String, &'static str, Value)> + Send + 'static,
        deliver: impl Fn(&mut Outbox) -> Result<usize, String> + Send + 'static,
        note: impl Fn(&str, usize) + Send + 'static,
    ) -> Result<Pump, String> {
        let mut outbox = Outbox::open(dir)?;
        let stopping = outbox.stopping.clone();
        let (stop, wake) = mpsc::sync_channel(1);
        let (finished, done) = mpsc::sync_channel(1);
        std::thread::Builder::new().name("relay-api-call-events".into()).spawn(move || {
            let mut delay = Duration::from_secs(1);
            let mut storage_failed = false;
            let mut retrying = false;
            loop {
                let stopping = match wake.recv_timeout(delay) {
                    Ok(()) => true,
                    Err(mpsc::RecvTimeoutError::Timeout) => false,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                };
                // Keep the previous batch on a failed write, without taking unbounded further batches.
                let result = outbox.flush().and_then(|_| outbox.push(take().into_iter().map(|(org, kind, data)| (org, kind.to_owned(), data))));
                let result = result.and_then(|_| {
                    if stopping || outbox.pending.is_empty() || outbox.stopping.load(Ordering::Relaxed) {
                        Ok(0)
                    } else {
                        deliver(&mut outbox)
                    }
                });
                if outbox.quarantined != 0 {
                    note("call events isolated in the local quarantine", std::mem::take(&mut outbox.quarantined));
                }
                if stopping {
                    let _ = finished.send(result.map(|_| ()));
                    break;
                }
                // A single closed org must not delay other orgs. Back off only local persistence errors.
                match result {
                    Err(why) => {
                        if !storage_failed {
                            note(&why, 1);
                        }
                        storage_failed = true;
                        delay = (delay * 2).min(Duration::from_secs(60));
                    }
                    Ok(n) => {
                        if n != 0 && !retrying {
                            note("event chains unavailable; queued for retry", n);
                        }
                        retrying = n != 0;
                        storage_failed = false;
                        delay = Duration::from_secs(1);
                    }
                }
            }
        }).map_err(|_| "the event worker could not start".to_string())?;
        Ok(Pump { stopping, stop, done })
    }

    pub(crate) fn stop(&self, timeout: Duration) -> Result<(), String> {
        self.stopping.store(true, Ordering::Relaxed);
        let _ = self.stop.try_send(());
        match self.done.recv_timeout(timeout) {
            Ok(result) => result,
            Err(mpsc::RecvTimeoutError::Timeout) => Err("the final event outbox flush timed out".into()),
            Err(mpsc::RecvTimeoutError::Disconnected) => Err("the event worker stopped before flushing".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fleet_ca::tests_dir;

    fn ev(org: &str, kind: &str, room: &str) -> Pending {
        (org.into(), kind.into(), json!({"room": room}))
    }

    #[test]
    fn an_event_leaves_the_outbox_only_once_the_chain_takes_it() {
        let dir = tests_dir("api-event-outbox-retry");
        let mut o = Outbox::open(&dir).unwrap();
        o.push([ev("acme", "meeting.started", "m-1"), ev("acme", "member.joined", "m-1"), ev("beta", "meeting.started", "m-2")]).unwrap();
        let mut seen = Vec::new();
        o.deliver(|org, kind, _| {
            seen.push(format!("{org}/{kind}"));
            if org == "acme" { Delivery::Retry } else { Delivery::Settled }
        }).unwrap();
        assert_eq!(seen, ["acme/meeting.started", "beta/meeting.started"]);
        let mut again = Outbox::open(&dir).unwrap();
        let mut sent = Vec::new();
        again.deliver(|org, kind, data| {
            sent.push((org.to_owned(), kind.to_owned(), data.clone()));
            Delivery::Settled
        }).unwrap();
        assert_eq!(sent, [ev("acme", "meeting.started", "m-1"), ev("acme", "member.joined", "m-1")]);
        assert!(!dir.join(FILE).exists());
        assert!(Outbox::open(&dir).unwrap().pending.is_empty());
    }

    #[test]
    fn a_full_outbox_preserves_its_oldest_events_in_quarantine() {
        let dir = tests_dir("api-event-outbox-full");
        let mut o = Outbox::open(&dir).unwrap();
        o.push((0..MAX_PENDING + 2).map(|i| ev("acme", "member.joined", &format!("m-{i}")))).unwrap();
        let records: Vec<_> = std::fs::read_to_string(dir.join(REJECTED)).unwrap().lines().map(|l| parse_json(l).unwrap()).collect();
        assert_eq!(records[0]["reason"], "capacity");
        assert_eq!(records[0]["data"]["room"], "m-0");
        assert_eq!(records[1]["data"]["room"], "m-1");
        assert_eq!(Outbox::open(&dir).unwrap().pending.len(), MAX_PENDING);
    }

    #[test]
    fn unreadable_and_malformed_outboxes_are_not_silently_replaced() {
        let dir = tests_dir("api-event-outbox-bad-lines");
        std::fs::create_dir(dir.join(FILE)).unwrap();
        assert!(Outbox::open(&dir).is_err());
        std::fs::remove_dir(dir.join(FILE)).unwrap();
        let bytes = b"\xffbad\n{\"org\":\"acme\",\"type\":\"meeting.started\"}\n";
        std::fs::write(dir.join(FILE), bytes).unwrap();
        std::fs::create_dir(dir.join(REJECTED)).unwrap();
        assert!(Outbox::open(&dir).is_err());
        assert_eq!(std::fs::read(dir.join(FILE)).unwrap(), bytes);
        std::fs::remove_dir(dir.join(REJECTED)).unwrap();
        let outbox = Outbox::open(&dir).unwrap();
        assert_eq!(outbox.pending[0].1, "meeting.started");
        let record = parse_json(&std::fs::read_to_string(dir.join(REJECTED)).unwrap()).unwrap();
        assert_eq!(record["raw"], b64u(b"\xffbad"));
        assert_eq!(Outbox::open(&dir).unwrap().quarantined, 0);
    }

    #[test]
    fn failed_quarantine_keeps_the_rejected_record_but_not_successful_appends() {
        let dir = tests_dir("api-event-outbox-quarantine");
        let mut o = Outbox::open(&dir).unwrap();
        let bad = ev("acme", "future.event", "m-1");
        o.push([bad.clone(), ev("acme", "member.joined", "m-2"), ev("beta", "meeting.started", "m-3")]).unwrap();
        std::fs::create_dir(dir.join(REJECTED)).unwrap();
        assert!(o.deliver(|_, kind, _| if kind == "future.event" { Delivery::Rejected } else { Delivery::Settled }).is_err());
        let mut again = Outbox::open(&dir).unwrap();
        assert_eq!(again.pending, [bad]);
        std::fs::remove_dir(dir.join(REJECTED)).unwrap();
        again.deliver(|_, _, _| Delivery::Rejected).unwrap();
        assert!(!dir.join(FILE).exists());
        let record = parse_json(&std::fs::read_to_string(dir.join(REJECTED)).unwrap()).unwrap();
        assert_eq!(record, json!({"reason": "schema", "org": "acme", "type": "future.event", "data": {"room": "m-1"}}));
    }

    #[test]
    fn failed_push_is_retried_before_delivery_even_without_new_events() {
        let dir = tests_dir("api-event-outbox-failed-push");
        let mut o = Outbox::open(&dir).unwrap();
        std::fs::create_dir(dir.join(FILE)).unwrap();
        let event = ev("acme", "meeting.started", "m-1");
        assert!(o.push([event.clone()]).is_err());
        assert!(o.deliver(|_, _, _| panic!("uncommitted event offered to chains")).is_err());
        std::fs::remove_dir(dir.join(FILE)).unwrap();
        o.push([]).unwrap();
        assert_eq!(Outbox::open(&dir).unwrap().pending, [event]);
    }

    #[test]
    fn stop_during_delivery_leaves_the_unattempted_tail_durable() {
        let dir = tests_dir("api-event-outbox-stop-delivery");
        let mut o = Outbox::open(&dir).unwrap();
        let tail = ev("acme", "meeting.ended", "m-1");
        o.push([ev("acme", "meeting.started", "m-1"), tail.clone()]).unwrap();
        let stopping = o.stopping.clone();
        o.deliver(|_, _, _| {
            stopping.store(true, Ordering::Relaxed);
            Delivery::Settled
        }).unwrap();
        assert_eq!(Outbox::open(&dir).unwrap().pending, [tail]);
    }

    #[test]
    fn stop_wakes_the_worker_and_waits_for_the_last_local_batch() {
        let dir = tests_dir("api-event-outbox-final");
        let (resume, wait) = mpsc::channel();
        let pump = Pump::start(&dir, move || {
            if wait.recv().is_err() {
                return Vec::new();
            }
            vec![("acme".into(), "member.left", json!({"room": "m-1"}))]
        }, |_| Ok(0), |_, _| {}).unwrap();
        assert!(pump.stop(Duration::ZERO).is_err());
        resume.send(()).unwrap();
        drop(resume);
        pump.stop(Duration::from_secs(5)).unwrap();
        assert_eq!(Outbox::open(&dir).unwrap().pending, [ev("acme", "member.left", "m-1")]);
    }

    #[test]
    fn stop_propagates_a_failed_final_write() {
        let dir = tests_dir("api-event-outbox-final-failed");
        let path = dir.join(FILE);
        let pump = Pump::start(&dir, move || {
            std::fs::create_dir_all(&path).unwrap();
            vec![("acme".into(), "member.left", Value::Null)]
        }, |_| Ok(0), |_, _| {}).unwrap();
        assert_eq!(pump.stop(Duration::from_secs(5)).unwrap_err(), SAVE_FAILED);
    }
}
