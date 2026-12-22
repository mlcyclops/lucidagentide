// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of desktop/turn_recovery.ts: one execution owns its answer, not its transports. Only the
//! current/latest turn is retained. `AbortSignal` wiring and the `ended` promise are not ported;
//! `detach` is the abort path.
use crate::turn_pending::PendingView;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// The event shape a turn streams: its `type` and optional `id` (used for "permission" replay).
pub trait TurnEventData: Clone {
    fn event_type(&self) -> &str;
    fn id(&self) -> Option<&str>;
}

#[derive(Clone, Debug, PartialEq)]
pub struct TurnStatus {
    pub turn_id: String,
    pub session_id: Option<String>,
    pub started_at: u64,
    pub running: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TurnSnapshot {
    pub turn_id: String,
    pub session_id: Option<String>,
    pub started_at: u64,
    pub running: bool,
    pub prompt: String,
    pub text: String,
    pub pending: Vec<PendingView>,
}

/// P-ACCT.2 (ADR-0831): how a turn ended.
#[derive(Default, Clone, Debug, PartialEq)]
pub struct TurnEnd {
    pub model: Option<String>,
    pub usage_limit: Option<bool>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TurnEvent<E> {
    Live(E),
    Snapshot(TurnSnapshot),
    Done { text: String, end: TurnEnd },
}

/// `Err` = the consumer threw: the observer is removed.
pub type Observer<E> = Box<dyn FnMut(&TurnEvent<E>) -> Result<(), ()>>;

/// `id` identifies the observer for `LiveTurn::detach`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Attachment {
    pub attached: bool,
    pub running: bool,
    pub id: u64,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Stand-in for omp's `Snowflake.next()`: a unique, time-ordered, non-empty hex id. The ms timestamp
/// sits in the high bits, a process-wide sequence in the low 22; strictly increasing within a process.
pub fn snowflake_next() -> String {
    static LAST: AtomicU64 = AtomicU64::new(0);
    let base = now_ms() << 22;
    let mut prev = LAST.load(Ordering::Relaxed);
    loop {
        let next = base.max(prev + 1);
        match LAST.compare_exchange_weak(prev, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return format!("{next:016x}"),
            Err(p) => prev = p,
        }
    }
}

pub struct LiveTurn<E> {
    pub turn_id: String,
    pub started_at: u64,
    pub prompt: String,
    pub request_id: Option<String>,
    pub text: String,
    pub session_id: Option<String>,
    running: bool,
    observers: Vec<(u64, Observer<E>)>,
    next_observer: u64,
    /// Insertion-ordered (JS `Map`): a re-set key keeps its slot.
    permissions: Vec<(String, E)>,
    pending: Option<Box<dyn Fn() -> Vec<PendingView>>>,
    end: TurnEnd,
}

impl<E: TurnEventData> LiveTurn<E> {
    pub fn new(
        prompt: &str,
        session_id: Option<&str>,
        pending: Box<dyn Fn() -> Vec<PendingView>>,
        request_id: Option<&str>,
    ) -> Self {
        LiveTurn {
            turn_id: snowflake_next(),
            started_at: now_ms(),
            prompt: prompt.to_string(),
            request_id: request_id.map(str::to_string),
            text: String::new(),
            session_id: session_id.map(str::to_string),
            running: true,
            observers: Vec::new(),
            next_observer: 0,
            permissions: Vec::new(),
            pending: Some(pending),
            end: TurnEnd::default(),
        }
    }

    pub fn running(&self) -> bool {
        self.running
    }

    pub fn status(&self) -> TurnStatus {
        TurnStatus {
            turn_id: self.turn_id.clone(),
            session_id: self.session_id.clone(),
            started_at: self.started_at,
            running: self.running,
        }
    }

    pub fn matches(&self, turn_id: Option<&str>, request_id: Option<&str>) -> bool {
        match turn_id {
            Some(t) => t == self.turn_id,
            None => request_id.is_none() || request_id == self.request_id.as_deref(),
        }
    }

    pub fn snapshot(&self) -> TurnSnapshot {
        TurnSnapshot {
            turn_id: self.turn_id.clone(),
            session_id: self.session_id.clone(),
            started_at: self.started_at,
            running: self.running,
            prompt: self.prompt.clone(),
            text: self.text.clone(),
            pending: self.pending.as_ref().map(|f| f()).unwrap_or_default(),
        }
    }

    pub fn subscriber_count(&self) -> usize {
        self.observers.len()
    }

    /// Delivers a snapshot, then replays open permissions (running) or delivers `done` and detaches
    /// (finished). An observer that errs on any delivery is detached and gets nothing more.
    pub fn attach(&mut self, mut observer: Observer<E>) -> Attachment {
        let running = self.running;
        let id = self.next_observer;
        self.next_observer += 1;
        let mut ok = observer(&TurnEvent::Snapshot(self.snapshot())).is_ok();
        if running {
            for (_, e) in &self.permissions {
                if !ok {
                    break;
                }
                ok = observer(&TurnEvent::Live(e.clone())).is_ok();
            }
            if ok {
                self.observers.push((id, observer));
            }
        } else if ok {
            let _ = observer(&TurnEvent::Done {
                text: self.text.clone(),
                end: self.end.clone(),
            });
        }
        Attachment {
            attached: true,
            running,
            id,
        }
    }

    pub fn detach(&mut self, a: &Attachment) {
        self.observers.retain(|(id, _)| *id != a.id);
    }

    pub fn emit(&mut self, e: E) {
        if !self.running {
            return;
        }
        if e.event_type() == "permission"
            && let Some(id) = e.id().filter(|id| !id.is_empty())
        {
            let id = id.to_string();
            match self.permissions.iter_mut().find(|(k, _)| *k == id) {
                Some(slot) => slot.1 = e.clone(),
                None => self.permissions.push((id, e.clone())),
            }
        }
        let event = TurnEvent::Live(e);
        self.observers.retain_mut(|(_, o)| o(&event).is_ok());
    }

    pub fn resolve_permission(&mut self, id: &str) {
        self.permissions.retain(|(k, _)| k != id);
    }

    /// Delivers `done` (with how the turn ended) to every observer, then detaches them all.
    pub fn finish(&mut self, end: Option<TurnEnd>) {
        if !self.running {
            return;
        }
        self.running = false;
        self.permissions.clear();
        self.pending = None;
        self.end = end.unwrap_or_default();
        let event = TurnEvent::Done {
            text: self.text.clone(),
            end: self.end.clone(),
        };
        for (_, o) in &mut self.observers {
            let _ = o(&event);
        }
        self.observers.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[derive(Clone, Debug, PartialEq)]
    struct Ev(&'static str, Option<&'static str>);
    impl TurnEventData for Ev {
        fn event_type(&self) -> &str {
            self.0
        }
        fn id(&self) -> Option<&str> {
            self.1
        }
    }

    fn rec(log: &Rc<RefCell<Vec<String>>>, fail_on: Option<&'static str>) -> Observer<Ev> {
        let log = log.clone();
        Box::new(move |e| {
            let tag = match e {
                TurnEvent::Live(ev) => ev.0.to_string(),
                TurnEvent::Snapshot(_) => "snap".into(),
                TurnEvent::Done { .. } => "done".into(),
            };
            log.borrow_mut().push(tag.clone());
            if Some(tag.as_str()) == fail_on {
                Err(())
            } else {
                Ok(())
            }
        })
    }

    #[test]
    fn observer_lifecycle() {
        let mut t: LiveTurn<Ev> = LiveTurn::new("p", None, Box::new(Vec::new), Some("r"));
        assert!(t.matches(None, Some("r")) && !t.matches(None, Some("x")) && t.matches(None, None));
        assert!(snowflake_next() < snowflake_next());
        let log = Rc::new(RefCell::new(Vec::new()));
        let a = t.attach(rec(&log, None));
        t.emit(Ev("permission", Some("p1")));
        t.attach(rec(&log, Some("text")));
        let late = Rc::new(RefCell::new(Vec::new()));
        t.attach(rec(&late, None));
        assert_eq!(*late.borrow(), ["snap", "permission"]);
        assert_eq!(t.subscriber_count(), 3);
        t.emit(Ev("text", None));
        assert_eq!(t.subscriber_count(), 2);
        t.detach(&a);
        t.finish(None);
        assert_eq!(t.subscriber_count(), 0);
        assert_eq!(
            *log.borrow(),
            ["snap", "permission", "snap", "permission", "text", "text"]
        );
        assert_eq!(*late.borrow(), ["snap", "permission", "text", "done"]);
        t.emit(Ev("text", None));
        let after = Rc::new(RefCell::new(Vec::new()));
        let at = t.attach(rec(&after, None));
        assert!(!at.running && t.subscriber_count() == 0);
        assert_eq!(*after.borrow(), ["snap", "done"]);
    }
}
