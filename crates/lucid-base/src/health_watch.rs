//! Session health watchdog verdicts (port of desktop/health_watch.ts).
//!
//! Times, durations, counters and budgets are `f64` on purpose: the TS contract is defined on
//! non-finite input (NaN, infinities, negatives).

use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HealthAction {
    Ok,
    Quiet,
    Probe,
    Recover,
}

impl HealthAction {
    pub fn as_str(self) -> &'static str {
        match self {
            HealthAction::Ok => "ok",
            HealthAction::Quiet => "quiet",
            HealthAction::Probe => "probe",
            HealthAction::Recover => "recover",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HealthConfig {
    pub quiet_ms: f64,
    pub probe_ms: f64,
    pub recover_ms: f64,
    pub max_probes: f64,
    pub max_recovers: f64,
}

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
    pub probes: f64,
    pub recovers: f64,
    pub started_at: f64,
    pub last_action_at: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HealthInput {
    /// A prompt turn is in flight.
    pub busy: bool,
    /// The omp child is gone. Evidence, not a clock: outranks every threshold.
    pub dead: bool,
    pub last_activity_at: f64,
    pub now: f64,
    /// Tool calls awaiting a result. Non-zero caps the verdict at `Quiet`.
    pub open_calls: f64,
    pub compacting: bool,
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
    clock: Box<dyn Fn() -> f64>,
}

impl CompactionWatch {
    pub fn new(clock: impl Fn() -> f64 + 'static) -> Self {
        Self {
            depth: 0,
            since: 0.0,
            clock: Box::new(clock),
        }
    }

    pub fn active(&self) -> bool {
        self.depth > 0 && (self.clock)() - self.since < COMPACTION_CEILING_MS
    }

    /// Depth only; `since` is left as is, like the TS.
    pub fn reset(&mut self) {
        self.depth = 0;
    }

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

#[derive(Debug, Clone, PartialEq)]
pub struct HealthVerdict {
    pub action: HealthAction,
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

#[derive(Debug, Clone, PartialEq)]
pub struct RecoverMark {
    pub reason: String,
    pub at: f64,
    pub silent_ms: f64,
    pub pending: Vec<String>,
}

/// The one-shot handoff between the health watchdog and the run it interrupted: the watchdog sets it,
/// the interrupted request takes it once, a user Stop clears it.
#[derive(Debug, Default)]
pub struct RecoverMarker {
    mark: Option<RecoverMark>,
}

impl RecoverMarker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set(&mut self, mark: RecoverMark) {
        self.mark = Some(mark);
    }

    pub fn take(&mut self) -> Option<RecoverMark> {
        self.mark.take()
    }

    pub fn clear(&mut self) {
        self.mark = None;
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResumeInput {
    /// A harness RECOVERY ended the in-flight request.
    pub recovered: bool,
    /// The session id survived the recovery.
    pub session_alive: bool,
    pub resumes_so_far: f64,
    /// None means [`RESUME_MAX_PER_RUN`].
    pub max: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResumeVerdict {
    pub resume: bool,
    pub reason: String,
}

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

#[derive(Debug, Clone, PartialEq)]
pub struct ResumeNoteInput {
    /// The operator's original request for this run.
    pub request: String,
    /// What the model had produced before it went quiet.
    pub progress: String,
    /// Labels of the tool calls that were still open when it wedged.
    pub pending: Vec<String>,
    pub stalled_ms: f64,
    /// 1-based: which restart this is, and the ceiling.
    pub attempt: f64,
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

pub fn on_probe(e: &HealthEpisode, now: f64) -> HealthEpisode {
    HealthEpisode {
        probes: count(e.probes) + 1.0,
        recovers: count(e.recovers),
        started_at: e.started_at,
        last_action_at: now,
    }
}

pub fn on_recover(e: &HealthEpisode, now: f64) -> HealthEpisode {
    HealthEpisode {
        probes: count(e.probes),
        recovers: count(e.recovers) + 1.0,
        started_at: e.started_at,
        last_action_at: now,
    }
}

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
