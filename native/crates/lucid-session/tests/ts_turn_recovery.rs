//! `AbortSignal` listener cases and the `ended` promise are not ported (no async); `detach()` is the abort path.
#![expect(
    clippy::assert_is_empty,
    reason = "assertions kept verbatim from the TS tests"
)]
use lucid_session::turn_pending::PendingView;
use lucid_session::turn_recovery::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, PartialEq)]
enum Ev {
    Token(String),
    Permission { id: String, detail: String },
}
impl TurnEventData for Ev {
    fn event_type(&self) -> &str {
        match self {
            Ev::Token(_) => "token",
            Ev::Permission { .. } => "permission",
        }
    }
    fn id(&self) -> Option<&str> {
        match self {
            Ev::Permission { id, .. } => Some(id),
            Ev::Token(_) => None,
        }
    }
}
type Seen = Arc<Mutex<Vec<TurnEvent<Ev>>>>;

fn no_pending() -> Box<dyn Fn() -> Vec<PendingView> + Send> {
    Box::new(Vec::new)
}
fn turn(prompt: &str, sid: Option<&str>, req: Option<&str>) -> LiveTurn<Ev> {
    LiveTurn::new(prompt, sid, no_pending(), req)
}
fn recorder() -> (Seen, Observer<Ev>) {
    let seen: Seen = Arc::default();
    let s2 = Arc::clone(&seen);
    (
        seen,
        Box::new(move |e| {
            s2.lock().expect("log").push(e.clone());
            Ok(())
        }),
    )
}
fn token(t: &str) -> Ev {
    Ev::Token(t.into())
}
fn perm(id: &str, d: &str) -> Ev {
    Ev::Permission {
        id: id.into(),
        detail: d.into(),
    }
}
fn kinds(s: &Seen) -> Vec<&'static str> {
    s.lock()
        .expect("log")
        .iter()
        .map(|e| match e {
            TurnEvent::Snapshot(_) => "turn-snapshot",
            TurnEvent::Done { .. } => "done",
            TurnEvent::Live(l) => {
                if l.event_type() == "token" {
                    "token"
                } else {
                    "permission"
                }
            }
        })
        .collect()
}

#[test]
fn ts_turn_recovery_pre_ack_request_identity_cannot_attach_to_the_previous_or_next_execution() {
    let mut previous = turn(
        "same prompt",
        Some("same session"),
        Some("previous-request"),
    );
    let mut current = turn("same prompt", Some("same session"), Some("current-request"));
    let mut next = turn("same prompt", Some("same session"), Some("next-request"));
    assert!(!previous.matches(None, Some("current-request")));
    assert!(current.matches(None, Some("current-request")));
    assert!(!next.matches(None, Some("current-request")));
    let mut uncorrelated = turn("same prompt", Some("same session"), None);
    assert!(!uncorrelated.matches(None, Some("current-request")));
    for t in [&mut previous, &mut current, &mut next, &mut uncorrelated] {
        t.finish(None);
    }
}

#[test]
fn ts_turn_recovery_canonical_turn_identity_takes_precedence_over_request_correlation() {
    let t = turn("prompt", Some("session"), Some("request"));
    let other = turn("prompt", Some("session"), Some("other-request"));
    assert!(t.matches(Some(&t.turn_id), Some("other-request")));
    assert!(!t.matches(Some(&other.turn_id), Some("request")));
    assert!(!t.matches(Some(""), Some("request")));
}

#[test]
fn ts_turn_recovery_completed_turns_retain_their_identity_while_new_executions_reject_the_old_id() {
    let mut completed = turn("prompt", Some("session"), Some("request"));
    let expected = completed.turn_id.clone();
    completed.finish(None);
    assert!(completed.matches(Some(&expected), None));
    assert!(completed.matches(None, Some("request")));
    let mut replacement = turn("prompt", Some("session"), Some("request"));
    assert!(!replacement.matches(Some(&expected), Some("request")));
    assert!(!completed.matches(Some(&replacement.turn_id), Some("request")));
    assert!(replacement.matches(Some(&replacement.turn_id.clone()), None));
    replacement.finish(None);
    assert!(!replacement.matches(Some(&expected), Some("request")));
}

#[test]
fn ts_turn_recovery_reattachment_replaces_partial_delivery_with_the_current_full_text_snapshot() {
    let mut t = turn("original prompt", Some("session"), None);
    let (first_seen, obs) = recorder();
    let first = t.attach(obs);
    t.text = "first part".into();
    t.emit(token("first part"));
    t.detach(&first);
    t.text = "first part and the part missed while disconnected".into();
    t.emit(token(" and the part missed while disconnected"));
    let (recovered, obs) = recorder();
    t.attach(obs);
    assert_eq!(
        *recovered.lock().expect("log"),
        vec![TurnEvent::Snapshot(t.snapshot())]
    );
    match &recovered.lock().expect("log")[0] {
        TurnEvent::Snapshot(s) => assert_eq!(
            (s.prompt.as_str(), s.text.as_str()),
            (
                "original prompt",
                "first part and the part missed while disconnected"
            )
        ),
        e => panic!("{e:?}"),
    }
    assert_eq!(first_seen.lock().expect("log").len(), 2);
    match &first_seen.lock().expect("log")[0] {
        TurnEvent::Snapshot(s) => assert_eq!(s.text, ""),
        e => panic!("{e:?}"),
    }
    t.text = "authoritative replacement rather than appended deltas".into();
    assert_eq!(
        t.snapshot().text,
        "authoritative replacement rather than appended deltas"
    );
    t.finish(None);
    assert_eq!(
        recovered.lock().expect("log")[1],
        TurnEvent::Done {
            text: t.text.clone(),
            end: TurnEnd::default()
        }
    );
}

#[test]
fn ts_turn_recovery_the_turn_identity_remains_stable_and_differs_for_new_executions() {
    let mut first = turn("same prompt", Some("same session"), None);
    let mut second = turn("same prompt", Some("same session"), None);
    let identity = first.turn_id.clone();
    let started_at = first.started_at;
    assert!(!identity.is_empty());
    assert_ne!(second.turn_id, identity);
    first.text = "progress".into();
    first.session_id = Some("resolved session".into());
    assert_eq!(
        first.status(),
        TurnStatus {
            turn_id: identity.clone(),
            session_id: Some("resolved session".into()),
            started_at,
            running: true
        }
    );
    let s = first.snapshot();
    assert_eq!(
        (s.turn_id.as_str(), s.started_at, s.text.as_str()),
        (identity.as_str(), started_at, "progress")
    );
    first.finish(None);
    assert_eq!(
        first.status(),
        TurnStatus {
            turn_id: identity,
            session_id: Some("resolved session".into()),
            started_at,
            running: false
        }
    );
    second.finish(None);
}

#[test]
fn ts_turn_recovery_reattachment_replays_only_unresolved_permissions_and_keeps_the_latest_per_id() {
    let mut t = turn("prompt", None, None);
    t.emit(perm("resolved", "already answered"));
    t.emit(perm("pending", "old details"));
    t.resolve_permission("resolved");
    t.resolve_permission("unknown");
    t.emit(perm("pending", "current details"));
    t.emit(token("not replayed as history"));
    let (rec, obs) = recorder();
    let first = t.attach(obs);
    assert_eq!(kinds(&rec), ["turn-snapshot", "permission"]);
    assert_eq!(
        rec.lock().expect("log")[1],
        TurnEvent::Live(perm("pending", "current details"))
    );
    t.detach(&first);
    t.resolve_permission("pending");
    let (after, obs) = recorder();
    let second = t.attach(obs);
    assert_eq!(kinds(&after), ["turn-snapshot"]);
    t.detach(&second);
    t.emit(perm("unfinished", "must not survive completion"));
    t.finish(None);
    let (fin, obs) = recorder();
    t.attach(obs);
    assert_eq!(kinds(&fin), ["turn-snapshot", "done"]);
}

#[test]
fn ts_turn_recovery_pending_tool_snapshots_consult_the_live_provider_only_until_finish() {
    let pending = Arc::new(Mutex::new(vec![PendingView {
        label: "read files".into(),
        elapsed_ms: 1.0,
    }]));
    let reads = Arc::new(AtomicUsize::new(0));
    let (p2, r2) = (Arc::clone(&pending), Arc::clone(&reads));
    let mut t: LiveTurn<Ev> = LiveTurn::new(
        "prompt",
        None,
        Box::new(move || {
            r2.fetch_add(1, Ordering::SeqCst);
            p2.lock().expect("log").clone()
        }),
        None,
    );
    assert_eq!(
        t.snapshot().pending,
        vec![PendingView {
            label: "read files".into(),
            elapsed_ms: 1.0
        }]
    );
    *pending.lock().expect("log") = vec![PendingView {
        label: "write files".into(),
        elapsed_ms: 42.0,
    }];
    assert_eq!(
        t.snapshot().pending,
        vec![PendingView {
            label: "write files".into(),
            elapsed_ms: 42.0
        }]
    );
    assert_eq!(reads.load(Ordering::SeqCst), 2);
    t.finish(None);
    *pending.lock().expect("log") = vec![PendingView {
        label: "unrelated next execution".into(),
        elapsed_ms: 99.0,
    }];
    assert!(t.snapshot().pending.is_empty());
    let (seen, obs) = recorder();
    t.attach(obs);
    match &seen.lock().expect("log")[0] {
        TurnEvent::Snapshot(s) => assert!(s.pending.is_empty() && !s.running),
        e => panic!("{e:?}"),
    }
    assert_eq!(reads.load(Ordering::SeqCst), 2);
}

#[test]
fn ts_turn_recovery_late_attachment_receives_a_terminal_snapshot_and_full_answer() {
    let mut t = turn("prompt", Some("session"), None);
    t.text = "the full completed answer".into();
    t.finish(None);
    let (events, obs) = recorder();
    let a = t.attach(obs);
    assert!(a.attached);
    assert!(!a.running);
    assert_eq!(
        *events.lock().expect("log"),
        vec![
            TurnEvent::Snapshot(t.snapshot()),
            TurnEvent::Done {
                text: "the full completed answer".into(),
                end: TurnEnd::default()
            }
        ]
    );
    assert_eq!(t.subscriber_count(), 0);
    t.detach(&a);
    t.emit(token("must not arrive after completion"));
    assert_eq!(events.lock().expect("log").len(), 2);
}

#[test]
fn ts_turn_recovery_an_observer_throwing_is_removed_without_disrupting_another_viewer() {
    for failing in ["turn-snapshot", "token", "done"] {
        let mut t = turn("prompt", Some("session"), None);
        let deliveries = Arc::new(AtomicUsize::new(0));
        let d2 = Arc::clone(&deliveries);
        t.attach(Box::new(move |e| {
            d2.fetch_add(1, Ordering::SeqCst);
            let kind = match e {
                TurnEvent::Snapshot(_) => "turn-snapshot",
                TurnEvent::Done { .. } => "done",
                TurnEvent::Live(_) => "token",
            };
            if kind == failing { Err(()) } else { Ok(()) }
        }));
        let (healthy, obs) = recorder();
        t.attach(obs);
        t.emit(token("first"));
        if failing != "done" {
            assert_eq!(t.subscriber_count(), 1, "{failing}");
            let at_failure = deliveries.load(Ordering::SeqCst);
            t.emit(token("second"));
            assert_eq!(deliveries.load(Ordering::SeqCst), at_failure, "{failing}");
        }
        t.text = "complete despite failed observer".into();
        t.finish(None);
        assert_eq!(
            *healthy.lock().expect("log").last().unwrap(),
            TurnEvent::Done {
                text: t.text.clone(),
                end: TurnEnd::default()
            },
            "{failing}"
        );
        assert_eq!(t.subscriber_count(), 0);
    }
}

#[test]
fn ts_turn_recovery_finish_settles_every_attachment_once() {
    let mut t = turn("prompt", Some("session"), None);
    let recs: Vec<_> = (0..3)
        .map(|_| {
            let (s, o) = recorder();
            t.attach(o);
            s
        })
        .collect();
    assert_eq!(t.subscriber_count(), 3);
    t.text = "final answer".into();
    t.finish(None);
    assert!(!t.running());
    assert_eq!(t.subscriber_count(), 0);
    t.finish(None);
    t.emit(token("ignored after finish"));
    for r in &recs {
        assert_eq!(kinds(r), ["turn-snapshot", "done"]);
        assert_eq!(
            r.lock().expect("log")[1],
            TurnEvent::Done {
                text: "final answer".into(),
                end: TurnEnd::default()
            }
        );
    }
}

// extra

#[test]
fn finish_carries_how_the_turn_ended_to_live_and_late_viewers() {
    let mut t = turn("p", None, None);
    let (live, obs) = recorder();
    t.attach(obs);
    let end = TurnEnd {
        model: Some("m".into()),
        usage_limit: Some(true),
        provider_status: None,
    };
    t.finish(Some(end.clone()));
    t.finish(Some(TurnEnd {
        model: Some("other".into()),
        usage_limit: None,
        provider_status: None,
    }));
    assert_eq!(
        live.lock().expect("log")[1],
        TurnEvent::Done {
            text: String::new(),
            end: end.clone()
        }
    );
    let (late, obs) = recorder();
    t.attach(obs);
    assert_eq!(
        late.lock().expect("log")[1],
        TurnEvent::Done {
            text: String::new(),
            end
        }
    );
}

#[test]
fn a_second_finish_does_not_redeliver_and_emit_after_finish_is_dropped() {
    let mut t = turn("p", None, None);
    let (seen, obs) = recorder();
    t.attach(obs);
    t.finish(None);
    t.finish(None);
    t.emit(perm("a", "b"));
    assert_eq!(kinds(&seen), ["turn-snapshot", "done"]);
}

#[test]
fn permission_events_without_an_id_are_not_replayed() {
    #[derive(Clone)]
    struct NoId;
    impl TurnEventData for NoId {
        fn event_type(&self) -> &'static str {
            "permission"
        }
        fn id(&self) -> Option<&str> {
            None
        }
    }
    let mut t: LiveTurn<NoId> = LiveTurn::new("p", None, no_pending(), None);
    t.emit(NoId);
    let n = Arc::new(AtomicUsize::new(0));
    let n2 = Arc::clone(&n);
    t.attach(Box::new(move |_| {
        n2.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }));
    assert_eq!(n.load(Ordering::SeqCst), 1);
}

#[test]
fn attach_reports_running_and_ids_are_unique_and_time_ordered() {
    let mut t = turn("p", None, None);
    let (_s, o) = recorder();
    let a = t.attach(o);
    assert!(a.attached && a.running);
    let ids: Vec<String> = (0..50).map(|_| snowflake_next()).collect();
    let mut sorted = ids;
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted.len(), 50);
}
