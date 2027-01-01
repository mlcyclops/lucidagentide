// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `fleet-goal`: `/api/fleet/goal*` of `desktop/dev.ts` over [`lucid_features::fleet_goal`]. Its agents are
//! the lanes of the group `fleet`, so the two switch together. The goal is read at the first request, and its heartbeat
//! runs from then on.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use hyper::StatusCode;
use lucid_features::aos::{AOS_INTERVAL_S, AosSnapshot, AosTurnOutcome};
use lucid_features::fleet_goal::{DispatchTicket, FleetGoal, FleetGoalDeps};
use lucid_features::lanes::manager::{LaneManager, Sink};
use lucid_features::lanes::view::LaneEvent;
use serde_json::{Value, json};

use super::FleetGroup;
use crate::local::{Asked, Local, Outcome, body_json};
use crate::log::log;

/// The goal of one engine.
pub struct FleetGoalGroup {
    fleet: Arc<FleetGroup>,
    path: PathBuf,
    open: Mutex<Option<Open>>,
}

impl std::fmt::Debug for FleetGoalGroup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FleetGoalGroup").finish_non_exhaustive()
    }
}

/// What the goal's own thread is told.
enum Told {
    Turn(DispatchTicket),
    Ended(DispatchTicket, AosTurnOutcome),
    Stop,
}

struct Open {
    goal: Arc<Mutex<FleetGoal>>,
    tell: mpsc::Sender<Told>,
}

impl Drop for Open {
    fn drop(&mut self) {
        // Gone already: nothing to stop.
        let _ = self.tell.send(Told::Stop);
    }
}

fn locked(goal: &Mutex<FleetGoal>) -> MutexGuard<'_, FleetGoal> {
    // The goal is committed whole.
    goal.lock().unwrap_or_else(PoisonError::into_inner)
}

impl FleetGoalGroup {
    /// The goal over the lanes of `fleet`, kept in `~/.omp/lucid-fleet-goal.json` under `home`.
    #[must_use]
    pub fn new(fleet: Arc<FleetGroup>, home: &std::path::Path) -> Self {
        Self {
            fleet,
            path: home.join(".omp/lucid-fleet-goal.json"),
            open: Mutex::new(None),
        }
    }

    fn goal(&self) -> Arc<Mutex<FleetGoal>> {
        let mut open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(open) = open.as_ref() {
            return Arc::clone(&open.goal);
        }
        let (tell, told) = mpsc::channel();
        let (observed, dispatched) = (Arc::clone(&self.fleet), tell.clone());
        let goal = Arc::new(Mutex::new(FleetGoal::new(FleetGoalDeps {
            lanes: Box::new(move || {
                Ok(observed.opened().map_or_else(Vec::new, |l| l.goal_lanes()))
            }),
            dispatch: Some(Box::new(move |ticket| {
                // The thread is gone only when the engine ends.
                let _ = dispatched.send(Told::Turn(ticket));
            })),
            now: Box::new(|| {
                let since = SystemTime::now().duration_since(UNIX_EPOCH);
                since.map_or(0.0, |d| d.as_secs_f64() * 1000.0).floor()
            }),
            path: self.path.clone(),
        })));
        let (fleet, kept, again) = (Arc::clone(&self.fleet), Arc::clone(&goal), tell.clone());
        let thread = thread::Builder::new().name("fleet goal".into());
        if let Err(e) = thread.spawn(move || keep_time(&fleet, &kept, &told, &again)) {
            log(format_args!("fleet goal: it has no heartbeat: {e}"));
        }
        *open = Some(Open {
            goal: Arc::clone(&goal),
            tell,
        });
        goal
    }

    /// The goal as `GET /api/fleet/goal` answers it.
    pub(crate) fn snapshot(&self) -> Value {
        json!(locked(&self.goal()).snapshot())
    }

    fn change(
        &self,
        body: &[u8],
        change: impl FnOnce(&mut FleetGoal, &Value) -> Result<AosSnapshot, String>,
    ) -> Result<Outcome, Outcome> {
        let body = body_json(body)?;
        let goal = self.goal();
        let changed = change(&mut locked(&goal), &body);
        // The reply of `desktop/fleet_goal.ts` as the route wraps it: a refusal is an answer, with its words.
        Ok(match changed {
            Ok(snapshot) => Outcome::data(&json!({ "ok": true, "data": snapshot })),
            Err(error) => Outcome::data(&json!({ "ok": false, "error": error })),
        })
    }
}

/// The heartbeat, the turns the goal dispatches, and what they answered. No tick before the lanes are open: a task
/// must not be judged against agents that have not come back yet.
fn keep_time(
    fleet: &FleetGroup,
    goal: &Mutex<FleetGoal>,
    told: &mpsc::Receiver<Told>,
    again: &mpsc::Sender<Told>,
) {
    let pace = Duration::from_secs(u64::from(AOS_INTERVAL_S));
    let mut due = Instant::now();
    loop {
        match told.recv_timeout(due.saturating_duration_since(Instant::now())) {
            Ok(Told::Turn(ticket)) => turn(fleet.opened(), ticket, again.clone()),
            Ok(Told::Ended(ticket, outcome)) => {
                if let Err(e) = locked(goal).turn_ended(ticket, &outcome) {
                    log(format_args!("fleet goal: {e}"));
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if fleet.opened().is_some() {
                    // A failed tick is counted and logged by the goal.
                    let _ = locked(goal).beat();
                }
                due = Instant::now() + pace;
            }
            Ok(Told::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
}

/// One task turn on its lane, over the fleet's own prompt path: the rules, the cards and the write claims apply.
fn turn(lanes: Option<LaneManager>, ticket: DispatchTicket, tell: mpsc::Sender<Told>) {
    let thread = thread::Builder::new().name("fleet goal turn".into());
    let started = thread.spawn(move || {
        let outcome = lanes.map_or_else(
            || Err("the agents are not running here".to_owned()),
            |lanes| say(&lanes, &ticket),
        );
        // The goal's thread is gone only when the engine ends.
        let _ = tell.send(Told::Ended(ticket, outcome));
    });
    if let Err(e) = started {
        log(format_args!("fleet goal: a task turn did not start: {e}"));
    }
}

/// The turn's answer, or the error it ended with.
fn say(lanes: &LaneManager, ticket: &DispatchTicket) -> AosTurnOutcome {
    let heard = Arc::new(Mutex::new((String::new(), String::new())));
    let writes = Arc::clone(&heard);
    let sink: Sink = Arc::new(move |event| {
        let mut heard = writes.lock().unwrap_or_else(PoisonError::into_inner);
        match event {
            LaneEvent::Token(text) => heard.0.push_str(text),
            LaneEvent::Error(message) => heard.1.clone_from(message),
            _ => {}
        }
    });
    let dispatch = &ticket.dispatch;
    lanes.prompt(&dispatch.lane_id, &dispatch.text, &sink, Vec::new());
    let heard = heard.lock().unwrap_or_else(PoisonError::into_inner);
    let (text, error) = &*heard;
    if error.is_empty() {
        Ok(text.clone())
    } else {
        Err(error.clone())
    }
}

impl Local for FleetGoalGroup {
    fn group(&self) -> &'static str {
        "fleet-goal"
    }

    fn needs_workspace(&self) -> bool {
        false
    }

    fn answer(&self, asked: &Asked<'_>, body: &[u8]) -> Outcome {
        let field = |body: &Value, name: &str| body.get(name).cloned().unwrap_or(Value::Null);
        let answer = match (asked.method, asked.path) {
            ("GET", "/api/fleet/goal") => {
                return Outcome::data(&locked(&self.goal()).snapshot());
            }
            ("POST", "/api/fleet/goal") => self.change(body, FleetGoal::set),
            ("POST", "/api/fleet/goal/criterion") => self.change(body, |goal, b| {
                goal.criterion(&field(b, "id"), &field(b, "met"))
            }),
            ("POST", "/api/fleet/goal/control") => {
                self.change(body, |goal, b| goal.control(&field(b, "action")))
            }
            ("POST", "/api/fleet/goal/task") => self.change(body, FleetGoal::add_task),
            ("POST", "/api/fleet/goal/task/check") => self.change(body, |goal, b| {
                goal.task_check(
                    &field(b, "taskId"),
                    &field(b, "checkId"),
                    &field(b, "passed"),
                )
            }),
            ("POST", "/api/fleet/goal/task/cancel") => {
                self.change(body, |goal, b| goal.cancel_task(&field(b, "taskId")))
            }
            _ => return Outcome::error(StatusCode::NOT_FOUND, "not found"),
        };
        answer.unwrap_or_else(|refused| refused)
    }
}
