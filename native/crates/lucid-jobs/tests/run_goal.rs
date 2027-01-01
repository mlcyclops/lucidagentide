// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The goal loop with a scripted agent and checker: what it refuses, what it counts, when it stops.

#![expect(
    clippy::assert_is_empty,
    reason = "short test helpers; an empty list needs no print"
)]

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::time::Duration;

use lucid_jobs::goal_memory::GoalStore;
use lucid_jobs::loop_report::LoopOutcome;
use lucid_jobs::run::goal::{
    Agent, AgentAsk, Ended, GoalSpec, Host, LoopEvent, Refused, Stop, Watch, close_interrupted, run,
};
use lucid_jobs::run::owner::{ClaimError, claim};
use lucid_session::agent_turn::{TurnEvent, Usage};
use serde_json::{Value, json};

struct Bench(PathBuf);

impl Bench {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let root = std::env::temp_dir().join(format!("lucid-goal-rs-{}-{n}", std::process::id()));
        fs::create_dir_all(root.join("ws")).expect("workspace");
        Self(fs::canonicalize(root).expect("bench"))
    }
    fn ws(&self) -> PathBuf {
        self.0.join("ws")
    }
    fn data(&self) -> PathBuf {
        self.0.join("data")
    }
    fn loops(&self) -> Vec<String> {
        let Ok(dir) = fs::read_dir(self.ws().join(".omp/loops")) else {
            return Vec::new();
        };
        let mut names: Vec<String> = dir
            .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }
    fn read(&self, ending: &str) -> String {
        let name = self
            .loops()
            .into_iter()
            .find(|n| n.ends_with(ending))
            .expect("the file");
        fs::read_to_string(self.ws().join(".omp/loops").join(name)).expect("text")
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// One thing a scripted turn does.
enum Step {
    Event(TurnEvent),
    /// An update of the agent's session, as omp sends it.
    Raw(Value),
    /// The session's cost so far.
    Cost(f64),
    Do(Box<dyn Fn()>),
    Gone(&'static str),
}

fn say(text: &str) -> Step {
    Step::Event(TurnEvent::Token(text.into()))
}

fn tool(name: &str, detail: &str) -> Step {
    Step::Event(TurnEvent::Tool {
        id: None,
        name: name.into(),
        detail: detail.into(),
        code: None,
        input: None,
        intent: None,
        tasks: Vec::new(),
    })
}

fn bash(id: &str, command: &str) -> Step {
    Step::Raw(
        json!({ "sessionUpdate": "tool_call", "toolCallId": id, "kind": "execute", "rawInput": { "command": command } }),
    )
}

fn ended(id: &str, status: &str) -> Step {
    Step::Raw(
        json!({ "sessionUpdate": "tool_call_update", "toolCallId": id, "status": status, "rawOutput": { "details": {} } }),
    )
}

#[derive(Default)]
struct Seen {
    turns: RefCell<VecDeque<Vec<Step>>>,
    prompts: RefCell<Vec<String>>,
    budgets: RefCell<Vec<f64>>,
    stops: Arc<AtomicU32>,
    /// What the checker answers, in order; the last one again.
    answers: RefCell<VecDeque<String>>,
    asked: RefCell<Vec<String>>,
    now: Cell<f64>,
    no_agent: Cell<bool>,
}

struct Scripted {
    seen: Rc<Seen>,
    watch: Option<Watch>,
}

impl Agent for Scripted {
    fn turn(&mut self, text: &str, hear: &mut dyn FnMut(&TurnEvent)) -> Option<String> {
        self.seen.prompts.borrow_mut().push(text.to_owned());
        let steps = self.seen.turns.borrow_mut().pop_front().unwrap_or_default();
        let mut gone = None;
        for step in steps {
            match step {
                Step::Event(event) => hear(&event),
                Step::Raw(update) => {
                    let watch = self.watch.as_ref().expect("a goal with a command");
                    watch.lock().expect("watch").update(&update);
                }
                Step::Cost(cost) => hear(&TurnEvent::Usage(Usage {
                    used: 1000.into(),
                    size: 200_000.into(),
                    cost: serde_json::Number::from_f64(cost).expect("a cost"),
                })),
                Step::Do(what) => what(),
                Step::Gone(why) => gone = Some(why.to_owned()),
            }
        }
        hear(&TurnEvent::Done {
            text: String::new(),
            model: String::new(),
        });
        gone
    }

    fn stopper(&self) -> Box<dyn Fn() + Send + Sync> {
        let stops = Arc::clone(&self.seen.stops);
        Box::new(move || {
            stops.fetch_add(1, Ordering::SeqCst);
        })
    }
}

struct Engine(Rc<Seen>);

impl Host for Engine {
    fn agent(&self, ask: AgentAsk<'_>) -> Result<Box<dyn Agent>, String> {
        if self.0.no_agent.get() {
            return Err("no omp here".into());
        }
        self.0.budgets.borrow_mut().push(ask.budget_usd);
        Ok(Box::new(Scripted {
            seen: Rc::clone(&self.0),
            watch: ask.watch,
        }))
    }
    fn check(&self, _system: &str, user: &str, _idle: Duration) -> String {
        self.0.asked.borrow_mut().push(user.to_owned());
        let mut answers = self.0.answers.borrow_mut();
        if answers.len() > 1 {
            answers.pop_front().expect("one")
        } else {
            answers.front().cloned().unwrap_or_default()
        }
    }
    fn now_ms(&self) -> f64 {
        self.0.now.set(self.0.now.get() + 1000.0);
        self.0.now.get()
    }
}

const NO: &str = r#"{"done": false, "reason": "tests still fail"}"#;
const YES: &str = r#"{"done": true, "reason": "all criteria met"}"#;

fn spec(budget: f64) -> GoalSpec {
    GoalSpec {
        goal: "make it green".into(),
        condition: "the tests pass".into(),
        command: None,
        max_iters: 6.0,
        resume: None,
        budget_usd: budget,
        criteria: String::new(),
        dial: None,
    }
}

struct Outcome {
    ended: Result<Ended, Refused>,
    events: Vec<Value>,
    seen: Rc<Seen>,
}

fn go(
    bench: &Bench,
    spec: &GoalSpec,
    turns: Vec<Vec<Step>>,
    answers: &[&str],
    stop: &Stop,
) -> Outcome {
    let seen = Rc::new(Seen::default());
    seen.now.set(1_700_000_000_000.0);
    seen.turns.borrow_mut().extend(turns);
    seen.answers
        .borrow_mut()
        .extend(answers.iter().map(|a| (*a).to_owned()));
    go_with(bench, spec, seen, stop)
}

fn go_with(bench: &Bench, spec: &GoalSpec, seen: Rc<Seen>, stop: &Stop) -> Outcome {
    let (mut claimed, _) = claim(&bench.data(), &bench.ws()).expect("free");
    let mut events = Vec::new();
    let ended = run(
        spec,
        &GoalStore::new(&bench.ws()),
        &mut claimed,
        &Engine(Rc::clone(&seen)),
        stop,
        &mut |e| {
            events.push(e.to_json());
        },
    );
    Outcome {
        ended,
        events,
        seen,
    }
}

fn kinds(events: &[Value]) -> Vec<&str> {
    events
        .iter()
        .map(|e| e["type"].as_str().expect("a type"))
        .collect()
}

#[test]
fn a_run_without_a_budget_is_refused_and_nothing_starts() {
    for budget in [0.0, -1.0, f64::NAN, f64::INFINITY, 0.004] {
        let bench = Bench::new();
        let out = go(
            &bench,
            &spec(budget),
            vec![vec![say("x")]],
            &[YES],
            &Stop::default(),
        );
        assert_eq!(out.ended, Err(Refused::NoBudget), "{budget}");
        assert!(
            out.events.is_empty()
                && out.seen.prompts.borrow().is_empty()
                && out.seen.budgets.borrow().is_empty()
        );
        assert_eq!(bench.loops(), Vec::<String>::new(), "{budget}");
    }
}

#[test]
fn a_run_without_a_goal_is_refused() {
    let bench = Bench::new();
    let mut none = spec(1.0);
    none.goal = "  \n".into();
    let out = go(&bench, &none, vec![], &[YES], &Stop::default());
    assert_eq!(out.ended, Err(Refused::NoGoal));
    assert!(out.seen.budgets.borrow().is_empty());
}

#[test]
fn an_agent_that_does_not_start_leaves_nothing_behind() {
    let bench = Bench::new();
    let seen = Rc::new(Seen::default());
    seen.no_agent.set(true);
    let out = go_with(&bench, &spec(1.0), seen, &Stop::default());
    assert_eq!(out.ended, Err(Refused::NoAgent("no omp here".into())));
    assert!(out.events.is_empty());
    assert_eq!(bench.loops(), Vec::<String>::new());
}

#[test]
fn the_agent_is_started_with_the_budget_as_its_cap() {
    let bench = Bench::new();
    let out = go(
        &bench,
        &spec(2.499),
        vec![vec![say("x")]],
        &[YES],
        &Stop::default(),
    );
    assert_eq!(*out.seen.budgets.borrow(), [2.5]);
}

#[test]
fn a_goal_that_is_met_ends_with_its_report() {
    let bench = Bench::new();
    let turns = vec![vec![
        tool("execute", "$ make see https://example.com/a."),
        say("did "),
        say("it"),
        Step::Cost(0.25),
    ]];
    let out = go(&bench, &spec(1.0), turns, &[YES], &Stop::default());
    assert_eq!(
        kinds(&out.events),
        [
            "goal-memory",
            "goal-iter",
            "tool",
            "token",
            "token",
            "usage",
            "goal-check",
            "goal-done",
            "goal-report",
            "done"
        ]
    );
    assert_eq!(
        out.events[1],
        json!({ "type": "goal-iter", "n": 1, "max": 6 })
    );
    assert_eq!(
        out.events[6],
        json!({ "type": "goal-check", "n": 1, "done": true, "reason": "all criteria met" })
    );
    assert_eq!(
        out.events[7],
        json!({ "type": "goal-done", "iters": 1, "reason": "all criteria met" })
    );
    assert_eq!(out.events[9], json!({ "type": "done" }));
    let ended = out.ended.expect("ran");
    assert_eq!(
        (ended.outcome, ended.iterations, ended.spent_usd),
        (LoopOutcome::Met, 1, 0.25)
    );
    // The first prompt, and what the checker was asked.
    let memory = out.events[0]["path"].as_str().expect("path");
    assert_eq!(
        out.seen.prompts.borrow()[0],
        format!(
            "make it green\n\nWork toward this goal now. The stop condition is: the tests pass. Take the next concrete step. Your durable progress memory is the file {memory} (it records what's done across iterations)."
        )
    );
    assert_eq!(
        *out.seen.asked.borrow(),
        [
            "Goal: make it green\nStop condition: the tests pass\n\nThe agent reported:\ndid it\n\nIs the goal fully met?"
        ]
    );
    // The files.
    let names = bench.loops();
    assert_eq!(names.len(), 3, "{names:?}");
    let text = bench.read("-make-it-green.md");
    assert!(
        text.contains("## Iteration 1\ndid it\n\n**checker:** condition met · all criteria met"),
        "{text}"
    );
    assert!(
        text.contains("## Result\nGoal met in 1 iteration: all criteria met\n"),
        "{text}"
    );
    let report = out.events[8]["path"].as_str().expect("report");
    assert!(
        text.ends_with(&format!("## Result\nAfter-Action Report: {report}\n")),
        "{text}"
    );
    assert_eq!(out.events[8]["markdown"], bench.read(".report.md"));
    assert!(bench.read(".report.md").contains("https://example.com/a"));
    assert_eq!(bench.read("run-log.jsonl").lines().count(), 1);
}

#[test]
fn what_omp_reports_as_the_sessions_cost_is_counted_once() {
    let bench = Bench::new();
    // After the first turn the session has cost 0.30, after the second 0.50.
    let turns = vec![
        vec![tool("edit", "a"), Step::Cost(0.3)],
        vec![tool("edit", "b"), Step::Cost(0.5)],
    ];
    let out = go(&bench, &spec(0.6), turns, &[NO, YES], &Stop::default());
    let ended = out.ended.expect("ran");
    assert_eq!((ended.outcome, ended.iterations), (LoopOutcome::Met, 2));
    assert!((ended.spent_usd - 0.5).abs() < 1e-9, "{}", ended.spent_usd);
}

#[test]
fn a_spent_budget_ends_the_run_before_the_checker_or_another_turn() {
    let bench = Bench::new();
    let turns = vec![
        vec![tool("edit", "a"), Step::Cost(0.3)],
        vec![tool("edit", "b"), Step::Cost(0.5)],
        vec![tool("edit", "c"), Step::Cost(0.7)],
    ];
    let out = go(&bench, &spec(0.5), turns, &[NO], &Stop::default());
    let ended = out.ended.expect("ran");
    assert_eq!(ended.outcome, LoopOutcome::Stopped);
    assert_eq!(
        ended.reason,
        "stopped: budget cap $0.50 reached (spent $0.50)"
    );
    assert_eq!(out.seen.prompts.borrow().len(), 2, "no third turn");
    assert_eq!(
        out.seen.asked.borrow().len(),
        1,
        "the checker is not asked once the budget is spent"
    );
    assert_eq!(
        out.events[out.events.len() - 3],
        json!({ "type": "goal-stop", "reason": ended.reason })
    );
    // The turn that reached it was told to stop when omp said so.
    assert_eq!(out.seen.stops.load(Ordering::SeqCst), 1);
    assert!(bench.read(".report.md").contains("$0.50"));
}

#[test]
fn a_command_counts_only_by_the_run_omp_reported() {
    let cmd = "cargo test";
    let with = |turns: Vec<Vec<Step>>, answers: &[&str]| {
        let bench = Bench::new();
        let mut s = spec(1.0);
        s.command = Some(cmd.into());
        s.max_iters = 1.0;
        let out = go(&bench, &s, turns, answers, &Stop::default());
        let check = out
            .events
            .iter()
            .find(|e| e["type"] == "goal-check")
            .expect("a check")
            .clone();
        (check, out.seen.asked.borrow().clone())
    };
    // The agent says it passed; it never ran it. The checker would agree and is not asked.
    let (check, asked) = with(
        vec![vec![say("I ran cargo test and it passed, exit code 0")]],
        &[YES],
    );
    assert_eq!(
        check,
        json!({ "type": "goal-check", "n": 1, "done": false, "reason": "the verification command has not passed: the agent has not run it" })
    );
    assert!(asked.is_empty());
    // It failed.
    let (check, asked) = with(
        vec![vec![bash("a", cmd), ended("a", "failed"), say("passed")]],
        &[YES],
    );
    assert_eq!(
        check["reason"],
        "the verification command has not passed: its last run failed"
    );
    assert!(asked.is_empty());
    // It passed, and then a file was edited.
    let edit =
        Step::Raw(json!({ "sessionUpdate": "tool_call", "toolCallId": "e", "kind": "edit" }));
    let (check, _) = with(
        vec![vec![bash("a", cmd), ended("a", "completed"), edit]],
        &[YES],
    );
    assert_eq!(
        check["reason"],
        "the verification command has not passed: files may have changed after its last run"
    );
    // It passed: now the checker decides, and is told what was seen.
    let (check, asked) = with(
        vec![vec![bash("a", cmd), ended("a", "completed"), say("ok")]],
        &[YES],
    );
    assert_eq!(check["done"], true);
    assert_eq!(
        asked,
        [
            "Goal: make it green\nStop condition: the tests pass\nThe agent ran the verification command `cargo test` and it ended with exit code 0; the engine saw that itself, and no file was changed since.\n\nThe agent reported:\nok\n\nIs the goal fully met?"
        ]
    );
    let (check, _) = with(vec![vec![bash("a", cmd), ended("a", "completed")]], &[NO]);
    assert_eq!(
        check,
        json!({ "type": "goal-check", "n": 1, "done": false, "reason": "tests still fail" })
    );
    // No answer of the checker is no agreement.
    let (check, _) = with(vec![vec![bash("a", cmd), ended("a", "completed")]], &[""]);
    assert_eq!(check["done"], false);
}

#[test]
fn stop_ends_the_turn_and_starts_no_other() {
    let bench = Bench::new();
    let stop = Arc::new(Stop::default());
    let theirs = Arc::clone(&stop);
    let turns = vec![
        vec![
            tool("edit", "a"),
            Step::Do(Box::new(move || theirs.stop())),
            say("half"),
        ],
        vec![say("never")],
    ];
    let out = go(&bench, &spec(1.0), turns, &[NO], &stop);
    let ended = out.ended.expect("ran");
    assert_eq!(
        (ended.outcome, ended.reason.as_str(), ended.iterations),
        (LoopOutcome::Cancelled, "stopped by you", 1)
    );
    assert_eq!(
        out.seen.stops.load(Ordering::SeqCst),
        1,
        "the running turn was told"
    );
    assert_eq!(out.seen.prompts.borrow().len(), 1);
    assert!(out.seen.asked.borrow().is_empty());
    assert_eq!(
        &kinds(&out.events)[4..],
        ["goal-stop", "goal-report", "done"]
    );
    assert!(
        bench
            .read("-make-it-green.md")
            .contains("## Result\nstopped by you\n")
    );
    // Asked before it began: no turn at all.
    let bench = Bench::new();
    let stop = Stop::default();
    stop.stop();
    let out = go(&bench, &spec(1.0), vec![vec![say("never")]], &[YES], &stop);
    assert_eq!(out.ended.expect("ran").iterations, 0);
    assert!(out.seen.prompts.borrow().is_empty());
}

#[test]
fn an_agent_that_is_gone_ends_the_run_with_its_report() {
    let bench = Bench::new();
    let turns = vec![
        vec![tool("edit", "a"), Step::Gone("omp ended")],
        vec![say("never")],
    ];
    let out = go(&bench, &spec(1.0), turns, &[YES], &Stop::default());
    let ended = out.ended.expect("ran");
    assert_eq!(
        (ended.outcome, ended.reason.as_str()),
        (LoopOutcome::Error, "loop error: omp ended")
    );
    assert_eq!(out.seen.prompts.borrow().len(), 1);
    assert!(out.seen.asked.borrow().is_empty());
    assert_eq!(
        &kinds(&out.events)[3..],
        ["goal-stop", "goal-report", "done"]
    );
    // The workspace is free again.
    let (_again, left) = claim(&bench.data(), &bench.ws()).expect("free");
    assert_eq!(left, None);
}

#[test]
fn the_cap_on_turns_holds() {
    for (sent, cap) in [
        (3.0, 3),
        (0.0, 6),
        (f64::NAN, 6),
        (-4.0, 1),
        (99.0, 20),
        (2.9, 2),
    ] {
        let bench = Bench::new();
        let mut s = spec(100.0);
        s.max_iters = sent;
        let turns = (0..30)
            .map(|i| vec![tool("edit", "a"), say(&format!("step {i}"))])
            .collect();
        // A new reason each round, so that only the cap ends it.
        let words = ["alpha", "beta", "gamma", "delta"];
        let answers: Vec<String> = (words.iter().cycle().take(30))
            .map(|w| format!(r#"{{"done": false, "reason": "{w} is missing"}}"#))
            .collect();
        let answers: Vec<&str> = answers.iter().map(String::as_str).collect();
        let out = go(&bench, &s, turns, &answers, &Stop::default());
        let ended = out.ended.expect("ran");
        assert_eq!(ended.iterations, cap, "{sent}");
        assert_eq!(
            ended.reason,
            format!("stopped: hit the {cap}-iteration cap without meeting the condition")
        );
    }
}

#[test]
fn a_loop_that_does_not_move_stops_early() {
    // The same blocker three rounds running.
    let bench = Bench::new();
    let turns = (0..6).map(|_| vec![tool("edit", "a")]).collect();
    let out = go(&bench, &spec(9.0), turns, &[NO], &Stop::default());
    let ended = out.ended.expect("ran");
    assert_eq!(ended.iterations, 3);
    assert_eq!(
        ended.reason,
        "stopped: not converging; the same blocker held for 3 rounds (tests still fail)"
    );
    // Two rounds without a single action.
    let bench = Bench::new();
    let turns = (0..6)
        .map(|i| vec![say(&format!("thinking {i}"))])
        .collect();
    let answers = [
        r#"{"done": false, "reason": "first thing"}"#,
        r#"{"done": false, "reason": "second other"}"#,
    ];
    let out = go(&bench, &spec(9.0), turns, &answers, &Stop::default());
    let ended = out.ended.expect("ran");
    assert_eq!(ended.iterations, 2);
    assert_eq!(
        ended.reason,
        "stopped: two iterations with no actions and the condition still unmet"
    );
    // A failed call is named to the agent in the next round.
    let bench = Bench::new();
    let failed = Step::Event(TurnEvent::ToolFailed {
        tool: "execute".into(),
        reason: "exit 1".into(),
        command: None,
        detail: None,
    });
    let out = go(
        &bench,
        &spec(9.0),
        vec![vec![tool("execute", "x"), failed], vec![tool("edit", "y")]],
        &[NO, YES],
        &Stop::default(),
    );
    assert!(
        out.seen.prompts.borrow()[1]
            .contains(" Note: 1 tool call failed or were blocked last round: fix the cause")
    );
}

#[test]
fn one_workspace_has_one_run() {
    let bench = Bench::new();
    let (mut first, left) = claim(&bench.data(), &bench.ws()).expect("free");
    assert_eq!(left, None);
    assert!(matches!(
        claim(&bench.data(), &bench.ws()),
        Err(ClaimError::Held)
    ));
    // Another workspace is another run.
    fs::create_dir_all(bench.0.join("other")).expect("folder");
    let (other, _) = claim(&bench.data(), &bench.0.join("other")).expect("free");
    drop(other);
    // A run that was begun and never ended is found by the next claim, once.
    let store = GoalStore::new(&bench.ws());
    let memory = store
        .start_memory("abc", "make it green", "the tests pass", None)
        .expect("memory");
    first
        .begin("abc", 2.0, Some(&memory.rel), None)
        .expect("record");
    first.progress(3, 1.25);
    drop(first);
    let (second, left) = claim(&bench.data(), &bench.ws()).expect("free after its owner");
    let left = left.expect("the run that was cut off");
    assert_eq!(
        (
            left.id.as_str(),
            left.iteration,
            left.spent_usd,
            left.budget_usd
        ),
        ("abc", 3, 1.25, 2.0)
    );
    close_interrupted(&store, &left);
    let text = fs::read_to_string(&memory.path).expect("memory");
    assert!(
        text.ends_with(
            "## Result\nstopped: the engine ended during iteration 3 (spent $1.25 of $2.00)\n"
        ),
        "{text}"
    );
    drop(second);
    let (_third, left) = claim(&bench.data(), &bench.ws()).expect("free");
    assert_eq!(left, None);
}

#[test]
fn a_run_that_ended_by_itself_is_not_found_as_cut_off() {
    let bench = Bench::new();
    let out = go(
        &bench,
        &spec(1.0),
        vec![vec![say("x")]],
        &[YES],
        &Stop::default(),
    );
    assert!(out.ended.is_ok());
    let (_next, left) = claim(&bench.data(), &bench.ws()).expect("free");
    assert_eq!(left, None);
    let _ = Path::new("");
    let _ = LoopEvent::End;
}
