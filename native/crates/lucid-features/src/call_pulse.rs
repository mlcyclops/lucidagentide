// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Is an open tool call still doing anything? (port of `desktop/call_pulse.ts`, P-LIVENESS.1,
//! ADR-0418). Evidence instead of a clock, and never an action: the verdict only marks a call "likely
//! stuck"; stopping it is the user's decision.
//!
//! The evidence is the CPU and I/O counters of the agent's work processes (any movement, or a process
//! starting or exiting, is activity) and the subagent transcripts. Where counters cannot be read the
//! verdict never fires. Walking the process tree and stopping a call is `call_pulse_proc.ts`; a
//! process table row reaches this module through [`PulseProc`].

use lucid_session::turn_pending::OpenCalls;

/// How often the engine samples the process table while some worker has a quiet open call, ms.
pub const PULSE_SAMPLE_MS: f64 = 15_000.0;
/// Observed flatness before a call is marked likely stuck, ms.
pub const PULSE_STUCK_MS: f64 = 5.0 * 60_000.0;
/// The same while a subagent run of this turn is still open: one long generation writes nothing.
pub const PULSE_STUCK_SUBAGENT_MS: f64 = 12.0 * 60_000.0;
/// Movement this recent reads as "active".
const ACTIVE_WINDOW_MS: f64 = 2.0 * 60_000.0;
/// A call's own processes may start marginally before the engine stamps the call.
const CALL_SLACK_MS: f64 = 500.0;

/// What the watch reads of one process.
pub trait PulseProc {
    /// Process id.
    fn pid(&self) -> u32;
    /// Image name, for the label.
    fn name(&self) -> &str;
    /// Creation time, epoch ms, when known.
    fn started_at(&self) -> Option<f64>;
    /// CPU time used, when the platform counts it.
    fn cpu_ms(&self) -> Option<f64>;
    /// Bytes of I/O, when the platform counts them.
    fn io_bytes(&self) -> Option<f64>;
}

/// The agent's work processes and whether their counters can prove activity.
#[derive(Debug, Clone, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "the TS shape")]
pub struct WorkerProcs<P> {
    /// The processes.
    pub procs: Vec<P>,
    /// Every counter can be read.
    pub measurable: bool,
}

/// The processes a call started at `call_started_at` owns: the only ones "Stop command" may end.
#[must_use]
pub fn call_processes<P: PulseProc>(work: &WorkerProcs<P>, call_started_at: f64) -> Vec<&P> {
    work.procs
        .iter()
        .filter(|p| {
            p.started_at()
                .is_some_and(|at| at >= call_started_at - CALL_SLACK_MS)
        })
        .collect()
}

/// When the oldest still-open call started.
#[must_use]
pub fn oldest_call_start(open: &OpenCalls) -> Option<f64> {
    open.values().map(|c| c.started_at).min_by(f64::total_cmp)
}

/// What a worker's subagent transcripts say.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "the TS shape")]
pub struct SubagentSignal {
    /// Newest transcript write of this turn, epoch ms; 0 for none.
    pub last_write_at: f64,
    /// Runs of this turn still open.
    pub live: f64,
}

/// Everything the liveness verdict needs.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct PulseEvidence {
    /// First successful look of this watch.
    pub since: f64,
    /// Last successful look.
    pub sampled_at: f64,
    /// Last look that showed movement (`since` until something moves).
    pub last_active_at: f64,
    /// The counters can be read.
    pub measurable: bool,
    /// Open subagent runs.
    pub live_subagents: u64,
    /// What moved last, for the label.
    pub mover: Option<String>,
    /// Live processes the oldest open call started (the Stop command targets), by name.
    pub call_procs: Vec<String>,
}

/// One look at the worker.
#[derive(Debug)]
#[expect(clippy::exhaustive_structs, reason = "the TS argument shape")]
pub struct PulseLook<'a, P> {
    /// When, epoch ms.
    pub at: f64,
    /// `None`: the look failed.
    pub work: Option<&'a WorkerProcs<P>>,
    /// When the oldest open call started.
    pub call_started_at: f64,
    /// The subagent transcripts.
    pub subagent: SubagentSignal,
}

/// A process across looks: pid and creation time.
type Key = (u32, Option<u64>);

#[derive(Debug, Clone)]
struct Counters {
    key: Key,
    name: String,
    cpu: f64,
    io: f64,
}

/// One worker's watch over its open call. Time always arrives with the look.
#[derive(Debug, Clone, Default)]
pub struct PulseTracker {
    /// In the order of the last look.
    prev: Vec<Counters>,
    ev: Option<PulseEvidence>,
}

impl PulseTracker {
    /// What the watch has seen.
    #[must_use]
    pub fn evidence(&self) -> Option<&PulseEvidence> {
        self.ev.as_ref()
    }

    /// Forget the watch: the worker is streaming again, idle, or on a new turn.
    pub fn reset(&mut self) {
        self.prev.clear();
        self.ev = None;
    }

    /// Folds one look in. A failed look advances nothing, so a broken sampler can never accumulate
    /// flatness.
    pub fn observe<P: PulseProc>(&mut self, look: &PulseLook<'_, P>) {
        let Some(work) = look.work else { return };
        if !look.at.is_finite() {
            return;
        }
        let mut next: Vec<Counters> = Vec::with_capacity(work.procs.len());
        let mut index = std::collections::HashMap::new();
        for p in &work.procs {
            let key = (p.pid(), p.started_at().map(f64::to_bits));
            let c = Counters {
                key,
                name: p.name().to_owned(),
                cpu: p.cpu_ms().unwrap_or(0.0),
                io: p.io_bytes().unwrap_or(0.0),
            };
            if let Some(seen) = index.get(&key).and_then(|&i: &usize| next.get_mut(i)) {
                *seen = c;
            } else {
                index.insert(key, next.len());
                next.push(c);
            }
        }
        let mover = self.ev.as_ref().and_then(|prev| {
            let moved = mover_between(&self.prev, &next);
            // An empty name is no mover, as in the TS `!mover`; alone it is still the label.
            if moved.as_deref().is_none_or(str::is_empty)
                && look.subagent.last_write_at > prev.sampled_at
            {
                Some("a subagent".to_owned())
            } else {
                moved
            }
        });
        let prev = self.ev.take();
        let active = mover.as_deref().is_some_and(|m| !m.is_empty());
        let live = look.subagent.live.floor().max(0.0);
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "floored and not negative; NaN reads as 0"
        )]
        let live_subagents = live as u64;
        self.ev = Some(PulseEvidence {
            since: prev.as_ref().map_or(look.at, |p| p.since),
            sampled_at: look.at,
            last_active_at: prev
                .as_ref()
                .filter(|_| !active)
                .map_or(look.at, |p| p.last_active_at),
            measurable: work.measurable,
            live_subagents,
            mover: mover.or_else(|| prev.and_then(|p| p.mover)),
            call_procs: call_processes(work, look.call_started_at)
                .iter()
                .map(|p| p.name().to_owned())
                .collect(),
        });
        self.prev = next;
    }
}

/// What moved between two looks: the process that used the most, else one that started, else one that
/// exited.
fn mover_between(prev: &[Counters], next: &[Counters]) -> Option<String> {
    let before: std::collections::HashMap<Key, &Counters> =
        prev.iter().map(|c| (c.key, c)).collect();
    let mut mover: Option<&str> = None;
    let mut best = 0.0;
    for c in next {
        let Some(was) = before.get(&c.key) else {
            mover = mover.or(Some(&c.name));
            continue;
        };
        let used = c.cpu - was.cpu + if c.io - was.io > 0.0 { 1.0 } else { 0.0 };
        if used > best {
            best = used;
            mover = Some(&c.name);
        }
    }
    if let Some(name) = mover {
        return Some(name.to_owned());
    }
    let after: std::collections::HashSet<Key> = next.iter().map(|c| c.key).collect();
    prev.iter()
        .find(|c| !after.contains(&c.key))
        .map(|c| format!("{} (exited)", c.name))
}

/// What the evidence says about the open call.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct PulseVerdict {
    /// Observed flatness: no movement and no stream event, measured between looks only.
    pub flat_ms: f64,
    /// Flatness that marks the call.
    pub threshold_ms: f64,
    /// Mark the call likely stuck. Never an action.
    pub stuck: bool,
    /// Movement was seen within the last two minutes of looks.
    pub active: bool,
}

/// Reads the evidence against the last stream event and how long the oldest open call has run.
/// Flatness counts from the later of the last movement and the last stream event, and only up to the
/// last successful look, so a stale sample cannot age into a verdict.
#[must_use]
pub fn pulse_verdict(
    ev: &PulseEvidence,
    last_signal_at: f64,
    call_elapsed_ms: f64,
) -> PulseVerdict {
    let threshold_ms = if ev.live_subagents > 0 {
        PULSE_STUCK_SUBAGENT_MS
    } else {
        PULSE_STUCK_MS
    };
    let signal = if last_signal_at.is_finite() {
        last_signal_at
    } else {
        ev.last_active_at
    };
    let flat_ms = (ev.sampled_at - ev.last_active_at.max(signal)).max(0.0);
    PulseVerdict {
        flat_ms,
        threshold_ms,
        stuck: ev.measurable && flat_ms >= threshold_ms && call_elapsed_ms >= threshold_ms,
        active: ev.last_active_at > ev.since
            && ev.sampled_at - ev.last_active_at <= ACTIVE_WINDOW_MS,
    }
}

/// The operator note queued after the user stops a call, so the agent reads why its command failed.
#[must_use]
pub fn stopped_call_note(label: &str, flat_ms: f64) -> String {
    let mins = lucid_session::util::js_num((flat_ms / 60_000.0).round().max(1.0));
    format!(
        "Operator note from the LUCID harness: the user stopped the running call ({label}) because it \
         showed no CPU or disk activity for about {mins} min. Do not rerun it unchanged. Work out what \
         it was waiting on (a server that never answered, a prompt waiting for input, a lock), then \
         continue the task another way, with a timeout if you retry."
    )
}
