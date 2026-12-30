// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Tests ported from `desktop/interject_store.test.ts` (15), then branches the TS suite leaves
//! uncovered (`char_`).

use lucid_base::health_watch::HEALTH_PROBE_NOTE;
use lucid_session::interject_store::*;
use std::time::Duration;

fn note(from: &str, name: &str, text: &str) -> PeerNote {
    PeerNote {
        from: from.into(),
        name: name.into(),
        text: text.into(),
    }
}

/// The user's own push.
fn push(running: Option<bool>) -> TargetState {
    TargetState {
        running,
        live: true,
    }
}

/// A harness note.
fn harness(running: Option<bool>) -> TargetState {
    TargetState {
        running,
        live: false,
    }
}

// ---- peer notes ----

#[test]
fn ts_interject_store_peer_queue_and_drain_fifo_separately_from_operator_notes() {
    let s = InterjectStore::new();
    s.add_interject("lane-b", "operator says hi", None).unwrap();
    assert_eq!(
        s.add_peer_note("lane-b", "lane-a", "alpha", "  I am about to edit app.ts  "),
        Ok(())
    );
    assert_eq!(
        s.drain_peer_notes("lane-b"),
        vec![note("lane-a", "alpha", "I am about to edit app.ts")]
    );
    assert_eq!(s.drain_peer_notes("lane-b"), vec![]);
    assert_eq!(s.pending_interject_count("lane-b"), 1);
}

#[test]
fn ts_interject_store_peer_refuses_self_empty_over_long_and_the_ninth_note() {
    let s = InterjectStore::new();
    assert_eq!(
        s.add_peer_note("lane-a", "lane-a", "alpha", "hello"),
        Err(PeerRefusal::SelfNote)
    );
    assert_eq!(
        s.add_peer_note("lane-b", "lane-a", "alpha", "   "),
        Err(PeerRefusal::Empty)
    );
    assert_eq!(
        s.add_peer_note("lane-b", "lane-a", "alpha", &"x".repeat(4001)),
        Err(PeerRefusal::TooLong(4001))
    );
    for i in 0..8 {
        s.add_peer_note("lane-b", "lane-a", "alpha", &format!("n{i}"))
            .unwrap();
    }
    assert_eq!(
        s.add_peer_note("lane-b", "lane-a", "alpha", "ninth"),
        Err(PeerRefusal::Cap("lane-b".into()))
    );
}

#[test]
fn ts_interject_store_peer_a_queued_matching_note_answers_a_waiter_at_once() {
    let s = InterjectStore::new();
    s.add_peer_note("lane-a", "lane-b", "beta", "take it")
        .unwrap();
    s.add_peer_note("lane-a", "master", "main composer", "unrelated")
        .unwrap();
    let r = s.await_peer_reply("lane-a", "lane-b").wait(Duration::ZERO);
    assert_eq!(r, Some(note("lane-b", "beta", "take it")));
    assert_eq!(
        s.drain_peer_notes("lane-a"),
        vec![note("master", "main composer", "unrelated")]
    );
}

#[test]
fn ts_interject_store_peer_a_note_arriving_while_someone_waits_resolves_the_wait() {
    let s = InterjectStore::new();
    let pending = s.await_peer_reply("lane-a", "lane-b");
    assert_eq!(
        s.add_peer_note("lane-a", "lane-b", "beta", "give me two minutes"),
        Ok(())
    );
    assert_eq!(
        pending.wait(Duration::from_secs(5)),
        Some(note("lane-b", "beta", "give me two minutes"))
    );
    assert_eq!(s.drain_peer_notes("lane-a"), vec![]);
}

#[test]
fn ts_interject_store_peer_a_wait_with_no_note_times_out_to_none() {
    let s = InterjectStore::new();
    assert_eq!(
        s.await_peer_reply("lane-a", "lane-b").wait(Duration::ZERO),
        None
    );
}

// ---- addInterject ----

#[test]
fn ts_interject_store_add_accepts_a_note_and_reports_it_pending() {
    let s = InterjectStore::new();
    assert_eq!(
        s.add_interject("master", "check the tests first", None),
        Ok(())
    );
    assert_eq!(s.pending_interject_count("master"), 1);
}

#[test]
fn ts_interject_store_add_trims_the_note_before_storing() {
    let s = InterjectStore::new();
    s.add_interject("master", "  focus on the parser  ", None)
        .unwrap();
    assert_eq!(s.drain_interjects("master"), ["focus on the parser"]);
}

#[test]
fn ts_interject_store_add_refuses_empty_and_whitespace_only_notes() {
    let s = InterjectStore::new();
    assert_eq!(
        s.add_interject("master", "", None),
        Err(InterjectRefusal::Empty)
    );
    assert_eq!(
        s.add_interject("master", "   \n\t ", None),
        Err(InterjectRefusal::Empty)
    );
    assert_eq!(s.pending_interject_count("master"), 0);
}

#[test]
fn ts_interject_store_add_refuses_a_missing_target() {
    let s = InterjectStore::new();
    let r = s.add_interject("  ", "hello", None).unwrap_err();
    assert_eq!(r.code(), "no-target");
    assert!(r.to_string().contains("target"));
}

#[test]
fn ts_interject_store_add_accepts_exactly_4000_refuses_4001_measured_after_trim() {
    let s = InterjectStore::new();
    s.add_interject("master", &"x".repeat(4000), None).unwrap();
    let over = s
        .add_interject("master", &"y".repeat(4001), None)
        .unwrap_err();
    assert!(over.to_string().contains("4000"));
    s.add_interject("master", &format!("  {}  ", "z".repeat(4000)), None)
        .unwrap();
    assert_eq!(s.pending_interject_count("master"), 2);
}

#[test]
fn ts_interject_store_add_caps_pending_notes_at_8_per_target() {
    let s = InterjectStore::new();
    for i in 0..8 {
        s.add_interject("lane-1", &format!("note {i}"), None)
            .unwrap();
    }
    let ninth = s.add_interject("lane-1", "one too many", None).unwrap_err();
    assert_eq!(ninth, InterjectRefusal::Cap);
    assert_eq!(s.pending_interject_count("lane-1"), 8);
    assert_eq!(s.add_interject("lane-2", "still room here", None), Ok(()));
}

// ---- drainInterjects ----

#[test]
fn ts_interject_store_drain_returns_notes_fifo_and_clears_the_queue() {
    let s = InterjectStore::new();
    s.add_interject("master", "first", None).unwrap();
    s.add_interject("master", "second", None).unwrap();
    assert_eq!(s.drain_interjects("master"), ["first", "second"]);
    assert_eq!(s.pending_interject_count("master"), 0);
    assert_eq!(s.drain_interjects("master"), Vec::<String>::new());
}

#[test]
fn ts_interject_store_drain_frees_capacity_for_new_notes() {
    let s = InterjectStore::new();
    for i in 0..8 {
        s.add_interject("master", &format!("note {i}"), None)
            .unwrap();
    }
    assert_eq!(
        s.add_interject("master", "refused", None),
        Err(InterjectRefusal::Cap)
    );
    s.drain_interjects("master");
    assert_eq!(s.add_interject("master", "accepted again", None), Ok(()));
}

#[test]
fn ts_interject_store_drain_per_target_isolation() {
    let s = InterjectStore::new();
    s.add_interject("master", "for the master", None).unwrap();
    s.add_interject("lane-a", "for lane a", None).unwrap();
    s.add_interject("lane-b", "for lane b", None).unwrap();
    assert_eq!(s.drain_interjects("lane-a"), ["for lane a"]);
    assert_eq!(s.pending_interject_count("master"), 1);
    assert_eq!(s.pending_interject_count("lane-b"), 1);
    assert_eq!(s.drain_interjects("master"), ["for the master"]);
    assert_eq!(s.drain_interjects("lane-b"), ["for lane b"]);
}

#[test]
fn ts_interject_store_drain_unknown_target_is_empty() {
    let s = InterjectStore::new();
    assert_eq!(s.drain_interjects("never-seen"), Vec::<String>::new());
}

// ---- branches the TS suite does not cover ----

#[test]
fn char_unknown_target_is_refused_live_or_not() {
    let s = InterjectStore::new();
    for state in [Some(push(None)), Some(harness(None))] {
        assert_eq!(
            s.add_interject("lane-1", "x", state),
            Err(InterjectRefusal::UnknownTarget)
        );
    }
    assert_eq!(s.pending_interject_count("lane-1"), 0);
}

#[test]
fn char_idle_refuses_only_a_live_push() {
    let s = InterjectStore::new();
    assert_eq!(
        s.add_interject("lane-1", "x", Some(push(Some(false)))),
        Err(InterjectRefusal::Idle)
    );
    assert_eq!(
        s.add_interject("lane-1", "x", Some(harness(Some(false)))),
        Ok(())
    );
    assert_eq!(
        s.add_interject("lane-1", "y", Some(push(Some(true)))),
        Ok(())
    );
    assert_eq!(s.drain_interjects("lane-1"), ["x", "y"]);
}

#[test]
fn char_refusal_codes_and_reasons_match_the_ts_strings() {
    use InterjectRefusal::*;
    let rows = [
        (NoTarget, "no-target", "target required"),
        (Empty, "empty", "empty note refused"),
        (
            TooLong(4001),
            "too-long",
            "note too long (4001 chars; max 4000)",
        ),
        (
            UnknownTarget,
            "unknown-target",
            "that session is no longer running",
        ),
        (Idle, "idle", "the turn had already ended"),
        (
            Cap,
            "cap",
            "8 earlier notes are still waiting for the agent's next tool step",
        ),
    ];
    for (r, code, reason) in rows {
        assert_eq!(r.code(), code);
        assert_eq!(r.to_string(), reason);
    }
}

#[test]
fn char_the_length_cap_counts_utf16_units() {
    let s = InterjectStore::new();
    // 2000 astral characters are 4000 units; one more unit is over.
    let at = "\u{1F600}".repeat(2000);
    assert_eq!(s.add_interject("master", &at, None), Ok(()));
    assert_eq!(
        s.add_interject("master", &format!("{at}x"), None),
        Err(InterjectRefusal::TooLong(4001))
    );
}

#[test]
fn char_carry_marks_every_note_and_drops_the_health_probe() {
    let s = InterjectStore::new();
    s.add_interject("master", HEALTH_PROBE_NOTE, None).unwrap();
    s.add_interject("master", "one", None).unwrap();
    s.add_interject("master", "two", None).unwrap();
    assert_eq!(
        s.carry_pending_notes("master"),
        format!("{CARRIED_MARKER}\none\n\n{CARRIED_MARKER}\ntwo")
    );
    assert_eq!(s.pending_interject_count("master"), 0);
    assert_eq!(s.carry_pending_notes("master"), "");
}

#[test]
fn char_targets_and_senders_are_trimmed_and_a_blank_name_falls_back_to_the_sender() {
    let s = InterjectStore::new();
    s.add_interject(" master ", "n", None).unwrap();
    assert_eq!(s.pending_interject_count("\u{FEFF}master\t"), 1);
    s.add_peer_note(" b ", " a ", "  ", "hi").unwrap();
    assert_eq!(s.drain_peer_notes("b"), vec![note("a", "a", "hi")]);
}

#[test]
fn char_peer_note_needs_both_ends() {
    let s = InterjectStore::new();
    for (to, from) in [("", "a"), ("b", " ")] {
        assert_eq!(
            s.add_peer_note(to, from, "n", "t"),
            Err(PeerRefusal::MissingEnds)
        );
    }
}

#[test]
fn char_await_without_both_ends_is_none_and_registers_nothing() {
    let s = InterjectStore::new();
    let blank = s.await_peer_reply("", "b");
    assert_eq!(blank.wait(Duration::from_secs(60)), None);
    assert_eq!(
        s.await_peer_reply("a", " ").wait(Duration::from_secs(60)),
        None
    );
}

#[test]
fn char_a_dropped_or_timed_out_waiter_takes_nothing_later() {
    let s = InterjectStore::new();
    drop(s.await_peer_reply("a", "b"));
    assert_eq!(s.await_peer_reply("a", "b").wait(Duration::ZERO), None);
    let living = s.await_peer_reply("a", "b");
    s.add_peer_note("a", "b", "n", "late").unwrap();
    assert_eq!(living.wait(Duration::ZERO), Some(note("b", "n", "late")));
    assert_eq!(s.drain_peer_notes("a"), vec![]);
}

#[test]
fn char_waiters_are_served_in_registration_order_and_only_by_their_peer() {
    let s = InterjectStore::new();
    let other = s.await_peer_reply("a", "c");
    let first = s.await_peer_reply("a", "b");
    let second = s.await_peer_reply("a", "b");
    s.add_peer_note("a", "b", "n", "1").unwrap();
    assert_eq!(first.wait(Duration::ZERO), Some(note("b", "n", "1")));
    assert_eq!(second.wait(Duration::ZERO), None);
    assert_eq!(other.wait(Duration::ZERO), None);
}

#[test]
fn char_a_waiter_takes_a_note_even_when_the_queue_is_full() {
    let s = InterjectStore::new();
    for i in 0..8 {
        s.add_peer_note("a", "c", "n", &format!("{i}")).unwrap();
    }
    let pending = s.await_peer_reply("a", "b");
    assert_eq!(s.add_peer_note("a", "b", "n", "through"), Ok(()));
    assert_eq!(
        pending.wait(Duration::ZERO),
        Some(note("b", "n", "through"))
    );
}

#[test]
fn char_a_note_from_another_thread_wakes_the_waiter() {
    let s = InterjectStore::new();
    let pending = s.await_peer_reply("a", "b");
    std::thread::scope(|scope| {
        scope.spawn(|| s.add_peer_note("a", "b", "n", "across").unwrap());
        assert_eq!(
            pending.wait(Duration::from_secs(30)),
            Some(note("b", "n", "across"))
        );
    });
}

#[test]
fn char_debug_never_prints_note_text() {
    let s = InterjectStore::new();
    s.add_interject("master", "sk-operator-secret", None)
        .unwrap();
    s.add_peer_note("a", "b", "n", "sk-peer-secret").unwrap();
    let pending = s.await_peer_reply("a", "b");
    let out = format!("{s:?} {pending:?} {:?}", note("b", "n", "sk-peer-secret"));
    assert!(!out.contains("secret"), "{out}");
}

#[test]
fn char_a_note_a_dropped_waiter_held_goes_back_to_the_queue() {
    let s = InterjectStore::new();
    let pending = s.await_peer_reply("a", "b");
    s.add_peer_note("a", "b", "n", "1").unwrap();
    s.add_peer_note("a", "b", "n", "2").unwrap();
    drop(pending);
    assert_eq!(
        s.drain_peer_notes("a"),
        vec![note("b", "n", "1"), note("b", "n", "2")]
    );
    // A note that was already queued when the wait was asked for, and never read.
    s.add_peer_note("a", "b", "n", "3").unwrap();
    drop(s.await_peer_reply("a", "b"));
    assert_eq!(s.drain_peer_notes("a"), vec![note("b", "n", "3")]);
}

#[test]
fn char_notes_two_dropped_waiters_held_keep_their_send_order() {
    let s = InterjectStore::new();
    let first = s.await_peer_reply("a", "b");
    let second = s.await_peer_reply("a", "b");
    s.add_peer_note("a", "c", "n", "0").unwrap();
    s.add_peer_note("a", "b", "n", "1").unwrap();
    s.add_peer_note("a", "b", "n", "2").unwrap();
    drop(first);
    drop(second);
    assert_eq!(
        s.drain_peer_notes("a"),
        vec![
            note("c", "n", "0"),
            note("b", "n", "1"),
            note("b", "n", "2")
        ]
    );
}
