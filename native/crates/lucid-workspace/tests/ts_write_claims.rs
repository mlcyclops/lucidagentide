// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Port of desktop/write_claims.test.ts (`ts_`), plus characterization tests (`char_`).
#![expect(missing_docs, reason = "test file: lints not enforced on tests")]
#![expect(clippy::unwrap_used, reason = "test file")]

use std::collections::HashSet;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use lucid_workspace::path_rules::PathRules;
use lucid_workspace::write_claims::*;

const ROOT: &str = "/w/repo";
const NONE: Duration = Duration::ZERO;
const LONG: Duration = Duration::from_secs(5);

fn who(id: &str, name: &str) -> Claimant {
    Claimant {
        id: id.to_owned(),
        name: name.to_owned(),
    }
}
fn main_() -> Claimant {
    who("master", "Main")
}
fn alpha() -> Claimant {
    who("lane-a", "alpha")
}
fn beta() -> Claimant {
    who("lane-b", "beta")
}

fn posix() -> Arc<WriteClaims> {
    Arc::new(WriteClaims::with_rules(PathRules::Posix))
}

fn now(c: &WriteClaims, me: &Claimant, paths: &[&str], cwd: &str) -> WriteVerdict {
    c.acquire(me, paths, cwd, NONE, |_| {})
}

/// A claim the scenario starts from.
fn claim(c: &WriteClaims, me: &Claimant, paths: &[&str], cwd: &str) {
    assert_eq!(now(c, me, paths, cwd), WriteVerdict::Claimed, "setup claim");
}

fn held(on: Claimant, file: &str, why: HeldWhy) -> WriteVerdict {
    WriteVerdict::Held(Held {
        on: Some(on),
        file: file.to_owned(),
        why,
    })
}

fn held_on(v: &WriteVerdict) -> Option<&Claimant> {
    match v {
        WriteVerdict::Held(h) => h.on.as_ref(),
        WriteVerdict::Claimed => None,
    }
}

type Told = Option<WaitView>;

fn view(on: Claimant, file: &str) -> WaitView {
    WaitView {
        on,
        file: file.to_owned(),
    }
}

/// An acquire on its own thread; `told` receives each `on_wait` call.
struct Waiting {
    done: thread::JoinHandle<WriteVerdict>,
    told: Receiver<Told>,
}

impl Waiting {
    fn start(c: &Arc<WriteClaims>, me: Claimant, paths: &[&str], cwd: &str) -> Waiting {
        let (tx, told): (Sender<Told>, Receiver<Told>) = mpsc::channel();
        let c = Arc::clone(c);
        let paths: Vec<String> = paths.iter().map(|p| (*p).to_owned()).collect();
        let cwd = cwd.to_owned();
        let done = thread::spawn(move || {
            c.acquire(&me, &paths, &cwd, LONG, |w| {
                tx.send(w.cloned()).unwrap();
            })
        });
        Waiting { done, told }
    }
    fn next(&self) -> Told {
        self.told.recv_timeout(LONG).expect("told")
    }
    /// The verdict, and every announcement not read yet.
    fn finish(self) -> (WriteVerdict, Vec<Told>) {
        let v = self.done.join().unwrap();
        (v, self.told.try_iter().collect())
    }
}

#[test]
fn ts_write_claims_two_workers_in_one_folder_writing_different_files_never_wait() {
    let c = posix();
    assert_eq!(
        c.acquire(&main_(), &["src/a.ts"], ROOT, LONG, |_| {}),
        WriteVerdict::Claimed
    );
    let told = Mutex::new(Vec::new());
    let v = c.acquire(&alpha(), &["src/b.ts", "docs/x.md"], ROOT, LONG, |w| {
        told.lock().unwrap().push(w.cloned());
    });
    assert_eq!(v, WriteVerdict::Claimed);
    assert!(told.lock().unwrap().is_empty());
}

#[test]
fn ts_write_claims_a_write_to_a_held_file_waits_is_told_whom_and_runs_when_that_turn_ends() {
    let c = posix();
    claim(&c, &main_(), &["src/a.ts"], ROOT);
    let abs = format!("{ROOT}/src/a.ts");
    let w = Waiting::start(&c, alpha(), &[&abs], "/elsewhere");
    assert_eq!(w.next(), Some(view(main_(), "a.ts")));
    c.end_turn("master");
    let (v, rest) = w.finish();
    assert_eq!(v, WriteVerdict::Claimed);
    assert_eq!(rest, vec![None]);
    // alpha now holds it: Main's next turn is the one that waits.
    assert_eq!(
        now(&c, &main_(), &["src/a.ts"], ROOT),
        held(alpha(), "a.ts", HeldWhy::Busy)
    );
}

#[test]
fn ts_write_claims_the_same_session_re_writing_its_own_file_never_waits() {
    let c = posix();
    claim(&c, &alpha(), &["a.ts"], ROOT);
    assert_eq!(now(&c, &alpha(), &["a.ts"], ROOT), WriteVerdict::Claimed);
}

#[test]
fn ts_write_claims_still_held_when_the_bound_runs_out_a_busy_refusal_names_holder_and_session() {
    let c = posix();
    claim(&c, &main_(), &["a.ts"], ROOT);
    let v = now(&c, &beta(), &["a.ts"], ROOT);
    assert_eq!(v, held(main_(), "a.ts", HeldWhy::Busy));
    let WriteVerdict::Held(h) = v else {
        panic!("held")
    };
    let text = write_refusal(&h, Duration::from_secs(20));
    assert!(text.contains("waited 20 s"));
    assert!(text.contains("\"Main\" (session id \"master\")"));
    assert!(text.contains("checkin_send"));
    assert!(!text.contains(['\u{2013}', '\u{2014}']));
}

#[test]
fn ts_write_claims_a_multi_file_write_claims_nothing_while_it_waits_then_claims_every_file() {
    let c = posix();
    claim(&c, &main_(), &["b.ts"], ROOT);
    let w = Waiting::start(&c, alpha(), &["a.ts", "b.ts"], ROOT);
    assert_eq!(w.next(), Some(view(main_(), "b.ts")));
    // a waiting alpha holds no a.ts
    assert_eq!(now(&c, &beta(), &["a.ts"], ROOT), WriteVerdict::Claimed);
    c.end_turn(&beta().id);
    c.end_turn("master");
    assert_eq!(w.finish().0, WriteVerdict::Claimed);
    assert_eq!(held_on(&now(&c, &beta(), &["a.ts"], ROOT)), Some(&alpha()));
}

#[test]
fn ts_write_claims_two_sessions_waiting_on_each_other_the_second_is_refused_as_a_deadlock() {
    let c = posix();
    claim(&c, &alpha(), &["a.ts"], ROOT);
    claim(&c, &beta(), &["b.ts"], ROOT);
    let w = Waiting::start(&c, alpha(), &["b.ts"], ROOT);
    assert_eq!(w.next(), Some(view(beta(), "b.ts")));
    // Beta's own bound is long: only the deadlock check can answer before alpha's turn ends.
    let started = Instant::now();
    let v = c.acquire(&beta(), &["a.ts"], ROOT, LONG, |_| {});
    assert_eq!(v, held(alpha(), "a.ts", HeldWhy::Deadlock));
    assert!(started.elapsed() < LONG);
    c.end_turn(&beta().id); // beta gives up its turn: alpha gets b.ts
    assert_eq!(w.finish().0, WriteVerdict::Claimed);
}

#[test]
fn ts_write_claims_the_waiters_own_turn_ending_ends_its_wait_at_once() {
    let c = posix();
    claim(&c, &main_(), &["a.ts"], ROOT);
    let w = Waiting::start(&c, alpha(), &["a.ts"], ROOT);
    w.next();
    c.end_turn(&alpha().id);
    let (v, rest) = w.finish();
    assert_eq!(v, held(main_(), "a.ts", HeldWhy::Ended));
    assert_eq!(rest, vec![None]);
    // Main still holds it
    assert_eq!(held_on(&now(&c, &beta(), &["a.ts"], ROOT)), Some(&main_()));
}

#[test]
fn ts_write_claims_a_claim_whose_holder_is_no_longer_running_never_makes_anyone_wait() {
    let c = posix();
    let running = Arc::new(Mutex::new(HashSet::from(["master".to_owned()])));
    let probe = Arc::clone(&running);
    c.set_is_running(move |id| probe.lock().unwrap().contains(id));
    claim(&c, &main_(), &["a.ts"], ROOT);
    assert_eq!(held_on(&now(&c, &alpha(), &["a.ts"], ROOT)), Some(&main_()));
    running.lock().unwrap().remove("master");
    assert_eq!(now(&c, &alpha(), &["a.ts"], ROOT), WriteVerdict::Claimed);
}

// Fails on Linux in the TS (node:path there is POSIX even with platform "win32"); passes on
// Windows. Here the path rules follow the constructor, so it runs everywhere.
#[test]
fn ts_write_claims_windows_paths_compare_case_insensitively_with_either_separator() {
    let c = WriteClaims::with_rules(PathRules::Windows);
    claim(&c, &main_(), &[r"C:\Repo\Src\A.ts"], r"C:\Repo");
    assert_eq!(
        held_on(&now(&c, &alpha(), &["src/a.ts"], "c:/repo")),
        Some(&main_())
    );
}

#[test]
fn char_write_claims_a_new_holder_is_announced_and_the_wait_end_is_told_once() {
    let c = posix();
    claim(&c, &main_(), &["a.ts"], ROOT);
    claim(&c, &beta(), &["b.ts"], ROOT);
    let w = Waiting::start(&c, alpha(), &["a.ts", "b.ts"], ROOT);
    assert_eq!(w.next(), Some(view(main_(), "a.ts")));
    c.end_turn("master");
    assert_eq!(w.next(), Some(view(beta(), "b.ts")));
    c.end_turn(&beta().id);
    let (v, rest) = w.finish();
    assert_eq!(v, WriteVerdict::Claimed);
    assert_eq!(rest, vec![None]);
}

#[test]
fn char_write_claims_a_deadlock_through_three_sessions_is_refused() {
    let c = posix();
    claim(&c, &main_(), &["m"], ROOT);
    claim(&c, &alpha(), &["a"], ROOT);
    claim(&c, &beta(), &["b"], ROOT);
    let first = Waiting::start(&c, main_(), &["a"], ROOT);
    first.next();
    let second = Waiting::start(&c, alpha(), &["b"], ROOT);
    second.next();
    assert_eq!(
        c.acquire(&beta(), &["m"], ROOT, LONG, |_| {}),
        held(main_(), "m", HeldWhy::Deadlock)
    );
    c.end_turn(&beta().id);
    assert_eq!(second.finish().0, WriteVerdict::Claimed);
    c.end_turn(&alpha().id);
    assert_eq!(first.finish().0, WriteVerdict::Claimed);
}

#[test]
fn char_write_claims_an_unbounded_wait_and_an_expired_one_both_answer() {
    let c = posix();
    claim(&c, &main_(), &["a.ts"], ROOT);
    let started = Instant::now();
    let v = c.acquire(&alpha(), &["a.ts"], ROOT, Duration::from_millis(60), |_| {});
    assert_eq!(v, held(main_(), "a.ts", HeldWhy::Busy));
    assert!(started.elapsed() >= Duration::from_millis(60));
    let shared = Arc::clone(&c);
    let v = c.acquire(&alpha(), &["a.ts"], ROOT, Duration::MAX, |w| {
        if w.is_some() {
            let c = Arc::clone(&shared);
            thread::spawn(move || c.end_turn("master"));
        }
    });
    assert_eq!(v, WriteVerdict::Claimed);
}

#[test]
fn char_write_claims_callbacks_may_call_back_into_the_claims() {
    let c = posix();
    let again = Arc::clone(&c);
    // The probe runs outside the lock: ending the holder's turn from inside it cannot deadlock.
    c.set_is_running(move |id| {
        again.end_turn(id);
        true
    });
    claim(&c, &main_(), &["a.ts"], ROOT);
    assert_eq!(now(&c, &alpha(), &["a.ts"], ROOT), WriteVerdict::Claimed);
}

#[test]
fn char_write_claims_a_caller_whose_turn_ended_during_the_probe_is_not_given_the_wait() {
    let c = posix();
    let again = Arc::clone(&c);
    c.set_is_running(move |_| {
        again.end_turn("lane-a");
        true
    });
    claim(&c, &main_(), &["a.ts"], ROOT);
    assert_eq!(
        c.acquire(&alpha(), &["a.ts"], ROOT, LONG, |_| {}),
        held(main_(), "a.ts", HeldWhy::Ended)
    );
}

#[test]
fn char_write_claims_refusal_texts_for_deadlock_and_ended() {
    let h = |why| Held {
        on: Some(who("lane-a", "alpha")),
        file: "x.rs".to_owned(),
        why,
    };
    assert_eq!(
        write_refusal(&h(HeldWhy::Deadlock), NONE),
        "x.rs is being edited by \"alpha\" (session id \"lane-a\"), which is itself waiting for a \
         file you are editing, so waiting here would deadlock. Call checkin_send to \"lane-a\" to \
         agree who goes first, or leave x.rs for later."
    );
    assert_eq!(
        write_refusal(&h(HeldWhy::Ended), NONE),
        "Your turn ended while this write waited for \"alpha\" (session id \"lane-a\") to finish \
         with x.rs."
    );
}

#[test]
fn char_write_claims_verdicts_serialize_to_the_ts_shape() {
    assert_eq!(
        serde_json::to_string(&WriteVerdict::Claimed).unwrap(),
        r#"{"held":false}"#
    );
    assert_eq!(
        serde_json::to_string(&held(main_(), "a.ts", HeldWhy::Busy)).unwrap(),
        r#"{"held":true,"on":{"id":"master","name":"Main"},"file":"a.ts","why":"busy"}"#
    );
}

/// Stricter than the original: a write of a turn that is over does not run.
#[test]
fn char_write_claims_a_turn_that_ended_is_not_told_to_write_when_nobody_holds_the_file() {
    let c = posix();
    let again = Arc::clone(&c);
    // Both turns end while the holder's is asked about.
    c.set_is_running(move |id| {
        again.end_turn("lane-a");
        again.end_turn(id);
        false
    });
    claim(&c, &main_(), &["a.ts"], ROOT);
    let WriteVerdict::Held(held) = c.acquire(&alpha(), &["a.ts"], ROOT, LONG, |_| {}) else {
        panic!("the write was let through");
    };
    assert_eq!((held.why, held.file.as_str()), (HeldWhy::Ended, "a.ts"));
    assert_eq!(held.on, None);
    let text = write_refusal(&held, NONE);
    assert_eq!(
        text,
        "Your turn ended before this write to a.ts could start."
    );
    let json = serde_json::to_string(&WriteVerdict::Held(held)).unwrap();
    assert_eq!(json, r#"{"held":true,"file":"a.ts","why":"ended"}"#);
}
