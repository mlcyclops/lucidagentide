// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/fleet_goal.ts` (P-AOS.1, ADR-0452; P-AOS.2, ADR-0453): the engine's AOS-1
//! orchestrator state. One standing fleet goal, persisted to `~/.omp/lucid-fleet-goal.json` (written
//! only when it changes, atomically), and an in-memory heartbeat. All the rules live in [`crate::aos`];
//! this is clock, disk, and feeding each dispatched turn's outcome back.
//!
//! Timers and prompting belong to the engine that owns this: it calls [`FleetGoal::beat`] once at start
//! and every [`AOS_INTERVAL_S`] seconds, its `dispatch` starts each turn and
//! returns at once, and it reports the end with [`FleetGoal::turn_ended`].

use std::fmt;
use std::io;
use std::path::PathBuf;

use lucid_base::atomic_file::write_atomic;
use lucid_session::util::home_dir;
use serde_json::Value;

use crate::aos::{
    AOS_INTERVAL_S, AosAgent, AosControl, AosDispatch, AosGoal, AosGoalStatus, AosHeartbeat,
    AosHeartbeatStatus, AosLaneInput, AosMark, AosSnapshot, AosTurnOutcome, add_task, cancel_task,
    control, is_terminal_goal, new_goal, parse_goal, recover_tasks, set_criterion, set_task_check,
    spent_usd, task_turn_ended, tick, validate_goal_input, validate_task_input,
};
use crate::state_file::read_capped;

/// Largest goal file that is read; a full one (50 tasks) is well under a tenth of it.
pub const MAX_GOAL_FILE_BYTES: usize = 16 << 20;

/// `~/.omp/lucid-fleet-goal.json`; `None` without a home directory.
pub fn fleet_goal_path() -> Option<PathBuf> {
    Some(home_dir()?.join(".omp").join("lucid-fleet-goal.json"))
}

/// One dispatched turn, to hand back to [`FleetGoal::turn_ended`].
///
/// A turn is reported once. A second report would land on the next attempt, so the ticket is given up
/// with the report and cannot be copied:
///
/// ```compile_fail
/// fn copy<T: Clone>() {}
/// copy::<lucid_features::fleet_goal::DispatchTicket>();
/// ```
///
/// ```compile_fail
/// use lucid_features::fleet_goal::{DispatchTicket, FleetGoal};
///
/// fn keeps_it(goal: &mut FleetGoal, ticket: DispatchTicket) {
///     let _ = goal.turn_ended(&ticket, &Err("boom".to_owned()));
/// }
/// ```
#[derive(Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct DispatchTicket {
    /// The goal it belongs to: an outcome for another goal is dropped, never applied by task id.
    pub goal_id: String,
    /// The lane, the prompt and the task.
    pub dispatch: AosDispatch,
}

/// What the orchestrator needs from the engine.
pub struct FleetGoalDeps {
    /// The lanes the heartbeat observes; an error counts as a failed tick.
    pub lanes: Box<dyn Fn() -> Result<Vec<AosLaneInput>, String> + Send>,
    /// Starts one turn and returns at once; `None` when this engine cannot prompt agents.
    pub dispatch: Option<Box<dyn FnMut(DispatchTicket) + Send>>,
    /// Now, epoch ms.
    pub now: Box<dyn Fn() -> f64 + Send>,
    /// The goal file, usually [`fleet_goal_path`].
    pub path: PathBuf,
}

impl fmt::Debug for FleetGoalDeps {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FleetGoalDeps")
            .field("can_prompt", &self.dispatch.is_some())
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

/// The engine's one standing goal and its heartbeat.
#[derive(Debug)]
pub struct FleetGoal {
    goal: Option<AosGoal>,
    heartbeat: AosHeartbeat,
    agents: Vec<AosAgent>,
    deps: FleetGoalDeps,
}

fn save_error(e: &io::Error) -> String {
    format!("Could not save the fleet goal: {e}")
}

impl FleetGoal {
    /// Reads the persisted goal. A task that was mid turn lost it with the previous engine.
    pub fn new(deps: FleetGoalDeps) -> Self {
        let goal = read_capped(&deps.path, MAX_GOAL_FILE_BYTES)
            .ok()
            .and_then(|text| parse_goal(&text));
        let mut this = Self {
            goal,
            heartbeat: AosHeartbeat {
                seq: 0,
                ts: 0.0,
                interval_s: f64::from(AOS_INTERVAL_S),
                status: AosHeartbeatStatus::Running,
                last_tick_ms: 0.0,
                consecutive_errors: 0,
            },
            agents: Vec::new(),
            deps,
        };
        let now = (this.deps.now)();
        if this.goal.as_mut().is_some_and(|g| recover_tasks(g, now)) {
            // Best effort, as TS: the recovered goal is kept in memory either way.
            let _ = this.save(this.goal.as_ref());
        }
        this
    }

    /// One heartbeat tick. It takes `&mut self`, so two can never overlap.
    ///
    /// # Errors
    /// The lanes could not be observed; the heartbeat counts and logs it, and nothing else changes.
    #[expect(
        clippy::print_stderr,
        reason = "ports console.error from fleet_goal.ts"
    )]
    pub fn beat(&mut self) -> Result<(), String> {
        let started = (self.deps.now)();
        let lanes = (self.deps.lanes)().inspect_err(|e| {
            self.heartbeat.consecutive_errors += 1;
            eprintln!("[aos] heartbeat tick failed: {e}");
        })?;
        let out = tick(self.goal.as_mut(), &self.heartbeat, &lanes, started);
        self.agents = out.agents;
        if out.changed {
            // Best effort, as TS: the tick's result stands in memory and the next change saves it.
            let _ = self.save(self.goal.as_ref());
        }
        self.heartbeat = AosHeartbeat {
            last_tick_ms: ((self.deps.now)() - started).max(0.0),
            consecutive_errors: 0,
            ..out.heartbeat
        };
        self.run(out.dispatch);
        Ok(())
    }

    /// What an observer reads.
    pub fn snapshot(&self) -> AosSnapshot {
        let elapsed_s = self.goal.as_ref().map_or(0.0, |g| {
            let until = if is_terminal_goal(g.status) {
                g.updated_at
            } else {
                (self.deps.now)()
            };
            (until - g.created_at).max(0.0) / 1000.0
        });
        AosSnapshot {
            goal: self.goal.clone(),
            heartbeat: self.heartbeat,
            agents: self.agents.clone(),
            spent_usd: self.goal.as_ref().map_or(0.0, spent_usd),
            elapsed_s,
        }
    }

    /// Sets the standing goal. There is exactly one, so an open one must be cancelled first.
    ///
    /// # Errors
    /// A goal is open, the request is not valid, or it could not be saved.
    pub fn set(&mut self, raw: &Value) -> Result<AosSnapshot, String> {
        if let Some(AosGoalStatus::Active | AosGoalStatus::Blocked) =
            self.goal.as_ref().map(|g| g.status)
        {
            return Err(
                "A fleet goal is already open. Cancel it before setting a new one.".to_owned(),
            );
        }
        let input = validate_goal_input(raw)?;
        let now = (self.deps.now)();
        let lanes = (self.deps.lanes)()?;
        let id = format!("goal-{}", uuid::Uuid::new_v4());
        self.adopt(Some(new_goal(input, id, &lanes, now)))?;
        self.heartbeat.status = AosHeartbeatStatus::Running;
        Ok(self.beat_and_snapshot())
    }

    /// A person verifies one criterion; ticking the last one achieves the goal at once.
    ///
    /// # Errors
    /// The values are not an id and a boolean, there is no such open criterion, or it could not be saved.
    pub fn criterion(&mut self, id: &Value, met: &Value) -> Result<AosSnapshot, String> {
        let (Some(id), Some(met)) = (id.as_str(), met.as_bool()) else {
            return Err("criterion needs an id and met: true|false".to_owned());
        };
        let now = (self.deps.now)();
        let mut next = self.goal.clone();
        if set_criterion(next.as_mut(), id, AosMark::from(met), now)? {
            self.adopt(next)?;
        }
        Ok(self.beat_and_snapshot())
    }

    /// Pause, resume, cancel or dismiss.
    ///
    /// # Errors
    /// Not one of those, refused for this goal, or it could not be saved.
    pub fn control(&mut self, action: &Value) -> Result<AosSnapshot, String> {
        let action = action
            .as_str()
            .and_then(AosControl::parse)
            .ok_or("action must be pause, resume, cancel, or dismiss")?;
        let now = (self.deps.now)();
        let (mut next, mut heartbeat) = (self.goal.clone(), self.heartbeat);
        if control(&mut next, &mut heartbeat, action, now)? {
            self.adopt(next)?;
        }
        self.heartbeat = heartbeat;
        if action == AosControl::Resume {
            return Ok(self.beat_and_snapshot());
        }
        Ok(self.snapshot())
    }

    /// Adds a task to the open goal; the beat that follows dispatches it if its agent is idle.
    ///
    /// # Errors
    /// The request is not valid, or it could not be saved.
    pub fn add_task(&mut self, raw: &Value) -> Result<AosSnapshot, String> {
        let lanes = (self.deps.lanes)()?;
        let ids: Vec<&str> = lanes.iter().map(|l| l.id.as_str()).collect();
        let input = validate_task_input(raw, self.goal.as_ref(), &ids)?;
        let now = (self.deps.now)();
        let mut next = self.goal.clone();
        if let Some(goal) = next.as_mut() {
            add_task(goal, input, now);
        }
        self.commit(next)
    }

    /// A person ticks or rejects a human acceptance check.
    ///
    /// # Errors
    /// The values are not two ids and a boolean, the check is not waiting for a person, or it could not
    /// be saved.
    pub fn task_check(
        &mut self,
        task_id: &Value,
        check_id: &Value,
        passed: &Value,
    ) -> Result<AosSnapshot, String> {
        let (Some(task_id), Some(check_id), Some(passed)) =
            (task_id.as_str(), check_id.as_str(), passed.as_bool())
        else {
            return Err("check needs taskId, checkId and passed: true|false".to_owned());
        };
        let now = (self.deps.now)();
        let mut next = self.goal.clone();
        set_task_check(next.as_mut(), task_id, check_id, AosMark::from(passed), now)?;
        self.commit(next)
    }

    /// Cancels a task.
    ///
    /// # Errors
    /// No such open task, or it could not be saved.
    pub fn cancel_task(&mut self, task_id: &Value) -> Result<AosSnapshot, String> {
        let task_id = task_id.as_str().ok_or("cancel needs a taskId")?;
        let now = (self.deps.now)();
        let mut next = self.goal.clone();
        cancel_task(next.as_mut(), task_id, now)?;
        self.commit(next)
    }

    /// Feeds one dispatched turn's outcome back to the task rules. The goal may have been replaced while
    /// the turn ran: an outcome for another goal is dropped.
    ///
    /// # Errors
    /// The goal could not be saved; the outcome is applied all the same.
    pub fn turn_ended(
        &mut self,
        ticket: DispatchTicket,
        outcome: &AosTurnOutcome,
    ) -> Result<(), String> {
        let now = (self.deps.now)();
        let AosDispatch { task_id, turn, .. } = ticket.dispatch;
        let Some(goal) = self.goal.as_mut().filter(|g| g.id == ticket.goal_id) else {
            return Ok(());
        };
        let Some(dispatch) = task_turn_ended(goal, &task_id, turn, outcome, now) else {
            return Ok(());
        };
        let saved = self.save(self.goal.as_ref()).map_err(|e| save_error(&e));
        self.run(dispatch);
        // The agent is free: a waiting task, or a dependent one, can start now.
        let _ = self.beat();
        saved
    }

    /// Starts the turns a tick or an outcome asked for.
    fn run(&mut self, dispatch: Vec<AosDispatch>) {
        for d in dispatch {
            let Some(goal_id) = self.goal.as_ref().map(|g| g.id.clone()) else {
                return;
            };
            let ticket = DispatchTicket {
                goal_id,
                dispatch: d,
            };
            if let Some(start) = self.deps.dispatch.as_mut() {
                start(ticket);
            } else {
                let outcome = Err("this engine cannot prompt agents".to_owned());
                // Best effort, as TS, which logs a failed save here.
                let _ = self.turn_ended(ticket, &outcome);
            }
        }
    }

    /// Saves a changed goal, then takes it.
    fn adopt(&mut self, goal: Option<AosGoal>) -> Result<(), String> {
        self.save(goal.as_ref()).map_err(|e| save_error(&e))?;
        self.goal = goal;
        Ok(())
    }

    /// Saves and takes a changed goal, then ticks so promotion and dispatch do not wait.
    fn commit(&mut self, goal: Option<AosGoal>) -> Result<AosSnapshot, String> {
        self.adopt(goal)?;
        Ok(self.beat_and_snapshot())
    }

    fn beat_and_snapshot(&mut self) -> AosSnapshot {
        // A failed tick is counted in the heartbeat the snapshot carries.
        let _ = self.beat();
        self.snapshot()
    }

    /// Writes the goal (`None` removes the file): temp file then rename, user-only, so a crash leaves the
    /// previous goal and never a torn one.
    fn save(&self, goal: Option<&AosGoal>) -> io::Result<()> {
        let Some(goal) = goal else {
            return match std::fs::remove_file(&self.deps.path) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            };
        };
        let text = serde_json::to_string_pretty(goal).map_err(io::Error::other)?;
        write_atomic(&self.deps.path, text.as_bytes()).map(drop)
    }
}
