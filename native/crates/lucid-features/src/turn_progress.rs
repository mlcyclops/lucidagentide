// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What a worker can honestly say about a turn in flight (port of `desktop/turn_progress.ts`,
//! P-PROGRESS.1 to .4): how long it has run, its last sign of life, the calls it waits on, whether it
//! is alive, and how far along it probably is.
//!
//! The estimate is a history, never a promise: the 75th percentile of recent turn lengths, the percent
//! stops at 95 until the turn ends, and no samples means no number. The time left is conditioned on
//! the time already run (P-PROGRESS.4, ADR-0413). Liveness is evidence only and never acts.
//!
//! Pure: time always arrives as `now`.

use std::collections::{HashMap, VecDeque};
use std::fmt;

use lucid_base::health_watch::HealthAction;
use lucid_policy::json::Value;
use lucid_session::turn_pending::PendingView;
use lucid_session::util::{js_num, js_trim, len_utf16, slice_utf16};
use serde::Serialize;

use crate::call_pulse::{PulseEvidence, pulse_verdict};

/// The polling cadence of the engine's `progress` event during a turn, ms.
pub const PROGRESS_TICK_MS: f64 = 5_000.0;
/// A signal younger than this is "streaming".
pub const STREAMING_MS: f64 = 5_000.0;
/// Silence with no open tool call past this is "quiet".
pub const QUIET_MS: f64 = 30_000.0;
/// What a running worker with no usable history shows in place of a number.
pub const ETA_ESTIMATING: &str = "ETA estimating";
/// A watchdog probe or recover younger than this is what the user should see.
const HEALTH_RECENT_MS: f64 = 60_000.0;
/// Percent never reaches 100 while a turn runs.
const PERCENT_CAP: f64 = 95.0;
/// Samples kept per history, oldest dropped first.
const HISTORY_CAP: usize = 200;
/// Turn samples a model needs before its own history is trusted.
const MIN_MODEL_SAMPLES: usize = 3;
/// Pooled samples needed before any estimate is shown.
const MIN_ANY_SAMPLES: usize = 5;
/// Past turns longer than the running one needed before their remainders count.
const MIN_SURVIVORS: usize = 5;
/// The percentile of those remainders reported as time left.
const LEFT_QUANTILE: f64 = 0.4;
/// UTF-16 units of a scope key kept per sample.
const SCOPE_CAP: usize = 128;

/// What a worker is doing, in evidence order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[expect(
    clippy::exhaustive_enums,
    reason = "the TS union is closed and callers match it"
)]
pub enum LivenessState {
    /// No turn in flight.
    Idle,
    /// Output arrived seconds ago.
    Streaming,
    /// A tool call is running.
    Working,
    /// Waiting for the model.
    Thinking,
    /// Silent with nothing open.
    Quiet,
    /// Likely stuck.
    Stuck,
    /// The watchdog asked for status.
    Probing,
    /// The watchdog restarted the agent.
    Recovering,
    /// The agent process exited.
    Dead,
}

/// The liveness pill and the sentence under it.
#[derive(Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Liveness {
    /// The state.
    pub state: LivenessState,
    /// One short phrase.
    pub label: String,
    /// What the evidence is and what happens next.
    pub detail: String,
    /// Stuck, and the open call started processes of its own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub can_stop_call: Option<bool>,
    /// How long the open call has shown no activity, set on a stuck or a suspect call.
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "crate::js::opt_number"
    )]
    pub flat_ms: Option<f64>,
}

/// Label and detail carry command text, so only their lengths print.
impl fmt::Debug for Liveness {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Liveness")
            .field("state", &self.state)
            .field("label_len", &self.label.len())
            .field("detail_len", &self.detail.len())
            .field("can_stop_call", &self.can_stop_call)
            .field("flat_ms", &self.flat_ms)
            .finish()
    }
}

fn liveness(state: LivenessState, label: impl Into<String>, detail: impl Into<String>) -> Liveness {
    Liveness {
        state,
        label: label.into(),
        detail: detail.into(),
        can_stop_call: None,
        flat_ms: None,
    }
}

/// Where the typical figure came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[expect(
    clippy::exhaustive_enums,
    reason = "the TS union is closed and callers match it"
)]
pub enum EstimateBasis {
    /// This model's turns.
    Model,
    /// Every model's turns.
    Any,
    /// No history.
    None,
}

/// How far along a turn probably is.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[expect(clippy::exhaustive_structs, reason = "the TS shape")]
pub struct TurnEstimate {
    /// Ms left; 0 once past the typical length with no longer turn on record.
    #[serde(serialize_with = "crate::js::opt_number")]
    pub eta_ms: Option<f64>,
    /// 0 to 95.
    #[serde(serialize_with = "crate::js::opt_number")]
    pub percent: Option<f64>,
    /// Where the typical figure came from.
    pub basis: EstimateBasis,
    /// Samples behind it.
    pub samples: usize,
    /// The 75th percentile of the sampled lengths.
    #[serde(serialize_with = "crate::js::opt_number")]
    pub typical_ms: Option<f64>,
    /// The turn has run longer than the typical length.
    pub overrun: bool,
}

/// No history, no number.
pub const NO_ESTIMATE: TurnEstimate = TurnEstimate {
    eta_ms: None,
    percent: None,
    basis: EstimateBasis::None,
    samples: 0,
    typical_ms: None,
    overrun: false,
};

/// One open tool call as the progress view shows it.
#[derive(Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[expect(clippy::exhaustive_structs, reason = "the TS shape")]
pub struct OpenStep {
    /// The pending label.
    pub label: String,
    /// Time waited.
    #[serde(serialize_with = "crate::js::number")]
    pub elapsed_ms: f64,
    /// The tool's typical length, when known.
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "crate::js::opt_number"
    )]
    pub typical_ms: Option<f64>,
}

impl fmt::Debug for OpenStep {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenStep")
            .field("label_len", &self.label.len())
            .field("elapsed_ms", &self.elapsed_ms)
            .field("typical_ms", &self.typical_ms)
            .finish()
    }
}

impl From<PendingView> for OpenStep {
    fn from(p: PendingView) -> Self {
        Self {
            label: p.label,
            elapsed_ms: p.elapsed_ms,
            typical_ms: None,
        }
    }
}

/// The whole progress view for one worker.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ProgressView {
    /// Since the turn started.
    #[serde(serialize_with = "crate::js::number")]
    pub elapsed_ms: f64,
    /// Since the last streamed event.
    #[serde(serialize_with = "crate::js::number")]
    pub last_signal_ms: f64,
    /// Tool calls settled.
    pub steps_done: u64,
    /// Tool calls still awaited, longest running first.
    pub steps_open: Vec<OpenStep>,
    /// The liveness verdict.
    pub liveness: Liveness,
    /// The time estimate.
    pub estimate: TurnEstimate,
}

/// A finished turn's length.
#[derive(Debug, Clone, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "the TS shape")]
pub struct TurnSample {
    /// The model.
    pub model: String,
    /// Wall clock length.
    pub total_ms: f64,
    /// The session id, "" when unknown.
    pub scope: String,
}

fn usable(n: f64) -> bool {
    n.is_finite() && n >= 0.0
}

fn scope_key(s: &str) -> &str {
    slice_utf16(js_trim(s), SCOPE_CAP)
}

/// Recent turn and tool lengths, bounded. Seeded from the latency ledger at boot and fed live.
#[derive(Debug, Clone)]
pub struct DurationHistory {
    turns: VecDeque<TurnSample>,
    tools: HashMap<String, VecDeque<f64>>,
    cap: usize,
}

impl Default for DurationHistory {
    fn default() -> Self {
        Self::with_cap(HISTORY_CAP)
    }
}

impl DurationHistory {
    /// A history keeping `cap` samples (0 means the default).
    #[must_use]
    pub fn with_cap(cap: usize) -> Self {
        Self {
            turns: VecDeque::new(),
            tools: HashMap::new(),
            cap: if cap == 0 { HISTORY_CAP } else { cap },
        }
    }

    /// Records a finished turn.
    pub fn add_turn(&mut self, model: &str, total_ms: f64, scope: &str) {
        if !usable(total_ms) || total_ms == 0.0 {
            return;
        }
        self.turns.push_back(TurnSample {
            model: js_trim(model).to_owned(),
            total_ms,
            scope: scope_key(scope).to_owned(),
        });
        while self.turns.len() > self.cap {
            self.turns.pop_front();
        }
    }

    /// Records a finished tool call.
    pub fn add_tool(&mut self, name: &str, ms: f64) {
        let key = js_trim(name).to_lowercase();
        if key.is_empty() || !usable(ms) {
            return;
        }
        let kept = self.tools.entry(key).or_default();
        kept.push_back(ms);
        while kept.len() > self.cap {
            kept.pop_front();
        }
    }

    /// Feeds latency ledger JSONL lines. Returns the turns taken.
    pub fn seed_from_latency_lines<S: AsRef<str>>(
        &mut self,
        lines: impl IntoIterator<Item = S>,
    ) -> usize {
        let mut n = 0;
        for t in lines.into_iter().filter_map(|l| ledger_turn(l.as_ref())) {
            self.add_turn(&t.model, t.total_ms, &t.scope);
            n += 1;
        }
        n
    }

    /// Turn lengths, oldest first, narrowed to a model and a scope ("" = any).
    #[must_use]
    pub fn turn_samples(&self, model: &str, scope: &str) -> Vec<f64> {
        let (m, s) = (js_trim(model), scope_key(scope));
        self.turns
            .iter()
            .filter(|t| (m.is_empty() || t.model == m) && (s.is_empty() || t.scope == s))
            .map(|t| t.total_ms)
            .collect()
    }

    /// This tool's sampled lengths.
    #[must_use]
    pub fn tool_samples(&self, name: &str) -> Vec<f64> {
        self.tools
            .get(&js_trim(name).to_lowercase())
            .map(|v| v.iter().copied().collect())
            .unwrap_or_default()
    }

    /// The 75th percentile of this tool's lengths, from two samples on.
    #[must_use]
    pub fn tool_typical(&self, name: &str) -> Option<f64> {
        let samples = self.tool_samples(name);
        (samples.len() >= 2).then(|| percentile(samples, 0.75))
    }

    /// Turn samples held.
    #[must_use]
    pub fn len(&self) -> usize {
        self.turns.len()
    }

    /// No turn samples yet.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.turns.is_empty()
    }
}

/// One latency ledger line (`{model, totalMs, ok, sessionId}`) as a turn. Only an ok turn with a real
/// length counts; a malformed line is skipped.
fn ledger_turn(line: &str) -> Option<TurnSample> {
    let o = Value::parse(js_trim(line)).ok()?;
    if o.get("ok") == Some(&Value::Bool(false)) {
        return None;
    }
    let model = o.get("model").and_then(Value::as_str)?;
    let total_ms = o
        .get("totalMs")
        .and_then(Value::as_f64)
        .filter(|t| usable(*t) && *t != 0.0)?;
    Some(TurnSample {
        model: js_trim(model).to_owned(),
        total_ms,
        scope: scope_key(o.get("sessionId").and_then(Value::as_str).unwrap_or("")).to_owned(),
    })
}

/// The turns in latency ledger lines, in ledger order.
pub fn ledger_turns<'a>(
    lines: impl IntoIterator<Item = &'a str>,
) -> impl Iterator<Item = TurnSample> {
    lines.into_iter().filter_map(ledger_turn)
}

/// What an estimate is made from.
#[derive(Debug, Clone, Copy)]
#[expect(clippy::exhaustive_structs, reason = "the TS argument shape")]
pub struct EstimateInput<'a> {
    /// Time already run.
    pub elapsed_ms: f64,
    /// The model.
    pub model: &'a str,
    /// The session, when known.
    pub scope: Option<&'a str>,
    /// Past lengths.
    pub history: &'a DurationHistory,
}

/// Elapsed against the typical length of this model's recent turns (or every model's when it has too
/// few). The backtest baseline.
#[must_use]
pub fn typical_estimate(i: &EstimateInput<'_>) -> TurnEstimate {
    let mut samples = i.history.turn_samples(i.model, "");
    let mut basis = EstimateBasis::Model;
    if samples.len() < MIN_MODEL_SAMPLES {
        samples = i.history.turn_samples("", "");
        basis = EstimateBasis::Any;
        if samples.len() < MIN_ANY_SAMPLES {
            return NO_ESTIMATE;
        }
    }
    estimate_from_samples(i.elapsed_ms, &samples, 1, basis)
}

/// [`typical_estimate`] with the time left taken from past turns longer than this one so far:
/// narrowest history first.
#[must_use]
pub fn estimate_turn(i: &EstimateInput<'_>) -> TurnEstimate {
    let e = typical_estimate(i);
    if e.typical_ms.is_none() {
        return e;
    }
    let scope = js_trim(i.scope.unwrap_or(""));
    let session = (!scope.is_empty()).then_some((i.model, scope));
    for (model, s) in session.into_iter().chain([(i.model, ""), ("", "")]) {
        let left: Vec<f64> = i
            .history
            .turn_samples(model, s)
            .into_iter()
            .filter(|total| *total > i.elapsed_ms)
            .map(|total| total - i.elapsed_ms)
            .collect();
        if left.len() >= MIN_SURVIVORS {
            return TurnEstimate {
                eta_ms: Some(percentile(left, LEFT_QUANTILE)),
                ..e
            };
        }
    }
    e
}

/// The same percentile for any worker with a sample set. Fewer than `min_samples` usable lengths is no
/// number.
#[must_use]
pub fn estimate_from_samples(
    elapsed_ms: f64,
    samples: &[f64],
    min_samples: usize,
    basis: EstimateBasis,
) -> TurnEstimate {
    if !usable(elapsed_ms) {
        return NO_ESTIMATE;
    }
    let good: Vec<f64> = samples
        .iter()
        .copied()
        .filter(|s| usable(*s) && *s > 0.0)
        .collect();
    let n = good.len();
    if n == 0 || n < min_samples {
        return NO_ESTIMATE;
    }
    let typical = percentile(good, 0.75).max(1.0);
    let overrun = elapsed_ms > typical;
    TurnEstimate {
        eta_ms: Some(if overrun { 0.0 } else { typical - elapsed_ms }),
        percent: Some(((elapsed_ms / typical) * 100.0).floor().min(PERCENT_CAP)),
        basis,
        samples: n,
        typical_ms: Some(typical),
        overrun,
    }
}

/// The time left as a truthy figure: not 0.
fn left(e: &TurnEstimate) -> Option<f64> {
    e.eta_ms.filter(|x| *x != 0.0 && !x.is_nan())
}

/// The ETA words for a running worker.
#[must_use]
pub fn eta_phrase(e: &TurnEstimate) -> String {
    let Some(typical) = e.typical_ms else {
        return ETA_ESTIMATING.into();
    };
    if !e.overrun {
        return format!("about {} left (est.)", human_ms(e.eta_ms.unwrap_or(0.0)));
    }
    match left(e) {
        Some(eta) => format!("longer than usual, about {} left (est.)", human_ms(eta)),
        None => format!("longer than usual (typically {})", human_ms(typical)),
    }
}

/// The whole prompt's ETA: the turn (`None` once it ended) and every helper still working for it
/// (`None` = its time left is unknown). The largest known figure; a floor when some are unknown.
#[must_use]
pub fn whole_eta_phrase(turn: Option<&TurnEstimate>, helpers: &[Option<f64>]) -> String {
    if helpers.is_empty() {
        return turn.map(eta_phrase).unwrap_or_default();
    }
    let turn_left = turn.map(|t| {
        if t.typical_ms.is_none() || (t.overrun && left(t).is_none()) {
            None
        } else {
            t.eta_ms
        }
    });
    let parts: Vec<Option<f64>> = helpers.iter().copied().chain(turn_left).collect();
    let known: Vec<f64> = parts
        .iter()
        .filter_map(|p| p.filter(|x| usable(*x)))
        .collect();
    let Some(most) = known.iter().copied().max_by(f64::total_cmp) else {
        return ETA_ESTIMATING.into();
    };
    let most = human_ms(most);
    if known.len() == parts.len() {
        format!("about {most} left (est.)")
    } else {
        format!("at least {most} left (est.)")
    }
}

/// The watchdog's last action.
#[derive(Debug, Clone, Copy, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "the TS shape")]
pub struct LastHealth {
    /// What it did.
    pub action: HealthAction,
    /// When, epoch ms.
    pub at: f64,
}

/// What the liveness verdict reads.
#[derive(Debug, Clone, Copy, Default)]
#[expect(clippy::exhaustive_structs, reason = "the TS argument shape")]
pub struct LivenessInput<'a> {
    /// A turn is in flight.
    pub busy: bool,
    /// The agent is compacting.
    pub compacting: bool,
    /// The child process is gone.
    pub dead: bool,
    /// Ms since the last streamed event.
    pub last_signal_ms: f64,
    /// Open calls, longest running first.
    pub steps_open: &'a [OpenStep],
    /// The watchdog's last action.
    pub last_health: Option<LastHealth>,
    /// What the open call's processes did between looks.
    pub pulse: Option<&'a PulseEvidence>,
    /// Now, epoch ms.
    pub now: f64,
}

/// What the evidence says right now. A dead child outranks everything, a recent watchdog action
/// outranks silence, an open call explains silence, and only unexplained silence is quiet.
#[must_use]
pub fn liveness_verdict(i: &LivenessInput<'_>) -> Liveness {
    use LivenessState as S;
    if i.dead {
        return liveness(
            S::Dead,
            "agent process exited",
            "The worker's agent process is gone. Restart it here; the conversation is kept and no app restart is needed.",
        );
    }
    if !i.busy {
        return liveness(S::Idle, "idle", "No turn in flight.");
    }
    if i.compacting {
        return liveness(
            S::Working,
            "compacting conversation",
            "The agent is summarizing earlier messages to make room for more work. This can take several minutes.",
        );
    }
    if let Some(h) = i.last_health {
        let ago = i.now - h.at;
        if usable(ago) && ago < HEALTH_RECENT_MS {
            let ago = human_ms(ago);
            return if h.action == HealthAction::Recover {
                liveness(
                    S::Recovering,
                    format!("recovering ({ago} ago)"),
                    "The watchdog restarted the agent process and is resuming the same session and the same run.",
                )
            } else {
                liveness(
                    S::Probing,
                    format!("asked for status {ago} ago"),
                    "The watchdog sent a status question into the running turn. An answer resets the clock; none within a few minutes leads to a recovery.",
                )
            };
        }
    }
    let silent = if usable(i.last_signal_ms) {
        i.last_signal_ms
    } else {
        f64::INFINITY
    };
    if silent < STREAMING_MS {
        return liveness(
            S::Streaming,
            "alive, streaming",
            "Output arrived within the last few seconds.",
        );
    }
    if let Some(longest) = i.steps_open.first() {
        return open_call(i, longest, silent);
    }
    if silent < QUIET_MS {
        return liveness(
            S::Thinking,
            format!("waiting for the model ({})", human_ms(silent)),
            "No tool call is open; the model has not sent anything for a moment.",
        );
    }
    liveness(
        S::Quiet,
        format!("no sign of life for {}", human_ms(silent)),
        "Nothing streamed and no tool call is open. The watchdog asks for status after 3 minutes and recovers the session after 7.",
    )
}

/// The verdict while a call is open: its processes and subagents are the evidence.
fn open_call(i: &LivenessInput<'_>, longest: &OpenStep, silent: f64) -> Liveness {
    use LivenessState as S;
    let typ = longest
        .typical_ms
        .map(|t| format!(" (usually about {})", human_ms(t)))
        .unwrap_or_default();
    let waiting = format!(
        "waiting on {} for {}",
        short_label(&longest.label),
        human_ms(longest.elapsed_ms)
    );
    if let Some(ev) = i.pulse.filter(|_| usable(silent)) {
        let v = pulse_verdict(ev, i.now - silent, longest.elapsed_ms);
        let flat = human_ms(v.flat_ms);
        if v.stuck {
            let sub = if ev.live_subagents > 0 {
                ", no subagent has written anything,"
            } else {
                ""
            };
            let stop = if ev.call_procs.is_empty() {
                " This call started no process of its own, so only Stop (the whole turn) or Restart agent can end it.".to_owned()
            } else {
                let names: Vec<&str> = ev.call_procs.iter().take(3).map(String::as_str).collect();
                format!(
                    " Stop command ends only what this call started ({}); the agent sees the failure and carries on.",
                    names.join(", ")
                )
            };
            let detail = format!(
                "{} has been open {}. Nothing it started has used CPU or disk for {flat}{sub} and the agent has sent nothing. A command waiting on a server that never answers looks exactly like this (network waits do not show in these counters). LUCID will not stop it on its own.{stop}",
                short_label(&longest.label),
                human_ms(longest.elapsed_ms),
            );
            return Liveness {
                can_stop_call: Some(!ev.call_procs.is_empty()),
                flat_ms: Some(v.flat_ms),
                ..liveness(
                    S::Stuck,
                    format!("likely stuck: no activity for {flat}"),
                    detail,
                )
            };
        }
        if v.active {
            let mover = ev.mover.as_deref();
            return liveness(
                S::Working,
                format!(
                    "{waiting} \u{b7} {} active",
                    mover.unwrap_or("its processes")
                ),
                format!(
                    "A tool call is running{typ}. {} used CPU or disk {} ago, so it is alive.",
                    mover.unwrap_or("Its processes"),
                    human_ms(i.now - ev.last_active_at)
                ),
            );
        }
        if ev.measurable && v.flat_ms >= QUIET_MS {
            // Past half the threshold the call might be stuck; the warning leads, so an ellipsized
            // line keeps it.
            let suspect = v.flat_ms * 2.0 >= v.threshold_ms;
            let label = if suspect {
                format!("might be stuck: no activity for {flat} \u{b7} {waiting}")
            } else {
                format!("{waiting} \u{b7} no activity for {flat}")
            };
            let detail = format!(
                "A tool call is running{typ}. Nothing it started has used CPU or disk for {flat}. At {} with no activity LUCID marks it likely stuck and offers to stop it; it never stops it on its own.",
                human_ms(v.threshold_ms)
            );
            return Liveness {
                flat_ms: suspect.then_some(v.flat_ms),
                ..liveness(S::Working, label, detail)
            };
        }
    }
    liveness(
        S::Working,
        waiting,
        format!(
            "A tool call is running{typ}. Silence while it runs is normal; the watchdog never interrupts an open call."
        ),
    )
}

/// The real tool name behind a pending label.
pub type ToolNameOf<'a> = &'a dyn Fn(&str) -> Option<String>;

/// What the progress view is built from.
#[derive(Clone, Copy)]
#[expect(clippy::exhaustive_structs, reason = "the TS argument shape")]
pub struct ProgressInput<'a> {
    /// A turn is in flight.
    pub busy: bool,
    /// The agent is compacting.
    pub compacting: bool,
    /// The child process is gone.
    pub dead: bool,
    /// When the turn started.
    pub started_at: Option<f64>,
    /// The last streamed event.
    pub last_activity_at: f64,
    /// Calls settled.
    pub steps_done: f64,
    /// Calls open.
    pub steps_open: &'a [PendingView],
    /// The watchdog's last action.
    pub last_health: Option<LastHealth>,
    /// The model.
    pub model: &'a str,
    /// The session, so its own history is tried first.
    pub scope: Option<&'a str>,
    /// Past lengths.
    pub history: &'a DurationHistory,
    /// Names the tool behind a label, so the typical length keys on it.
    pub tool_name_of: Option<ToolNameOf<'a>>,
    /// The open call evidence.
    pub pulse: Option<&'a PulseEvidence>,
    /// Now, epoch ms.
    pub now: f64,
}

impl<'a> ProgressInput<'a> {
    /// An idle worker at time 0.
    #[must_use]
    pub fn new(history: &'a DurationHistory) -> Self {
        Self {
            busy: false,
            compacting: false,
            dead: false,
            started_at: None,
            last_activity_at: 0.0,
            steps_done: 0.0,
            steps_open: &[],
            last_health: None,
            model: "",
            scope: None,
            history,
            tool_name_of: None,
            pulse: None,
            now: 0.0,
        }
    }
}

impl fmt::Debug for ProgressInput<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProgressInput")
            .field("busy", &self.busy)
            .field("dead", &self.dead)
            .field("steps_open", &self.steps_open.len())
            .field("now", &self.now)
            .finish_non_exhaustive()
    }
}

/// The whole progress view for one worker at `now`.
#[must_use]
pub fn progress_view(i: &ProgressInput<'_>) -> ProgressView {
    let since = |t: f64| Some(i.now - t).filter(|d| usable(*d)).unwrap_or(0.0);
    let elapsed_ms = i.started_at.map_or(0.0, since);
    let last_signal_ms = since(i.last_activity_at);
    let steps_open: Vec<OpenStep> = i
        .steps_open
        .iter()
        .map(|s| {
            let named = i.tool_name_of.and_then(|f| f(&s.label));
            let name = named
                .as_deref()
                .unwrap_or_else(|| s.label.split(':').next().unwrap_or(""));
            OpenStep {
                typical_ms: i.history.tool_typical(name),
                ..OpenStep::from(s.clone())
            }
        })
        .collect();
    let liveness = liveness_verdict(&LivenessInput {
        busy: i.busy,
        compacting: i.compacting,
        dead: i.dead,
        last_signal_ms,
        steps_open: &steps_open,
        last_health: i.last_health,
        pulse: i.pulse,
        now: i.now,
    });
    let estimate = if i.busy {
        estimate_turn(&EstimateInput {
            elapsed_ms,
            model: i.model,
            scope: i.scope,
            history: i.history,
        })
    } else {
        NO_ESTIMATE
    };
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "floored and usable"
    )]
    let steps_done = if usable(i.steps_done) {
        i.steps_done.floor() as u64
    } else {
        0
    };
    ProgressView {
        elapsed_ms,
        last_signal_ms,
        steps_done,
        steps_open,
        liveness,
        estimate,
    }
}

fn running(p: &ProgressView) -> bool {
    !matches!(p.liveness.state, LivenessState::Idle | LivenessState::Dead)
}

/// One line for a HUD or a card. The ETA part is opt-in and appears only once history gives a number.
#[must_use]
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "the TS `showEta` argument"
)]
pub fn progress_line(p: &ProgressView, show_eta: bool) -> String {
    let mut line = human_ms(p.elapsed_ms);
    let open = u64::try_from(p.steps_open.len()).unwrap_or(u64::MAX);
    let steps = p.steps_done.saturating_add(open);
    if steps > 0 {
        line = format!("{line} \u{b7} step {steps}");
    }
    if running(p) && show_eta && p.estimate.typical_ms.is_some() {
        line = format!("{line} \u{b7} {}", eta_phrase(&p.estimate));
    }
    line
}

/// The last engine sample aged by `age_ms` of local time. A settled or dead worker is returned as is.
#[must_use]
pub fn aged_progress(p: &ProgressView, age_ms: f64) -> ProgressView {
    if !running(p) || !usable(age_ms) {
        return p.clone();
    }
    let e = p.estimate;
    let estimate = match (e.eta_ms, e.typical_ms) {
        (Some(eta), Some(typical)) => TurnEstimate {
            eta_ms: Some((eta - age_ms).max(0.0)),
            // "Longer than usual" waits for the elapsed time to pass the typical length.
            overrun: e.overrun || p.elapsed_ms + age_ms > typical,
            ..e
        },
        _ => e,
    };
    ProgressView {
        elapsed_ms: p.elapsed_ms + age_ms,
        last_signal_ms: p.last_signal_ms + age_ms,
        estimate,
        ..p.clone()
    }
}

/// The view with its estimate removed, for a user who has not opted into it.
#[must_use]
pub fn without_estimate(p: ProgressView) -> ProgressView {
    ProgressView {
        estimate: NO_ESTIMATE,
        ..p
    }
}

/// "42 s", "1 m 4 s", "1 h 30 m"; "?" for no real duration.
#[must_use]
pub fn human_ms(ms: f64) -> String {
    if !usable(ms) {
        return "?".into();
    }
    let s = (ms / 1000.0).round();
    if s < 60.0 {
        return format!("{} s", js_num(s));
    }
    let (m, rs) = ((s / 60.0).floor(), s % 60.0);
    if m < 60.0 {
        return if rs == 0.0 {
            format!("{} m", js_num(m))
        } else {
            format!("{} m {} s", js_num(m), js_num(rs))
        };
    }
    format!("{} h {} m", js_num((m / 60.0).floor()), js_num(m % 60.0))
}

/// The nearest rank percentile. `values` is not empty.
fn percentile(mut values: Vec<f64>, p: f64) -> f64 {
    values.sort_by(f64::total_cmp);
    #[expect(
        clippy::as_conversions,
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a bounded sample count and a quantile in 0..1; the cast saturates at 0"
    )]
    let rank = (p * values.len() as f64).ceil() as usize;
    let at = rank.saturating_sub(1).min(values.len().saturating_sub(1));
    values.get(at).copied().unwrap_or(f64::NAN)
}

fn short_label(label: &str) -> String {
    let t = js_trim(label);
    if len_utf16(t) > 40 {
        format!("{}\u{2026}", slice_utf16(t, 39))
    } else {
        t.to_owned()
    }
}
