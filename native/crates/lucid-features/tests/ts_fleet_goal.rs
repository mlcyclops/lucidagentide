// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `desktop/fleet_goal.test.ts` (P-AOS.1, P-AOS.2) plus the disk and dispatch edges it does not name.
//! TS awaits the dispatch promise; here the test reports each turn's end itself.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use lucid_features::aos::{AosGoalStatus, AosHeartbeatStatus, AosLaneInput, AosTaskStatus};
use lucid_features::fleet_goal::{DispatchTicket, FleetGoal, FleetGoalDeps, MAX_GOAL_FILE_BYTES};
use serde_json::{Value, json};

/// A directory that is removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("lucid-goal-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a temp dir");
        Self(dir)
    }

    fn file(&self) -> PathBuf {
        self.0.join("goal.json")
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

type Sent = Arc<Mutex<Vec<DispatchTicket>>>;
type Clock = Arc<Mutex<f64>>;
type Lanes = Arc<Mutex<Result<Vec<AosLaneInput>, String>>>;

#[derive(Clone, Copy, PartialEq)]
enum Prompting {
    Possible,
    Impossible,
}

struct Engine {
    now: Clock,
    lanes: Lanes,
    sent: Sent,
    dir: TempDir,
}

impl Engine {
    fn new(lanes: Vec<AosLaneInput>) -> Self {
        Self {
            now: Arc::new(Mutex::new(1_000_000.0)),
            lanes: Arc::new(Mutex::new(Ok(lanes))),
            sent: Sent::default(),
            dir: TempDir::new(),
        }
    }

    fn make_at(&self, path: &Path, prompting: Prompting) -> FleetGoal {
        let (now, lanes, sent) = (
            Arc::clone(&self.now),
            Arc::clone(&self.lanes),
            Arc::clone(&self.sent),
        );
        let dispatch: Box<dyn FnMut(DispatchTicket) + Send> =
            Box::new(move |t| sent.lock().expect("unpoisoned").push(t));
        FleetGoal::new(FleetGoalDeps {
            lanes: Box::new(move || lanes.lock().expect("unpoisoned").clone()),
            dispatch: (prompting == Prompting::Possible).then_some(dispatch),
            now: Box::new(move || *now.lock().expect("unpoisoned")),
            path: path.to_owned(),
        })
    }

    fn make(&self) -> FleetGoal {
        self.make_at(&self.dir.file(), Prompting::Possible)
    }

    fn take(&self) -> Vec<DispatchTicket> {
        std::mem::take(&mut *self.sent.lock().expect("unpoisoned"))
    }
}

/// A lane; `working` is mid turn.
fn lane(id: &str, name: &str, status: &str) -> AosLaneInput {
    AosLaneInput {
        id: id.to_owned(),
        name: name.to_owned(),
        status: status.to_owned(),
        busy: status == "working",
        last_activity_at: 1_000_000.0,
        cost: 0.0,
    }
}

fn idle() -> AosLaneInput {
    lane("a", "api", "awaiting-input")
}

fn input() -> Value {
    json!({ "title": "ship the beta", "criteria": ["tests green", "notes written"], "maxUsd": 20, "maxHours": 8 })
}

fn task(title: &str, checks: &Value) -> Value {
    json!({ "title": title, "prompt": "fix the dock", "outputContract": "a green test", "checks": checks, "assignee": "a", "dependsOn": [] })
}

#[test]
fn ts_a_goal_survives_an_engine_restart_and_only_one_is_open() {
    let e = Engine::new(vec![]);
    let mut a = e.make();
    a.set(&input()).unwrap();
    assert_eq!(
        a.set(&input()).unwrap_err(),
        "A fleet goal is already open. Cancel it before setting a new one."
    );
    let b = e.make(); // a fresh engine reads the same file
    let goal = b.snapshot().goal.unwrap();
    assert_eq!(goal.title, "ship the beta");
    assert!(
        goal.id.starts_with("goal-") && goal.id.len() == 41,
        "{}",
        goal.id
    );
    let criteria: Vec<&str> = goal.criteria.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(criteria, ["tests green", "notes written"]);
}

#[test]
fn ts_the_last_criterion_achieves_the_goal_and_dismissing_removes_the_file() {
    let e = Engine::new(vec![]);
    let mut g = e.make();
    g.set(&input()).unwrap();
    g.criterion(&json!("c1"), &json!(true)).unwrap();
    let r = g.criterion(&json!("c2"), &json!(true)).unwrap();
    assert_eq!(r.goal.unwrap().status, AosGoalStatus::Achieved);
    assert_eq!(r.heartbeat.status, AosHeartbeatStatus::Stopped);
    g.control(&json!("dismiss")).unwrap();
    assert!(!e.dir.file().exists());
    assert!(e.make().snapshot().goal.is_none());
}

#[test]
fn ts_a_torn_goal_file_is_no_goal() {
    let e = Engine::new(vec![]);
    std::fs::write(e.dir.file(), "{\"id\":\"goal-1\",\"title\":").unwrap();
    assert!(e.make().snapshot().goal.is_none());
}

#[test]
fn an_unreadable_oversized_or_special_goal_file_is_no_goal() {
    let e = Engine::new(vec![]);
    e.make().set(&input()).unwrap();
    let mut text = std::fs::read_to_string(e.dir.file()).unwrap();
    text.push_str(&" ".repeat(MAX_GOAL_FILE_BYTES));
    std::fs::write(e.dir.file(), text).unwrap();
    assert!(e.make().snapshot().goal.is_none());
    // A directory, and on unix a FIFO nobody writes to: neither is read, and neither hangs.
    assert!(
        e.make_at(&e.dir.0, Prompting::Possible)
            .snapshot()
            .goal
            .is_none()
    );
    #[cfg(unix)]
    {
        let fifo = e.dir.0.join("fifo");
        let made = std::process::Command::new("mkfifo").arg(&fifo).status();
        assert!(made.unwrap().success());
        assert!(
            e.make_at(&fifo, Prompting::Possible)
                .snapshot()
                .goal
                .is_none()
        );
    }
}

#[test]
fn a_goal_that_cannot_be_saved_is_refused_and_not_adopted() {
    let e = Engine::new(vec![]);
    let mut g = e.make_at(
        &e.dir.0.join("no-such-dir").join("goal.json"),
        Prompting::Possible,
    );
    let refused = g.set(&input()).unwrap_err();
    assert!(
        refused.starts_with("Could not save the fleet goal: "),
        "{refused}"
    );
    assert!(g.snapshot().goal.is_none());
}

#[test]
fn the_goal_file_is_private_and_reads_as_the_ts_one() {
    let e = Engine::new(vec![idle()]);
    e.make().set(&input()).unwrap();
    // Unix file modes only; Windows has none, as in the original.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(e.dir.file())
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    let text = std::fs::read_to_string(e.dir.file()).unwrap();
    assert!(text.starts_with("{\n  \"id\": \"goal-"), "{text}");
    assert!(text.contains("\"createdAt\": 1000000,"), "{text}");
}

#[test]
fn ts_the_heartbeat_beats_from_the_first_tick_and_a_pause_holds_the_goal() {
    let e = Engine::new(vec![lane("a", "a", "working")]);
    let mut g = e.make();
    g.beat().unwrap();
    assert_eq!(g.snapshot().heartbeat.seq, 1);
    assert_eq!(
        g.snapshot().heartbeat.ts.to_bits(),
        1_000_000.0_f64.to_bits()
    );
    g.set(&input()).unwrap();
    g.control(&json!("pause")).unwrap();
    *e.now.lock().unwrap() += 10_000.0;
    g.beat().unwrap();
    assert_eq!(g.snapshot().heartbeat.status, AosHeartbeatStatus::Paused);
    assert_eq!(g.snapshot().goal.unwrap().status, AosGoalStatus::Active);
    assert_eq!(g.snapshot().elapsed_s.to_bits(), 10.0_f64.to_bits());
    let r = g.control(&json!("resume")).unwrap();
    assert_eq!(r.heartbeat.status, AosHeartbeatStatus::Running);
}

#[test]
fn a_beat_that_cannot_observe_the_lanes_counts_an_error() {
    let e = Engine::new(vec![]);
    let mut g = e.make();
    *e.lanes.lock().unwrap() = Err("fleet is gone".to_owned());
    assert_eq!(g.beat(), Err("fleet is gone".to_owned()));
    assert_eq!(g.beat(), Err("fleet is gone".to_owned()));
    assert_eq!(g.snapshot().heartbeat.consecutive_errors, 2);
    assert_eq!(g.snapshot().heartbeat.seq, 0);
    assert_eq!(g.set(&input()).unwrap_err(), "fleet is gone");
    *e.lanes.lock().unwrap() = Ok(vec![]);
    g.beat().unwrap();
    assert_eq!(g.snapshot().heartbeat.consecutive_errors, 0);
}

#[test]
fn route_values_of_the_wrong_shape_are_refused() {
    let e = Engine::new(vec![idle()]);
    let mut g = e.make();
    assert_eq!(
        g.criterion(&json!(1), &json!(true)).unwrap_err(),
        "criterion needs an id and met: true|false"
    );
    assert_eq!(
        g.criterion(&json!("c1"), &json!("yes")).unwrap_err(),
        "criterion needs an id and met: true|false"
    );
    assert_eq!(
        g.control(&json!("destroy")).unwrap_err(),
        "action must be pause, resume, cancel, or dismiss"
    );
    assert_eq!(
        g.task_check(&json!("t-1"), &json!("k1"), &json!(1))
            .unwrap_err(),
        "check needs taskId, checkId and passed: true|false"
    );
    assert_eq!(
        g.cancel_task(&Value::Null).unwrap_err(),
        "cancel needs a taskId"
    );
    assert_eq!(
        g.add_task(&task("fix", &json!(["x"]))).unwrap_err(),
        "Set a fleet goal first: tasks belong to the open goal."
    );
}

#[test]
fn ts_a_task_runs_end_to_end_through_the_dispatch_seam() {
    let e = Engine::new(vec![idle()]);
    let mut g = e.make();
    g.set(&input()).unwrap();
    g.add_task(&task("fix", &json!(["$ bun test", "rows render"])))
        .unwrap();
    let first_line = |t: &DispatchTicket| t.dispatch.text.lines().next().unwrap().to_owned();
    let mut work = e.take();
    assert_eq!(work.len(), 1);
    let work = work.remove(0);
    assert_eq!(
        first_line(&work),
        "[Fleet goal \"ship the beta\", task t-1: fix]"
    );
    g.turn_ended(work, &Ok("Fixed it.".to_owned())).unwrap();
    let mut verify = e.take();
    assert_eq!(verify.len(), 1);
    let verify = verify.remove(0);
    assert!(first_line(&verify).starts_with("[Task t-1 verification] You are verifying"));
    let reply = r#"{"checks":[{"id":"k1","pass":true,"detail":"exit 0"}]}"#;
    g.turn_ended(verify, &Ok(reply.to_owned())).unwrap();
    assert_eq!(
        g.snapshot().goal.unwrap().tasks[0].status,
        AosTaskStatus::NeedsReview
    );
    let done = g
        .task_check(&json!("t-1"), &json!("k2"), &json!(true))
        .unwrap();
    assert_eq!(done.goal.unwrap().tasks[0].status, AosTaskStatus::Done);
    // The outcome was saved: a fresh engine reads it.
    assert_eq!(
        e.make().snapshot().goal.unwrap().tasks[0].status,
        AosTaskStatus::Done
    );
}

#[test]
fn ts_an_outcome_after_its_goal_was_replaced_is_dropped() {
    let e = Engine::new(vec![idle()]);
    let mut g = e.make();
    g.set(&input()).unwrap();
    g.add_task(&task("fix", &json!(["looks right"]))).unwrap();
    let old = e.take().remove(0);
    g.control(&json!("cancel")).unwrap();
    g.control(&json!("dismiss")).unwrap();
    g.set(&input()).unwrap();
    g.add_task(&task("other", &json!(["looks right"]))).unwrap();
    let before = g.snapshot().goal.unwrap().tasks[0].clone();
    assert_eq!(before.status, AosTaskStatus::Running);
    g.turn_ended(old, &Ok("late result from the old goal".to_owned()))
        .unwrap();
    assert_eq!(g.snapshot().goal.unwrap().tasks[0], before);
}

#[test]
fn a_restart_retries_the_turn_it_lost() {
    let e = Engine::new(vec![idle()]);
    let mut g = e.make();
    g.set(&input()).unwrap();
    g.add_task(&task("fix", &json!(["looks right"]))).unwrap();
    drop(g);
    let task = e.make().snapshot().goal.unwrap().tasks[0].clone();
    assert_eq!(task.status, AosTaskStatus::Ready);
    assert_eq!(
        task.last_failure.as_deref(),
        Some("the engine restarted during this task's turn")
    );
}

#[test]
fn without_a_way_to_prompt_a_task_uses_up_its_attempts() {
    let e = Engine::new(vec![idle()]);
    let mut g = e.make_at(&e.dir.file(), Prompting::Impossible);
    g.set(&input()).unwrap();
    let r = g.add_task(&task("fix", &json!(["looks right"]))).unwrap();
    let task = &r.goal.unwrap().tasks[0];
    assert_eq!(task.status, AosTaskStatus::Failed);
    assert_eq!(task.attempts, 2);
    assert_eq!(
        task.last_failure.as_deref(),
        Some("the agent's turn failed: this engine cannot prompt agents")
    );
}

#[test]
fn a_person_cancels_a_task() {
    let e = Engine::new(vec![idle()]);
    let mut g = e.make();
    g.set(&input()).unwrap();
    g.add_task(&task("fix", &json!(["looks right"]))).unwrap();
    let r = g.cancel_task(&json!("t-1")).unwrap();
    assert_eq!(r.goal.unwrap().tasks[0].status, AosTaskStatus::Cancelled);
    assert_eq!(
        g.cancel_task(&json!("t-1")).unwrap_err(),
        "The task is already cancelled."
    );
}

/// The status of the first task in the goal file, read as bytes: no engine gets to repair it first.
fn saved_status(path: &Path) -> Value {
    let text = std::fs::read_to_string(path).expect("a goal file");
    let goal: Value = serde_json::from_str(&text).expect("JSON");
    goal["tasks"][0]["status"].clone()
}

#[test]
fn a_turns_outcome_is_saved_when_it_is_reported() {
    let e = Engine::new(vec![idle()]);
    let mut g = e.make();
    g.set(&input()).unwrap();
    g.add_task(&task("fix", &json!(["looks right"]))).unwrap();
    let work = e.take().remove(0);
    g.turn_ended(work, &Ok("Fixed it.".to_owned())).unwrap();
    assert_eq!(saved_status(&e.dir.file()), "needs_review");
}

#[test]
fn a_restart_saves_the_tasks_it_recovered() {
    let e = Engine::new(vec![idle()]);
    let mut g = e.make();
    g.set(&input()).unwrap();
    g.add_task(&task("fix", &json!(["looks right"]))).unwrap();
    drop(g);
    assert_eq!(saved_status(&e.dir.file()), "running");
    drop(e.make());
    assert_eq!(saved_status(&e.dir.file()), "ready");
}

#[test]
fn a_dismiss_that_cannot_delete_the_file_is_refused() {
    let e = Engine::new(vec![]);
    let mut g = e.make();
    g.set(&input()).unwrap();
    g.control(&json!("cancel")).unwrap();
    // A directory where the file was: removing it as a file fails.
    std::fs::remove_file(e.dir.file()).unwrap();
    std::fs::create_dir(e.dir.file()).unwrap();
    let refused = g.control(&json!("dismiss")).unwrap_err();
    assert!(
        refused.starts_with("Could not save the fleet goal: "),
        "{refused}"
    );
    assert!(g.snapshot().goal.is_some());
}
