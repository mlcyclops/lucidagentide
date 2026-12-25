// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Session health watchdog verdicts (port of `desktop/health_watch.ts`).
//!
//! Times, durations, counters and budgets are `f64` on purpose: the TS contract is defined on
//! non-finite input (NaN, infinities, negatives).

use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

/// What the watchdog does about a session (TS `HealthAction`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirrored from the TS union"
)]
pub enum HealthAction {
    /// Nothing to do.
    Ok,
    /// Silent, but only watching.
    Quiet,
    /// Ask the session for a status line.
    Probe,
    /// Cancel and respawn the session in place.
    Recover,
}

impl HealthAction {
    /// The wire name.
    pub fn as_str(self) -> &'static str {
        match self {
            HealthAction::Ok => "ok",
            HealthAction::Quiet => "quiet",
            HealthAction::Probe => "probe",
            HealthAction::Recover => "recover",
        }
    }
}

/// Watchdog thresholds and budgets (TS `HealthConfig`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HealthConfig {
    /// Silence before the verdict turns `Quiet`, in ms.
    pub quiet_ms: f64,
    /// Silence before a `Probe`, in ms.
    pub probe_ms: f64,
    /// Silence before a `Recover`, in ms.
    pub recover_ms: f64,
    /// Probes allowed per episode.
    pub max_probes: f64,
    /// Recoveries allowed per episode.
    pub max_recovers: f64,
}

/// The default thresholds (TS `HEALTH_DEFAULTS`).
pub const HEALTH_DEFAULTS: HealthConfig = HealthConfig {
    quiet_ms: 90_000.0,
    probe_ms: 180_000.0,
    recover_ms: 420_000.0,
    max_probes: 2.0,
    max_recovers: 2.0,
};

/// Per-stall-episode counters. Any real activity resets them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HealthEpisode {
    /// Probes sent this episode.
    pub probes: f64,
    /// Recoveries done this episode.
    pub recovers: f64,
    /// When the episode started, epoch ms.
    pub started_at: f64,
    /// When the harness last acted, epoch ms (0 for never).
    pub last_action_at: f64,
}

/// One watchdog tick's inputs (TS `HealthInput`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HealthInput {
    /// A prompt turn is in flight.
    pub busy: bool,
    /// The omp child is gone. Evidence, not a clock: outranks every threshold.
    pub dead: bool,
    /// Last real activity, epoch ms.
    pub last_activity_at: f64,
    /// Current time, epoch ms.
    pub now: f64,
    /// Tool calls awaiting a result. Non-zero caps the verdict at `Quiet`.
    pub open_calls: f64,
    /// A compaction is in progress.
    pub compacting: bool,
    /// This stall episode's counters.
    pub episode: HealthEpisode,
}

/// How long one compaction may hold the watchdog off (P-MODEL.12, ADR-0828).
pub const COMPACTION_CEILING_MS: f64 = 30.0 * 60_000.0;

fn system_now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64() * 1000.0)
}

/// Counts `_omp/compaction/start` / `end` pairs on the live turn. Active for at most
/// [`COMPACTION_CEILING_MS`] from the first start of a run of passes.
pub struct CompactionWatch {
    depth: u32,
    since: f64,
    clock: Box<dyn Fn() -> f64 + Send>,
}

impl fmt::Debug for CompactionWatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CompactionWatch")
            .field("depth", &self.depth)
            .field("since", &self.since)
            .finish_non_exhaustive()
    }
}

impl CompactionWatch {
    /// A watch reading time from `clock` (epoch ms).
    pub fn new(clock: impl Fn() -> f64 + Send + 'static) -> Self {
        Self {
            depth: 0,
            since: 0.0,
            clock: Box::new(clock),
        }
    }

    /// True while a compaction is open and under the ceiling.
    pub fn active(&self) -> bool {
        self.depth > 0 && (self.clock)() - self.since < COMPACTION_CEILING_MS
    }

    /// Depth only; `since` is left as is, like the TS.
    pub fn reset(&mut self) {
        self.depth = 0;
    }

    /// Feed one notification; true when it was a compaction start or end for the owning session.
    pub fn observe(&mut self, method: &str, session: &str, owner: Option<&str>) -> bool {
        let Some(owner) = owner.filter(|o| !o.is_empty()) else {
            return false;
        };
        if session != owner {
            return false;
        }
        match method {
            "_omp/compaction/start" => {
                if self.depth == 0 {
                    self.since = (self.clock)();
                }
                self.depth += 1;
                true
            }
            "_omp/compaction/end" if self.depth > 0 => {
                self.depth -= 1;
                true
            }
            _ => false,
        }
    }
}

impl Default for CompactionWatch {
    fn default() -> Self {
        Self::new(system_now_ms)
    }
}

/// The watchdog's verdict for one tick (TS `HealthVerdict`).
#[derive(Debug, Clone, PartialEq)]
pub struct HealthVerdict {
    /// What to do.
    pub action: HealthAction,
    /// How long the session has been silent, in ms.
    pub silent_ms: f64,
    /// Why, in one plain sentence, safe to show a user verbatim. Never empty.
    pub reason: String,
}

/// Minimum gap between two harness actions on one session.
pub const HEALTH_ACTION_GAP_MS: f64 = 30_000.0;

/// The canned operator note a probe sends.
pub const HEALTH_PROBE_NOTE: &str = "Operator note from the LUCID harness: this session has gone quiet with a turn still in flight. \
Status? Answer in one short line: what you are working on right now, what you are waiting on, and \
your next step. This is not a stop order. After that one line, continue the work you were already doing.";

/// A fresh episode starting at `now` with a full budget.
pub fn new_episode(now: f64) -> HealthEpisode {
    HealthEpisode {
        probes: 0.0,
        recovers: 0.0,
        started_at: now,
        last_action_at: 0.0,
    }
}

/// How many times ONE run may be auto-resumed after a harness recovery.
pub const RESUME_MAX_PER_RUN: f64 = 2.0;

/// What the watchdog records when it recovers a run (TS `RecoverMark`).
#[derive(Debug, Clone, PartialEq)]
pub struct RecoverMark {
    /// The verdict reason.
    pub reason: String,
    /// When the recovery happened, epoch ms.
    pub at: f64,
    /// How long the run had been silent, in ms.
    pub silent_ms: f64,
    /// Labels of the tool calls still open.
    pub pending: Vec<String>,
}

/// The one-shot handoff between the health watchdog and the run it interrupted: the watchdog sets it,
/// the interrupted request takes it once, a user Stop clears it.
#[derive(Debug, Default)]
pub struct RecoverMarker {
    mark: Option<RecoverMark>,
}

impl RecoverMarker {
    /// An empty marker.
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the mark (the watchdog).
    pub fn set(&mut self, mark: RecoverMark) {
        self.mark = Some(mark);
    }

    /// Take the mark once (the interrupted request).
    pub fn take(&mut self) -> Option<RecoverMark> {
        self.mark.take()
    }

    /// Whether a mark is set: a recovery is under way.
    pub fn is_set(&self) -> bool {
        self.mark.is_some()
    }

    /// Drop the mark (a user Stop).
    pub fn clear(&mut self) {
        self.mark = None;
    }
}

/// Whether to auto-resume a run (TS `ResumeInput`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResumeInput {
    /// A harness RECOVERY ended the in-flight request.
    pub recovered: bool,
    /// The session id survived the recovery.
    pub session_alive: bool,
    /// Auto-resumes this run has already had.
    pub resumes_so_far: f64,
    /// None means [`RESUME_MAX_PER_RUN`].
    pub max: Option<f64>,
}

/// The resume decision (TS `ResumeVerdict`).
#[derive(Debug, Clone, PartialEq)]
pub struct ResumeVerdict {
    /// True to auto-resume.
    pub resume: bool,
    /// Why, in one plain sentence.
    pub reason: String,
}

/// Decide whether a recovered run is resumed automatically.
pub fn resume_verdict(i: &ResumeInput) -> ResumeVerdict {
    let max = count(i.max.unwrap_or(RESUME_MAX_PER_RUN));
    let spent = count(i.resumes_so_far);
    if !i.recovered {
        return ResumeVerdict {
            resume: false,
            reason: "This run did not end in a harness recovery, so there is nothing to resume."
                .into(),
        };
    }
    if !i.session_alive {
        return ResumeVerdict {
            resume: false,
            reason: "The session could not be reloaded after the restart, so this run cannot be resumed and the next message starts a clean session.".into(),
        };
    }
    if spent >= max {
        #[expect(clippy::float_cmp, reason = "exact compare is the TS === semantics")]
        let plural = if spent == 1.0 { "" } else { "s" };
        return ResumeVerdict {
            resume: false,
            reason: format!(
                "This run stalled again after being restarted {spent} time{plural}, so the harness is leaving it stopped instead of restarting it again. The work so far is saved in this session."
            ),
        };
    }
    ResumeVerdict {
        resume: true,
        reason: format!(
            "The session stalled with a turn still in flight. Restarting the stalled session and picking up where it left off (restart {} of {max}). Nothing already done is lost.",
            spent + 1.0
        ),
    }
}

/// Collapse whitespace, trim, and cut to `max` chars with `...`.
fn clip(s: &str, max: usize) -> String {
    let t = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.chars().count() > max {
        format!("{}...", t.chars().take(max).collect::<String>())
    } else {
        t
    }
}

/// Inputs for the resumed run's note (TS `ResumeNoteInput`).
#[derive(Debug, Clone, PartialEq)]
pub struct ResumeNoteInput {
    /// The operator's original request for this run.
    pub request: String,
    /// What the model had produced before it went quiet.
    pub progress: String,
    /// Labels of the tool calls that were still open when it wedged.
    pub pending: Vec<String>,
    /// How long the run had been silent, in ms.
    pub stalled_ms: f64,
    /// 1-based: which restart this is, and the ceiling.
    pub attempt: f64,
    /// Restarts allowed.
    pub max: f64,
}

/// The note that goes to the agent on the resumed run.
pub fn build_resume_note(i: &ResumeNoteInput) -> String {
    let waited = human_ms(if usable(i.stalled_ms) {
        i.stalled_ms
    } else {
        0.0
    });
    let mut parts = vec![format!(
        "Operator note from the LUCID harness: your previous turn went quiet for {waited} with a turn still in flight, \
so this session was restarted and you are resuming mid-run (restart {} of {}).",
        count(i.attempt),
        count(i.max)
    )];
    let request = clip(&i.request, 400);
    if !request.is_empty() {
        parts.push(format!("The request you were working on: \"{request}\""));
    }
    let progress = clip(&i.progress, 300);
    if !progress.is_empty() {
        parts.push(format!(
            "The last thing you produced was: \"...{progress}\""
        ));
    }
    let pending: Vec<String> = i
        .pending
        .iter()
        .filter(|p| !crate::jsnode::js_trim(p).is_empty())
        .map(|p| clip(p, 80))
        .collect();
    if !pending.is_empty() {
        parts.push(format!("You were waiting on: {}.", pending.join(", ")));
    }
    parts.push(
        "Continue from where you left off. Do NOT start over and do NOT redo work that is already finished. \
If you were part-way through writing or editing a file, read it first and verify its actual state \
before continuing. If the step you were waiting on cannot be completed, say so and move to the next one."
            .into(),
    );
    parts.join(" ")
}

/// Real activity ends the episode: the next stall starts from a full budget.
pub fn on_activity(_e: &HealthEpisode, now: f64) -> HealthEpisode {
    new_episode(now)
}

/// A probe was sent: count it and stamp the action time.
pub fn on_probe(e: &HealthEpisode, now: f64) -> HealthEpisode {
    HealthEpisode {
        probes: count(e.probes) + 1.0,
        recovers: count(e.recovers),
        started_at: e.started_at,
        last_action_at: now,
    }
}

/// A recovery was done: count it and stamp the action time.
pub fn on_recover(e: &HealthEpisode, now: f64) -> HealthEpisode {
    HealthEpisode {
        probes: count(e.probes),
        recovers: count(e.recovers) + 1.0,
        started_at: e.started_at,
        last_action_at: now,
    }
}

/// The watchdog's verdict for one tick, with the action gap applied.
pub fn health_verdict(i: &HealthInput, cfg: &HealthConfig) -> HealthVerdict {
    if !usable(i.now) || !usable(i.last_activity_at) {
        return HealthVerdict {
            action: HealthAction::Ok,
            silent_ms: 0.0,
            reason:
                "The activity clock is unreadable, so the harness is not acting on this session."
                    .into(),
        };
    }
    let silent_ms = (i.now - i.last_activity_at).max(0.0);
    let v = ladder(i, cfg, silent_ms);
    if matches!(v.action, HealthAction::Probe | HealthAction::Recover)
        && within_action_gap(&i.episode, i.now)
    {
        return HealthVerdict {
            action: HealthAction::Quiet,
            silent_ms,
            reason: format!(
                "The harness acted on this session less than {} ago, so it is waiting before acting again.",
                human_ms(HEALTH_ACTION_GAP_MS)
            ),
        };
    }
    v
}

/// One-line UI label for a verdict.
pub fn health_label(v: &HealthVerdict) -> String {
    let t = if usable(v.silent_ms) {
        human_ms(v.silent_ms)
    } else {
        "an unknown time".into()
    };
    match v.action {
        HealthAction::Ok => "Healthy".into(),
        HealthAction::Quiet => format!("Quiet for {t}"),
        HealthAction::Probe => format!("Asking for status after {t}"),
        HealthAction::Recover => format!("Recovering session after {t}"),
    }
}

fn ladder(i: &HealthInput, cfg: &HealthConfig, silent_ms: f64) -> HealthVerdict {
    let at = |action: HealthAction, reason: String| HealthVerdict {
        action,
        silent_ms,
        reason,
    };

    if i.dead {
        return recover_or_stop(
            &i.episode,
            cfg,
            &at,
            "The engine child for this session is gone",
        );
    }
    if !i.busy {
        return at(
            HealthAction::Ok,
            "No turn is in flight, so this session being quiet is expected.".into(),
        );
    }
    if silent_ms < threshold(cfg.quiet_ms) {
        return at(
            HealthAction::Ok,
            format!(
                "The turn is streaming, last output {} ago.",
                human_ms(silent_ms)
            ),
        );
    }

    let open = if i.open_calls.is_finite() {
        i.open_calls.floor().max(0.0)
    } else {
        1.0
    };
    if open > 0.0 {
        #[expect(clippy::float_cmp, reason = "exact compare is the TS === semantics")]
        let calls = if open == 1.0 {
            "1 tool call is".to_string()
        } else {
            format!("{open} tool calls are")
        };
        return at(
            HealthAction::Quiet,
            format!(
                "No output for {}, but {calls} still running, so the harness is only watching.",
                human_ms(silent_ms)
            ),
        );
    }

    if i.compacting {
        return at(
            HealthAction::Quiet,
            "The agent is compacting the conversation. The watchdog is waiting for compaction to finish.".into(),
        );
    }

    if silent_ms >= threshold(cfg.recover_ms) {
        let lead = format!(
            "No output for {} with no tool call running",
            human_ms(silent_ms)
        );
        return recover_or_stop(&i.episode, cfg, &at, &lead);
    }

    if silent_ms >= threshold(cfg.probe_ms) {
        let probes = count(i.episode.probes);
        if probes < count(cfg.max_probes) {
            return at(
                HealthAction::Probe,
                format!(
                    "No output for {} with no tool call running, so the harness is asking this session for a status update.",
                    human_ms(silent_ms)
                ),
            );
        }
        #[expect(clippy::float_cmp, reason = "exact compare is the TS === semantics")]
        let asked = if probes == 1.0 {
            "once".to_string()
        } else {
            format!("{probes} times")
        };
        return at(
            HealthAction::Quiet,
            format!(
                "No output for {} and the harness has already asked for status {asked}, so it is waiting rather than asking again.",
                human_ms(silent_ms)
            ),
        );
    }

    at(
        HealthAction::Quiet,
        format!(
            "No output for {} while a turn is in flight.",
            human_ms(silent_ms)
        ),
    )
}

/// The one place a `Recover` can be minted, so the retry budget cannot be bypassed.
fn recover_or_stop(
    e: &HealthEpisode,
    cfg: &HealthConfig,
    at: &dyn Fn(HealthAction, String) -> HealthVerdict,
    lead: &str,
) -> HealthVerdict {
    let recovers = count(e.recovers);
    if recovers < count(cfg.max_recovers) {
        return at(
            HealthAction::Recover,
            format!("{lead}, so the harness is canceling and respawning it in place."),
        );
    }
    #[expect(clippy::float_cmp, reason = "exact compare is the TS === semantics")]
    let tried = if recovers == 1.0 {
        "1 recovery attempt".to_string()
    } else {
        format!("{recovers} recovery attempts")
    };
    at(
        HealthAction::Quiet,
        format!(
            "{lead}, and the harness has stopped retrying after {tried}, so this session needs a manual restart."
        ),
    )
}

fn within_action_gap(e: &HealthEpisode, now: f64) -> bool {
    if count(e.probes) + count(e.recovers) == 0.0 {
        return false;
    }
    if !usable(e.last_action_at) {
        return true;
    }
    now - e.last_action_at < HEALTH_ACTION_GAP_MS
}

/// A timestamp or duration we are willing to do arithmetic on. NaN, infinity and negatives are not.
fn usable(n: f64) -> bool {
    n.is_finite() && n >= 0.0
}

/// An unusable threshold becomes unreachable rather than falling back to a default.
fn threshold(ms: f64) -> f64 {
    if usable(ms) { ms } else { f64::INFINITY }
}

/// Whole, non-negative counters and budgets. An unusable one is zero.
fn count(n: f64) -> f64 {
    if n.is_finite() && n > 0.0 {
        n.floor()
    } else {
        0.0
    }
}

fn human_ms(ms: f64) -> String {
    let total = (ms / 1000.0).round();
    if total < 60.0 {
        return format!("{total}s");
    }
    let m = (total / 60.0).floor();
    let s = total % 60.0;
    if s == 0.0 {
        format!("{m}m")
    } else {
        format!("{m}m {s}s")
    }
}
