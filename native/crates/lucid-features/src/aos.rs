// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/aos.ts` (P-AOS.1, ADR-0452; P-AOS.2, ADR-0453): LUCID's binding of AOS-1, the Agent
//! Orchestration Standard (github.com/tomtomsatnav/agent-orchestration-standard, MIT, Copyright (c) 2026
//! Tom Mitchell). One standing fleet goal with success criteria and a mandatory budget, kept moving by a
//! heartbeat whose age any observer turns into liveness.
//!
//! This is the pure half: the closed lifecycles, goal and task validation, the per-tick evaluation (beat,
//! observe, reap, verify, budget check, dispatch) and the liveness rule. No I/O, no clock. The engine
//! half is [`crate::fleet_goal`].
//!
//! A command check is run by the agent in a separate verification turn that may not modify files and must
//! answer in strict JSON; anything it does not answer with `"pass": true` fails. A human check is ticked
//! by a person. A failed check retries with the failure fed back, up to `max_attempts`.
//!
//! Where TS returns a new object, these functions change the goal in place and say whether they did.
//! Times are epoch milliseconds in `f64`, as JavaScript holds them.

use std::fmt;

use lucid_session::util::{
    collapse_ws, js_num, js_number, js_string, js_trim, len_utf16, slice_utf16, tail_utf16,
};
use serde::Serialize;
use serde::de::IgnoredAny;
use serde::ser::{SerializeMap, Serializer};
use serde_json::Value;

use crate::js::{number, parse_json, to_fixed};

/// The heartbeat interval in seconds (AOS-1's default is 60): an observer sees a frozen engine in 15 s.
pub const AOS_INTERVAL_S: u32 = 10;
/// A running lane with no ACP traffic for this long (ms) is stalled.
pub const AOS_STALL_AFTER_MS: f64 = 300_000.0;
/// Longest goal or task title.
pub const AOS_TITLE_MAX: usize = 200;
/// Longest criterion or check.
pub const AOS_CRITERION_MAX: usize = 300;
/// Most criteria of a goal.
pub const AOS_CRITERIA_MAX: usize = 20;
/// Largest spend cap, dollars.
pub const AOS_MAX_USD: f64 = 10_000.0;
/// Largest time cap, seconds.
pub const AOS_MAX_WALL_CLOCK_S: f64 = 2_592_000.0;
/// Most tasks of a goal.
pub const AOS_TASKS_MAX: usize = 50;
/// Attempts a new task gets.
pub const AOS_MAX_ATTEMPTS: u32 = 2;
/// Characters of a work turn's result that are kept (its end).
pub const AOS_RESULT_MAX: usize = 2000;
/// Longest task prompt.
const PROMPT_MAX: usize = 8000;
/// Longest output contract.
const CONTRACT_MAX: usize = 1000;
/// Most checks of a task.
const CHECKS_MAX: usize = 10;
/// Bytes a verdict search may read in all, so unmatched braces cannot make it quadratic.
const VERDICT_SCAN_BUDGET: usize = 4 << 20;

/// A `Copy` enum with its wire names, serialized as them.
macro_rules! wire_enum {
    ($(#[$meta:meta])* $name:ident { $($(#[$vmeta:meta])* $variant:ident => $wire:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        #[non_exhaustive]
        pub enum $name {
            $($(#[$vmeta])* $variant),+
        }

        impl $name {
            /// The wire name.
            pub fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $wire),+
                }
            }

            /// The value of a wire name.
            pub fn parse(s: &str) -> Option<Self> {
                match s {
                    $($wire => Some(Self::$variant),)+
                    _ => None,
                }
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(self.as_str())
            }
        }
    };
}

wire_enum! {
    /// Goal lifecycle. A goal is created active; achieved and cancelled are terminal.
    AosGoalStatus {
        /// Being worked on.
        Active => "active",
        /// Over budget; starts no new work.
        Blocked => "blocked",
        /// Every criterion met.
        Achieved => "achieved",
        /// Cancelled by a person.
        Cancelled => "cancelled",
    }
}

wire_enum! {
    /// Heartbeat status. Terminal goals stop it; a person pauses it.
    AosHeartbeatStatus {
        /// Evaluating.
        Running => "running",
        /// Beating, evaluating nothing.
        Paused => "paused",
        /// The goal is over.
        Stopped => "stopped",
    }
}

wire_enum! {
    /// Derived by an observer from the heartbeat's age, never stored.
    AosLiveness {
        /// Under 1.5 intervals.
        Alive => "alive",
        /// Under 3 intervals.
        Late => "late",
        /// Older, or no evidence at all.
        Dead => "dead",
    }
}

wire_enum! {
    /// Agent lifecycle, mapped from a lane.
    AosAgentStatus {
        /// Between turns.
        Idle => "idle",
        /// Mid turn.
        Running => "running",
        /// The lane failed.
        Errored => "errored",
        /// Mid turn and silent.
        Stalled => "stalled",
    }
}

wire_enum! {
    /// What a person may do to the goal.
    AosControl {
        /// Hold the heartbeat.
        Pause => "pause",
        /// Release it.
        Resume => "resume",
        /// End the goal.
        Cancel => "cancel",
        /// Clear a finished goal away.
        Dismiss => "dismiss",
    }
}

wire_enum! {
    /// Task lifecycle. `Running` covers both the work turn and the verification turn.
    AosTaskStatus {
        /// Waiting for dependencies.
        Pending => "pending",
        /// Waiting for an idle agent.
        Ready => "ready",
        /// A turn is in flight.
        Running => "running",
        /// Waiting for a person.
        NeedsReview => "needs_review",
        /// Passed.
        Done => "done",
        /// Out of attempts.
        Failed => "failed",
        /// Cancelled.
        Cancelled => "cancelled",
    }
}

impl AosTaskStatus {
    /// Done, failed or cancelled.
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Done | Self::Failed | Self::Cancelled)
    }
}

wire_enum! {
    /// Who verifies a check.
    AosCheckKind {
        /// A person ticks it.
        Human => "human",
        /// The agent runs it; exit code 0 passes.
        Command => "command",
    }
}

wire_enum! {
    /// Which turn of a task is running.
    AosTurn {
        /// The work.
        Work => "work",
        /// The verification of its command checks.
        Verify => "verify",
    }
}

/// Whether the goal is over.
pub fn is_terminal_goal(status: AosGoalStatus) -> bool {
    matches!(status, AosGoalStatus::Achieved | AosGoalStatus::Cancelled)
}

/// A person's tick on a criterion or a check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "yes or no")]
pub enum AosMark {
    /// Met, or passed.
    Yes,
    /// Not met, or rejected.
    No,
}

impl From<bool> for AosMark {
    fn from(yes: bool) -> Self {
        if yes { Self::Yes } else { Self::No }
    }
}

/// One acceptance check. `Debug` prints no command text or detail.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct AosCheck {
    /// `k1`, `k2`, ...
    pub id: String,
    /// Who verifies it.
    pub kind: AosCheckKind,
    /// The command or the question.
    pub text: String,
    /// The outcome, once there is one.
    pub passed: Option<bool>,
    /// What was said about it.
    pub detail: Option<String>,
}

impl fmt::Debug for AosCheck {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AosCheck")
            .field("id", &self.id)
            .field("kind", &self.kind)
            .field("text_len", &self.text.len())
            .field("passed", &self.passed)
            .finish_non_exhaustive()
    }
}

/// A unit of work assigned to one agent. `Debug` prints no prompt, contract, result or failure text.
#[derive(Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AosTask {
    /// `t-1`, `t-2`, ...
    pub id: String,
    /// Its title.
    pub title: String,
    /// What the agent is asked to do.
    pub prompt: String,
    /// What the agent must deliver.
    pub output_contract: String,
    /// The checks it must pass.
    pub acceptance: Vec<AosCheck>,
    /// The lane it runs on.
    pub assignee: String,
    /// Tasks that must be done first.
    pub depends_on: Vec<String>,
    /// Where it is.
    pub status: AosTaskStatus,
    /// Attempts started.
    pub attempts: u32,
    /// Attempts allowed.
    pub max_attempts: u32,
    /// The turn in flight.
    pub turn: Option<AosTurn>,
    /// The end of the last work turn's reply.
    pub result: Option<String>,
    /// Why the last attempt failed; fed into the next one.
    pub last_failure: Option<String>,
    /// When it was added.
    #[serde(serialize_with = "number")]
    pub created_at: f64,
    /// When it last changed.
    #[serde(serialize_with = "number")]
    pub updated_at: f64,
}

impl fmt::Debug for AosTask {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AosTask")
            .field("id", &self.id)
            .field("assignee", &self.assignee)
            .field("depends_on", &self.depends_on)
            .field("status", &self.status)
            .field("attempts", &self.attempts)
            .field("turn", &self.turn)
            .field("acceptance", &self.acceptance)
            .finish_non_exhaustive()
    }
}

/// One prompt the heartbeat sends to an agent. `Debug` prints the prompt's length.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AosDispatch {
    /// The task it belongs to.
    pub task_id: String,
    /// The lane it goes to.
    pub lane_id: String,
    /// Work or verification.
    pub turn: AosTurn,
    /// The prompt.
    pub text: String,
}

impl fmt::Debug for AosDispatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AosDispatch")
            .field("task_id", &self.task_id)
            .field("lane_id", &self.lane_id)
            .field("turn", &self.turn)
            .field("text_len", &self.text.len())
            .finish()
    }
}

/// How a dispatched turn ended: the reply, or why there is none.
pub type AosTurnOutcome = Result<String, String>;

/// One success criterion. `Debug` prints the text's length.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct AosCriterion {
    /// `c1`, `c2`, ...
    pub id: String,
    /// The criterion.
    pub text: String,
    /// A person said it is met.
    pub met: bool,
}

impl fmt::Debug for AosCriterion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AosCriterion")
            .field("id", &self.id)
            .field("text_len", &self.text.len())
            .field("met", &self.met)
            .finish()
    }
}

/// Both caps are required and positive.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AosBudget {
    /// Spend cap, dollars.
    #[serde(serialize_with = "number")]
    pub max_usd: f64,
    /// Time cap, seconds.
    #[serde(serialize_with = "number")]
    pub max_wall_clock_s: f64,
}

/// A lane's spend while the goal is open.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct AosLaneSpend {
    /// The lane's last reported cumulative session cost.
    #[serde(serialize_with = "number")]
    pub last: f64,
    /// What the goal has been charged for it.
    #[serde(serialize_with = "number")]
    pub total: f64,
}

/// Spend by lane, in first-seen order; serializes as the TS object.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SpendLedger(Vec<(String, AosLaneSpend)>);

impl SpendLedger {
    /// The spend of `lane`.
    pub fn get(&self, lane: &str) -> Option<AosLaneSpend> {
        self.0.iter().find(|(k, _)| k == lane).map(|&(_, v)| v)
    }

    /// Records `lane`'s last cost and its charged total.
    pub fn set(&mut self, lane: &str, last: f64, total: f64) {
        let entry = AosLaneSpend { last, total };
        match self.0.iter_mut().find(|(k, _)| k == lane) {
            Some(slot) => slot.1 = entry,
            None => self.0.push((lane.to_owned(), entry)),
        }
    }

    /// Everything charged.
    pub fn total(&self) -> f64 {
        self.0.iter().fold(0.0, |sum, (_, v)| sum + v.total)
    }
}

impl Serialize for SpendLedger {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        for (lane, spend) in &self.0 {
            map.serialize_entry(lane, spend)?;
        }
        map.end()
    }
}

/// The standing goal. Serializes to the file and wire shape; [`parse_goal`] is the way back. `Debug`
/// prints no title or blocked reason.
#[derive(Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AosGoal {
    /// Its id.
    pub id: String,
    /// Its title.
    pub title: String,
    /// Where it is.
    pub status: AosGoalStatus,
    /// The success criteria.
    pub criteria: Vec<AosCriterion>,
    /// The caps.
    pub budget: AosBudget,
    /// Why it is blocked.
    pub blocked_reason: Option<String>,
    /// Spend by lane.
    pub spend: SpendLedger,
    /// Tasks in creation order.
    pub tasks: Vec<AosTask>,
    /// When it was set.
    #[serde(serialize_with = "number")]
    pub created_at: f64,
    /// When it last changed.
    #[serde(serialize_with = "number")]
    pub updated_at: f64,
}

impl fmt::Debug for AosGoal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AosGoal")
            .field("id", &self.id)
            .field("status", &self.status)
            .field("criteria", &self.criteria)
            .field("budget", &self.budget)
            .field("spend", &self.spend)
            .field("tasks", &self.tasks)
            .finish_non_exhaustive()
    }
}

/// The engine's pulse.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AosHeartbeat {
    /// Beats so far.
    pub seq: u64,
    /// When the last one was.
    #[serde(serialize_with = "number")]
    pub ts: f64,
    /// Seconds between beats.
    #[serde(serialize_with = "number")]
    pub interval_s: f64,
    /// What it is doing.
    pub status: AosHeartbeatStatus,
    /// How long the last tick took, ms.
    #[serde(serialize_with = "number")]
    pub last_tick_ms: f64,
    /// Failed ticks in a row.
    pub consecutive_errors: u64,
}

/// One lane as an agent.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AosAgent {
    /// The lane.
    pub lane_id: String,
    /// Its name.
    pub name: String,
    /// Where it is.
    pub status: AosAgentStatus,
    /// Its last ACP traffic.
    #[serde(serialize_with = "number")]
    pub last_event_at: f64,
}

/// What an observer reads.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AosSnapshot {
    /// The goal, when there is one.
    pub goal: Option<AosGoal>,
    /// The heartbeat.
    pub heartbeat: AosHeartbeat,
    /// The lanes.
    pub agents: Vec<AosAgent>,
    /// Dollars charged to the goal.
    #[serde(serialize_with = "number")]
    pub spent_usd: f64,
    /// Seconds the goal has run.
    #[serde(serialize_with = "number")]
    pub elapsed_s: f64,
}

/// What the heartbeat observes of one lane.
#[derive(Debug, Clone, PartialEq)]
pub struct AosLaneInput {
    /// Lane id.
    pub id: String,
    /// Lane name.
    pub name: String,
    /// Fleet status, `error` and `stopped` among them.
    pub status: String,
    /// Mid turn.
    pub busy: bool,
    /// Last ACP traffic.
    pub last_activity_at: f64,
    /// Cumulative session cost; 0 before any report.
    pub cost: f64,
}

/// Alive under 1.5 intervals, late under 3, dead from there. A beat from the future or never stamped is
/// no evidence of life.
pub fn aos_liveness(age_ms: f64, interval_s: f64) -> AosLiveness {
    if !age_ms.is_finite() || age_ms < 0.0 || interval_s.is_nan() || interval_s <= 0.0 {
        return AosLiveness::Dead;
    }
    let interval = interval_s * 1000.0;
    if age_ms < 1.5 * interval {
        AosLiveness::Alive
    } else if age_ms < 3.0 * interval {
        AosLiveness::Late
    } else {
        AosLiveness::Dead
    }
}

/// One lane as an agent: mid turn and silent for [`AOS_STALL_AFTER_MS`] is stalled.
pub fn agent_status(lane: &AosLaneInput, now: f64) -> AosAgentStatus {
    if lane.status == "error" {
        AosAgentStatus::Errored
    } else if !lane.busy {
        AosAgentStatus::Idle
    } else if now - lane.last_activity_at >= AOS_STALL_AFTER_MS {
        AosAgentStatus::Stalled
    } else {
        AosAgentStatus::Running
    }
}

/// A validated goal request. `Debug` prints no title or criterion.
#[derive(Clone, PartialEq)]
pub struct AosGoalInput {
    /// Title.
    pub title: String,
    /// Criteria.
    pub criteria: Vec<String>,
    /// Caps.
    pub budget: AosBudget,
}

impl fmt::Debug for AosGoalInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AosGoalInput")
            .field("criteria", &self.criteria.len())
            .field("budget", &self.budget)
            .finish_non_exhaustive()
    }
}

/// `v.replace(/\s+/g, " ").trim()`, "" for anything but a string.
fn one_line(v: &Value) -> String {
    js_trim(&collapse_ws(v.as_str().unwrap_or_default())).to_owned()
}

/// Validates a goal request from the UI.
///
/// # Errors
/// What is wrong, naming the field.
pub fn validate_goal_input(raw: &Value) -> Result<AosGoalInput, String> {
    let title = one_line(&raw["title"]);
    if title.is_empty() {
        return Err("The goal needs a title.".to_owned());
    }
    if len_utf16(&title) > AOS_TITLE_MAX {
        return Err(format!("Keep the title under {AOS_TITLE_MAX} characters."));
    }
    let criteria: Vec<String> = raw["criteria"]
        .as_array()
        .into_iter()
        .flatten()
        .map(one_line)
        .filter(|c| !c.is_empty())
        .collect();
    if criteria.is_empty() {
        return Err(
            "Add at least one success criterion: how will you know the goal is met?".to_owned(),
        );
    }
    if criteria.len() > AOS_CRITERIA_MAX {
        return Err(format!("At most {AOS_CRITERIA_MAX} criteria."));
    }
    if criteria.iter().any(|c| len_utf16(c) > AOS_CRITERION_MAX) {
        return Err(format!(
            "Keep each criterion under {AOS_CRITERION_MAX} characters."
        ));
    }
    let num = |k: &str| raw.get(k).map_or(f64::NAN, js_number);
    let max_usd = num("maxUsd");
    if !(max_usd > 0.0 && max_usd <= AOS_MAX_USD) {
        return Err("The budget needs a spend cap between $0 and $10,000 (AOS-1: a goal without a budget is invalid).".to_owned());
    }
    let max_wall_clock_s = (num("maxHours") * 3600.0).round();
    if !(max_wall_clock_s > 0.0 && max_wall_clock_s <= AOS_MAX_WALL_CLOCK_S) {
        return Err("The budget needs a time cap: more than 0 hours and at most 30 days (AOS-1: a goal without a budget is invalid).".to_owned());
    }
    Ok(AosGoalInput {
        title,
        criteria,
        budget: AosBudget {
            max_usd,
            max_wall_clock_s,
        },
    })
}

/// A new active goal. Every live lane's session cost so far is its baseline: only later spend is charged.
pub fn new_goal(input: AosGoalInput, id: String, lanes: &[AosLaneInput], now: f64) -> AosGoal {
    let mut spend = SpendLedger::default();
    for l in lanes {
        spend.set(&l.id, l.cost.max(0.0), 0.0);
    }
    AosGoal {
        id,
        title: input.title,
        status: AosGoalStatus::Active,
        criteria: input
            .criteria
            .into_iter()
            .enumerate()
            .map(|(i, text)| AosCriterion {
                id: format!("c{}", i + 1),
                text,
                met: false,
            })
            .collect(),
        budget: input.budget,
        blocked_reason: None,
        spend,
        tasks: Vec::new(),
        created_at: now,
        updated_at: now,
    }
}

/// Everything the goal has been charged.
pub fn spent_usd(goal: &AosGoal) -> f64 {
    goal.spend.total()
}

/// Folds the lanes' cumulative costs into the ledger; true when it changed. A lane whose cost dropped
/// started a new session, so its whole new amount is new spend.
pub fn charge_lanes(goal: &mut AosGoal, lanes: &[AosLaneInput]) -> bool {
    // Every lane is compared with the ledger as it was before this poll, as in TS.
    let mut next: Option<SpendLedger> = None;
    for l in lanes {
        let cost = if l.cost.is_finite() {
            l.cost.max(0.0)
        } else {
            0.0
        };
        let prev = goal.spend.get(&l.id);
        let (delta, total) = match prev {
            Some(p) if p.last.total_cmp(&cost).is_eq() => continue,
            Some(p) => (if cost >= p.last { cost - p.last } else { cost }, p.total),
            // First seen after the goal started: its whole cost is goal spend.
            None => (cost, 0.0),
        };
        next.get_or_insert_with(|| goal.spend.clone())
            .set(&l.id, cost, total + delta);
    }
    let changed = next.is_some();
    if let Some(spend) = next {
        goal.spend = spend;
    }
    changed
}

/// The budget line the goal crossed.
pub fn budget_exceeded(goal: &AosGoal, now: f64) -> Option<String> {
    let spent = spent_usd(goal);
    if spent >= goal.budget.max_usd {
        return Some(format!(
            "spend cap reached: ${} of ${}",
            to_fixed(spent, 2),
            to_fixed(goal.budget.max_usd, 2)
        ));
    }
    let elapsed = (now - goal.created_at).max(0.0) / 1000.0;
    (elapsed >= goal.budget.max_wall_clock_s).then(|| {
        format!(
            "time cap reached: {} of {}",
            human_seconds(elapsed),
            human_seconds(goal.budget.max_wall_clock_s)
        )
    })
}

/// "45 s", "12 m", "3 h 5 m", "2 d 4 h".
pub fn human_seconds(s: f64) -> String {
    let t = s.floor().max(0.0);
    let parts = |big: f64, big_unit: &str, small_s: f64, small_unit: &str| {
        let whole = (t / big).floor();
        let rest = ((t % big) / small_s).floor();
        if rest > 0.0 {
            format!("{} {big_unit} {} {small_unit}", js_num(whole), js_num(rest))
        } else {
            format!("{} {big_unit}", js_num(whole))
        }
    };
    if t < 60.0 {
        format!("{} s", js_num(t))
    } else if t < 3600.0 {
        format!("{} m", js_num((t / 60.0).floor()))
    } else if t < 86_400.0 {
        parts(3600.0, "h", 60.0, "m")
    } else {
        parts(86_400.0, "d", 3600.0, "h")
    }
}

/// What one heartbeat tick did.
#[derive(Debug, Clone, PartialEq)]
pub struct AosTick {
    /// The new beat.
    pub heartbeat: AosHeartbeat,
    /// The lanes as agents.
    pub agents: Vec<AosAgent>,
    /// The goal changed.
    pub changed: bool,
    /// Turns to start.
    pub dispatch: Vec<AosDispatch>,
}

/// One heartbeat tick: beat, observe, reap, verify, budget check, dispatch. A paused heartbeat still
/// beats but evaluates nothing; a terminal goal stops the evaluation while the beat goes on, so a finished
/// goal never reads as a dead engine.
pub fn tick(
    goal: Option<&mut AosGoal>,
    hb: &AosHeartbeat,
    lanes: &[AosLaneInput],
    now: f64,
) -> AosTick {
    let agents = lanes
        .iter()
        .map(|l| AosAgent {
            lane_id: l.id.clone(),
            name: l.name.clone(),
            status: agent_status(l, now),
            last_event_at: l.last_activity_at,
        })
        .collect();
    let mut out = AosTick {
        heartbeat: AosHeartbeat {
            seq: hb.seq + 1,
            ts: now,
            status: AosHeartbeatStatus::Running,
            ..*hb
        },
        agents,
        changed: false,
        dispatch: Vec::new(),
    };
    let paused = hb.status == AosHeartbeatStatus::Paused;
    let Some(goal) = goal else {
        if paused {
            out.heartbeat.status = AosHeartbeatStatus::Paused;
        }
        return out;
    };
    if is_terminal_goal(goal.status) {
        out.heartbeat.status = AosHeartbeatStatus::Stopped;
        return out;
    }
    if paused {
        out.heartbeat.status = AosHeartbeatStatus::Paused;
        return out;
    }
    out.changed = charge_lanes(goal, lanes);
    if !goal.criteria.is_empty() && goal.criteria.iter().all(|c| c.met) {
        goal.status = AosGoalStatus::Achieved;
        goal.blocked_reason = None;
        goal.updated_at = now;
        out.heartbeat.status = AosHeartbeatStatus::Stopped;
        out.changed = true;
        return out;
    }
    let reason = budget_exceeded(goal, now);
    let blocked = goal.status == AosGoalStatus::Blocked;
    if reason.is_some() && (!blocked || goal.blocked_reason != reason) {
        goal.status = AosGoalStatus::Blocked;
        goal.blocked_reason = reason;
        goal.updated_at = now;
        out.changed = true;
    } else if reason.is_none() && blocked {
        goal.status = AosGoalStatus::Active;
        goal.blocked_reason = None;
        goal.updated_at = now;
        out.changed = true;
    }
    // A blocked goal starts no new work.
    if goal.status == AosGoalStatus::Active {
        let (changed, dispatch) = plan_tasks(goal, lanes, now);
        out.changed |= changed;
        out.dispatch = dispatch;
    }
    out
}

fn no_goal() -> String {
    "There is no fleet goal.".to_owned()
}

fn already(status: AosGoalStatus) -> String {
    format!("The goal is already {}.", status.as_str())
}

/// A person's control of the goal and the heartbeat; true when the goal changed (`dismiss` removes it).
///
/// # Errors
/// Why it was refused; nothing changes then.
pub fn control(
    goal: &mut Option<AosGoal>,
    hb: &mut AosHeartbeat,
    action: AosControl,
    now: f64,
) -> Result<bool, String> {
    let Some(open) = goal else {
        return Err(no_goal());
    };
    let terminal = is_terminal_goal(open.status);
    if action == AosControl::Dismiss {
        if !terminal {
            return Err("Cancel the goal before dismissing it.".to_owned());
        }
        *goal = None;
        hb.status = AosHeartbeatStatus::Running;
        return Ok(true);
    }
    if terminal {
        return Err(already(open.status));
    }
    Ok(match action {
        AosControl::Pause => {
            hb.status = AosHeartbeatStatus::Paused;
            false
        }
        AosControl::Resume => {
            hb.status = AosHeartbeatStatus::Running;
            false
        }
        AosControl::Cancel | AosControl::Dismiss => {
            open.status = AosGoalStatus::Cancelled;
            open.blocked_reason = None;
            // Its open tasks end with it: nothing may dispatch under a cancelled goal.
            for t in open.tasks.iter_mut().filter(|t| !t.status.is_terminal()) {
                t.status = AosTaskStatus::Cancelled;
                t.turn = None;
                t.last_failure = Some("the goal was canceled".to_owned());
                t.updated_at = now;
            }
            open.updated_at = now;
            hb.status = AosHeartbeatStatus::Stopped;
            true
        }
    })
}

/// A person verifies one criterion; true when the goal changed.
///
/// # Errors
/// No open goal, or no such criterion.
pub fn set_criterion(
    goal: Option<&mut AosGoal>,
    id: &str,
    met: AosMark,
    now: f64,
) -> Result<bool, String> {
    let goal = goal.ok_or_else(no_goal)?;
    if is_terminal_goal(goal.status) {
        return Err(already(goal.status));
    }
    let met = met == AosMark::Yes;
    let c = goal.criteria.iter().find(|c| c.id == id);
    if c.ok_or("No such criterion.")?.met == met {
        return Ok(false);
    }
    for c in goal.criteria.iter_mut().filter(|c| c.id == id) {
        c.met = met;
    }
    goal.updated_at = now;
    Ok(true)
}

/// A persisted check, or `None` when its id, kind or text is not one.
fn parse_check(c: &Value) -> Option<AosCheck> {
    Some(AosCheck {
        id: c["id"].as_str()?.to_owned(),
        kind: c["kind"].as_str().and_then(AosCheckKind::parse)?,
        text: c["text"].as_str()?.to_owned(),
        passed: c["passed"].as_bool(),
        detail: c["detail"].as_str().map(str::to_owned),
    })
}

/// A persisted task, or `None` when it is not one. Unreadable attempt counts allow no further retry.
fn parse_task(t: &Value) -> Option<AosTask> {
    let s = |k: &str| t[k].as_str().map(str::to_owned);
    let count = |k: &str, unreadable: u32| {
        t[k].as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or(unreadable)
    };
    Some(AosTask {
        id: s("id")?,
        title: s("title")?,
        prompt: s("prompt")?,
        output_contract: s("outputContract")?,
        assignee: s("assignee")?,
        status: t["status"].as_str().and_then(AosTaskStatus::parse)?,
        acceptance: t["acceptance"]
            .as_array()?
            .iter()
            .map(parse_check)
            .collect::<Option<_>>()?,
        depends_on: t["dependsOn"]
            .as_array()?
            .iter()
            .map(|d| d.as_str().map_or_else(|| d.to_string(), str::to_owned))
            .collect(),
        attempts: count("attempts", u32::MAX),
        max_attempts: count("maxAttempts", 0),
        turn: t["turn"].as_str().and_then(AosTurn::parse),
        result: s("result"),
        last_failure: s("lastFailure"),
        created_at: t["createdAt"].as_f64().unwrap_or(0.0),
        updated_at: t["updatedAt"].as_f64().unwrap_or(0.0),
    })
}

fn parse_criterion(c: &Value) -> Option<AosCriterion> {
    Some(AosCriterion {
        id: c["id"].as_str()?.to_owned(),
        text: c["text"].as_str()?.to_owned(),
        met: c["met"].as_bool()?,
    })
}

/// Reads a persisted goal. Anything malformed is `None` (the orbit offers a new goal); a task that is not
/// one is left out.
pub fn parse_goal(text: &str) -> Option<AosGoal> {
    let g = parse_json(text)?;
    let cap = |k: &str| g["budget"][k].as_f64().filter(|&n| n > 0.0);
    let mut spend = SpendLedger::default();
    for (lane, v) in g["spend"].as_object().into_iter().flatten() {
        if let (Some(last), Some(total)) = (v["last"].as_f64(), v["total"].as_f64()) {
            spend.set(lane, last, total);
        }
    }
    Some(AosGoal {
        id: g["id"].as_str()?.to_owned(),
        title: g["title"].as_str()?.to_owned(),
        status: g["status"].as_str().and_then(AosGoalStatus::parse)?,
        criteria: g["criteria"]
            .as_array()?
            .iter()
            .map(parse_criterion)
            .collect::<Option<_>>()?,
        budget: AosBudget {
            max_usd: cap("maxUsd")?,
            max_wall_clock_s: cap("maxWallClockS")?,
        },
        blocked_reason: g["blockedReason"].as_str().map(str::to_owned),
        spend,
        tasks: g["tasks"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(parse_task)
            .collect(),
        created_at: g["createdAt"].as_f64()?,
        updated_at: g["updatedAt"].as_f64()?,
    })
}

/// The orbit's one-line goal summary pieces.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct GoalProgress {
    /// Criteria met.
    pub met: usize,
    /// Criteria in all.
    pub total: usize,
    /// Percent met, rounded.
    #[serde(serialize_with = "number")]
    pub pct: f64,
    /// "$1.00 of $10.00".
    pub spend: String,
    /// "1 m of 1 h".
    pub time: String,
}

/// The summary pieces of a snapshot; empty without a goal.
pub fn goal_progress(s: &AosSnapshot) -> GoalProgress {
    let Some(g) = &s.goal else {
        return GoalProgress::default();
    };
    let met = g.criteria.iter().filter(|c| c.met).count();
    let total = g.criteria.len();
    let count = |n: usize| f64::from(u32::try_from(n).unwrap_or(u32::MAX));
    GoalProgress {
        met,
        total,
        pct: if total == 0 {
            0.0
        } else {
            (count(met) / count(total) * 100.0).round()
        },
        spend: format!(
            "${} of ${}",
            to_fixed(s.spent_usd, 2),
            to_fixed(g.budget.max_usd, 2)
        ),
        time: format!(
            "{} of {}",
            human_seconds(s.elapsed_s),
            human_seconds(g.budget.max_wall_clock_s)
        ),
    }
}

/// One check of a task request. `Debug` prints no command text.
#[derive(Clone, PartialEq, Eq)]
pub struct AosCheckInput {
    /// Command or human.
    pub kind: AosCheckKind,
    /// The command or the question.
    pub text: String,
}

impl fmt::Debug for AosCheckInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AosCheckInput")
            .field("kind", &self.kind)
            .field("text_len", &self.text.len())
            .finish()
    }
}

/// A validated task request. `Debug` prints no prompt, contract or command.
#[derive(Clone, PartialEq, Eq)]
pub struct AosTaskInput {
    /// Title.
    pub title: String,
    /// What to do.
    pub prompt: String,
    /// What to deliver.
    pub output_contract: String,
    /// Checks.
    pub checks: Vec<AosCheckInput>,
    /// The lane that runs it.
    pub assignee: String,
    /// Tasks it waits for.
    pub depends_on: Vec<String>,
}

impl fmt::Debug for AosTaskInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AosTaskInput")
            .field("assignee", &self.assignee)
            .field("depends_on", &self.depends_on)
            .field("checks", &self.checks.len())
            .finish_non_exhaustive()
    }
}

/// The checks of a request: a line starting `$ ` is a command, any other one a person ticks.
fn check_lines(v: &Value) -> Vec<AosCheckInput> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(js_trim)
        .filter(|l| !l.is_empty())
        .map(|l| match l.strip_prefix("$ ") {
            Some(cmd) => AosCheckInput {
                kind: AosCheckKind::Command,
                text: js_trim(cmd).to_owned(),
            },
            None => AosCheckInput {
                kind: AosCheckKind::Human,
                text: collapse_ws(l),
            },
        })
        .collect()
}

/// Validates a task request: an output contract and at least one acceptance check are required, and
/// dependencies may only name tasks that exist, so the graph is acyclic by construction.
///
/// # Errors
/// What is wrong with it.
pub fn validate_task_input(
    raw: &Value,
    goal: Option<&AosGoal>,
    lane_ids: &[&str],
) -> Result<AosTaskInput, String> {
    let goal = goal
        .filter(|g| !is_terminal_goal(g.status))
        .ok_or("Set a fleet goal first: tasks belong to the open goal.")?;
    if goal.tasks.len() >= AOS_TASKS_MAX {
        return Err(format!("At most {AOS_TASKS_MAX} tasks per goal."));
    }
    let title = one_line(&raw["title"]);
    if title.is_empty() || len_utf16(&title) > AOS_TITLE_MAX {
        return Err("The task needs a short title.".to_owned());
    }
    let prompt = js_trim(raw["prompt"].as_str().unwrap_or_default());
    if prompt.is_empty() || len_utf16(prompt) > PROMPT_MAX {
        return Err("Tell the agent what to do (up to 8,000 characters).".to_owned());
    }
    let output_contract = one_line(&raw["outputContract"]);
    if output_contract.is_empty() || len_utf16(&output_contract) > CONTRACT_MAX {
        return Err(
            "Say what the agent must deliver (AOS-1: every task has an output contract)."
                .to_owned(),
        );
    }
    let checks = check_lines(&raw["checks"]);
    if checks.is_empty() || checks.iter().any(|c| c.text.is_empty()) {
        return Err("Add at least one acceptance check (AOS-1). Start a line with \"$ \" for a command the agent runs.".to_owned());
    }
    if checks.len() > CHECKS_MAX
        || checks
            .iter()
            .any(|c| len_utf16(&c.text) > AOS_CRITERION_MAX)
    {
        return Err(format!(
            "At most {CHECKS_MAX} checks, each under {AOS_CRITERION_MAX} characters."
        ));
    }
    let assignee = raw["assignee"].as_str().unwrap_or_default();
    if !lane_ids.contains(&assignee) {
        return Err("Pick the agent that runs this task.".to_owned());
    }
    let mut depends_on: Vec<String> = Vec::new();
    for d in raw["dependsOn"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if !goal.tasks.iter().any(|t| t.id == d) {
            return Err("A dependency names a task that does not exist.".to_owned());
        }
        if !depends_on.iter().any(|o| o == d) {
            depends_on.push(d.to_owned());
        }
    }
    Ok(AosTaskInput {
        title,
        prompt: prompt.to_owned(),
        output_contract,
        checks,
        assignee: assignee.to_owned(),
        depends_on,
    })
}

/// Appends a task, pending; the next tick promotes it once its dependencies are done.
pub fn add_task(goal: &mut AosGoal, input: AosTaskInput, now: f64) {
    // TS `Number(t.id.slice(2)) || 0` over the ids.
    let last = goal.tasks.iter().fold(0.0, |max: f64, t| {
        let tail: String = t.id.chars().skip(2).collect();
        let n = js_number(&Value::String(tail));
        max.max(if n.is_nan() { 0.0 } else { n })
    });
    goal.tasks.push(AosTask {
        id: format!("t-{}", js_num(last + 1.0)),
        title: input.title,
        prompt: input.prompt,
        output_contract: input.output_contract,
        acceptance: input
            .checks
            .into_iter()
            .enumerate()
            .map(|(i, c)| AosCheck {
                id: format!("k{}", i + 1),
                kind: c.kind,
                text: c.text,
                passed: None,
                detail: None,
            })
            .collect(),
        assignee: input.assignee,
        depends_on: input.depends_on,
        status: AosTaskStatus::Pending,
        attempts: 0,
        max_attempts: AOS_MAX_ATTEMPTS,
        turn: None,
        result: None,
        last_failure: None,
        created_at: now,
        updated_at: now,
    });
    goal.updated_at = now;
}

/// Puts `task` in place of every task with its id.
fn put(goal: &mut AosGoal, task: &AosTask) {
    goal.updated_at = task.updated_at;
    for t in goal.tasks.iter_mut().filter(|t| t.id == task.id) {
        t.clone_from(task);
    }
}

fn task_of<'a>(goal: &'a AosGoal, id: &str) -> Option<&'a AosTask> {
    goal.tasks.iter().find(|t| t.id == id)
}

/// The work prompt an agent receives. A person wrote the task; this only frames it.
pub fn work_prompt(goal: &AosGoal, task: &AosTask) -> String {
    let checks: Vec<String> = task
        .acceptance
        .iter()
        .map(|c| match c.kind {
            AosCheckKind::Command => format!(
                "- `{}` must exit 0 (run in a separate verification turn)",
                c.text
            ),
            _ => format!("- {} (a person checks this)", c.text),
        })
        .collect();
    let retry = task.last_failure.as_ref().map_or_else(String::new, |why| {
        format!("\n\nThe previous attempt did not pass: {why}\nFix that first.")
    });
    format!(
        "[Fleet goal \"{}\", task {}: {}]\n\n{}\n\nDeliver: {}\nAcceptance checks:\n{}{retry}\n\nWhen you are done, reply with a one-paragraph result.",
        goal.title,
        task.id,
        task.title,
        task.prompt,
        task.output_contract,
        checks.join("\n")
    )
}

/// The verification prompt: run each command exactly, change nothing, answer in strict JSON.
pub fn verify_prompt(task: &AosTask) -> String {
    let commands: Vec<String> = task
        .acceptance
        .iter()
        .filter(|c| c.kind == AosCheckKind::Command)
        .map(|c| format!("{}: `{}`", c.id, c.text))
        .collect();
    format!(
        "[Task {} verification] You are verifying, not working. Run each command below EXACTLY as written in this folder. Do not modify any file and do not try to fix anything. Then reply with ONLY one line of strict JSON: {{\"checks\":[{{\"id\":\"k1\",\"pass\":true,\"detail\":\"exit code and a short reason\"}}]}} with one entry per command; \"pass\" is true only when the command exited 0.\n\n{}",
        task.id,
        commands.join("\n")
    )
}

/// The `checks` array of the first balanced JSON object in `text` that has one. `None` also when an
/// object before it is JSON that cannot be held here.
fn checks_array(text: &str) -> Option<Vec<Value>> {
    let mut budget = VERDICT_SCAN_BUDGET;
    for (i, _) in text.match_indices('{') {
        let (mut depth, mut in_string, mut escaped) = (0_usize, false, false);
        for (j, &ch) in text.as_bytes().iter().enumerate().skip(i) {
            budget = budget.checked_sub(1)?;
            if in_string {
                if escaped {
                    escaped = false;
                } else if ch == b'\\' {
                    escaped = true;
                } else if ch == b'"' {
                    in_string = false;
                }
                continue;
            }
            match ch {
                b'"' => in_string = true,
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth > 0 {
                        continue;
                    }
                    budget = budget.checked_sub(j - i)?;
                    let object = &text[i..=j];
                    match parse_json(object) {
                        Some(mut o) => {
                            if let Some(Value::Array(checks)) = o.get_mut("checks").map(Value::take)
                            {
                                return Some(checks);
                            }
                        }
                        // JSON that `serde_json` cannot hold (a number beyond f64, nesting over 128).
                        // TS may read a failing verdict here, so nothing later may answer for it.
                        None if serde_json::from_str::<IgnoredAny>(object).is_ok() => return None,
                        None => {}
                    }
                    break;
                }
                _ => {}
            }
        }
    }
    None
}

/// What the verification reply said about one check. `Debug` prints the detail's length.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct CheckVerdict {
    /// It said `"pass": true`.
    pub passed: bool,
    /// Its reason.
    pub detail: String,
}

impl fmt::Debug for CheckVerdict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CheckVerdict")
            .field("passed", &self.passed)
            .field("detail_len", &self.detail.len())
            .finish()
    }
}

/// Reads a verification reply, one verdict per id. Fail-closed: a check the reply does not answer with
/// `"pass": true` fails.
pub fn parse_check_verdict(text: &str, ids: &[&str]) -> Vec<(String, CheckVerdict)> {
    let answers = checks_array(text).unwrap_or_default();
    ids.iter()
        .map(|&id| {
            let verdict = match answers.iter().find(|a| a["id"].as_str() == Some(id)) {
                Some(a) => {
                    let passed = a["pass"] == Value::Bool(true);
                    let said = match &a["detail"] {
                        Value::Null => String::new(),
                        v => js_string(v),
                    };
                    let detail = match slice_utf16(&said, 240) {
                        "" if passed => "passed",
                        "" => "failed",
                        d => d,
                    };
                    CheckVerdict {
                        passed,
                        detail: detail.to_owned(),
                    }
                }
                None => CheckVerdict {
                    passed: false,
                    detail: "no verdict for this check in the verification reply".to_owned(),
                },
            };
            (id.to_owned(), verdict)
        })
        .collect()
}

/// A failed attempt: retry with the reason while attempts remain, else the task fails.
fn fail_attempt(task: &mut AosTask, reason: String, now: f64) {
    if task.attempts < task.max_attempts {
        task.status = AosTaskStatus::Ready;
        for c in &mut task.acceptance {
            c.passed = None;
            if c.kind != AosCheckKind::Command {
                c.detail = None;
            }
        }
    } else {
        task.status = AosTaskStatus::Failed;
    }
    task.turn = None;
    task.last_failure = Some(reason);
    task.updated_at = now;
}

/// After the commands passed (or there were none): done when every human check is ticked, else review.
fn after_commands(task: &mut AosTask, now: f64) {
    let ticked = task
        .acceptance
        .iter()
        .filter(|c| c.kind == AosCheckKind::Human)
        .all(|c| c.passed == Some(true));
    task.status = if ticked {
        AosTaskStatus::Done
    } else {
        AosTaskStatus::NeedsReview
    };
    task.turn = None;
    task.updated_at = now;
}

/// Promotes pending tasks whose dependencies are done, cancels those whose dependency failed, and starts
/// ready tasks on idle agents, at most one running task per agent. Returns whether the goal changed, and
/// the turns to start.
pub fn plan_tasks(
    goal: &mut AosGoal,
    lanes: &[AosLaneInput],
    now: f64,
) -> (bool, Vec<AosDispatch>) {
    let ids: Vec<String> = goal.tasks.iter().map(|t| t.id.clone()).collect();
    let mut changed = false;
    let mut dispatch: Vec<AosDispatch> = Vec::new();
    for id in ids {
        let Some(mut t) = task_of(goal, &id).cloned() else {
            continue;
        };
        if t.status == AosTaskStatus::Pending {
            // A dependency that is gone (a hand-edited file) is broken too; TS throws there.
            let broken = t.depends_on.iter().find(|d| {
                task_of(goal, d).is_none_or(|d| {
                    matches!(d.status, AosTaskStatus::Failed | AosTaskStatus::Cancelled)
                })
            });
            if let Some(broken) = broken {
                t.last_failure = Some(format!("dependency {broken} did not complete"));
                t.status = AosTaskStatus::Cancelled;
                t.updated_at = now;
                put(goal, &t);
                changed = true;
                continue;
            }
            let done =
                |d: &String| task_of(goal, d).is_some_and(|d| d.status == AosTaskStatus::Done);
            if t.depends_on.iter().all(done) {
                t.status = AosTaskStatus::Ready;
                t.updated_at = now;
                put(goal, &t);
                changed = true;
            }
        }
        if t.status != AosTaskStatus::Ready {
            continue;
        }
        let Some(lane) = lanes.iter().find(|l| l.id == t.assignee) else {
            t.status = AosTaskStatus::Failed;
            t.last_failure = Some("its agent is gone".to_owned());
            t.updated_at = now;
            put(goal, &t);
            changed = true;
            continue;
        };
        let taken = lane.busy
            || lane.status == "stopped"
            || goal
                .tasks
                .iter()
                .any(|x| x.assignee == lane.id && x.status == AosTaskStatus::Running)
            || dispatch.iter().any(|d| d.lane_id == lane.id);
        if taken {
            continue;
        }
        t.status = AosTaskStatus::Running;
        t.turn = Some(AosTurn::Work);
        t.attempts = t.attempts.saturating_add(1);
        t.updated_at = now;
        put(goal, &t);
        changed = true;
        let text = work_prompt(goal, &t);
        dispatch.push(AosDispatch {
            task_id: t.id,
            lane_id: lane.id.clone(),
            turn: AosTurn::Work,
            text,
        });
    }
    (changed, dispatch)
}

/// A dispatched turn ended. A work turn goes on to verification, review or a failed attempt; a
/// verification turn is decided by the fail-closed verdict. `None` when the task is no longer running that
/// turn (cancelled meanwhile), and nothing changes; else the turns to start.
pub fn task_turn_ended(
    goal: &mut AosGoal,
    task_id: &str,
    turn: AosTurn,
    outcome: &AosTurnOutcome,
    now: f64,
) -> Option<Vec<AosDispatch>> {
    let mut t = task_of(goal, task_id)
        .filter(|t| t.status == AosTaskStatus::Running && t.turn == Some(turn))?
        .clone();
    let mut dispatch = Vec::new();
    match outcome {
        Err(error) => {
            let why = format!("the agent's turn failed: {}", slice_utf16(error, 200));
            fail_attempt(&mut t, why, now);
        }
        Ok(text) if turn == AosTurn::Work => {
            let result = tail_utf16(js_trim(text), AOS_RESULT_MAX);
            t.result = (!result.is_empty()).then(|| result.to_owned());
            t.updated_at = now;
            if t.acceptance.iter().any(|c| c.kind == AosCheckKind::Command) {
                t.turn = Some(AosTurn::Verify);
                dispatch.push(AosDispatch {
                    task_id: t.id.clone(),
                    lane_id: t.assignee.clone(),
                    turn: AosTurn::Verify,
                    text: verify_prompt(&t),
                });
            } else {
                after_commands(&mut t, now);
            }
        }
        Ok(text) => {
            let ids: Vec<&str> = t
                .acceptance
                .iter()
                .filter(|c| c.kind == AosCheckKind::Command)
                .map(|c| c.id.as_str())
                .collect();
            let verdicts = parse_check_verdict(text, &ids);
            for c in &mut t.acceptance {
                if let Some((_, v)) = verdicts.iter().find(|(id, _)| *id == c.id) {
                    c.passed = Some(v.passed);
                    c.detail = Some(v.detail.clone());
                }
            }
            t.updated_at = now;
            let failed: Vec<String> = t
                .acceptance
                .iter()
                .filter(|c| c.kind == AosCheckKind::Command && c.passed != Some(true))
                .map(|c| {
                    let detail = c.detail.as_deref().unwrap_or("null");
                    format!("`{}`: {detail}", c.text)
                })
                .collect();
            if failed.is_empty() {
                after_commands(&mut t, now);
            } else {
                fail_attempt(&mut t, failed.join("; "), now);
            }
        }
    }
    put(goal, &t);
    Some(dispatch)
}

/// A person ticks or rejects a human check. A rejection is a failed attempt; the last tick on a task in
/// review completes it.
///
/// # Errors
/// No such task or human check, or the task is not in review.
pub fn set_task_check(
    goal: Option<&mut AosGoal>,
    task_id: &str,
    check_id: &str,
    mark: AosMark,
    now: f64,
) -> Result<(), String> {
    let goal = goal.ok_or_else(no_goal)?;
    let mut t = task_of(goal, task_id).ok_or("No such task.")?.clone();
    let text = t
        .acceptance
        .iter()
        .find(|c| c.id == check_id)
        .filter(|c| c.kind == AosCheckKind::Human)
        .ok_or("Only a person's check can be ticked here; command checks are run by the agent.")?
        .text
        .clone();
    if t.status != AosTaskStatus::NeedsReview {
        return Err("This task is not waiting for review.".to_owned());
    }
    let passed = mark == AosMark::Yes;
    for c in t.acceptance.iter_mut().filter(|c| c.id == check_id) {
        c.passed = Some(passed);
        let detail = if passed {
            "checked by a person"
        } else {
            "rejected by a person"
        };
        c.detail = Some(detail.to_owned());
    }
    t.updated_at = now;
    if passed {
        after_commands(&mut t, now);
    } else {
        fail_attempt(&mut t, format!("a reviewer rejected: {text}"), now);
    }
    put(goal, &t);
    Ok(())
}

/// Cancels a task. A running turn is left to finish; its outcome is ignored.
///
/// # Errors
/// No such task, or it is already over.
pub fn cancel_task(goal: Option<&mut AosGoal>, task_id: &str, now: f64) -> Result<(), String> {
    let goal = goal.ok_or_else(no_goal)?;
    let mut t = task_of(goal, task_id).ok_or("No such task.")?.clone();
    if t.status.is_terminal() {
        return Err(format!("The task is already {}.", t.status.as_str()));
    }
    t.status = AosTaskStatus::Cancelled;
    t.turn = None;
    t.last_failure = Some("canceled by a person".to_owned());
    t.updated_at = now;
    put(goal, &t);
    Ok(())
}

/// On engine start: a task mid turn lost it with the old process. It goes back to ready, and the attempt
/// it used still counts, so a crash loop cannot retry forever. True when the goal changed.
pub fn recover_tasks(goal: &mut AosGoal, now: f64) -> bool {
    let running: Vec<AosTask> = goal
        .tasks
        .iter()
        .filter(|t| t.status == AosTaskStatus::Running)
        .cloned()
        .collect();
    let changed = !running.is_empty();
    for mut t in running {
        fail_attempt(
            &mut t,
            "the engine restarted during this task's turn".to_owned(),
            now,
        );
        put(goal, &t);
    }
    changed
}
