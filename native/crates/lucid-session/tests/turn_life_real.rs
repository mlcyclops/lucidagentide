// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `turn_life` with a real omp and an offline model (`diff/turn_life_model.ts`): omp, the engine or
//! the window goes at a random moment of each turn, then the person says "go on".
//!
//! `LUCID_TEST_OMP=<.../@oh-my-pi/pi-coding-agent/dist/cli.js> LUCID_TEST_TURNS=200 cargo test
//! -p lucid-session --test turn_life_real -- --ignored --nocapture kills`
//!
//! What must hold in every round: a window never misses or repeats a piece of the answer, what it
//! showed is there again after a crash, every step of the agent ran exactly once, and at the end no
//! process is left.
#![cfg(target_os = "linux")]

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{BufRead as _, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command as Program, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use lucid_models::acp::AcpClient;
use lucid_models::omp_start::{Isolation, Ready, Sandbox, Session};
use lucid_session::agent_turn::{Decision, Judge, Meaning, Question, Request, Verdict};
use lucid_session::turn_life::*;
use serde_json::{Value, json};

use omp::text;

#[path = "../../lucid-models/tests/support/omp.rs"]
mod omp;

const LONG: Duration = Duration::from_secs(60);

fn out(line: &Value) {
    let mut stdout = std::io::stdout().lock();
    // The driver may be gone.
    let _ = writeln!(stdout, "@{line}").and_then(|()| stdout.flush());
}

struct AllowAll;

impl Judge for AllowAll {
    fn judge(&self, _: Request<'_>) -> Verdict {
        Verdict::Allow {
            reason: "a test".into(),
        }
    }
    fn denied_now(&self, _: &lucid_session::agent_turn::Command) -> bool {
        false
    }
    fn remember(&self, _: &Question, _: Meaning) -> Result<(), String> {
        Ok(())
    }
    fn record(&self, _: &Decision) {}
}

struct RealOmp {
    root: PathBuf,
    cli: String,
}

impl App for RealOmp {
    fn launch(&self) -> Result<Ready, String> {
        let chat = Session::Chat {
            instructions: "Be brief.".into(),
            code_graph: false,
            secrets: BTreeMap::new(),
        };
        let mut launch = omp::launch(&self.root, chat);
        launch.omp.clone_from(&self.cli);
        let data = text(&self.root.join("obs.duckdb"));
        launch.base.environment.lucid = [("LUCID_AGENT_DB".to_owned(), data)].into();
        let start = launch.check().map_err(|e| e.to_string())?;
        let answer = Sandbox::Unavailable {
            reason: "no sandbox backend exists for this test".into(),
            isolation: Isolation::NotRequired,
        };
        start.contain(answer).map_err(|e| e.to_string())
    }
    fn folder(&self) -> PathBuf {
        self.root.join("ws")
    }
    fn prepare(&self, _: &AcpClient, _: &str, _: &Ask) -> Result<Prepared, String> {
        Ok(Prepared::default())
    }
    fn recovered(&self, recovery: &Recovery) {
        out(&json!({ "recovered": recovery.ok, "error": recovery.error }));
    }
}

/// The engine: a process of its own, driven by lines on stdin.
#[test]
#[ignore = "a part of `kills`"]
fn engine() {
    let root = PathBuf::from(std::env::var("LIFE_ROOT").expect("started by `kills`"));
    let files = Files {
        omp_log: Some(root.join("omp.log")),
        ..Files::of_engine(&root.join("home"), 7)
    };
    let last = read_last_session(&files.last_session);
    let app = RealOmp {
        cli: std::env::var("LUCID_TEST_OMP").expect("omp"),
        root,
    };
    let chat = Chat::new(Box::new(app), Arc::new(AllowAll), Clocks::default(), files);
    let window = Arc::new(Mutex::new(0_u64));
    let show = |view: Window| {
        let mine = {
            let mut now = window.lock().expect("window");
            *now += 1;
            *now
        };
        let window = Arc::clone(&window);
        thread::spawn(move || {
            loop {
                let event = view.next(LONG);
                let now = window.lock().expect("window");
                if *now != mine {
                    return;
                }
                match event {
                    Next::Event(event) => out(&json!({ "event": to_json(&event) })),
                    Next::Over | Next::Behind => return,
                    Next::Quiet => {}
                }
            }
        });
    };
    for line in std::io::stdin().lock().lines() {
        let line: Value = serde_json::from_str(&line.expect("a line")).expect("JSON");
        let id = line["id"].as_str();
        match line["do"].as_str().expect("what to do") {
            "send" => {
                let ask = Ask {
                    request_id: id.map(str::to_owned),
                    ..Ask::new(line["text"].as_str().expect("a text"))
                };
                match chat.send(ask) {
                    Sent::Started(view) => show(view),
                    other => out(&json!({ "wrong": format!("{other:?}") })),
                }
            }
            "leave" => {
                *window.lock().expect("window") += 1;
                out(&json!({ "left": true }));
            }
            "attach" => match chat.attach(None, id) {
                Some(view) => show(view),
                None => out(&json!({ "unknown": true })),
            },
            "load" => {
                let loaded = match &last {
                    Some(last) => chat.load(&last.session),
                    None => Ok(()),
                };
                out(&json!({ "loaded": loaded.is_ok(), "error": loaded.err() }));
            }
            _ => break,
        }
    }
    out(&json!({ "closed": chat.shut_down() }));
}

struct Engine {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<Value>,
}

/// What a window shows of one turn.
#[derive(Default, Debug)]
struct Shown {
    text: String,
    done: Option<String>,
    events: Vec<Value>,
}

impl Shown {
    fn add(&mut self, event: &Value) {
        self.events.push(event.clone());
        match event["type"].as_str() {
            Some("turn-snapshot") => {
                let text = event["snapshot"]["text"].as_str().expect("text");
                assert!(
                    text.starts_with(&self.text),
                    "lost: had {:?}, now {text:?}",
                    self.text
                );
                text.clone_into(&mut self.text);
            }
            // That omp is gone is no part of the answer.
            Some("token") => {
                let piece = event["text"].as_str().expect("text");
                if !piece.starts_with("\n[agent unavailable: ") {
                    self.text.push_str(piece);
                }
            }
            Some("done") => {
                assert!(self.done.is_none(), "two ends");
                self.done = Some(event["text"].as_str().expect("text").to_owned());
            }
            _ => {}
        }
    }

    /// Every piece once, in order, without a hole.
    fn check(&self) {
        let pieces = self.text.split('<').skip(1).map(|piece| {
            let piece = piece.split('>').next().expect("a piece");
            let mut parts = piece.split('.').skip(1);
            let mut next = || {
                parts
                    .next()
                    .expect("a number")
                    .parse::<u32>()
                    .expect("a number")
            };
            (next(), next())
        });
        let mut last: Option<(u32, u32)> = None;
        for (step, word) in pieces {
            let fits = match last {
                None => word == 0,
                Some((s, w)) => (step, word) == (s, w + 1) || (step == s + 1 && word == 0),
            };
            assert!(fits, "after {last:?} came {step}.{word}: {}", self.text);
            last = Some((step, word));
        }
        if let Some(done) = &self.done {
            assert_eq!(done, &self.text, "the end says the same");
        }
    }
}

impl Engine {
    fn start(root: &Path) -> Self {
        let mut child = Program::new(std::env::current_exe().expect("this test"))
            .args(["--ignored", "--exact", "engine", "--nocapture"])
            .env("LIFE_ROOT", root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("an engine");
        let stdout = BufReader::new(child.stdout.take().expect("stdout"));
        let (tell, lines) = mpsc::channel();
        thread::spawn(move || {
            for line in stdout.lines().map_while(Result::ok) {
                // libtest writes "test engine ... " before the first line.
                let Some((_, line)) = line.split_once('@') else {
                    continue;
                };
                // Killed in the middle of a line.
                let Ok(line) = serde_json::from_str(line) else {
                    return;
                };
                if tell.send(line).is_err() {
                    return;
                }
            }
        });
        Self {
            stdin: child.stdin.take().expect("stdin"),
            child,
            lines,
        }
    }

    fn tell(&mut self, line: &Value) {
        writeln!(self.stdin, "{line}").expect("the engine reads");
    }

    /// Read for `time`, or until `pred` says so. True when it did.
    fn read(
        &mut self,
        shown: &mut Shown,
        time: Duration,
        pred: impl Fn(&Value, &Shown) -> bool,
    ) -> bool {
        let end = Instant::now() + time;
        loop {
            match self
                .lines
                .recv_timeout(end.saturating_duration_since(Instant::now()))
            {
                Ok(line) => {
                    assert!(line["wrong"].is_null(), "{line}");
                    if !line["event"].is_null() {
                        shown.add(&line["event"]);
                    }
                    if pred(&line, shown) {
                        return true;
                    }
                }
                Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => return false,
            }
        }
    }

    fn read_to_end(&mut self, shown: &mut Shown) {
        let done = shown.done.is_some() || self.read(shown, LONG, |_, shown| shown.done.is_some());
        assert!(done, "no end: {:?}", shown.events);
    }

    /// The omp this engine started, also while it starts.
    fn omp(&self) -> Option<u32> {
        let id = self.child.id();
        let tasks = fs::read_dir(format!("/proc/{id}/task")).ok()?;
        let mut children = String::new();
        for task in tasks.filter_map(Result::ok) {
            children += &fs::read_to_string(task.path().join("children")).unwrap_or_default();
        }
        let mut pids = children.split_whitespace().filter_map(|p| p.parse().ok());
        pids.find(|pid| {
            let args = fs::read_to_string(format!("/proc/{pid}/cmdline")).unwrap_or_default();
            args.contains("\0acp\0")
        })
    }

    fn kill(&mut self) {
        self.child.kill().expect("SIGKILL");
        self.child.wait().expect("its end");
    }
}

fn kill_pid(pid: u32) {
    // It may have ended already.
    let _ = Program::new("kill")
        .args(["-KILL", &pid.to_string()])
        .stderr(Stdio::null())
        .status();
}

fn alive(pid: u32) -> bool {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
    stat.rsplit(')')
        .next()
        .is_some_and(|rest| !rest.is_empty() && !rest.starts_with(" Z"))
}

/// Every process that was started for `root`.
fn left(root: &Path) -> Vec<String> {
    let mark = format!("HOME={}", text(&root.join("home")));
    let pids = fs::read_dir("/proc").expect("proc").filter_map(Result::ok);
    pids.filter_map(|entry| {
        let env = fs::read(entry.path().join("environ")).ok()?;
        env.split(|b| *b == 0).find(|v| *v == mark.as_bytes())?;
        let cmd = fs::read_to_string(entry.path().join("cmdline")).ok()?;
        Some(cmd.replace('\0', " "))
    })
    .collect()
}

struct Dice(u64);

impl Dice {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

/// A user with an omp and a model that listens. Returns the model.
fn furnish(root: &Path, ledger: &Path) -> Child {
    fs::create_dir_all(root).expect("folder");
    omp::stand_in(root, &json!({}));
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("diff/turn_life_model.ts");
    let url = root.join("url");
    fs::write(ledger, "").expect("ledger");
    let model = Program::new("bun")
        .args([&*script, ledger, &*url])
        .stdin(Stdio::piped())
        .spawn()
        .expect("a model");
    let end = Instant::now() + LONG;
    while !url.exists() {
        assert!(Instant::now() < end, "no model");
        thread::sleep(Duration::from_millis(10));
    }
    let url = fs::read_to_string(&url).expect("url");
    let agent = root.join("home/.omp/agent");
    fs::write(agent.join("models.yml"), format!(
        "providers:\n  fake:\n    baseUrl: {url}/v1\n    api: openai-completions\n    apiKey: none\n    models:\n      - id: fake-1\n        name: Fake\n        contextWindow: 200000\n        maxTokens: 8000\n"
    )).expect("models");
    fs::write(agent.join("config.yml"), "modelRoles:\n  default: fake/fake-1\n  smol: fake/fake-1\n  slow: fake/fake-1\n  task: fake/fake-1\n").expect("config");
    model
}

/// What the engine does while no turn runs: how often its threads wake up in five seconds.
fn idle(engine: u32) -> String {
    let wakes = || {
        let tasks = fs::read_dir(format!("/proc/{engine}/task")).expect("tasks");
        let status = |t: PathBuf| fs::read_to_string(t.join("status")).unwrap_or_default();
        let each = tasks.filter_map(Result::ok).map(|t| status(t.path()));
        let count = |s: String| {
            let line = s
                .lines()
                .find_map(|l| l.strip_prefix("voluntary_ctxt_switches:"))?;
            line.trim().parse::<u64>().ok()
        };
        let all: Vec<_> = each.filter_map(count).collect();
        (all.len(), all.iter().sum::<u64>())
    };
    // The last turn's threads end.
    thread::sleep(Duration::from_secs(1));
    let (threads, before) = wakes();
    thread::sleep(Duration::from_secs(5));
    let (_, after) = wakes();
    let status = fs::read_to_string(format!("/proc/{engine}/status")).unwrap_or_default();
    let memory = status
        .lines()
        .find(|l| l.starts_with("VmRSS"))
        .unwrap_or_default();
    format!(
        "idle: {threads} threads, {} wakes in 5 s, {memory}",
        after.saturating_sub(before)
    )
}

/// The engine closes, and nothing is left.
#[expect(clippy::print_stdout, reason = "a number for the report")]
fn finish(root: &Path, mut engine: Engine, mut model: Child) {
    println!("{}", idle(engine.child.id()));
    engine.tell(&json!({ "do": "close" }));
    assert!(
        engine.read(&mut Shown::default(), LONG, |l, _| l["closed"] == true),
        "omp's end"
    );
    drop(model.stdin.take());
    model.wait().expect("the model's end");
    engine.child.wait().expect("the engine's end");
    let end = Instant::now() + LONG;
    while !left(root).is_empty() {
        assert!(Instant::now() < end, "left: {:?}", left(root));
        thread::sleep(Duration::from_millis(100));
    }
}

/// The window goes for `away` milliseconds. What it was sent before it left was shown.
fn leave_and_return(engine: &mut Engine, shown: &mut Shown, id: &str, away: u64) {
    if shown.done.is_none() {
        engine.tell(&json!({ "do": "leave" }));
        let mut gone = Shown::default();
        std::mem::swap(&mut gone, shown);
        let left = engine.read(&mut gone, LONG, |l, _| l["left"] == true);
        assert!(left, "the window goes");
        engine.read(
            &mut Shown::default(),
            Duration::from_millis(away),
            |_, _| false,
        );
        engine.tell(&json!({ "do": "attach", "id": id }));
        shown.text = gone.text;
        engine.read_to_end(shown);
    }
}

/// Turns in one session; returns how often each thing was killed, and where the turn was.
fn session(root: &Path, turns: u64, seed: u64) -> HashMap<&'static str, u64> {
    let ledger = root.join("ledger");
    let model = furnish(root, &ledger);
    let mut dice = Dice(seed);
    let mut count: HashMap<&'static str, u64> = HashMap::new();
    let mut engine = Engine::start(root);
    let nothing = &mut Shown::default();
    engine.tell(&json!({ "do": "send", "id": "first", "text": "hello" }));
    engine.read_to_end(nothing);
    for turn in 0..turns {
        let id = format!("r{turn}");
        // No key is the beginning of another.
        let key = format!("k{turn}x");
        let say = json!({ "do": "send", "id": id, "text": format!("LIFE:{key}:3:4:8") });
        engine.tell(&say);
        let mut shown = Shown::default();
        let running = engine.omp().is_some_and(alive);
        let moment = Duration::from_millis(dice.below(if running { 1000 } else { 3500 }));
        engine.read(&mut shown, moment, |_, _| false);
        let was = if shown.done.is_some() {
            "after the end"
        } else if shown.events.len() < 2 {
            "before the first word"
        } else {
            "in the turn"
        };
        let what = ["omp", "engine", "window"][usize::try_from(dice.below(3)).expect("small")];
        *count.entry(what).or_default() += 1;
        *count.entry(was).or_default() += 1;
        match what {
            "omp" => {
                if let Some(pid) = engine.omp() {
                    kill_pid(pid);
                }
                engine.read_to_end(&mut shown);
                // The window says that nothing happened, so the person asks again.
                if shown.events.iter().any(|e| e["type"] == "no-response") {
                    *count.entry("asked again").or_default() += 1;
                    shown = Shown::default();
                    engine.tell(&say);
                    engine.read_to_end(&mut shown);
                }
            }
            "window" => leave_and_return(&mut engine, &mut shown, &id, dice.below(200)),
            _ => {
                let old = engine.omp();
                engine.kill();
                // What it had written before is still in the pipe.
                engine.read(&mut shown, LONG, |_, _| false);
                engine = Engine::start(root);
                engine.tell(&json!({ "do": "load" }));
                let mut answer = Shown::default();
                assert!(
                    engine.read(&mut answer, LONG, |l, _| l["loaded"] == true),
                    "not loaded"
                );
                if old.is_some_and(alive) {
                    *count.entry("old omp still there").or_default() += 1;
                }
                if shown.done.is_none() {
                    engine.tell(&json!({ "do": "attach", "id": id }));
                    let known = engine.read(&mut shown, LONG, |l, s| {
                        l["unknown"] == true || s.done.is_some()
                    });
                    assert!(known, "neither known nor unknown");
                    if shown.done.is_none() {
                        // It never got as far as omp, or it was over.
                        *count.entry("unknown after the crash").or_default() += 1;
                        let sent = fs::read_to_string(root.join("home/.omp/lucid-turns.jsonl"));
                        if !sent.unwrap_or_default().contains(&key) {
                            engine.tell(&say);
                            engine.read_to_end(&mut shown);
                        }
                    }
                }
            }
        }
        shown.check();
        engine.tell(&json!({ "do": "send", "id": format!("{id} on"), "text": "Go on" }));
        let mut on = Shown::default();
        engine.read_to_end(&mut on);
        on.check();
        let ledger = fs::read_to_string(&ledger).expect("ledger");
        let of_turn: Vec<_> = ledger
            .lines()
            .filter(|l| l.starts_with(&format!("{key}.")))
            .collect();
        let want: Vec<_> = (0..3).map(|step| format!("{key}.{step}")).collect();
        assert_eq!(
            of_turn, want,
            "turn {turn}, {what} {was}: {:?} then {:?}",
            shown.events, on.events
        );
    }
    finish(root, engine, model);
    count
}

#[test]
#[ignore = "needs a real omp in LUCID_TEST_OMP"]
fn kills() {
    let turns: u64 = std::env::var("LUCID_TEST_TURNS").map_or(20, |n| n.parse().expect("a number"));
    let seed: u64 = std::env::var("LUCID_TEST_SEED").map_or(1, |n| n.parse().expect("a number"));
    let sessions = 4;
    let root = std::env::temp_dir().join(format!("lucid-life-real-{}", std::process::id()));
    let totals = Mutex::new(HashMap::<&str, u64>::new());
    thread::scope(|s| {
        for n in 0..sessions {
            let (root, totals) = (root.join(n.to_string()), &totals);
            s.spawn(move || {
                let count = session(&root, turns.div_ceil(sessions), seed * 1_000_003 + n + 1);
                let mut totals = totals.lock().expect("totals");
                for (what, n) in count {
                    *totals.entry(what).or_default() += n;
                }
            });
        }
    });
    let mut totals: Vec<_> = totals.into_inner().expect("totals").into_iter().collect();
    totals.sort_unstable();
    println!("{totals:?}");
    fs::remove_dir_all(&root).expect("folder");
}
