// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `desktop/call_pulse.test.ts` (P-LIVENESS.1, ADR-0418): an open call is marked likely stuck only on
//! observed flatness past the threshold, never on a failed look, on a platform that cannot measure, or
//! while anything moves. Its `workerProcesses` test covers `call_pulse_proc.ts`, which is not ported.

use lucid_features::call_pulse::{
    PULSE_SAMPLE_MS, PULSE_STUCK_MS, PULSE_STUCK_SUBAGENT_MS, PulseLook, PulseProc, PulseTracker,
    SubagentSignal, WorkerProcs, call_processes, oldest_call_start, stopped_call_note,
};
use lucid_features::turn_progress::{
    Liveness, LivenessInput, LivenessState, OpenStep, liveness_verdict,
};
use lucid_session::turn_pending::{OpenCalls, PendingCall, PendingView};

const T0: f64 = 1_790_000_000_000.0;
/// The open call started a minute into the agent's life.
const CALL: f64 = T0 + 60_000.0;
const NO_SUB: SubagentSignal = SubagentSignal {
    last_write_at: 0.0,
    live: 0.0,
};

#[derive(Clone)]
struct Proc {
    pid: u32,
    name: &'static str,
    started_at: Option<f64>,
    cpu_ms: Option<f64>,
    io_bytes: Option<f64>,
}

impl PulseProc for Proc {
    fn pid(&self) -> u32 {
        self.pid
    }
    fn name(&self) -> &str {
        self.name
    }
    fn started_at(&self) -> Option<f64> {
        self.started_at
    }
    fn cpu_ms(&self) -> Option<f64> {
        self.cpu_ms
    }
    fn io_bytes(&self) -> Option<f64> {
        self.io_bytes
    }
}

fn proc(pid: u32, name: &'static str, started_at: f64, cpu_ms: f64, io_bytes: f64) -> Proc {
    Proc {
        pid,
        name,
        started_at: Some(started_at),
        cpu_ms: Some(cpu_ms),
        io_bytes: Some(io_bytes),
    }
}

fn node(cpu_ms: f64) -> Proc {
    proc(40, "node.exe", CALL + 500.0, cpu_ms, 0.0)
}

#[expect(clippy::unnecessary_wraps, reason = "a failed look is `None`")]
fn work(procs: &[Proc]) -> Option<WorkerProcs<Proc>> {
    Some(WorkerProcs {
        procs: procs.to_vec(),
        measurable: true,
    })
}

#[expect(clippy::needless_pass_by_value, reason = "looks are built inline")]
fn look(t: &mut PulseTracker, at: f64, work: Option<WorkerProcs<Proc>>, subagent: SubagentSignal) {
    t.observe(&PulseLook {
        at,
        work: work.as_ref(),
        call_started_at: CALL,
        subagent,
    });
}

/// Feed `n` looks `PULSE_SAMPLE_MS` apart starting at `from`; `at(i)` builds the look.
fn feed(
    t: &mut PulseTracker,
    from: f64,
    n: u32,
    at: impl Fn(u32) -> Option<WorkerProcs<Proc>>,
    sub: SubagentSignal,
) -> f64 {
    let mut now = from;
    for i in 0..n {
        now = from + f64::from(i) * PULSE_SAMPLE_MS;
        look(t, now, at(i), sub);
    }
    now
}

/// How many looks span `ms`.
fn looks(ms: f64) -> u32 {
    (1..1000)
        .find(|&n| f64::from(n) * PULSE_SAMPLE_MS >= ms)
        .expect("a short span")
}

/// The liveness verdict for a call open since `CALL`, with the last stream event at `signal_at`.
fn verdict(t: &PulseTracker, now: f64, signal_at: f64) -> Liveness {
    let steps = [OpenStep {
        label: "bash: node scrape.ts".into(),
        elapsed_ms: now - CALL,
        typical_ms: None,
    }];
    liveness_verdict(&LivenessInput {
        busy: true,
        last_signal_ms: now - signal_at,
        steps_open: &steps,
        pulse: t.evidence(),
        now,
        ..LivenessInput::default()
    })
}

#[test]
fn a_process_whose_counters_never_move_is_marked_at_the_threshold_not_before() {
    let mut t = PulseTracker::default();
    let flat = |_| work(&[proc(40, "node.exe", CALL + 500.0, 120.0, 4096.0)]);
    let now = feed(&mut t, CALL + 30_000.0, looks(PULSE_STUCK_MS), flat, NO_SUB);
    // one look short of the threshold
    assert_eq!(verdict(&t, now, CALL).state, LivenessState::Working);
    let now = feed(&mut t, now + PULSE_SAMPLE_MS, 1, flat, NO_SUB);
    let v = verdict(&t, now, CALL);
    assert_eq!(v.state, LivenessState::Stuck);
    assert_eq!(v.can_stop_call, Some(true));
    assert!(v.detail.contains("node.exe"), "{}", v.detail);
}

#[test]
fn any_cpu_tick_or_process_starting_or_exiting_keeps_the_call_alive() {
    let n = looks(PULSE_STUCK_MS) + 4;
    let mut t = PulseTracker::default();
    // 16 ms of CPU every fourth look
    let ticking = |i: u32| work(&[node(120.0 + 16.0 * f64::from(i / 4))]);
    let now = feed(&mut t, CALL + 30_000.0, n, ticking, NO_SUB);
    let v = verdict(&t, now, CALL);
    assert_eq!(v.state, LivenessState::Working);
    assert!(v.label.contains("node.exe active"), "{}", v.label);

    let mut churn = PulseTracker::default();
    let spawning = |i: u32| {
        let mut procs = vec![node(0.0)];
        if i == n - 2 {
            procs.push(proc(41, "curl.exe", CALL + 1000.0, 0.0, 0.0));
        }
        work(&procs)
    };
    let end = feed(&mut churn, CALL + 30_000.0, n, spawning, NO_SUB);
    assert_ne!(verdict(&churn, end, CALL).state, LivenessState::Stuck);
}

#[test]
fn a_stream_event_after_the_last_movement_restarts_the_flat_clock() {
    let mut t = PulseTracker::default();
    let n = looks(PULSE_STUCK_MS) + 2;
    let now = feed(&mut t, CALL + 30_000.0, n, |_| work(&[node(0.0)]), NO_SUB);
    assert_eq!(verdict(&t, now, CALL).state, LivenessState::Stuck);
    assert_eq!(
        verdict(&t, now, now - 60_000.0).state,
        LivenessState::Working
    );
}

#[test]
fn failed_looks_never_age_into_a_verdict() {
    let mut t = PulseTracker::default();
    let now = feed(&mut t, CALL + 30_000.0, 3, |_| work(&[node(0.0)]), NO_SUB);
    // ten minutes of failed looks
    let now = feed(&mut t, now + PULSE_SAMPLE_MS, 40, |_| None, NO_SUB);
    let sampled = t.evidence().expect("evidence").sampled_at;
    assert!(sampled < CALL + 30_000.0 + 3.0 * PULSE_SAMPLE_MS);
    assert_ne!(verdict(&t, now, CALL).state, LivenessState::Stuck);
}

#[test]
fn a_live_subagent_run_raises_the_threshold_and_its_writes_count_as_activity() {
    let mut t = PulseTracker::default();
    let live = SubagentSignal {
        last_write_at: CALL + 1000.0,
        live: 1.0,
    };
    let n = looks(PULSE_STUCK_MS) + 2;
    let now = feed(&mut t, CALL + 30_000.0, n, |_| work(&[]), live);
    // 5 min is normal for one long subagent generation
    assert_eq!(verdict(&t, now, CALL).state, LivenessState::Working);
    let n = looks(PULSE_STUCK_SUBAGENT_MS - PULSE_STUCK_MS);
    let now = feed(&mut t, now + PULSE_SAMPLE_MS, n, |_| work(&[]), live);
    let v = verdict(&t, now, CALL);
    assert_eq!(v.state, LivenessState::Stuck);
    // nothing of its own to stop: only Stop or Restart agent
    assert_eq!(v.can_stop_call, Some(false));
    assert!(v.detail.contains("no subagent has written anything"));
    let wrote = SubagentSignal {
        last_write_at: now + 1000.0,
        live: 1.0,
    };
    look(&mut t, now + PULSE_SAMPLE_MS, work(&[]), wrote);
    assert_eq!(
        verdict(&t, now + PULSE_SAMPLE_MS, CALL).state,
        LivenessState::Working
    );
}

#[test]
fn a_call_flat_for_half_the_threshold_might_be_stuck() {
    let mut t = PulseTracker::default();
    let flat = |_| work(&[node(0.0)]);
    let half = looks(PULSE_STUCK_MS / 2.0);
    let now = feed(&mut t, CALL + 30_000.0, half, flat, NO_SUB);
    let early = verdict(&t, now, CALL);
    assert_eq!(early.state, LivenessState::Working);
    assert_eq!(early.flat_ms, None);
    let now = feed(&mut t, now + PULSE_SAMPLE_MS, 1, flat, NO_SUB);
    let warn = verdict(&t, now, CALL);
    assert_eq!(warn.state, LivenessState::Working);
    assert!(warn.flat_ms.expect("flat") >= PULSE_STUCK_MS / 2.0);
    // leads, so an ellipsized line keeps it
    assert!(
        warn.label.starts_with("might be stuck: no activity for"),
        "{}",
        warn.label
    );
}

#[test]
fn where_counters_cannot_be_read_nothing_is_marked_stuck() {
    let mut t = PulseTracker::default();
    let posix = |_| {
        Some(WorkerProcs {
            procs: vec![node(0.0)],
            measurable: false,
        })
    };
    let now = feed(&mut t, CALL + 30_000.0, 60, posix, NO_SUB);
    assert_eq!(verdict(&t, now, CALL).state, LivenessState::Working);
}

// Not in the TS tests.
#[test]
fn a_call_owns_only_what_it_started() {
    let w = WorkerProcs {
        procs: vec![
            proc(1, "early", CALL - 501.0, 0.0, 0.0),
            proc(2, "slack", CALL - 500.0, 0.0, 0.0),
            proc(3, "after", CALL + 1.0, 0.0, 0.0),
            Proc {
                started_at: None,
                ..node(0.0)
            },
        ],
        measurable: true,
    };
    let owned: Vec<&str> = call_processes(&w, CALL).iter().map(|p| p.name).collect();
    assert_eq!(owned, ["slack", "after"]);
}

#[test]
fn names_what_moved_and_forgets_on_reset() {
    let mut t = PulseTracker::default();
    look(
        &mut t,
        1.0,
        work(&[node(0.0), proc(2, "git", CALL, 0.0, 0.0)]),
        NO_SUB,
    );
    assert_eq!(t.evidence().expect("first").mover, None);
    // more CPU wins over a byte of I/O
    look(
        &mut t,
        2.0,
        work(&[node(5.0), proc(2, "git", CALL, 0.0, 9.0)]),
        NO_SUB,
    );
    assert_eq!(
        t.evidence().expect("moved").mover.as_deref(),
        Some("node.exe")
    );
    look(&mut t, 3.0, work(&[node(5.0)]), NO_SUB);
    let ev = t.evidence().expect("exit").clone();
    assert_eq!(ev.mover.as_deref(), Some("git (exited)"));
    assert_eq!((ev.since, ev.last_active_at), (1.0, 3.0));
    // nothing moved: the last mover is kept and the activity clock stays
    look(&mut t, 4.0, work(&[node(5.0)]), NO_SUB);
    let ev = t.evidence().expect("flat").clone();
    assert_eq!(ev.mover.as_deref(), Some("git (exited)"));
    assert_eq!((ev.sampled_at, ev.last_active_at), (4.0, 3.0));
    look(&mut t, f64::NAN, work(&[]), NO_SUB);
    assert_eq!(t.evidence().map(|e| e.sampled_at), Some(4.0));
    t.reset();
    assert_eq!(t.evidence(), None);
}

#[test]
fn finds_the_oldest_open_call_and_words_the_stop_note() {
    let mut open = OpenCalls::default();
    assert_eq!(oldest_call_start(&open), None);
    for (id, at) in [("a", 30.0), ("b", 10.0), ("c", 20.0)] {
        let call = PendingCall {
            label: id.into(),
            started_at: at,
        };
        open.insert(id.into(), call);
    }
    assert_eq!(oldest_call_start(&open), Some(10.0));
    let note = stopped_call_note("bash: curl", 150_000.0);
    assert_eq!(
        note,
        "Operator note from the LUCID harness: the user stopped the running call (bash: curl) because it \
         showed no CPU or disk activity for about 3 min. Do not rerun it unchanged. Work out what it was \
         waiting on (a server that never answered, a prompt waiting for input, a lock), then continue the \
         task another way, with a timeout if you retry."
    );
    assert!(stopped_call_note("x", 0.0).contains("about 1 min"));
    let view = PendingView {
        label: "bash: secret-token".into(),
        elapsed_ms: 1.0,
    };
    let step = OpenStep::from(view);
    assert!(!format!("{step:?}").contains("secret-token"));
}

// Not in the TS tests.

#[test]
fn a_subagent_write_counts_when_the_process_that_started_has_no_name() {
    let unnamed = || proc(41, "", CALL + 1000.0, 0.0, 0.0);
    let second = CALL + 30_000.0 + PULSE_SAMPLE_MS;
    let written = SubagentSignal {
        last_write_at: second,
        live: 1.0,
    };
    for (sub, mover, active_at) in [
        (written, "a subagent", second),
        (NO_SUB, "", CALL + 30_000.0),
    ] {
        let mut t = PulseTracker::default();
        look(&mut t, CALL + 30_000.0, work(&[node(0.0)]), NO_SUB);
        look(&mut t, second, work(&[node(0.0), unnamed()]), sub);
        let seen = t.evidence().expect("evidence");
        assert_eq!(seen.mover.as_deref(), Some(mover));
        assert!((seen.last_active_at - active_at).abs() < f64::EPSILON);
    }
}
