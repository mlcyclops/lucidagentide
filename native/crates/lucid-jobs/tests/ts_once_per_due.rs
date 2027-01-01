// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A job that is due runs once, whoever owns the list: the scheduler of `desktop/job_scheduler.ts`
//! run by Bun (`LUCID_TEST_BUN`, else `bun` on PATH) and the Rust one, as two processes on one list,
//! also when the owner changes while the job is due or runs. Overlap is the worst case: both look at
//! the list as its owner.

use std::fs;
use std::io::{BufRead as _, BufReader, Write as _};
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use lucid_jobs::scheduled::arm::ArmKey;
use lucid_jobs::scheduled::scheduler::{
    Allowed, Audit, Ended, Host, Lane, Recorded, Scheduler, Turn,
};
use lucid_jobs::scheduled::store::{Job, Store, local};
use serde_json::{Value, json};

const KEY: [u8; 32] = [7; 32];

/// A command per line on stdin. `tick` looks at the list once and answers `done <runs so far>`;
/// `hold` makes the next run wait for `go` and say `running` when it begins.
const SCRIPT: &str = r#"
import { join } from "node:path";
const [root] = process.argv.slice(2);
const { JobScheduler } = await import(join(root, "desktop/job_scheduler.ts"));
const { setArmKey } = await import(join(root, "desktop/job_wake.ts"));
const key = Buffer.alloc(32, 7);
setArmKey(() => key);
let runs = 0, held = false, go = null;
const lane = { id: "lane-1", name: "lane", cwd: process.env.HOME, model: "a/b", status: "idle", autoApprove: false };
const scheduler = new JobScheduler({
  lanes: async () => [lane], laneBusy: () => false, setAuto: () => {}, setModel: async () => ({ ok: true }),
  ledgerLookup: () => null, recover: async () => ({ ok: false }), cancel: () => {}, audit: () => {},
  prompt: async () => {
    runs += 1;
    if (!held) return;
    held = false;
    const wait = Promise.withResolvers();
    go = wait.resolve;
    console.log("running");
    await wait.promise;
  },
});
for await (const line of console) {
  if (line === "tick") scheduler.tick().then(() => console.log(`done ${runs}`));
  else if (line === "hold") held = true;
  else if (line === "go") go();
}
"#;

fn now() -> i64 {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("a clock");
    i64::try_from(since.as_millis()).expect("a time")
}

#[derive(Default)]
struct Held {
    running: Option<mpsc::Sender<()>>,
    go: Option<mpsc::Receiver<()>>,
    /// The next turn panics, as a fault in this program would.
    fault: bool,
    /// The error the next turn ends with.
    error: Option<String>,
}

struct Fake {
    /// Set while the list is another program's.
    lost: Arc<AtomicBool>,
    folder: String,
    runs: Arc<Mutex<u32>>,
    held: Arc<Mutex<Held>>,
}

impl Host for Fake {
    type Hold = ();

    fn hold(&self) -> Option<()> {
        (!self.lost.load(Ordering::SeqCst)).then_some(())
    }

    fn log(&self, line: &str) {
        writeln!(std::io::stderr(), "{line}").expect("stderr");
    }

    fn now(&self) -> i64 {
        now()
    }

    fn allowed(&self) -> Allowed {
        Allowed {
            enabled: true,
            wake: false,
            auto: false,
        }
    }

    fn arm_key(&self) -> Result<ArmKey, String> {
        Ok(ArmKey::new(KEY.to_vec(), true))
    }

    fn lanes(&self) -> Vec<Lane> {
        vec![Lane {
            id: "lane-1".to_owned(),
            name: "lane".to_owned(),
            cwd: self.folder.clone(),
            model: "a/b".to_owned(),
            status: "idle".to_owned(),
            auto_approve: false,
        }]
    }

    fn busy(&self, _: &str) -> bool {
        false
    }

    fn held_elsewhere(&self, _: &str) -> bool {
        false
    }

    fn session_elsewhere(&self, _: &str) -> bool {
        false
    }

    fn recorded(&self, _: Option<&str>, _: &str, _: &str) -> Option<Recorded> {
        None
    }

    fn recover(&self, _: &Recorded) -> Result<Lane, String> {
        Err("no".to_owned())
    }

    fn set_auto(&self, _: &str, _: bool) {}

    fn set_model(&self, _: &str, _: &str) -> Result<(), String> {
        Ok(())
    }

    fn prompt(&self, _: &str, _: &Job) -> Turn {
        *self.runs.lock().expect("runs") += 1;
        let held = std::mem::take(&mut *self.held.lock().expect("held"));
        assert!(!held.fault, "the turn fails as a fault would");
        if let (Some(running), Some(go)) = (held.running, held.go) {
            running.send(()).expect("the test waits");
            go.recv().expect("the test goes on");
        }
        Turn {
            error: held.error,
            answer: String::new(),
        }
    }

    fn cancel(&self, _: &str) {}

    fn report(&self, _: &Job, _: &Ended<'_>, _: &str) -> Result<(String, String), String> {
        Err("no report is asked for".to_owned())
    }

    fn own_report(&self, _: &str, _: i64) -> Option<String> {
        None
    }

    fn disarmed(&self, _: &Job) -> Value {
        json!({ "registered": false, "note": "switched off" })
    }

    fn audit(&self, _: &Audit<'_>) {}
}

struct Ts {
    child: Child,
    to: ChildStdin,
    from: BufReader<ChildStdout>,
}

impl Ts {
    fn start(dir: &Path) -> Self {
        let script = dir.join("scheduler.mjs");
        fs::write(&script, SCRIPT).expect("the script");
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let bun = std::env::var_os("LUCID_TEST_BUN").unwrap_or_else(|| "bun".into());
        let mut child = Command::new(bun)
            .args([&script, &repo])
            .env("HOME", dir)
            .env("USERPROFILE", dir)
            .env_remove("LUCID_SCHEDULED_JOBS_FILE")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("bun runs");
        let to = child.stdin.take().expect("stdin");
        let from = BufReader::new(child.stdout.take().expect("stdout"));
        Self { child, to, from }
    }

    fn say(&mut self, word: &str) {
        writeln!(self.to, "{word}").expect("bun listens");
    }

    fn hear(&mut self) -> String {
        let mut line = String::new();
        self.from.read_line(&mut line).expect("bun answers");
        line.trim().to_owned()
    }

    /// One tick; how often TypeScript has run a job.
    fn tick(&mut self) -> u32 {
        self.say("tick");
        self.runs()
    }

    fn runs(&mut self) -> u32 {
        let line = self.hear();
        line.strip_prefix("done ")
            .and_then(|n| n.parse().ok())
            .unwrap_or_else(|| panic!("bun said {line}"))
    }
}

impl Drop for Ts {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// An armed job whose one fire of the day was a minute ago.
fn due_job(folder: &str) -> Job {
    let at = now() - 60_000;
    #[expect(clippy::cast_precision_loss, clippy::as_conversions, reason = "ms")]
    let when = local(at as f64).expect("a time");
    let Value::Object(map) = json!({
        "id": "job_once", "name": "once a day", "prompt": "do it",
        "cron": format!("{} {} * * *", when.minute(), when.hour()),
        "target": { "name": "lane", "cwd": folder, "laneId": "lane-1" },
        "autoApprove": false, "maxMinutes": 5, "missed": "run-once", "armed": false,
        "createdAt": at - 3_600_000, "history": [],
    }) else {
        unreachable!("an object")
    };
    ArmKey::new(KEY.to_vec(), true)
        .arm(&Job(map))
        .expect("random bytes")
}

/// The one row of the history, as `(outcome, note, ended)`.
fn row_of(store: &Store) -> (String, String, bool) {
    let jobs = store.load();
    let history = jobs[0].history();
    assert_eq!(history.len(), 1, "{history:?}");
    let said = |key: &str| history[0][key].as_str().unwrap_or_default().to_owned();
    (
        said("outcome"),
        said("note"),
        history[0].get("endedAt").is_some(),
    )
}

#[test]
fn a_run_whose_end_cannot_be_recorded_is_closed_by_whoever_has_the_list_then() {
    let dir: PathBuf = std::env::temp_dir().join(format!("lucid-cut-off-{}", std::process::id()));
    let folder = dir.to_string_lossy().into_owned();
    fs::create_dir_all(dir.join(".omp")).expect("a test folder");
    let store = Store::new(dir.join(".omp/lucid-scheduled-jobs.json"));
    let lost = Arc::new(AtomicBool::new(false));
    let held = Arc::new(Mutex::new(Held::default()));
    let scheduler = Scheduler::new(
        Store::new(store.file().to_path_buf()),
        Fake {
            lost: Arc::clone(&lost),
            folder: folder.clone(),
            runs: Arc::default(),
            held: Arc::clone(&held),
        },
    );
    let mut ts = Ts::start(&dir);
    let going = ("ok".to_owned(), "running".to_owned(), false);
    let cut = (
        "interrupted".to_owned(),
        "the run's end was not recorded: LUCID was restarted or the job changed hands while it ran"
            .to_owned(),
        true,
    );

    // The list becomes TypeScript's while this program runs the job.
    store.save(&[due_job(&folder)]).expect("the list");
    let (running, began) = mpsc::channel();
    let (go, wait) = mpsc::channel();
    *held.lock().expect("held") = Held {
        running: Some(running),
        go: Some(wait),
        ..Held::default()
    };
    thread::scope(|s| {
        s.spawn(|| scheduler.tick());
        began.recv().expect("the run begins");
        lost.store(true, Ordering::SeqCst);
        ts.tick();
        assert_eq!(row_of(&store), going, "the run is on: its claim is held");
        go.send(()).expect("the run goes on");
    });
    assert_eq!(row_of(&store), going, "not this program's to write");
    ts.tick();
    assert_eq!(row_of(&store), cut);
    assert_eq!(store.load()[0].text("lastOutcome"), "interrupted");

    // The TypeScript engine is ended in the middle of a run, and the list is this program's.
    lost.store(false, Ordering::SeqCst);
    store.save(&[due_job(&folder)]).expect("the list");
    ts.say("hold");
    ts.say("tick");
    assert_eq!(ts.hear(), "running");
    scheduler.tick();
    assert_eq!(row_of(&store), going, "the run is on: its claim is held");
    drop(ts);
    scheduler.tick();
    assert_eq!(row_of(&store), cut);
    fs::remove_dir_all(dir).expect("removed");
}

#[test]
fn a_run_that_panics_leaves_its_job_free_to_run_again() {
    let dir: PathBuf = std::env::temp_dir().join(format!("lucid-panic-run-{}", std::process::id()));
    let folder = dir.to_string_lossy().into_owned();
    fs::create_dir_all(dir.join(".omp")).expect("a test folder");
    let store = Store::new(dir.join(".omp/lucid-scheduled-jobs.json"));
    let runs = Arc::new(Mutex::new(0));
    let held = Arc::new(Mutex::new(Held::default()));
    let scheduler = Scheduler::new(
        Store::new(store.file().to_path_buf()),
        Fake {
            lost: Arc::default(),
            folder: folder.clone(),
            runs: Arc::clone(&runs),
            held: Arc::clone(&held),
        },
    );
    store.save(&[due_job(&folder)]).expect("the list");
    held.lock().expect("held").fault = true;
    assert!(panic::catch_unwind(AssertUnwindSafe(|| scheduler.tick())).is_err());
    assert_eq!(scheduler.running(), Vec::<String>::new());
    // Due once more: the next look still runs it.
    store.save(&[due_job(&folder)]).expect("the list");
    scheduler.tick();
    assert_eq!(*runs.lock().expect("runs"), 2);
    fs::remove_dir_all(dir).expect("removed");
}

#[test]
fn an_edit_that_could_not_read_the_list_writes_nothing() {
    let dir: PathBuf = std::env::temp_dir().join(format!("lucid-half-list-{}", std::process::id()));
    let folder = dir.to_string_lossy().into_owned();
    fs::create_dir_all(dir.join(".omp")).expect("a test folder");
    let store = Store::new(dir.join(".omp/lucid-scheduled-jobs.json"));
    let scheduler = Scheduler::new(
        Store::new(store.file().to_path_buf()),
        Fake {
            lost: Arc::default(),
            folder: folder.clone(),
            runs: Arc::default(),
            held: Arc::default(),
        },
    );
    store.save(&[due_job(&folder)]).expect("the list");
    let whole = fs::read_to_string(store.file()).expect("the list");
    fs::write(store.file(), &whole[..whole.len() / 2]).expect("half a list");
    // Whoever was writing it finishes between the edit's read and its write.
    let done = scheduler.edit(|jobs| {
        fs::write(store.file(), &whole).expect("the list");
        (true, jobs.len())
    });
    assert!(done.is_err(), "{done:?}");
    // Nothing of the half read list was written: neither over the half list nor over the whole one.
    let left = fs::read_to_string(store.file()).expect("the list");
    assert!(left == whole || left == whole[..whole.len() / 2], "{left}");
    fs::remove_dir_all(dir).expect("removed");
}

#[test]
fn a_job_the_scheduler_switches_off_says_what_became_of_its_task() {
    let dir: PathBuf = std::env::temp_dir().join(format!("lucid-disarm-{}", std::process::id()));
    let folder = dir.to_string_lossy().into_owned();
    fs::create_dir_all(dir.join(".omp")).expect("a test folder");
    let store = Store::new(dir.join(".omp/lucid-scheduled-jobs.json"));
    let scheduler = Scheduler::new(
        Store::new(store.file().to_path_buf()),
        Fake {
            lost: Arc::default(),
            folder: folder.clone(),
            runs: Arc::default(),
            held: Arc::default(),
        },
    );
    let mut edited = due_job(&folder);
    edited.set("prompt", "do something else");
    store.save(&[edited]).expect("the list");
    scheduler.tick();
    let job = &store.load()[0];
    assert!(!job.armed());
    assert_eq!(
        job.0.get("osTask"),
        Some(&json!({ "registered": false, "note": "switched off" }))
    );
    fs::remove_dir_all(dir).expect("removed");
}

#[test]
fn a_job_switched_off_while_an_earlier_one_ran_does_not_run() {
    let dir: PathBuf = std::env::temp_dir().join(format!("lucid-reread-{}", std::process::id()));
    let folder = dir.to_string_lossy().into_owned();
    fs::create_dir_all(dir.join(".omp")).expect("a test folder");
    let store = Store::new(dir.join(".omp/lucid-scheduled-jobs.json"));
    let runs = Arc::new(Mutex::new(0));
    let held = Arc::new(Mutex::new(Held::default()));
    let scheduler = Scheduler::new(
        Store::new(store.file().to_path_buf()),
        Fake {
            lost: Arc::default(),
            folder: folder.clone(),
            runs: Arc::clone(&runs),
            held: Arc::clone(&held),
        },
    );
    let mut second = due_job(&folder);
    second.set("id", "job_second");
    let second = ArmKey::new(KEY.to_vec(), true)
        .arm(&second)
        .expect("random bytes");
    store.save(&[due_job(&folder), second]).expect("the list");
    let (running, began) = mpsc::channel();
    let (go, wait) = mpsc::channel();
    *held.lock().expect("held") = Held {
        running: Some(running),
        go: Some(wait),
        ..Held::default()
    };
    thread::scope(|s| {
        s.spawn(|| scheduler.tick());
        began.recv().expect("the first run begins");
        scheduler
            .edit(|jobs| {
                jobs[1].set("armed", false);
                (true, ())
            })
            .expect("switched off");
        go.send(()).expect("the run goes on");
    });
    assert_eq!(*runs.lock().expect("runs"), 1);
    // A run starts when its prompt is sent, not when the look that found it began.
    let began_at = now();
    let job = store.load().remove(0);
    scheduler.fire(&job, began_at, began_at - 3_600_000, true);
    let started = store.load()[0].history()[0]["startedAt"]
        .as_i64()
        .expect("a start");
    assert!(started >= began_at, "{started} < {began_at}");
    fs::remove_dir_all(dir).expect("removed");
}

#[test]
fn the_error_of_a_run_is_masked_in_the_history() {
    let dir: PathBuf = std::env::temp_dir().join(format!("lucid-masked-{}", std::process::id()));
    let folder = dir.to_string_lossy().into_owned();
    fs::create_dir_all(dir.join(".omp")).expect("a test folder");
    let store = Store::new(dir.join(".omp/lucid-scheduled-jobs.json"));
    let held = Arc::new(Mutex::new(Held::default()));
    let scheduler = Scheduler::new(
        Store::new(store.file().to_path_buf()),
        Fake {
            lost: Arc::default(),
            folder: folder.clone(),
            runs: Arc::default(),
            held: Arc::clone(&held),
        },
    );
    store.save(&[due_job(&folder)]).expect("the list");
    held.lock().expect("held").error = Some("no DB_PASSWORD=hunter2-long".to_owned());
    scheduler.tick();
    assert_eq!(row_of(&store).1, "no DB_PASSWORD=[redacted]");
    fs::remove_dir_all(dir).expect("removed");
}

#[test]
fn a_due_job_runs_once_across_a_change_of_owner() {
    let dir: PathBuf =
        std::env::temp_dir().join(format!("lucid-once-per-due-{}", std::process::id()));
    let folder = dir.to_string_lossy().into_owned();
    fs::create_dir_all(dir.join(".omp")).expect("a test folder");
    let store = Store::new(dir.join(".omp/lucid-scheduled-jobs.json"));
    let runs = Arc::new(Mutex::new(0));
    let held = Arc::new(Mutex::new(Held::default()));
    let scheduler = Scheduler::new(
        Store::new(store.file().to_path_buf()),
        Fake {
            lost: Arc::default(),
            folder: folder.clone(),
            runs: Arc::clone(&runs),
            held: Arc::clone(&held),
        },
    );
    let ours = || *runs.lock().expect("runs");
    let fresh = || store.save(&[due_job(&folder)]).expect("the list");
    let mut ts = Ts::start(&dir);

    // TypeScript runs the job; the owner changes while the run is on, and after it.
    fresh();
    ts.say("hold");
    ts.say("tick");
    assert_eq!(ts.hear(), "running");
    scheduler.tick();
    assert_eq!(ours(), 0, "claimed by the run that is on");
    ts.say("go");
    assert_eq!(ts.runs(), 1);
    scheduler.tick();
    assert_eq!(ours(), 0, "the cursor has moved past the fire");

    // This program runs it; the owner changes back meanwhile.
    fresh();
    let (running, began) = mpsc::channel();
    let (go, wait) = mpsc::channel();
    *held.lock().expect("held") = Held {
        running: Some(running),
        go: Some(wait),
        ..Held::default()
    };
    thread::scope(|s| {
        s.spawn(|| scheduler.tick());
        began.recv().expect("the run begins");
        assert_eq!(ts.tick(), 1, "claimed by the run that is on");
        go.send(()).expect("the run goes on");
    });
    assert_eq!(ours(), 1);
    assert_eq!(ts.tick(), 1, "the cursor has moved past the fire");

    // Both look at the same due job at the same moment.
    let mut total = ours() + 1;
    // One starts a little before the other, then the other way round, so that each is first in some.
    let before = ours();
    for round in 0..25_u64 {
        fresh();
        let later = |ms| thread::sleep(std::time::Duration::from_millis(ms));
        thread::scope(|s| {
            s.spawn(|| {
                later(round.saturating_sub(12));
                scheduler.tick();
            });
            later(12_u64.saturating_sub(round));
            ts.say("tick");
        });
        let theirs = ts.runs();
        total += 1;
        assert_eq!(ours() + theirs, total, "round {round}: one run");
        assert_eq!(store.load()[0].history().len(), 1, "round {round}");
    }
    let won = ours() - before;
    assert!(won > 0 && won < 25, "each of the two ran some: {won} of 25");
    drop(ts);
    fs::remove_dir_all(dir).expect("removed");
}
