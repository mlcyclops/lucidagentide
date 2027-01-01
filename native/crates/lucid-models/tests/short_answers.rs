// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `short_answers` against a scripted omp (`harness/mcp/testing/fake_acp_steps.ts`, through `bun`).
//!
//! The table `diff/short_answers_cases.json` ran on the original too (`diff/short_answers.ts`);
//! `tests/fixtures/short_answers.json` is what it sent and answered. The other tests are about what
//! the original has no counterpart for.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use lucid_base::repo_root::gate_refusal;
use lucid_models::acp::{AbortSignal, AcpSpawn, ContainedSpawn};
use lucid_models::omp_bin::OmpProof;
use lucid_models::omp_start::*;
use lucid_models::short_answers::*;
use serde_json::{Value, json};

use omp::{OVERLAYS, bun, package, repo, text};

#[path = "support/omp.rs"]
mod omp;

fn until(what: &str, pred: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !pred() {
        assert!(Instant::now() < end, "not reached: {what}");
        thread::sleep(Duration::from_millis(5));
    }
}

/// A folder of its own for one engine, with the scripted omp in it.
struct Bench {
    root: PathBuf,
}

impl Bench {
    fn new(agent: &Value, prompts: &Value) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let root = std::env::temp_dir().join(format!("lucid-short-rs-{}-{n}", std::process::id()));
        fs::create_dir_all(&root).expect("bench folder");
        let bench = Self {
            root: fs::canonicalize(root).expect("bench folder"),
        };
        // "own" is made by the code under test.
        omp::stand_in(&bench.root, &json!({ "agent": agent, "prompts": prompts }));
        bench
    }

    fn overlay(&self, name: &str) -> PathBuf {
        self.root.join("settings").join(name)
    }

    fn omp(&self) -> PathBuf {
        omp::script(&self.root)
    }

    fn launch(&self) -> Launch {
        omp::launch(&self.root, Session::ShortAnswer)
    }

    fn engine(&self, limits: Limits, change: impl FnOnce(&mut TestHost)) -> ShortAnswers {
        let mut host = TestHost {
            launch: Ok(self.launch()),
            rule: Ok(rule(&json!({}), Lockdown::Off, &[], None)),
            sandbox: Box::new(|_| Ok(no_sandbox(Isolation::NotRequired))),
            refused: Arc::default(),
            on_launch: Box::new(|| {}),
            moved: Arc::default(),
            on_models: Box::new(|| {}),
            changed: Arc::default(),
        };
        change(&mut host);
        ShortAnswers::new(Box::new(host), limits, None)
    }

    fn plain(&self) -> ShortAnswers {
        self.engine(Limits::default(), |_| {})
    }

    /// What `launch` would start, or why it starts nothing. Nothing runs.
    fn start(&self, launch: &Launch) -> Result<AcpSpawn, String> {
        let seen = Arc::new(Mutex::new(None));
        let engine = self.engine(Limits::default(), |host| {
            host.launch = Ok(launch.clone());
            let seen = Arc::clone(&seen);
            host.sandbox = Box::new(move |start| {
                let folder = fs::symlink_metadata(&start.cwd).expect("start folder");
                if !folder.is_dir() {
                    return Err("not started in a folder".into());
                }
                *seen.lock().expect("seen") = Some(start.clone());
                Err("only looked at".into())
            });
        });
        let end = engine.ask(&question("Q"), |_| {}).end;
        let start = seen.lock().expect("seen").take();
        start.ok_or(match end {
            End::NotStarted(reason) => reason,
            other => format!("{other:?}"),
        })
    }

    fn trace(&self) -> Vec<Value> {
        fs::read_to_string(self.root.join("trace"))
            .unwrap_or_default()
            .split_inclusive('\n')
            // A line may be in the middle of being written.
            .filter(|l| l.ends_with('\n'))
            .map(|l| serde_json::from_str(l).expect("trace line"))
            .collect()
    }

    fn pids(&self) -> Vec<u64> {
        let mut pids: Vec<u64> = Vec::new();
        for line in self.trace() {
            let pid = line["pid"].as_u64().expect("pid");
            if !pids.contains(&pid) {
                pids.push(pid);
            }
        }
        pids
    }

    fn methods(&self) -> Vec<String> {
        self.trace()
            .iter()
            .filter_map(|l| l["method"].as_str().map(str::to_owned))
            .collect()
    }

    fn count(&self, method: &str) -> usize {
        self.methods().iter().filter(|m| *m == method).count()
    }

    fn signal(&self, name: &str) {
        fs::write(self.root.join("signals").join(name), "").expect("signal");
    }

    /// The folders omp was started in that are still there.
    fn start_folders(&self) -> usize {
        fs::read_dir(self.root.join("own")).map_or(0, Iterator::count)
    }

    /// What the original's run recorded, from this trace, but for the starts: they differ by design
    /// (`tests/omp_start.rs`).
    fn recorded(&self) -> Value {
        let pids = self.pids();
        let trace = self.trace();
        let sent: Vec<Value> = trace
            .iter()
            .filter(|l| l["method"].is_string())
            .map(|l| {
                let process = pids.iter().position(|p| l["pid"] == *p);
                json!({ "process": process, "method": l["method"], "params": l["params"] })
            })
            .collect();
        let all = |key: &str| -> Vec<Value> {
            trace.iter().filter_map(|l| l.get(key).cloned()).collect()
        };
        for start in all("start") {
            let own = text(&self.root.join("own/omp-start-"));
            let cwd = start["cwd"].as_str().expect("cwd");
            assert!(cwd.starts_with(&own), "started in {cwd}");
        }
        let recorded = json!({ "sent": sent, "replies": all("reply") });
        let tidy = recorded
            .to_string()
            .replace(&text(&self.root), "<root>")
            .replace(&text(&repo()), "<repo>");
        serde_json::from_str(&tidy).expect("tidy")
    }

    fn anything_runs(&self) -> bool {
        self.pids().iter().any(|pid| {
            Command::new("/bin/sh")
                .args(["-c", &format!("kill -0 {pid} 2>/dev/null")])
                .status()
                .expect("sh")
                .success()
        })
    }

    fn assert_nothing_runs(&self) {
        assert!(!self.anything_runs(), "an omp is still there");
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

type AnswerSandbox = dyn Fn(&AcpSpawn) -> Result<Sandbox, String> + Send + Sync;

fn no_sandbox(isolation: Isolation) -> Sandbox {
    Sandbox::Unavailable {
        reason: "no sandbox backend exists for this test".into(),
        isolation,
    }
}

fn rule(managed: &Value, lockdown: Lockdown, offered: &[&str], current: Option<&str>) -> ModelRule {
    let offered: Vec<String> = offered.iter().map(ToString::to_string).collect();
    let managed = ManagedConfig::read(managed).expect("a policy that can be read");
    ModelRule::new(ModelFacts {
        managed: Managed::Config(&managed),
        lockdown,
        local_providers: &[],
        offered: &offered,
        current,
    })
}

struct TestHost {
    launch: Result<Launch, String>,
    rule: Result<ModelRule, String>,
    sandbox: Box<AnswerSandbox>,
    refused: Arc<Mutex<Vec<String>>>,
    on_launch: Box<dyn Fn() + Send + Sync>,
    /// Where the workspace is, when it is no longer where `launch` says.
    moved: Arc<Mutex<Option<String>>>,
    /// Called once the model rule was read.
    on_models: Box<dyn Fn() + Send + Sync>,
    /// The model rule, when it is no longer `rule`.
    changed: Arc<Mutex<Option<ModelRule>>>,
}

impl Host for TestHost {
    fn workspace(&self) -> String {
        let moved = self.moved.lock().expect("moved").clone();
        let launch = self.launch.as_ref();
        moved
            .or_else(|| launch.ok().map(|l| l.workspace.clone()))
            .unwrap_or_default()
    }
    fn models(&self) -> Result<ModelRule, String> {
        let changed = self.changed.lock().expect("changed").clone();
        let rule = changed.map_or_else(|| self.rule.clone(), Ok);
        (self.on_models)();
        rule
    }
    fn launch(&self) -> Result<Launch, String> {
        (self.on_launch)();
        self.launch.clone()
    }
    fn sandbox(&self, start: &AcpSpawn) -> Result<Sandbox, String> {
        (self.sandbox)(start)
    }
    fn refused(&self, reason: &str) {
        self.refused.lock().expect("refused").push(reason.into());
    }
}

fn question(user: &str) -> Question {
    Question {
        system: "SYSTEM".into(),
        user: user.into(),
        ..Question::default()
    }
}

fn millis(v: &Value) -> Option<Duration> {
    v.as_u64().map(Duration::from_millis)
}

fn string(v: &Value) -> Option<String> {
    v.as_str().map(str::to_owned)
}

/// Runs the `ask` of a case and gives its answers in the order they were asked.
fn ask(bench: &Bench, engine: &ShortAnswers, spec: &Value) -> Vec<(Answer, Vec<Value>)> {
    let signal = AbortSignal::new();
    let cancel = spec["cancel"].as_str();
    if cancel == Some("before") {
        signal.abort();
    }
    let q = Question {
        model: string(&spec["model"]),
        fallback: string(&spec["fallback"]),
        idle: millis(&spec["idle_ms"]),
        images: spec["images"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|i| Image {
                data: string(&i["data"]).expect("data"),
                mime_type: string(&i["mimeType"]).expect("mimeType"),
            })
            .collect(),
        signal: Some(signal.clone()),
        ..question(spec["ask"].as_str().expect("ask"))
    };
    let prompts = bench.count("session/prompt");
    thread::scope(|scope| {
        if cancel == Some("prompt") {
            scope.spawn(|| {
                until("the prompt", || bench.count("session/prompt") > prompts);
                signal.abort();
            });
        }
        let mut phases = Vec::new();
        let mut second = None;
        let answer = engine.ask(&q, |progress| {
            phases.push(match progress {
                Progress::Queued => {
                    bench.signal("queued");
                    json!("queued")
                }
                Progress::Starting => json!("starting"),
                Progress::Model(model) => json!({ "model": model }),
                Progress::Writing => {
                    if cancel == Some("writing") {
                        signal.abort();
                    }
                    if spec["with"].is_object() {
                        second = Some(scope.spawn(|| ask(bench, engine, &spec["with"])));
                    }
                    json!("writing")
                }
                other => panic!("unknown progress {other:?}"),
            });
        });
        let mut all = vec![(answer, phases)];
        all.extend(second.into_iter().flat_map(|s| s.join().expect("second")));
        all
    })
}

fn check(name: &str, case: &Value, ts: &Value) {
    let bench = Bench::new(&case["agent"], &case["prompts"]);
    let d = Limits::default();
    let limit = |key: &str, default| millis(&case["limits"][key]).unwrap_or(default);
    // The scripted omp notes down a message when it gets to read it, and is killed when the limit passes. A busy
    // machine takes seconds to start Bun and to read, so these two limits are never shorter here.
    let reads = |key: &str, default| limit(key, default).max(Duration::from_secs(10));
    let limits = Limits {
        handshake: reads("handshake", d.handshake),
        session: reads("session", d.session),
        total: limit("complete", d.total),
        spare: d.spare,
    };
    let engine = bench.engine(limits, |host| {
        if case["gate"] == "missing"
            && let Ok(launch) = &mut host.launch
        {
            launch.base.repo.proven = false;
        }
        if let Some(offered) = case["offered"].as_array() {
            let offered: Vec<&str> = offered.iter().filter_map(Value::as_str).collect();
            let active = case["active"].as_str();
            host.rule = Ok(rule(&json!({}), Lockdown::On, &offered, active));
        }
    });
    let mut answers = Vec::new();
    for step in case["run"].as_array().expect("run") {
        if let Some(model) = step["warm"].as_str() {
            engine.warm(Some(model));
        } else {
            answers.extend(ask(&bench, &engine, step));
        }
    }

    let differs = &case["differs"];
    let want = |key: &str| {
        if differs[key].is_null() {
            &ts[key]
        } else {
            &differs[key]
        }
    };
    let sent = want("sent").as_array().expect("sent").len();
    // The close of a session is sent without waiting.
    until(&format!("{name}: {sent} messages"), || {
        bench.methods().len() >= sent
    });
    drop(engine);
    bench.assert_nothing_runs();
    assert_eq!(bench.start_folders(), 0, "{name}: start folders left");

    let got = bench.recorded();
    for key in ["sent", "replies"] {
        assert_eq!(&got[key], want(key), "{name}: {key}");
    }
    let wanted = want("answers").as_array().expect("answers");
    assert_eq!(answers.len(), wanted.len(), "{name}: answers");
    for (i, ((answer, phases), want)) in answers.iter().zip(wanted).enumerate() {
        match &want["text"] {
            Value::String(text) => assert_eq!(&answer.text, text, "{name}: answer {i}"),
            long => {
                assert_eq!(long["length"], answer.text.len(), "{name}: length");
                let letters = long["letters"].as_str().expect("letters");
                assert!(answer.text.chars().all(|c| letters.contains(c)), "{name}");
            }
        }
        if want["phases"].is_array() {
            assert_eq!(&json!(phases), &want["phases"], "{name}: phases {i}");
        }
        let end = format!("{:?}", answer.end);
        let end = end.split('(').next().unwrap_or_default();
        let ends = case["ends"][i].as_str().unwrap_or("Done");
        assert_eq!(end, ends, "{name}: end {i}: {:?}", answer.end);
    }
}

#[test]
fn every_case_sends_and_answers_what_the_original_did() {
    let cases: Vec<Value> =
        serde_json::from_str(include_str!("../diff/short_answers_cases.json")).expect("cases");
    let recorded: Value =
        serde_json::from_str(include_str!("fixtures/short_answers.json")).expect("fixture");
    assert_eq!(recorded.as_object().expect("object").len(), cases.len());
    let next = AtomicUsize::new(0);
    let failed = Mutex::new(Vec::new());
    thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                while let Some(case) = cases.get(next.fetch_add(1, Ordering::SeqCst)) {
                    let name = case["name"].as_str().expect("name");
                    assert_eq!(
                        &recorded[name]["case"], case,
                        "{name}: changed since it ran on the original, run diff/short_answers.ts"
                    );
                    let run =
                        std::panic::AssertUnwindSafe(|| check(name, case, &recorded[name]["ts"]));
                    if std::panic::catch_unwind(run).is_err() {
                        failed.lock().expect("failed").push(name.to_owned());
                    }
                }
            });
        }
    });
    let failed = failed.into_inner().expect("failed");
    assert!(failed.is_empty(), "failed: {failed:#?}");
}

#[test]
fn a_panic_of_the_owner_leaves_no_process() {
    let bench = Bench::new(
        &json!({}),
        &json!({ "Q": [{ "chunk": "a" }, { "hang": true }] }),
    );
    thread::scope(|scope| {
        let engine = bench.plain();
        let owner = scope.spawn(move || {
            engine.ask(&question("Q"), |p| {
                assert_ne!(p, Progress::Writing, "on purpose");
            })
        });
        owner.join().expect_err("panics");
    });
    assert_eq!(bench.pids().len(), 1);
    bench.assert_nothing_runs();
}

#[test]
fn a_panic_of_one_caller_closes_its_session_and_the_next_question_works() {
    let bench = Bench::new(
        &json!({}),
        &json!({ "Q": [{ "chunk": "a" }, { "hang": true }], "R": [{ "chunk": "fine" }] }),
    );
    let engine = bench.plain();
    thread::scope(|scope| {
        let asking = scope.spawn(|| {
            engine.ask(&question("Q"), |p| {
                assert_ne!(p, Progress::Writing, "on purpose");
            })
        });
        asking.join().expect_err("panics");
    });
    let answer = engine.ask(&question("R"), |_| {});
    assert_eq!((answer.text.as_str(), answer.end), ("fine", End::Done));
    let methods = bench.methods();
    assert_eq!(methods[3..5], ["session/cancel", "session/close"]);
    assert_eq!(bench.pids().len(), 1);
}

#[test]
fn close_ends_a_process_that_is_still_starting_and_nothing_starts_after_it() {
    let bench = Bench::new(&json!({ "initialize": "hang" }), &json!({}));
    let engine = bench.engine(
        Limits {
            handshake: Duration::from_secs(600),
            ..Limits::default()
        },
        |_| {},
    );
    thread::scope(|scope| {
        let asking = scope.spawn(|| engine.ask(&question("Q"), |_| {}));
        until("initialize", || bench.count("initialize") == 1);
        assert!(engine.close(), "confirmed");
        let answer = asking.join().expect("asked");
        assert!(matches!(answer.end, End::NotStarted(_)), "{answer:?}");
    });
    bench.assert_nothing_runs();
    let after = engine.ask(&question("Q"), |_| {});
    assert_eq!(after.end, End::NotStarted("closed".into()));
    engine.warm(None);
    assert_eq!(bench.pids().len(), 1);
}

#[test]
fn restart_ends_the_running_question_and_the_next_one_gets_a_new_process() {
    let bench = Bench::new(
        &json!({}),
        &json!({ "Q": [{ "chunk": "a" }, { "hang": true }], "R": [{ "chunk": "fine" }] }),
    );
    let engine = bench.plain();
    let answer = thread::scope(|scope| {
        let (writes, written) = mpsc::channel();
        let engine = &engine;
        let asking = scope.spawn(move || {
            engine.ask(&question("Q"), |p| {
                if p == Progress::Writing {
                    writes.send(()).expect("heard");
                }
            })
        });
        written.recv().expect("writing");
        assert!(engine.restart(), "confirmed");
        asking.join().expect("asked")
    });
    assert!(matches!(answer.end, End::Died(_)), "{answer:?}");
    assert_eq!(answer.text, "a");
    bench.assert_nothing_runs();
    assert_eq!(engine.ask(&question("R"), |_| {}).text, "fine");
    assert_eq!(bench.pids().len(), 2);
}

#[test]
fn a_question_canceled_in_the_queue_does_not_wait_for_the_one_before() {
    let bench = Bench::new(
        &json!({}),
        &json!({ "Q": [{ "chunk": "one" }, { "file": "go" }] }),
    );
    let engine = bench.plain();
    thread::scope(|scope| {
        let first = scope.spawn(|| engine.ask(&question("Q"), |_| {}));
        until("the prompt", || bench.count("session/prompt") == 1);
        let signal = AbortSignal::new();
        let waiting = Question {
            signal: Some(signal.clone()),
            ..question("R")
        };
        let answer = engine.ask(&waiting, |p| {
            assert_eq!(p, Progress::Queued);
            signal.abort();
        });
        assert_eq!(answer.end, End::Canceled);
        // Only now may the first one end.
        bench.signal("go");
        assert_eq!(first.join().expect("first").text, "one");
    });
    assert_eq!(bench.count("session/new"), 1);
}

/// The lock has its case in the table; a list of the organization holds the same way.
#[test]
fn a_listed_model_that_omp_refuses_is_not_replaced_by_its_own() {
    let bench = Bench::new(
        &json!({ "refuse": ["p/new"] }),
        &json!({ "Q": [{ "chunk": "never" }] }),
    );
    let engine = bench.engine(Limits::default(), |host| {
        let listed = json!({ "models": { "allowed": ["p/new"] } });
        host.rule = Ok(rule(&listed, Lockdown::Off, &["p/new"], None));
    });
    let mut asked = question("Q");
    asked.model = Some("p/new".into());
    let end = engine.ask(&asked, |_| {}).end;
    assert!(matches!(end, End::Refused(_)), "{end:?}");
    assert_eq!(bench.count("session/prompt"), 0);
}

#[test]
fn without_a_model_list_nothing_starts_and_the_refusal_is_reported() {
    let bench = Bench::new(&json!({}), &json!({}));
    let refused = Arc::new(Mutex::new(Vec::new()));
    let engine = bench.engine(Limits::default(), |host| {
        host.rule = Err("not known".into());
        host.refused = Arc::clone(&refused);
    });
    engine.warm(Some("p/small"));
    let answer = engine.ask(&question("Q"), |_| panic!("no progress"));
    assert!(matches!(answer.end, End::Refused(_)), "{answer:?}");
    assert_eq!(refused.lock().expect("refused").len(), 1);
    assert_eq!(bench.pids(), [0_u64; 0]);
}

#[test]
fn a_prepared_session_that_is_too_old_is_not_used() {
    let bench = Bench::new(&json!({}), &json!({ "Q": [{ "chunk": "one" }] }));
    let limits = Limits {
        spare: Duration::ZERO,
        ..Limits::default()
    };
    let engine = bench.engine(limits, |_| {});
    engine.warm(None);
    assert_eq!(engine.ask(&question("Q"), |_| {}).text, "one");
    assert_eq!(bench.count("session/new"), 2);
}

#[test]
fn an_answer_over_the_limit_is_cut_off_and_canceled() {
    let bench = Bench::new(
        &json!({}),
        &json!({ "Q": [{ "flood": 170, "size": 100_000 }, { "hang": true }] }),
    );
    let engine = bench.plain();
    let answer = engine.ask(&question("Q"), |_| {});
    assert_eq!(answer.end, End::TooLong);
    assert_eq!(answer.text.len(), 167 * 100_000);
    until("the close", || bench.count("session/close") == 1);
    assert_eq!(bench.count("session/cancel"), 1);
}

#[test]
fn an_omp_that_cannot_run_or_a_host_that_refuses_starts_nothing() {
    let bench = Bench::new(&json!({}), &json!({}));
    let gone = bench.engine(Limits::default(), |host| {
        if let Ok(launch) = &mut host.launch {
            launch.base.bun = text(&bench.root.join("no-bun"));
        }
    });
    let answer = gone.ask(&question("Q"), |_| {});
    assert!(
        matches!(&answer.end, End::NotStarted(e) if e.contains("no-bun")),
        "{answer:?}"
    );
    let refuses = bench.engine(Limits::default(), |host| {
        host.launch = Err("the settings could not be written".into());
    });
    assert_eq!(
        refuses.ask(&question("Q"), |_| {}).end,
        End::NotStarted("the settings could not be written".into())
    );
    assert_eq!(bench.pids(), [0_u64; 0]);
}

#[test]
fn every_required_file_that_is_missing_refuses_the_start() {
    let bench = Bench::new(&json!({}), &json!({}));
    let repo = bench.root.join("repo");
    let omp_dir = repo.join("harness/omp");
    fs::create_dir_all(&omp_dir).expect("omp dir");
    let gate = omp_dir.join("security_extension.ts");
    let mut files = vec![gate.clone()];
    for name in [
        "refuse_tools_extension.ts",
        "asksage_extension.ts",
        "azure_entra_extension.ts",
        "vault_redact_extension.ts",
        "native_session.ts",
        "native_session.yml",
        "native_short_answer.yml",
        "acp_config.yml",
        "cache_config.yml",
        "browser_approval.yml",
        "start_preload.ts",
        "dotenv_read.ts",
        "env_names.json",
        "stderr_notice.ts",
        "omp_bun",
        "empty_bunfig.toml",
        "empty_tsconfig.json",
        "../../scanner-sidecar/server.py",
    ] {
        files.push(omp_dir.join(name));
    }
    fs::create_dir(repo.join("scanner-sidecar")).expect("scanner");
    files.extend(OVERLAYS.map(|o| bench.overlay(o)));
    let write = |file: &Path| {
        fs::write(file, "").expect("file");
        fs::set_permissions(file, fs::Permissions::from_mode(0o755)).expect("chmod");
    };
    for file in &files {
        write(file);
    }
    let mut launch = bench.launch();
    launch.base.repo.root = text(&repo);
    bench.start(&launch).expect("complete");

    for file in &files {
        fs::remove_file(file).expect("remove");
        let error = bench.start(&launch).expect_err("refused");
        let wanted = if *file == gate {
            LaunchError::NoGate(gate_refusal(&launch.base.repo))
        } else if file.ends_with("server.py") {
            LaunchError::Missing(repo.join("scanner-sidecar/server.py"))
        } else {
            LaunchError::Missing(file.clone())
        };
        assert_eq!(error, wanted.to_string());
        // A folder of that name is no file.
        fs::create_dir(file).expect("folder");
        bench.start(&launch).expect_err("refused");
        fs::remove_dir(file).expect("remove");
        write(file);
    }
    launch.base.repo.proven = false;
    let error = bench.start(&launch).expect_err("refused");
    assert_eq!(error, gate_refusal(&launch.base.repo));
}

#[test]
fn the_names_to_hide_are_sorted_and_named_once() {
    let bench = Bench::new(&json!({}), &json!({}));
    let mut launch = bench.launch();
    launch.redact = Redact::Names(["B", "A", "B"].map(String::from).into());
    launch.judge_bans = ["x/2", "x/1"].map(String::from).into();
    let env = bench.start(&launch).expect("complete").env;
    let value = |name: &str| {
        let found = env.iter().find(|(k, _)| k == name);
        found.map(|(_, v)| v.as_str())
    };
    assert_eq!(value("LUCID_VAULT_REDACT_NAMES"), Some("A,B"));
    assert_eq!(value("LUCID_JUDGE_BANS"), Some("x/2,x/1"));
}

#[test]
fn find_omp_takes_the_first_one_a_start_can_use_and_runs_none() {
    let bench = Bench::new(&json!({}), &json!({}));
    let omp = text(&bench.omp());
    let mut base = bench.launch().base;
    // No other omp of this machine.
    base.environment
        .user
        .insert("PATH".into(), "/usr/bin".into());
    let find = |bin: &str| find_omp(Some(bin), &base).expect("a folder");
    let found = find(&omp);
    assert_eq!(found.refused, [""; 0]);
    let found = found.resolution;
    assert_eq!((found.bin, found.proof), (omp.clone(), OmpProof::Proven));
    assert!(!bench.root.join("probed").exists(), "it ran");
    assert_eq!(bench.start_folders(), 0);
    let absent = text(&bench.root.join("no-omp"));
    let next = find(&absent);
    assert_eq!(next.resolution.rejected[0], absent);
    package(&bench.root, "19.7.0");
    let untested = find(&omp);
    assert_eq!(untested.resolution.rejected[0], omp);
    assert!(untested.refused[0].contains("omp 19.7.0, and LUCID was tested with"));
}

#[test]
fn names_to_hide_that_say_nothing_start_nothing() {
    let bench = Bench::new(&json!({}), &json!({}));
    let mut launch = bench.launch();
    let blank = Redact::Nothing { reason: " ".into() };
    let lists = [
        &[][..],
        &[""],
        &[" "],
        &["A B"],
        &["A,B"],
        &["1A"],
        &["Ä"],
        &["GOOD", ""],
    ];
    let names = lists.map(|l| Redact::Names(l.iter().map(ToString::to_string).collect()));
    for redact in names.into_iter().chain([blank]) {
        launch.redact = redact;
        assert_eq!(
            bench.start(&launch),
            Err(LaunchError::RedactNotStated.to_string()),
            "{:?}",
            launch.redact
        );
    }
    launch.redact = Redact::Names(vec!["_a1".into(), "B_2".into()]);
    bench.start(&launch).expect("these are names");
}

#[test]
fn only_pieces_of_the_session_that_is_asked_are_taken() {
    let bench = Bench::new(
        &json!({}),
        &json!({
            "Q": [{ "chunk": "one" }, { "until": "session/prompt" }, { "chunk": "LATE" }, { "say": "late" }, { "hang": true }],
            "R": [{ "hear": "late" }, { "chunk": "two" }],
        }),
    );
    let engine = bench.plain();
    let first = Question {
        idle: Some(Duration::from_millis(1500)),
        ..question("Q")
    };
    let answer = engine.ask(&first, |_| {});
    assert_eq!((answer.text.as_str(), answer.end), ("one", End::Stalled));
    assert_eq!(engine.ask(&question("R"), |_| {}).text, "two");
}

#[test]
fn a_permission_request_is_refused() {
    let bench = Bench::new(
        &json!({}),
        &json!({ "Q": [{ "ask": "rm -rf /" }, { "chunk": "ok" }] }),
    );
    assert_eq!(bench.plain().ask(&question("Q"), |_| {}).text, "ok");
    let refusal = json!({ "code": -32000, "message": "this client does not handle that request" });
    assert_eq!(bench.recorded()["replies"], json!([{ "error": refusal }]));
}

/// A wrapped start that ends in the program and arguments of `inner`.
fn wrapped(cmd: &str, args: &[&str], inner: &AcpSpawn) -> ContainedSpawn {
    let own = args.iter().map(ToString::to_string);
    ContainedSpawn {
        cmd: cmd.into(),
        args: own
            .chain([inner.cmd.clone()])
            .chain(inner.args.iter().cloned())
            .collect(),
        env: vec![],
        release: None,
    }
}

#[test]
fn a_wrapped_start_runs_through_the_wrapper_and_leaves_nothing() {
    let bench = Bench::new(&json!({}), &json!({ "Q": [{ "chunk": "inside" }] }));
    let seen = text(&bench.root.join("seen"));
    let released = Arc::new(AtomicUsize::new(0));
    let engine = {
        let (seen, released) = (seen.clone(), Arc::clone(&released));
        bench.engine(Limits::default(), |host| {
            host.sandbox = Box::new(move |inner| {
                let script = "echo \"$PROXY $LUCID_MODEL\" >> \"$0\"; exec \"$@\"";
                let mut start = wrapped("/bin/sh", &["-c", script, &seen], inner);
                // The variables of the start itself win.
                start.env = [("PROXY", "p"), ("LUCID_MODEL", "other")]
                    .map(|(k, v)| (k.into(), v.into()))
                    .into();
                let released = Arc::clone(&released);
                start.release = Some(Box::new(move || {
                    released.fetch_add(1, Ordering::SeqCst);
                }));
                Ok(Sandbox::Wrapped {
                    start,
                    carries: Carries::Arguments,
                })
            });
        })
    };
    assert_eq!(engine.ask(&question("Q"), |_| {}).text, "inside");
    assert_eq!(fs::read_to_string(&seen).expect("seen"), "p p/chat\n");
    assert_eq!(released.load(Ordering::SeqCst), 1);
    drop(engine);
    assert_eq!(released.load(Ordering::SeqCst), 1);
    bench.assert_nothing_runs();
}

/// Where bubblewrap works, the end of the wrapper is the end of omp.
#[cfg(target_os = "linux")]
#[test]
fn a_panic_of_the_owner_leaves_no_process_in_bubblewrap() {
    const BWRAP: &str = "/usr/bin/bwrap";
    const ARGS: [&str; 5] = ["--die-with-parent", "--dev-bind", "/", "/", "--"];
    let works = Command::new(BWRAP).args(ARGS).arg("/bin/true").status();
    if !works.is_ok_and(|status| status.success()) {
        return;
    }
    let prompts = json!({ "Q": [{ "chunk": "a" }, { "hang": true }] });
    let bench = Bench::new(&json!({}), &prompts);
    let engine = bench.engine(Limits::default(), |host| {
        host.sandbox = Box::new(|inner| {
            Ok(Sandbox::Wrapped {
                start: wrapped(BWRAP, &ARGS, inner),
                carries: Carries::Arguments,
            })
        });
    });
    thread::scope(|scope| {
        let owner = scope.spawn(move || {
            engine.ask(&question("Q"), |p| {
                assert_ne!(p, Progress::Writing, "on purpose");
            })
        });
        owner.join().expect_err("panics");
    });
    assert_eq!(bench.pids().len(), 1);
    // The kernel ends it once the wrapper is gone, which is a moment later.
    until("the end of omp", || !bench.anything_runs());
}

#[test]
fn without_a_usable_answer_to_the_sandbox_nothing_starts() {
    let bench = Bench::new(&json!({}), &json!({}));
    let released = Arc::new(AtomicUsize::new(0));
    let sh = |change: fn(&mut ContainedSpawn)| -> Box<AnswerSandbox> {
        let released = Arc::clone(&released);
        Box::new(move |inner| {
            let mut start = wrapped("/bin/sh", &["-c", "exec \"$@\"", "sh"], inner);
            change(&mut start);
            let released = Arc::clone(&released);
            start.release = Some(Box::new(move || {
                released.fetch_add(1, Ordering::SeqCst);
            }));
            Ok(Sandbox::Wrapped {
                start,
                carries: Carries::Arguments,
            })
        })
    };
    let answers: Vec<(&str, Box<AnswerSandbox>)> = vec![
        ("not known", Box::new(|_| Err("not known".into()))),
        (
            "managed policy requires",
            Box::new(|_| Ok(no_sandbox(Isolation::Required))),
        ),
        (
            "no reason",
            Box::new(|_| {
                Ok(Sandbox::Unavailable {
                    reason: String::new(),
                    isolation: Isolation::NotRequired,
                })
            }),
        ),
        ("absolute path", sh(|s| s.cmd = "sh".into())),
        ("unchanged", sh(|s| s.args.truncate(4))),
        (
            "unchanged",
            sh(|s| {
                s.args.remove(5);
            }),
        ),
        ("unchanged", sh(|s| s.args.push("--more".into()))),
        ("unchanged", sh(|s| s.args[6] = "other".into())),
        (
            "the program itself",
            Box::new(|inner| {
                Ok(Sandbox::Wrapped {
                    start: ContainedSpawn {
                        cmd: inner.cmd.clone(),
                        args: inner.args.clone(),
                        env: vec![],
                        release: None,
                    },
                    carries: Carries::Arguments,
                })
            }),
        ),
    ];
    let refused = |want: &str, answer: Box<AnswerSandbox>| {
        let engine = bench.engine(Limits::default(), |host| host.sandbox = answer);
        let end = engine.ask(&question("Q"), |_| {}).end;
        assert!(
            matches!(&end, End::NotStarted(e) if e.contains(want)),
            "{want}: {end:?}"
        );
    };
    for (want, answer) in answers {
        refused(want, answer);
    }
    assert_eq!(released.load(Ordering::SeqCst), 5, "one for each /bin/sh");
    assert_eq!(bench.pids(), [0_u64; 0]);
}

/// The model of each question asked under `rule`; None: refused.
fn models_under(rule: ModelRule, agent: &Value, asked: &[Option<&str>]) -> Vec<Option<String>> {
    let bench = Bench::new(agent, &json!({ "Q": [{ "chunk": "ok" }] }));
    let engine = bench.engine(Limits::default(), |host| host.rule = Ok(rule));
    asked
        .iter()
        .map(|model| {
            let mut on = None;
            let q = Question {
                model: model.map(str::to_owned),
                ..question("Q")
            };
            let answer = engine.ask(&q, |p| {
                if let Progress::Model(model) = p {
                    on = Some(model.expect("always named under a restriction"));
                }
            });
            let refused = matches!(answer.end, End::Refused(_));
            assert_eq!(refused, on.is_none(), "{answer:?}");
            assert_eq!(answer.text.is_empty(), refused, "{answer:?}");
            on
        })
        .collect()
}

#[test]
fn a_rule_carries_the_managed_lists_with_and_without_the_lock() {
    let offered = ["x/denied-1", "x/small", "asksage-openai/a", "y/other"];
    let on = |managed: Value, lock, current| {
        let rule = rule(&managed, lock, &offered, current);
        let asked = [
            Some("x/denied-1"),
            Some("y/other"),
            Some("X/Small-new"),
            None,
        ];
        models_under(rule, &json!({}), &asked)
            .into_iter()
            .map(|m| m.unwrap_or_else(|| "refused".into()))
            .collect::<Vec<_>>()
    };
    let lists = json!({ "models": { "allowed": ["X/", "asksage"], "denied": ["Denied", ""] } });
    assert_eq!(
        on(lists.clone(), Lockdown::Off, Some("y/other")),
        ["x/small", "x/small", "X/Small-new", "x/small"]
    );
    assert_eq!(
        on(lists, Lockdown::On, None),
        ["asksage-openai/a"; 4],
        "both must hold"
    );
    for lock in [
        json!({ "asksageOnly": true }),
        json!({ "models": { "asksageOnly": true } }),
    ] {
        assert_eq!(on(lock, Lockdown::Off, None), ["asksage-openai/a"; 4]);
    }
    let nothing = json!({ "models": { "allowed": ["z/"] } });
    assert_eq!(on(nothing, Lockdown::Off, None), ["refused"; 4]);
}

#[test]
fn under_managed_lists_a_model_omp_refuses_is_never_replaced_by_its_own() {
    let managed = json!({ "models": { "denied": ["denied"] } });
    let rule = rule(&managed, Lockdown::Off, &["x/small"], None);
    let agent = json!({ "refuse": ["x/small"] });
    assert_eq!(models_under(rule, &agent, &[Some("x/small")]), [None]);
}

#[test]
fn attested_providers_answer_under_the_lock_of_the_user() {
    let enclave = [lucid_policy::lockdown_route::EnclaveProviderRef {
        omp_provider: "dgx".into(),
        enabled: true,
        enclave: Some(true),
        base_url: None,
    }];
    let offered = ["dgx/glm".to_owned()];
    let make = |managed: &Value| {
        let managed = ManagedConfig::read(managed).expect("a policy that can be read");
        ModelRule::new(ModelFacts {
            managed: Managed::Config(&managed),
            lockdown: Lockdown::On,
            local_providers: &enclave,
            offered: &offered,
            current: None,
        })
    };
    let user = make(&json!({}));
    assert_eq!(
        models_under(user, &json!({}), &[None]),
        [Some("dgx/glm".into())]
    );
    let managed = make(&json!({ "asksageOnly": true }));
    assert_eq!(models_under(managed, &json!({}), &[None]), [None]);
}

#[test]
fn a_managed_configuration_is_not_read_with_a_slip_or_an_unknown_model_key() {
    let denied = json!({ "models": { "denied": ["x/"] } });
    ManagedConfig::read(&denied).expect("known");
    ManagedConfig::read(&json!({ "models": null, "asksageOnly": null })).expect("known");
    let every_key = json!({
        "orgName": "O", "attribution": {}, "asksageOnly": false, "updateChannel": "feed",
        "updateFeedUrl": "", "security": {}, "logging": {}, "skillRegistry": {}, "collab": {},
        "workspaceRoots": [], "mcpCatalog": [], "browserRelay": "off",
        "browserRelayExtensionDir": "", "jobs": {}, "fleet": {}, "features": {}, "mcpServers": [],
        "models": { "asksageOnly": false, "allowed": [], "denied": [], "lock": true },
    });
    ManagedConfig::read(&every_key).expect("known");
    // Keys of a newer version, and notes, are left alone.
    let newer = json!({
        "telemetry": { "off": true }, "$schema": "x", "_comment": "x",
        "security": { "new": 1 }, "models": { "denied": ["x/"] },
    });
    assert_eq!(
        ManagedConfig::read(&newer).expect("read"),
        ManagedConfig::read(&denied).expect("read")
    );
    let top = "ask your administrator to put the settings at the top level";
    let correct = "ask your administrator to correct it";
    let models = "write it \"models\"";
    for (config, key, then) in [
        (json!([]), "no object", correct),
        (json!(null), "no object", correct),
        (
            json!({ "config": denied, "path": "/etc/lucidagentide/managed-config.json" }),
            "\"config\"",
            top,
        ),
        (json!({ "config": null }), "\"config\"", top),
        (json!({ "path": null }), "\"path\"", top),
        (json!({ "model": {} }), "\"model\"", models),
        (json!({ "Model": {} }), "\"Model\"", models),
        (json!({ "Models": denied }), "\"Models\"", models),
        (
            json!({ "AskSageOnly": true }),
            "\"AskSageOnly\"",
            "write it \"asksageOnly\"",
        ),
        (json!({ "asksageOnly": "yes" }), "asksageOnly", correct),
        (json!({ "models": ["x/"] }), "models", correct),
        (
            json!({ "models": { "Denied": ["x/"] } }),
            "\"Denied\" under models",
            "write it \"denied\"",
        ),
        (
            json!({ "models": { "deny": ["x/"] } }),
            "\"deny\" under models",
            "update LUCID or ask your administrator",
        ),
        (
            json!({ "models": { "allowed": "x/" } }),
            "models.allowed",
            correct,
        ),
        (
            json!({ "models": { "allowed": [""] } }),
            "models.allowed",
            correct,
        ),
        (
            json!({ "models": { "denied": [" ", "\t"] } }),
            "models.denied",
            correct,
        ),
        (
            json!({ "models": { "denied": ["x/", 1] } }),
            "models.denied",
            correct,
        ),
        (
            json!({ "models": { "asksageOnly": 1 } }),
            "models.asksageOnly",
            correct,
        ),
    ] {
        let error = ManagedConfig::read(&config).expect_err(&config.to_string());
        assert!(error.contains(key) && error.ends_with(then), "{error}");
    }
}

#[test]
fn a_question_is_refused_with_the_reason_the_host_has_no_rule() {
    let bench = Bench::new(&json!({}), &json!({}));
    let reason = ManagedConfig::read(&json!({ "models": { "onlyThese": [] } })).expect_err("new");
    let refused = Arc::new(Mutex::new(Vec::new()));
    let engine = bench.engine(Limits::default(), |host| {
        host.rule = Err(reason.clone());
        host.refused = Arc::clone(&refused);
    });
    let end = engine.ask(&question("Q"), |_| {}).end;
    assert_eq!(end, End::Refused(reason.clone()));
    assert_eq!(*refused.lock().expect("refused"), [reason]);
    assert_eq!(bench.pids(), [0_u64; 0]);
}

#[test]
fn omp_starts_in_a_new_folder_of_its_own_and_the_session_gets_the_workspace() {
    let bench = Bench::new(&json!({}), &json!({ "Q": [{ "chunk": "ok" }] }));
    let engine = bench.plain();
    assert_eq!(engine.ask(&question("Q"), |_| {}).text, "ok");
    let trace = bench.trace();
    let start = &trace[0]["start"];
    let opened = trace.iter().find(|l| l["method"] == "session/new");
    let ws = text(&bench.root.join("ws"));
    assert_eq!(opened.expect("session")["params"]["cwd"], ws);

    let own = fs::read_dir(bench.root.join("own")).expect("own");
    let folders: Vec<_> = own.map(|e| e.expect("entry").path()).collect();
    assert_eq!(folders.len(), 1);
    assert_eq!(start["cwd"], text(&folders[0]));
    let inside: Vec<_> = fs::read_dir(&folders[0]).expect("folder").collect();
    assert_eq!(inside.len(), 2);
    let bunfig = fs::read(folders[0].join("bunfig.toml")).expect("bunfig");
    assert_eq!(bunfig, b"");
    let tsconfig = fs::read_to_string(folders[0].join("tsconfig.json")).expect("tsconfig");
    assert_eq!(tsconfig, "{}\n");
    let mode = fs::symlink_metadata(&folders[0])
        .expect("folder")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o700);
    drop(engine);
    assert_eq!(bench.start_folders(), 0);
}

#[test]
fn a_folder_or_a_link_that_is_there_already_is_never_the_start_folder() {
    let bench = Bench::new(&json!({}), &json!({}));
    let own = bench.root.join("own");
    let launch = bench.launch();
    let first = bench.start(&launch).expect("complete").cwd;
    let name = text(&first);
    let (stem, n) = name.rsplit_once('-').expect("numbered");
    let n: usize = n.parse().expect("number");
    // Other tests of this process count too, so a range of the next names is taken.
    for n in n + 1..n + 200 {
        let next = PathBuf::from(format!("{stem}-{n}"));
        if n % 2 == 0 {
            std::os::unix::fs::symlink(bench.root.join("ws"), next).expect("link");
        } else {
            fs::create_dir(next).expect("folder");
        }
    }
    let cwd = &bench.start(&launch).expect("complete").cwd;
    let used: usize = text(cwd)
        .rsplit_once('-')
        .expect("numbered")
        .1
        .parse()
        .expect("number");
    assert!(used >= n + 200, "{used} was taken");

    let mut launch = launch;
    for wrong in [
        PathBuf::from("own"),
        bench.root.join("absent/own"),
        bench.omp(),
    ] {
        launch.base.own_folder = wrong;
        let error = bench.start(&launch).expect_err("refused");
        assert!(error.contains("no folder in"), "{error}");
    }
    launch.base.own_folder.clone_from(&own);
    for mode in [0o777, 0o770, 0o1777] {
        fs::set_permissions(&own, fs::Permissions::from_mode(mode)).expect("chmod");
        bench.start(&launch).expect_err("others may write to it");
    }
}

#[test]
fn bun_is_run_by_its_own_name_without_env_files() {
    let bench = Bench::new(&json!({}), &json!({}));
    let mut launch = bench.launch();
    let omp = launch.omp.clone();
    let preload = text(&repo().join("harness/omp/start_preload.ts"));
    let runs = |launch: &Launch, script: &str| {
        let start = bench.start(launch).expect("complete");
        let own = |flag: &str, file: &str| format!("{flag}={}", text(&start.cwd.join(file)));
        assert_eq!(start.cmd, bun());
        let wanted = [
            own("--config", "bunfig.toml"),
            "--no-env-file".into(),
            own("--tsconfig-override", "tsconfig.json"),
            "--preload".into(),
            preload.clone(),
            script.into(),
            "acp".into(),
            "--cwd".into(),
            launch.workspace.clone(),
        ];
        assert_eq!(start.args[..wanted.len()], wanted);
    };
    runs(&launch, &omp);
    let link = bench.root.join("link");
    std::os::unix::fs::symlink(&omp, &link).expect("link");
    launch.omp = text(&link);
    runs(&launch, &omp);

    // A Windows shim, in a project and global.
    for (shim, package) in [
        (
            "p/node_modules/.bin",
            "p/node_modules/@oh-my-pi/pi-coding-agent",
        ),
        (
            "b/bin",
            "b/install/global/node_modules/@oh-my-pi/pi-coding-agent",
        ),
    ] {
        let (shim, package) = (bench.root.join(shim), bench.root.join(package));
        fs::create_dir_all(&shim).expect("shim folder");
        for file in ["omp.exe", "omp.bunx"] {
            fs::write(shim.join(file), "MZ").expect("shim");
        }
        launch.omp = text(&shim.join("omp.exe"));
        let error = bench.start(&launch).expect_err("no script");
        assert!(error.contains("shim without omp's script"), "{error}");
        fs::create_dir_all(package.join("dist")).expect("script folder");
        let script = package.join("dist/cli.js");
        fs::write(&script, "").expect("script");
        fs::copy(
            bench.root.join("omp/package.json"),
            package.join("package.json"),
        )
        .expect("copy");
        runs(&launch, &text(&script));
    }

    launch.omp.clone_from(&omp);
    launch.base.bun = "bun".into();
    let error = bench.start(&launch).expect_err("refused");
    assert!(error.contains("where Bun is"), "{error}");
    launch.base.bun = bun();
    // Only the script of omp's package can be given what a start needs.
    let other = bench.root.join("other");
    launch.omp = text(&other);
    for content in ["\x7fELF", "#!/bin/sh\nexec bun cli.js\n"] {
        fs::write(&other, content).expect("program");
        let error = bench.start(&launch).expect_err("refused");
        assert!(error.contains("not the script of omp's package"), "{error}");
    }
    launch.omp = "omp".into();
    bench.start(&launch).expect_err("refused");
    launch.omp = omp;
    launch.workspace = "ws".into();
    bench.start(&launch).expect_err("refused");
}

/// Lets a test hold the host at one point of a start.
struct Stop {
    reached: mpsc::Receiver<()>,
    go_on: mpsc::Sender<()>,
}

/// Stops the first call of the function it gives.
fn stop_once() -> (Stop, impl Fn() + Send + Sync) {
    let (here, reached) = mpsc::channel();
    let (go_on, wait) = mpsc::channel();
    let once = Mutex::new(Some((here, wait)));
    let call = move || {
        let first = once.lock().expect("once").take();
        if let Some((here, wait)) = first {
            here.send(()).expect("the test waits");
            // An error: the test is over.
            let _ = wait.recv();
        }
    };
    (Stop { reached, go_on }, call)
}

#[test]
fn a_start_under_way_at_a_restart_never_runs() {
    for at_sandbox in [false, true] {
        let bench = Bench::new(&json!({}), &json!({ "Q": [{ "chunk": "new" }] }));
        let (stop, call) = stop_once();
        let engine = bench.engine(Limits::default(), |host| {
            if at_sandbox {
                host.sandbox = Box::new(move |_| {
                    call();
                    Ok(no_sandbox(Isolation::NotRequired))
                });
            } else {
                host.on_launch = Box::new(call);
            }
        });
        thread::scope(|scope| {
            let before = scope.spawn(|| engine.ask(&question("Q"), |_| {}));
            stop.reached.recv().expect("the start is under way");
            assert!(engine.restart(), "confirmed");
            stop.go_on.send(()).expect("held");
            let end = before.join().expect("asked").end;
            assert!(matches!(end, End::NotStarted(_)), "{end:?}");
        });
        assert_eq!(bench.pids(), [0_u64; 0], "at_sandbox: {at_sandbox}");
        assert_eq!(engine.ask(&question("Q"), |_| {}).text, "new");
        assert_eq!(bench.pids().len(), 1);
    }
}

#[test]
fn a_question_after_a_restart_does_not_get_the_start_from_before() {
    let bench = Bench::new(&json!({}), &json!({ "Q": [{ "chunk": "new" }] }));
    let (stop, call) = stop_once();
    let launches = Arc::new(AtomicUsize::new(0));
    let engine = bench.engine(Limits::default(), |host| {
        let launches = Arc::clone(&launches);
        host.on_launch = Box::new(move || {
            launches.fetch_add(1, Ordering::SeqCst);
            call();
        });
    });
    thread::scope(|scope| {
        let signal = AbortSignal::new();
        let given_up = Question {
            signal: Some(signal.clone()),
            ..question("Q")
        };
        let engine = &engine;
        let before = scope.spawn(move || engine.ask(&given_up, |_| {}));
        stop.reached.recv().expect("the start is under way");
        signal.abort();
        assert_eq!(before.join().expect("asked").end, End::Canceled);
        assert!(engine.restart(), "confirmed");
        let after = scope.spawn(|| engine.ask(&question("Q"), |_| {}));
        thread::sleep(Duration::from_millis(100));
        assert_eq!(launches.load(Ordering::SeqCst), 1, "one start at a time");
        stop.go_on.send(()).expect("held");
        assert_eq!(after.join().expect("asked").text, "new");
    });
    assert_eq!(launches.load(Ordering::SeqCst), 2);
    assert_eq!(bench.pids().len(), 1);
}

#[test]
fn a_question_whose_model_rule_was_read_before_a_restart_never_runs() {
    let offered = ["public/gpt", "asksage-openai/a"];
    let under = |lock| rule(&json!({}), lock, &offered, None);
    let asked = Question {
        model: Some("public/gpt".into()),
        ..question("Q")
    };
    for warm in [false, true] {
        let bench = Bench::new(&json!({}), &json!({ "Q": [{ "chunk": "ok" }] }));
        let (stop, call) = stop_once();
        let changed = Arc::new(Mutex::new(None));
        let engine = bench.engine(Limits::default(), |host| {
            host.rule = Ok(under(Lockdown::Off));
            host.changed = Arc::clone(&changed);
            host.on_models = Box::new(call);
        });
        thread::scope(|scope| {
            let before = scope.spawn(|| {
                if warm {
                    engine.warm(Some("public/gpt"));
                    None
                } else {
                    Some(engine.ask(&asked, |_| {}).end)
                }
            });
            stop.reached.recv().expect("the rule is read");
            *changed.lock().expect("changed") = Some(under(Lockdown::On));
            assert!(engine.restart(), "confirmed");
            stop.go_on.send(()).expect("held");
            if let Some(end) = before.join().expect("asked") {
                assert_eq!(end, End::NotStarted("restarted meanwhile".into()));
            }
        });
        assert_eq!(bench.pids(), [0_u64; 0], "warm: {warm}");
        let mut on = None;
        let answer = engine.ask(&asked, |p| {
            if let Progress::Model(model) = p {
                on = model;
            }
        });
        assert_eq!(answer.text, "ok", "{answer:?}");
        assert_eq!(on.as_deref(), Some("asksage-openai/a"));
    }
}

#[test]
fn a_warm_that_runs_out_of_time_leaves_the_running_question_alone() {
    let bench = Bench::new(
        &json!({ "settle_model": "hang" }),
        &json!({ "Q": [{ "chunk": "one" }, { "file": "go" }, { "chunk": "two" }], "R": [{ "chunk": "new" }] }),
    );
    let limits = Limits {
        session: Duration::from_millis(1000),
        ..Limits::default()
    };
    let engine = bench.engine(limits, |_| {});
    thread::scope(|scope| {
        let (writes, written) = mpsc::channel();
        let engine = &engine;
        let asking = scope.spawn(move || {
            engine.ask(&question("Q"), |p| {
                if p == Progress::Writing {
                    writes.send(()).expect("heard");
                }
            })
        });
        written.recv().expect("writing");
        engine.warm(Some("p/small"));
        // Nor does the next one replace the process under the question.
        engine.warm(Some("p/small"));
        // An end on another thread would be over by now.
        thread::sleep(Duration::from_millis(300));
        bench.signal("go");
        let answer = asking.join().expect("asked");
        assert_eq!((answer.text.as_str(), answer.end), ("onetwo", End::Done));
    });
    assert_eq!(bench.pids().len(), 1);
    assert_eq!(engine.ask(&question("R"), |_| {}).text, "new");
    assert_eq!(bench.pids().len(), 2, "the next question replaces it");
}

#[test]
fn a_start_given_up_while_the_host_is_in_launch_goes_no_further() {
    for how in ["restart", "moved", "dropped"] {
        let bench = Bench::new(&json!({}), &json!({}));
        let (stop, call) = stop_once();
        let sandboxes = Arc::new(AtomicUsize::new(0));
        // Held by the host, so as long as the engine or its start thread is there.
        let host_is_there = Arc::new(());
        let engine = bench.engine(Limits::default(), |host| {
            let held = Arc::clone(&host_is_there);
            host.on_launch = Box::new(move || {
                drop(Arc::clone(&held));
                call();
            });
            let sandboxes = Arc::clone(&sandboxes);
            host.sandbox = Box::new(move |_| {
                sandboxes.fetch_add(1, Ordering::SeqCst);
                Ok(no_sandbox(Isolation::NotRequired))
            });
        });
        let signal = AbortSignal::new();
        let q = Question {
            signal: Some(signal.clone()),
            ..question("Q")
        };
        let release = || stop.go_on.send(()).expect("held");
        if how == "dropped" {
            thread::scope(|scope| {
                let asking = scope.spawn(|| engine.ask(&q, |_| {}).end);
                stop.reached.recv().expect("the start is under way");
                signal.abort();
                assert_eq!(asking.join().expect("asked"), End::Canceled);
            });
            drop(engine);
            release();
            until("the start thread is gone", || {
                Arc::strong_count(&host_is_there) == 1
            });
        } else {
            let ended = thread::scope(|scope| {
                let asking = scope.spawn(|| engine.ask(&q, |_| {}).end);
                stop.reached.recv().expect("the start is under way");
                if how == "restart" {
                    assert!(engine.restart(), "confirmed");
                    release();
                    asking.join().expect("asked")
                } else {
                    let during = engine.without_process(|| {
                        release();
                        asking.join().expect("asked")
                    });
                    during.expect("nothing ran")
                }
            });
            assert!(matches!(ended, End::NotStarted(_)), "{how}: {ended:?}");
        }
        assert_eq!(sandboxes.load(Ordering::SeqCst), 0, "{how}: sandbox asked");
        assert!(!bench.root.join("own").exists(), "{how}: a folder was made");
        assert_eq!(bench.pids(), [0_u64; 0]);
    }
}

#[test]
fn cancel_and_the_total_limit_hold_while_the_process_starts() {
    let bench = Bench::new(&json!({ "initialize": "hang" }), &json!({}));
    let limits = Limits {
        // Longer than the limit below: a question that waits for the start to end is too late.
        handshake: Duration::from_secs(60),
        total: Duration::from_millis(1500),
        ..Limits::default()
    };
    let engine = bench.engine(limits, |_| {});
    let began = Instant::now();
    assert_eq!(engine.ask(&question("Q"), |_| {}).end, End::TimedOut);
    until("initialize", || bench.count("initialize") == 1);
    let signal = AbortSignal::new();
    let q = Question {
        signal: Some(signal.clone()),
        ..question("Q")
    };
    thread::scope(|scope| {
        let asking = scope.spawn(|| engine.ask(&q, |_| {}));
        thread::sleep(Duration::from_millis(100));
        signal.abort();
        assert_eq!(asking.join().expect("asked").end, End::Canceled);
    });
    assert!(began.elapsed() < Duration::from_secs(20), "waited too long");
    assert_eq!(bench.pids().len(), 1);
    drop(engine);
    bench.assert_nothing_runs();
}

#[test]
fn the_next_question_uses_the_start_of_a_canceled_one() {
    let bench = Bench::new(&json!({}), &json!({ "Q": [{ "chunk": "ok" }] }));
    let (stop, call) = stop_once();
    let engine = bench.engine(Limits::default(), |host| host.on_launch = Box::new(call));
    let signal = AbortSignal::new();
    let canceled = Question {
        signal: Some(signal.clone()),
        ..question("Q")
    };
    thread::scope(|scope| {
        let first = scope.spawn(|| engine.ask(&canceled, |_| {}));
        stop.reached.recv().expect("the start is under way");
        signal.abort();
        assert_eq!(first.join().expect("asked").end, End::Canceled);
        stop.go_on.send(()).expect("held");
    });
    assert_eq!(engine.ask(&question("Q"), |_| {}).text, "ok");
    assert_eq!(bench.pids().len(), 1);
}

#[test]
fn a_process_that_opens_no_session_in_time_is_replaced() {
    let bench = Bench::new(&json!({ "new": "hang" }), &json!({}));
    let limits = Limits {
        session: Duration::from_millis(500),
        ..Limits::default()
    };
    let engine = bench.engine(limits, |_| {});
    for asked in 1..=2 {
        let end = engine.ask(&question("Q"), |_| {}).end;
        assert!(matches!(end, End::Failed(_)), "{end:?}");
        assert_eq!(bench.pids().len(), asked);
        until("the end of the process", || !bench.anything_runs());
    }
}

#[test]
fn only_a_refusal_of_omp_counts_as_a_refused_model() {
    // What the question ends with, and whether it said which model it runs on.
    let ends =
        |managed: &Value, limits: Limits, act: &(dyn Fn(&ShortAnswers, &AbortSignal) + Sync)| {
            let bench = Bench::new(&json!({ "settle_model": "hang" }), &json!({ "Q": [] }));
            let rule = rule(managed, Lockdown::Off, &[], None);
            let engine = bench.engine(limits, |host| host.rule = Ok(rule));
            let signal = AbortSignal::new();
            let q = Question {
                model: Some("x/small".into()),
                signal: Some(signal.clone()),
                ..question("Q")
            };
            let mut on = false;
            let end = thread::scope(|scope| {
                scope.spawn(|| {
                    until("the model is set", || {
                        bench.count("session/set_config_option") == 1
                    });
                    act(&engine, &signal);
                });
                engine
                    .ask(&q, |p| on |= matches!(p, Progress::Model(_)))
                    .end
            });
            (end, on)
        };
    let short = Limits {
        session: Duration::from_millis(1500),
        ..Limits::default()
    };
    for managed in [json!({}), json!({ "models": { "denied": ["denied"] } })] {
        let canceled = ends(&managed, Limits::default(), &|_, signal| signal.abort());
        assert_eq!(canceled, (End::Canceled, false));
        let died = ends(&managed, Limits::default(), &|engine, _| {
            engine.restart();
        });
        assert!(matches!(died, (End::Died(_), false)), "{died:?}");
        let late = ends(&managed, short, &|_, _| {});
        assert!(matches!(late, (End::Failed(_), false)), "{late:?}");
    }
}

#[test]
fn a_prepared_session_of_another_workspace_is_not_used() {
    let bench = Bench::new(&json!({}), &json!({ "Q": [{ "chunk": "ok" }] }));
    let moved = Arc::new(Mutex::new(None));
    let engine = bench.engine(Limits::default(), |host| host.moved = Arc::clone(&moved));
    engine.warm(None);
    let other = text(&bench.root.join("other-ws"));
    fs::create_dir(&other).expect("workspace");
    *moved.lock().expect("moved") = Some(other.clone());
    assert_eq!(engine.ask(&question("Q"), |_| {}).text, "ok");
    let trace = bench.trace();
    let of = |method: &str| trace.iter().rfind(|l| l["method"] == method);
    assert_eq!(of("session/new").expect("new")["params"]["cwd"], other);
    let asked = &of("session/prompt").expect("prompt")["params"]["sessionId"];
    assert_eq!(asked, "s2");
}

#[test]
fn after_close_the_host_is_not_asked_for_a_start() {
    let bench = Bench::new(&json!({}), &json!({}));
    let launches = Arc::new(AtomicUsize::new(0));
    let engine = bench.engine(Limits::default(), |host| {
        let launches = Arc::clone(&launches);
        host.on_launch = Box::new(move || {
            launches.fetch_add(1, Ordering::SeqCst);
        });
    });
    assert!(engine.close(), "confirmed");
    engine.warm(None);
    let end = engine.ask(&question("Q"), |_| {}).end;
    assert_eq!(end, End::NotStarted("closed".into()));
    assert_eq!(launches.load(Ordering::SeqCst), 0);
}

#[test]
fn a_panic_of_the_host_during_a_start_ends_the_question_only() {
    let bench = Bench::new(&json!({}), &json!({ "Q": [{ "chunk": "ok" }] }));
    let engine = bench.engine(Limits::default(), |host| {
        let first = AtomicUsize::new(0);
        host.on_launch = Box::new(move || {
            assert_ne!(first.fetch_add(1, Ordering::SeqCst), 0, "on purpose");
        });
    });
    let end = engine.ask(&question("Q"), |_| {}).end;
    assert!(matches!(end, End::NotStarted(_)), "{end:?}");
    assert_eq!(engine.ask(&question("Q"), |_| {}).text, "ok");
}

#[test]
fn removing_the_start_folder_does_not_follow_a_link_in_its_place() {
    let bench = Bench::new(&json!({}), &json!({ "Q": [{ "chunk": "ok" }] }));
    let ws = bench.root.join("ws");
    fs::write(ws.join("tsconfig.json"), "{}\n").expect("tsconfig");
    let engine = bench.plain();
    assert_eq!(engine.ask(&question("Q"), |_| {}).text, "ok");
    let trace = bench.trace();
    let folder = PathBuf::from(trace[0]["start"]["cwd"].as_str().expect("cwd"));
    fs::rename(&folder, bench.root.join("aside")).expect("rename");
    std::os::unix::fs::symlink(&ws, &folder).expect("link");
    drop(engine);
    assert!(
        ws.join("tsconfig.json").is_file(),
        "the user's file is gone"
    );
    assert!(fs::symlink_metadata(&folder).is_ok(), "the link stays");
}

#[test]
fn a_start_folder_is_not_kept_for_a_process_that_ended() {
    let bench = Bench::new(
        &json!({}),
        &json!({ "Q": [{ "exit": 1 }], "R": [{ "chunk": "ok" }] }),
    );
    let engine = bench.plain();
    engine.warm(Some("p/small"));
    let end = engine.ask(&question("Q"), |_| {}).end;
    assert!(matches!(end, End::Died(_)), "{end:?}");
    assert_eq!(engine.ask(&question("R"), |_| {}).text, "ok");
    assert_eq!(bench.pids().len(), 2);
    assert_eq!(bench.start_folders(), 1);
    assert!(engine.restart(), "confirmed");
    assert_eq!(bench.start_folders(), 0);
}

#[test]
fn a_start_removes_the_folders_of_processes_that_are_gone() {
    let bench = Bench::new(&json!({}), &json!({}));
    let launch = bench.launch();
    bench.start(&launch).expect("complete");
    let own = bench.root.join("own");
    let mut child = Command::new("/bin/sh")
        .args(["-c", ":"])
        .spawn()
        .expect("sh");
    let gone = child.id();
    child.wait().expect("ended");
    let runs = std::process::id();
    let folder = |name: String, files: &[&str]| {
        let path = own.join(name);
        fs::create_dir(&path).expect("folder");
        for file in files {
            fs::write(path.join(file), "{}\n").expect("file");
        }
        path
    };
    let removed = [
        folder(format!("omp-start-{gone}-0"), &["tsconfig.json"]),
        folder(format!("omp-start-{gone}-1"), &[]),
        // Of this number and not made here: left by an engine before this one, in a container.
        folder(format!("omp-start-{runs}-999999"), &["tsconfig.json"]),
    ];
    let link = own.join(format!("omp-start-{gone}-2"));
    let stays = [
        folder(format!("omp-start-{gone}-3"), &["tsconfig.json", "notes"]),
        folder(format!("omp-start-{gone}"), &["tsconfig.json"]),
        folder("other".into(), &["tsconfig.json"]),
    ];
    std::os::unix::fs::symlink(&stays[2], &link).expect("link");
    // One that this process made and still uses.
    let engine = bench.plain();
    engine.warm(None);
    let used = PathBuf::from(bench.trace()[0]["start"]["cwd"].as_str().expect("cwd"));
    bench.start(&launch).expect("complete");
    assert!(used.join("tsconfig.json").exists(), "{}", used.display());
    for path in removed {
        assert!(!path.exists(), "{}", path.display());
    }
    for path in stays.iter().chain([&link]) {
        assert!(path.join("tsconfig.json").exists(), "{}", path.display());
    }
    assert!(stays[0].join("notes").exists());
}

#[test]
fn nothing_runs_or_starts_while_the_workspace_is_moved() {
    let bench = Bench::new(&json!({}), &json!({ "Q": [{ "chunk": "ok" }] }));
    let engine = bench.plain();
    assert_eq!(engine.ask(&question("Q"), |_| {}).text, "ok");
    let moved = engine.without_process(|| {
        bench.assert_nothing_runs();
        engine.warm(None);
        let end = engine.ask(&question("Q"), |_| {}).end;
        assert!(matches!(end, End::NotStarted(_)), "{end:?}");
        assert_eq!(engine.without_process(|| ()), None, "one at a time");
        bench.pids().len()
    });
    assert_eq!(moved, Some(1));
    assert_eq!(engine.ask(&question("Q"), |_| {}).text, "ok");
    assert_eq!(bench.pids().len(), 2);

    thread::scope(|scope| {
        let moving = scope.spawn(|| engine.without_process(|| panic!("on purpose")));
        moving.join().expect_err("panics");
    });
    assert_eq!(engine.ask(&question("Q"), |_| {}).text, "ok");
}

#[test]
fn a_start_under_way_when_the_workspace_is_moved_never_runs() {
    let bench = Bench::new(&json!({}), &json!({}));
    let (stop, call) = stop_once();
    let engine = bench.engine(Limits::default(), |host| host.on_launch = Box::new(call));
    thread::scope(|scope| {
        let asking = scope.spawn(|| engine.ask(&question("Q"), |_| {}));
        stop.reached.recv().expect("the start is under way");
        engine.without_process(|| ()).expect("nothing ran");
        stop.go_on.send(()).expect("held");
        let end = asking.join().expect("asked").end;
        assert!(matches!(end, End::NotStarted(_)), "{end:?}");
    });
    assert_eq!(bench.pids(), [0_u64; 0]);
}

/// The kernel ends such a process with the thread that started it, not with the engine.
#[cfg(target_os = "linux")]
#[test]
fn a_process_bound_to_its_parent_outlives_the_thread_that_asked_first() {
    const PRCTL: &str = "/usr/bin/setpriv";
    if !Path::new(PRCTL).exists() {
        return;
    }
    let bench = Bench::new(&json!({}), &json!({ "Q": [{ "chunk": "ok" }] }));
    let engine = bench.engine(Limits::default(), |host| {
        host.sandbox = Box::new(|inner| {
            Ok(Sandbox::Wrapped {
                start: wrapped(PRCTL, &["--pdeathsig", "KILL"], inner),
                carries: Carries::Arguments,
            })
        });
    });
    thread::scope(|scope| {
        let first = scope.spawn(|| engine.ask(&question("Q"), |_| {}).text);
        assert_eq!(first.join().expect("asked"), "ok");
    });
    thread::sleep(Duration::from_millis(200));
    assert_eq!(engine.ask(&question("Q"), |_| {}).text, "ok");
    assert_eq!(bench.pids().len(), 1);
}

#[test]
fn a_process_that_ends_right_after_its_start_is_started_once_per_question() {
    let bench = Bench::new(&json!({}), &json!({}));
    let started = bench.root.join("started");
    let script = format!(
        "#!/usr/bin/env bun\nrequire('node:fs').appendFileSync({}, 'x');\nprocess.stdin.once('data', () => {{ require('node:fs').writeSync(1, '{{\"id\":1,\"result\":{{}}}}\\n'); process.exit(0); }});\n",
        json!(text(&started)),
    );
    fs::write(bench.omp(), script).expect("omp");
    let engine = bench.plain();
    for asked in 1..=2 {
        let end = engine.ask(&question("Q"), |_| {}).end;
        assert!(matches!(end, End::Died(_)), "{end:?}");
        assert_eq!(fs::read(&started).expect("started").len(), asked);
    }
}

#[test]
fn a_rule_that_changes_while_a_question_is_prepared_is_followed() {
    let offered = ["x/old", "x/new"];
    let denies = |model: &str| {
        let managed = json!({ "models": { "denied": [model] } });
        rule(&managed, Lockdown::Off, &offered, None)
    };
    let asked = Question {
        model: Some("x/old".into()),
        ..question("Q")
    };
    // While the process starts: the question goes to the model of now.
    let bench = Bench::new(&json!({}), &json!({ "Q": [{ "chunk": "ok" }] }));
    let changed = Arc::new(Mutex::new(None));
    let engine = bench.engine(Limits::default(), |host| {
        host.rule = Ok(denies("x/new"));
        host.changed = Arc::clone(&changed);
        let (changed, denies) = (Arc::clone(&changed), denies("x/old"));
        host.on_launch = Box::new(move || {
            *changed.lock().expect("changed") = Some(denies.clone());
        });
    });
    assert_eq!(engine.ask(&asked, |_| {}).text, "ok");
    let set = |bench: &Bench| -> Vec<Value> {
        let trace = bench.trace().into_iter();
        trace
            .filter(|l| l["method"] == "session/set_config_option")
            .map(|l| l["params"]["value"].clone())
            .collect()
    };
    assert_eq!(set(&bench), ["x/new"]);

    // After the model was set: the question does not leave.
    let bench = Bench::new(&json!({}), &json!({ "Q": [{ "chunk": "ok" }] }));
    let changed = Arc::new(Mutex::new(None));
    let refused = Arc::new(Mutex::new(Vec::new()));
    let reads = Arc::new(AtomicUsize::new(0));
    let engine = bench.engine(Limits::default(), |host| {
        host.rule = Ok(denies("x/new"));
        host.changed = Arc::clone(&changed);
        host.refused = Arc::clone(&refused);
        let (changed, denies) = (Arc::clone(&changed), denies("x/old"));
        host.on_models = Box::new(move || {
            // Read when the question is asked and when the process is up.
            if reads.fetch_add(1, Ordering::SeqCst) == 1 {
                *changed.lock().expect("changed") = Some(denies.clone());
            }
        });
    });
    let answer = engine.ask(&asked, |_| {});
    assert!(matches!(answer.end, End::Refused(_)), "{answer:?}");
    assert_eq!(set(&bench), ["x/old"]);
    assert_eq!(bench.count("session/prompt"), 0);
    assert_eq!(refused.lock().expect("refused").len(), 1);
}

#[test]
fn the_text_of_a_question_names_no_file_to_omp() {
    let sent = "#a (#b) \"#c\" ##d x@y # e\n#~/f".replace('#', "@\u{feff}");
    let bench = Bench::new(
        &json!({}),
        &json!({ sent: [{ "chunk": "see @\u{feff}a" }] }),
    );
    let asked = question("@a (@b) \"@c\" @@d x@y @ e\n@~/f");
    let answer = bench.plain().ask(&asked, |_| {});
    // Nor does the answer hand the mark on.
    assert_eq!((answer.text.as_str(), answer.end), ("see @a", End::Done));
}

#[test]
fn a_start_for_another_kind_of_session_answers_nothing() {
    let bench = Bench::new(&json!({}), &json!({}));
    let engine = bench.engine(Limits::default(), |host| {
        if let Ok(launch) = &mut host.launch {
            launch.session = Session::Chat {
                instructions: String::new(),
                code_graph: false,
                secrets: std::collections::BTreeMap::new(),
            };
        }
    });
    let end = engine.ask(&question("Q"), |_| {}).end;
    assert!(matches!(end, End::NotStarted(_)), "{end:?}");
    assert_eq!(bench.pids(), [0_u64; 0]);
}
