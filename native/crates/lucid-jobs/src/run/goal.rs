// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The goal loop (port of `runGoal` and `checkGoal` in `desktop/acp_backend.ts`): turns of the
//! agent toward a goal, a separate checker after each, a cap on the turns, a budget, and a report
//! at the end.
//!
//! Stricter than the original:
//!
//! - A run without a budget is refused. The agent of a run is started for the run with that budget
//!   as omp's own cap ([`AgentAsk::budget_usd`]), so omp sends no model request once it is spent,
//!   in the middle of a turn too.
//! - Spend is what omp reports for the session, counted once.
//! - A verification command counts by [`CommandWatch`] only, and the checker has to agree.
//! - A loop has nobody to ask: what a chat would ask a person is refused (see [`Agent`]).

use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use lucid_policy::exec_policy::LoopDial;
use lucid_session::agent_turn::TurnEvent;
use serde_json::{Value, json};

use super::owner::{Claim, Interrupted};
use super::proof::CommandWatch;
use crate::goal_memory::{GoalMemory, GoalStore, append_goal_iteration, finish_goal_memory};
use crate::goal_verdict::{GoalVerdict, parse_goal_verdict};
use crate::js;
use crate::loop_budget::{add_turn_spend, new_loop_spend, normalize_budget, over_budget};
use crate::loop_report::{
    IterStat, LocStat, LoopBlock, LoopError, LoopMetrics, LoopOutcome, extract_urls, format_spend,
    normalize_tool_name, render_loop_report, stall_signature, summarize_loop,
};
use crate::loop_runlog::to_run_record;

/// The watch of a run's command, shared with whoever reads omp.
pub type Watch = Arc<Mutex<CommandWatch>>;

/// What a loop is asked to do (the body of `POST /api/goal`).
#[derive(Clone, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "the caller builds it")]
pub struct GoalSpec {
    /// The goal.
    pub goal: String,
    /// When it is met; empty: the command, else that the goal is accomplished.
    pub condition: String,
    /// A command whose passing run proves it.
    pub command: Option<String>,
    /// The cap on turns as it was sent; 1 to 20, anything else 6.
    pub max_iters: f64,
    /// The memory file of an earlier run to go on from, relative to the workspace.
    pub resume: Option<String>,
    /// Dollars the run may spend. Required.
    pub budget_usd: f64,
    /// The success criteria of the pre-flight design, for the checker.
    pub criteria: String,
    /// How far each kind of command may go unasked; for whoever judges the agent's calls.
    pub dial: Option<LoopDial>,
}

impl fmt::Debug for GoalSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GoalSpec")
            .field("max_iters", &self.max_iters)
            .field("budget_usd", &self.budget_usd)
            .finish_non_exhaustive()
    }
}

/// Why no run began. Nothing was started or written.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Refused {
    /// No goal.
    NoGoal,
    /// No budget: not a positive amount of at least a cent.
    NoBudget,
    /// The run could not be recorded.
    NoRecord(String),
    /// The agent did not start.
    NoAgent(String),
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoGoal => f.write_str("a goal loop needs a goal"),
            Self::NoBudget => {
                f.write_str("a goal loop needs a budget: set how many dollars it may spend")
            }
            Self::NoRecord(why) => write!(f, "the run cannot be recorded: {why}"),
            Self::NoAgent(why) => write!(f, "the agent did not start: {why}"),
        }
    }
}

impl std::error::Error for Refused {}

/// What the agent of a run is started with.
#[derive(Debug)]
#[non_exhaustive]
pub struct AgentAsk<'a> {
    /// omp's own cap on the spend of this agent and its sub-agents (`--max-cost`).
    pub budget_usd: f64,
    /// The dial of the run.
    pub dial: Option<&'a LoopDial>,
    /// Gets every update of the agent's session, when the goal has a command.
    pub watch: Option<Watch>,
}

/// The agent of one run: an omp of its own, on one session.
pub trait Agent {
    /// Run one turn with `text` and report its events. A question for a person is refused at once:
    /// nobody is there. `Some(reason)` when omp is gone and no further turn can run.
    fn turn(&mut self, text: &str, hear: &mut dyn FnMut(&TurnEvent)) -> Option<String>;
    /// Ends the running turn from another thread; harmless when none runs.
    fn stopper(&self) -> Box<dyn Fn() + Send + Sync>;
    /// The calls refused since the last time this was asked, for the report.
    fn blocks(&mut self, _iteration: u32) -> Vec<LoopBlock> {
        Vec::new()
    }
}

/// What the loop needs from the engine around it.
pub trait Host {
    /// Start the agent of a run.
    ///
    /// # Errors
    /// Why it did not start, as the user reads it.
    fn agent(&self, ask: AgentAsk<'_>) -> Result<Box<dyn Agent>, String>;
    /// Ask the checker: a model without tools, apart from the agent. Empty when there is no answer.
    fn check(&self, system: &str, user: &str, idle: Duration) -> String;
    /// The time, in milliseconds since 1970.
    fn now_ms(&self) -> f64;
    /// Called once before the first turn; what it returns is called after the last and gives the
    /// lines changed since.
    fn lines_changed(&self) -> Option<Box<dyn FnOnce() -> Option<LocStat>>> {
        None
    }
}

/// Stops a run from another thread (`POST /api/goal/cancel`).
#[derive(Default)]
pub struct Stop {
    asked: AtomicBool,
    turn: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
}

impl fmt::Debug for Stop {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Stop")
            .field("asked", &self.asked)
            .finish_non_exhaustive()
    }
}

impl Stop {
    /// End the running turn and start no other.
    pub fn stop(&self) {
        self.asked.store(true, Ordering::SeqCst);
        if let Some(turn) = self
            .turn
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
        {
            turn();
        }
    }

    /// Whether it was asked.
    pub fn asked(&self) -> bool {
        self.asked.load(Ordering::SeqCst)
    }

    fn arm(&self, turn: Option<Box<dyn Fn() + Send + Sync>>) {
        *self.turn.lock().unwrap_or_else(PoisonError::into_inner) = turn;
    }
}

/// One event of a loop, in order (`ChatEvent` of the original).
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum LoopEvent {
    /// The memory file of the run, relative to the workspace.
    Memory(String),
    /// A turn begins.
    Iter {
        /// Which, from 1.
        n: u32,
        /// The cap.
        max: u32,
    },
    /// An event of the agent's turn.
    Turn(TurnEvent),
    /// What the checker said.
    Check {
        /// After which turn.
        n: u32,
        /// Met.
        done: bool,
        /// Why.
        reason: String,
    },
    /// The goal is met.
    Done {
        /// After how many turns.
        iters: u32,
        /// The checker's reason.
        reason: String,
    },
    /// The loop ended without it.
    Stop(String),
    /// The report.
    Report {
        /// Its file, relative to the workspace; empty when it was not written.
        path: String,
        /// One line.
        summary: String,
        /// The whole.
        markdown: String,
    },
    /// The last event.
    End,
}

impl LoopEvent {
    /// The event as the window's stream carries it.
    pub fn to_json(&self) -> Value {
        match self {
            Self::Memory(path) => json!({ "type": "goal-memory", "path": path }),
            Self::Iter { n, max } => json!({ "type": "goal-iter", "n": n, "max": max }),
            Self::Turn(event) => event.to_json(),
            Self::Check { n, done, reason } => {
                json!({ "type": "goal-check", "n": n, "done": done, "reason": reason })
            }
            Self::Done { iters, reason } => {
                json!({ "type": "goal-done", "iters": iters, "reason": reason })
            }
            Self::Stop(reason) => json!({ "type": "goal-stop", "reason": reason }),
            Self::Report {
                path,
                summary,
                markdown,
            } => {
                json!({ "type": "goal-report", "path": path, "summary": summary, "markdown": markdown })
            }
            Self::End => json!({ "type": "done" }),
        }
    }
}

/// How a run ended.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Ended {
    /// How.
    pub outcome: LoopOutcome,
    /// Why.
    pub reason: String,
    /// Dollars spent, as omp reported them.
    pub spent_usd: f64,
    /// Turns run.
    pub iterations: u32,
}

const CHECKER: &str = "You are a strict CHECKER, separate from the agent that did the work. Decide whether the goal is fully met against the success criteria. Be conservative: if you are not sure, answer done=false. Output ONLY strict JSON on one line: {\"done\": bool, \"reason\": \"<one line: which criteria are met/unmet>\"}.";

/// `Math.min(Math.max(1, Math.floor(n) || 6), 20)`.
fn turns_cap(sent: f64) -> u32 {
    let floor = sent.floor();
    let wanted = if floor.is_nan() || floor == 0.0 {
        6.0
    } else {
        floor
    };
    // Between 1 and 20: the conversion is exact.
    format!("{}", wanted.clamp(1.0, 20.0)).parse().unwrap_or(6)
}

/// `Date.now().toString(36)`.
fn base36(ms: f64) -> String {
    let mut n = if ms.is_finite() && ms > 0.0 {
        format!("{ms:.0}").parse::<u128>().unwrap_or(0)
    } else {
        0
    };
    let mut digits = Vec::new();
    loop {
        let digit = u32::try_from(n % 36).unwrap_or(0);
        digits.push(char::from_digit(digit, 36).unwrap_or('0'));
        n /= 36;
        if n == 0 {
            break;
        }
    }
    digits.iter().rev().collect()
}

/// `s.slice(-units)` in UTF-16 units; a pair that would be cut is left out.
fn tail(s: &str, units: usize) -> &str {
    let mut kept = 0;
    for (i, c) in s.char_indices().rev() {
        kept += c.len_utf16();
        if kept > units {
            return &s[i + c.len_utf8()..];
        }
    }
    s
}

fn plural(n: u32) -> &'static str {
    if n == 1 { "" } else { "s" }
}

/// Everything one run collects.
struct Tally {
    tool_calls: Vec<(String, u32)>,
    errors: Vec<LoopError>,
    websites: Vec<String>,
    per_iteration: Vec<IterStat>,
    blocks: Vec<LoopBlock>,
}

impl Tally {
    fn site(&mut self, text: &str) {
        for url in extract_urls(text, 50) {
            if !self.websites.contains(&url) {
                self.websites.push(url);
            }
        }
    }

    fn tool(&mut self, name: &str) {
        let kind = normalize_tool_name(name);
        match self.tool_calls.iter_mut().find(|(k, _)| *k == kind) {
            Some((_, count)) => *count += 1,
            None => self.tool_calls.push((kind, 1)),
        }
    }
}

/// The checker's verdict for one round.
fn check(
    spec: &GoalSpec,
    condition: &str,
    command: &str,
    work: &str,
    watch: Option<&Watch>,
    host: &dyn Host,
) -> GoalVerdict {
    let criteria = js::trim(&spec.criteria);
    let criteria = if criteria.is_empty() {
        String::new()
    } else {
        format!(
            "\n\nGrade against these success criteria (report which are met / unmet):\n{}",
            js::head(criteria, 1500)
        )
    };
    let mut seen = String::new();
    if let Some(watch) = watch {
        let proof = watch.lock().unwrap_or_else(PoisonError::into_inner).proof();
        if let Some(why) = proof.why_not() {
            return GoalVerdict {
                done: false,
                reason: format!("the verification command has not passed: {why}"),
            };
        }
        seen = format!(
            "\nThe agent ran the verification command `{command}` and it ended with exit code 0; the engine saw that itself, and no file was changed since."
        );
    }
    let work = if work.is_empty() { "(no output)" } else { work };
    let user = format!(
        "Goal: {}\nStop condition: {condition}{seen}{criteria}\n\nThe agent reported:\n{}\n\nIs the goal fully met?",
        js::trim(&spec.goal),
        js::head(work, 4000)
    );
    parse_goal_verdict(&host.check(CHECKER, &user, Duration::from_secs(120)))
}

/// Write into the memory file of a run whose engine ended that it was cut off. Call it with what
/// [`claim`](super::owner::claim) found.
pub fn close_interrupted(store: &GoalStore, left: &Interrupted) {
    let Some((memory, _)) = left
        .memory
        .as_deref()
        .and_then(|rel| store.resume(rel).ok())
    else {
        return;
    };
    let result = format!(
        "stopped: the engine ended during iteration {} (spent {} of {})",
        left.iteration,
        format_spend(left.spent_usd),
        format_spend(left.budget_usd)
    );
    finish_goal_memory(Some(&memory), &result);
}

/// Run a goal loop to its end on the workspace of `claim`. `tell` hears every event, the last one
/// [`LoopEvent::End`].
///
/// # Errors
/// [`Refused`], and nothing ran.
#[expect(
    clippy::too_many_lines,
    reason = "one loop, in the order of the original"
)]
pub fn run(
    spec: &GoalSpec,
    store: &GoalStore,
    claim: &mut Claim,
    host: &dyn Host,
    stop: &Stop,
    tell: &mut dyn FnMut(&LoopEvent),
) -> Result<Ended, Refused> {
    let goal = js::trim(&spec.goal);
    if goal.is_empty() {
        return Err(Refused::NoGoal);
    }
    let budget = normalize_budget(spec.budget_usd);
    if budget <= 0.0 {
        return Err(Refused::NoBudget);
    }
    let command = spec.command.as_deref().map_or("", js::trim);
    let condition = [spec.condition.as_str(), command]
        .into_iter()
        .find(|c| !c.is_empty())
        .map_or("the goal is fully accomplished", js::trim);
    let max = turns_cap(spec.max_iters);
    let watch: Option<Watch> =
        (!command.is_empty()).then(|| Arc::new(Mutex::new(CommandWatch::new(command))));

    let mut agent = host
        .agent(AgentAsk {
            budget_usd: budget,
            dial: spec.dial.as_ref(),
            watch: watch.clone(),
        })
        .map_err(Refused::NoAgent)?;

    let resumed = spec
        .resume
        .as_deref()
        .and_then(|rel| store.resume(rel).ok());
    let started = host.now_ms();
    let id = resumed
        .as_ref()
        .and_then(|(memory, _)| {
            let name = memory.rel.rsplit(['/', '\\']).next()?;
            name.split('-')
                .next()
                .filter(|id| !id.is_empty())
                .map(str::to_owned)
        })
        .unwrap_or_else(|| base36(started));
    let (memory, prior): (Option<GoalMemory>, Option<String>) =
        if let Some((memory, prior)) = resumed {
            (Some(memory), Some(prior))
        } else {
            let command = (!command.is_empty()).then_some(command);
            (store.start_memory(&id, goal, condition, command).ok(), None)
        };
    let memory = memory.as_ref();
    claim
        .begin(&id, budget, memory.map(|m| m.rel.as_str()), None)
        .map_err(|e| Refused::NoRecord(e.to_string()))?;
    if let Some(memory) = memory {
        tell(&LoopEvent::Memory(memory.rel.clone()));
    }
    let mem_note = memory.map_or_else(String::new, |m| {
        format!(
            " Your durable progress memory is the file {} (it records what's done across iterations).",
            m.rel
        )
    });
    let resume_note = prior.map_or_else(String::new, |prior| {
        format!(
            "\n\nThis loop was already in progress. Below is the most recent progress: do NOT redo completed work, continue from where it stopped:\n{}",
            tail(&prior, 3000)
        )
    });
    let lines = host.lines_changed();

    let mut tally = Tally {
        tool_calls: Vec::new(),
        errors: Vec::new(),
        websites: Vec::new(),
        per_iteration: Vec::new(),
        blocks: Vec::new(),
    };
    let mut outcome = LoopOutcome::Stopped;
    let mut reason = format!("stopped: hit the {max}-iteration cap without meeting the condition");
    let mut memory_result: Option<String> = None;
    let (mut no_progress, mut stall_count, mut last_errors) = (0_u32, 0_u32, 0_u32);
    let mut last_sig = String::new();
    let mut spend = new_loop_spend();
    // omp reports what the session has cost so far, not what a turn cost.
    let mut session_cost = 0.0_f64;
    let mut saw_usage = false;
    stop.arm(Some(agent.stopper()));

    for i in 1..=max {
        if stop.asked() {
            outcome = LoopOutcome::Cancelled;
            reason = "stopped by you".into();
            break;
        }
        claim.progress(i, spend.usd);
        tell(&LoopEvent::Iter { n: i, max });
        let mut work = String::new();
        let (mut acted, mut tools, mut errors) = (false, 0_u32, 0_u32);
        let (mut peak_cost, mut peak_context) = (session_cost, 0.0_f64);
        let mut budget_hit = false;
        let fail_note = if last_errors > 0 {
            format!(
                " Note: {last_errors} tool call{} failed or were blocked last round: fix the cause (paths, permissions, syntax) rather than repeating them.",
                plural(last_errors)
            )
        } else {
            String::new()
        };
        let text = if i == 1 {
            let verified = if command.is_empty() {
                String::new()
            } else {
                format!(" (verified by running `{command}`)")
            };
            format!(
                "{goal}\n\nWork toward this goal now. The stop condition is: {condition}{verified}. Take the next concrete step.{mem_note}{resume_note}"
            )
        } else {
            format!(
                "Continue toward the goal. Stop condition: {condition}. Take the next concrete step; if you believe the condition now holds, say so briefly and stop.{mem_note}{fail_note}"
            )
        };
        let stopper = agent.stopper();
        let gone = agent.turn(&text, &mut |event| {
            match event {
                // One loop is one stream: the end of a turn is not its end.
                TurnEvent::Done { .. } => return,
                TurnEvent::Token(piece) => work.push_str(piece),
                TurnEvent::Tool { name, detail, .. } => {
                    acted = true;
                    tools += 1;
                    tally.tool(name);
                    tally.site(detail);
                }
                TurnEvent::ToolFailed { tool, reason, .. } => {
                    errors += 1;
                    let detail = format!("{tool}: {reason}");
                    tally.errors.push(LoopError {
                        iter: i,
                        detail: js::head(&detail, 200).to_owned(),
                    });
                }
                TurnEvent::Usage(usage) => {
                    saw_usage = true;
                    peak_cost = js::max(peak_cost, usage.cost.as_f64().unwrap_or(0.0));
                    peak_context = js::max(peak_context, usage.used.as_f64().unwrap_or(0.0));
                    let so_far = spend.usd + (peak_cost - session_cost);
                    if !budget_hit && over_budget(so_far, budget) {
                        budget_hit = true;
                        stopper();
                    }
                }
                _ => {}
            }
            tell(&LoopEvent::Turn(event.clone()));
        });
        tally.site(&work);
        tally.blocks.extend(agent.blocks(i));
        last_errors = errors;
        spend = add_turn_spend(&spend, peak_cost - session_cost, peak_context);
        session_cost = peak_cost;
        claim.progress(i, spend.usd);
        let mut round = |done: bool, reason: &str| {
            tally.per_iteration.push(IterStat {
                n: i,
                tools,
                errors,
                done,
                reason: reason.to_owned(),
            });
        };
        if stop.asked() {
            round(false, "cancelled");
            outcome = LoopOutcome::Cancelled;
            reason = "stopped by you".into();
            break;
        }
        if let Some(why) = gone {
            round(false, "the agent ended");
            outcome = LoopOutcome::Error;
            reason = format!("loop error: {why}");
            break;
        }
        if over_budget(spend.usd, budget) {
            round(
                false,
                &format!("budget cap {} reached", format_spend(budget)),
            );
            reason = format!(
                "stopped: budget cap {} reached (spent {})",
                format_spend(budget),
                format_spend(spend.usd)
            );
            break;
        }

        let verdict = check(spec, condition, command, &work, watch.as_ref(), host);
        tell(&LoopEvent::Check {
            n: i,
            done: verdict.done,
            reason: verdict.reason.clone(),
        });
        append_goal_iteration(memory, i, &work, &verdict);
        round(verdict.done, &verdict.reason);
        if verdict.done {
            outcome = LoopOutcome::Met;
            memory_result = Some(format!(
                "Goal met in {i} iteration{}: {}",
                plural(i),
                verdict.reason
            ));
            reason = verdict.reason;
            break;
        }
        let sig = stall_signature(&verdict.reason);
        stall_count = if !sig.is_empty() && sig == last_sig {
            stall_count + 1
        } else {
            1
        };
        last_sig = sig;
        if stall_count >= 3 {
            reason = format!(
                "stopped: not converging; the same blocker held for {stall_count} rounds ({})",
                verdict.reason
            );
            break;
        }
        no_progress = if acted { 0 } else { no_progress + 1 };
        if no_progress >= 2 {
            reason = "stopped: two iterations with no actions and the condition still unmet".into();
            memory_result = Some("stopped: no progress for two iterations".into());
            break;
        }
    }
    stop.arm(None);
    // The agent's omp ends here: nothing of the run is left running.
    drop(agent);

    if outcome == LoopOutcome::Met {
        let iters = u32::try_from(tally.per_iteration.len()).unwrap_or(max);
        tell(&LoopEvent::Done {
            iters,
            reason: reason.clone(),
        });
    } else {
        tell(&LoopEvent::Stop(reason.clone()));
    }
    finish_goal_memory(memory, memory_result.as_deref().unwrap_or(&reason));

    let now = host.now_ms();
    let iterations = u32::try_from(tally.per_iteration.len()).unwrap_or(max);
    let metrics = LoopMetrics {
        goal: goal.to_owned(),
        condition: condition.to_owned(),
        command: (!command.is_empty()).then(|| command.to_owned()),
        outcome,
        outcome_reason: if reason.is_empty() {
            "(no reason recorded)".into()
        } else {
            reason.clone()
        },
        iterations,
        max_iters: max,
        duration_ms: now - started,
        tool_calls: tally.tool_calls,
        loc: lines.and_then(|after| after()),
        errors: tally.errors,
        blocks: tally.blocks,
        dial: spec.dial.clone(),
        websites: tally.websites,
        per_iteration: tally.per_iteration,
        spend_usd: saw_usage.then_some(spend.usd),
        peak_context_tokens: saw_usage.then_some(spend.peak_context_tokens),
        budget_usd: Some(budget),
    };
    let markdown = render_loop_report(&metrics);
    let path = store.save_report(&id, goal, &markdown).unwrap_or_default();
    if !path.is_empty() {
        finish_goal_memory(memory, &format!("After-Action Report: {path}"));
    }
    let _ = store.append_run_log(&to_run_record(&metrics, &id, now));
    tell(&LoopEvent::Report {
        path,
        summary: summarize_loop(&metrics),
        markdown,
    });
    claim.end();
    tell(&LoopEvent::End);
    Ok(Ended {
        outcome,
        reason,
        spent_usd: spend.usd,
        iterations,
    })
}
