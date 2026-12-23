// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `short_answers` against a scripted omp (`harness/mcp/testing/fake_acp_steps.ts`, through `bun`).
//!
//! The table `diff/short_answers_cases.json` ran on the original too (`diff/short_answers.ts`);
//! `tests/fixtures/short_answers.json` is what it sent and answered. The other tests are about what
//! the original has no counterpart for.
#![cfg(unix)]

use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use lucid_base::exe_path::{is_executable, program_path};
use lucid_base::repo_root::RepoResolution;
use lucid_models::acp::{AbortSignal, AcpSpawn, ContainedSpawn};
use lucid_models::omp_bin::OmpProof;
use lucid_models::short_answers::*;
use serde_json::{Value, json};

fn until(what: &str, pred: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !pred() {
        assert!(Instant::now() < end, "not reached: {what}");
        thread::sleep(Duration::from_millis(5));
    }
}

fn repo() -> PathBuf {
    fs::canonicalize(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")).expect("repo")
}

fn bun() -> String {
    let env: HashMap<String, String> = std::env::vars().collect();
    program_path("bun", &env, "linux", is_executable).expect("bun is on PATH")
}

fn text(path: &Path) -> String {
    path.to_str().expect("UTF-8 path").to_owned()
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
        for dir in ["home/.omp", "ws", "signals", "own"] {
            fs::create_dir_all(root.join(dir)).expect("bench folder");
        }
        let bench = Self {
            root: fs::canonicalize(root).expect("bench folder"),
        };
        let at = |name: &str| text(&bench.root.join(name));
        let steps = json!({ "agent": agent, "prompts": prompts });
        fs::write(at("steps.json"), steps.to_string()).expect("steps");
        let env = json!({
            "FAKE_ACP_MODE": "steps",
            "FAKE_ACP_STEPS": at("steps.json"),
            "FAKE_ACP_TRACE": at("trace"),
            "FAKE_ACP_DIR": at("signals"),
        });
        // As the real one: a script that Bun runs.
        let script = format!(
            "#!/usr/bin/env bun\nif (process.argv.includes('--version')) {{ require('node:fs').writeFileSync({}, process.cwd()); process.exit(0); }}\nif (process.argv.includes('--help')) {{ console.log('--cwd=<value>'); process.exit(0); }}\nObject.assign(process.env, {env});\nawait import({});\n",
            json!(at("probed")),
            json!(text(&repo().join("harness/mcp/testing/fake_acp_agent.ts"))),
        );
        fs::write(at("omp"), script).expect("omp");
        fs::set_permissions(at("omp"), fs::Permissions::from_mode(0o755)).expect("chmod");
        for overlay in OVERLAYS {
            fs::write(bench.overlay(overlay), "{}\n").expect("overlay");
        }
        bench
    }

    fn overlay(&self, name: &str) -> PathBuf {
        self.root.join("home/.omp").join(name)
    }

    fn launch(&self) -> Launch {
        Launch {
            omp: text(&self.root.join("omp")),
            bun: Some(bun()),
            own_folder: self.root.join("own"),
            repo: RepoResolution {
                root: text(&repo()),
                proven: true,
                rejected: vec![],
            },
            overlays: ConfigOverlays {
                judgment: self.overlay(OVERLAYS[0]),
                model_roles: self.overlay(OVERLAYS[1]),
                result_window: self.overlay(OVERLAYS[2]),
                per_call_model: self.overlay(OVERLAYS[3]),
                skills: self.overlay(OVERLAYS[4]),
            },
            workspace: text(&self.root.join("ws")),
            tell_workspace: TellWorkspace::BySession,
            model: "p/chat".into(),
            identity: "<host>".into(),
            identity_source: "workstation".into(),
            judge_local_providers: vec![],
            judge_bans: vec![],
            redact: Redact::Nothing {
                reason: "the test has no vault".into(),
            },
            windows_hide: true,
        }
    }

    fn engine(&self, limits: Limits, change: impl FnOnce(&mut TestHost)) -> ShortAnswers {
        let mut host = TestHost {
            launch: Ok(self.launch()),
            rule: Some(rule(&json!({}), Lockdown::Off, &[], None)),
            sandbox: Box::new(|_| Ok(no_sandbox(Isolation::NotRequired))),
            refused: Arc::default(),
        };
        change(&mut host);
        ShortAnswers::new(Box::new(host), limits, None)
    }

    fn plain(&self) -> ShortAnswers {
        self.engine(Limits::default(), |_| {})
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
        fs::read_dir(self.root.join("own")).expect("own").count()
    }

    /// What the original's run recorded, from this trace. The folder a process starts in differs
    /// by design, and is checked here.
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
        let mut starts = all("start");
        for start in &mut starts {
            let own = text(&self.root.join("own/omp-start-"));
            let cwd = start["cwd"].as_str().expect("cwd");
            assert!(cwd.starts_with(&own), "started in {cwd}");
            start["cwd"] = json!("<root>/ws");
        }
        let recorded = json!({ "starts": starts, "sent": sent, "replies": all("reply") });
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

const OVERLAYS: [&str; 5] = [
    "lucid-judgment.yml",
    "lucid-model-roles.yml",
    "lucid-result-window.yml",
    "lucid-per-call-model.yml",
    "lucid-shopping.json",
];

type AnswerSandbox = dyn Fn(&AcpSpawn) -> Result<Sandbox, String> + Send + Sync;

fn no_sandbox(isolation: Isolation) -> Sandbox {
    Sandbox::Unavailable {
        reason: "no sandbox backend exists for this test".into(),
        isolation,
    }
}

fn rule(managed: &Value, lockdown: Lockdown, offered: &[&str], current: Option<&str>) -> ModelRule {
    let offered: Vec<String> = offered.iter().map(ToString::to_string).collect();
    ModelRule::new(ModelFacts {
        managed: Managed::Config(managed),
        lockdown,
        local_providers: &[],
        offered: &offered,
        current,
    })
    .expect("a policy that can be read")
}

struct TestHost {
    launch: Result<Launch, String>,
    rule: Option<ModelRule>,
    sandbox: Box<AnswerSandbox>,
    refused: Arc<Mutex<Vec<String>>>,
}

impl Host for TestHost {
    fn workspace(&self) -> String {
        self.launch
            .as_ref()
            .map(|l| l.workspace.clone())
            .unwrap_or_default()
    }
    fn models(&self) -> Option<ModelRule> {
        self.rule.clone()
    }
    fn mcp_servers(&self) -> Vec<Value> {
        vec![
            json!({ "type": "http", "name": "docs", "url": "http://127.0.0.1:9/mcp", "headers": [] }),
        ]
    }
    fn launch(&self) -> Result<Launch, String> {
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
        text_only: true,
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
        text_only: spec["text_only"] == true,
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
    let limits = Limits {
        handshake: limit("handshake", d.handshake),
        session: limit("session", d.session),
        total: limit("complete", d.total),
        spare: d.spare,
    };
    let engine = bench.engine(limits, |host| {
        if case["gate"] == "missing"
            && let Ok(launch) = &mut host.launch
        {
            launch.repo.proven = false;
        }
        if let Some(offered) = case["offered"].as_array() {
            let offered: Vec<&str> = offered.iter().filter_map(Value::as_str).collect();
            let active = case["active"].as_str();
            host.rule = Some(rule(&json!({}), Lockdown::On, &offered, active));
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
    for key in ["starts", "sent", "replies"] {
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

#[test]
fn without_a_model_list_nothing_starts_and_the_refusal_is_reported() {
    let bench = Bench::new(&json!({}), &json!({}));
    let refused = Arc::new(Mutex::new(Vec::new()));
    let engine = bench.engine(Limits::default(), |host| {
        host.rule = None;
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
            launch.omp = text(&bench.root.join("no-omp"));
        }
    });
    let answer = gone.ask(&question("Q"), |_| {});
    assert!(
        matches!(&answer.end, End::NotStarted(e) if e.contains("failed to start")),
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
    let preview = omp_dir.join("preview_extension.ts");
    let mut files = vec![gate.clone()];
    for name in [
        "asksage_extension.ts",
        "azure_entra_extension.ts",
        "vault_redact_extension.ts",
        "acp_config.yml",
    ] {
        files.push(omp_dir.join(name));
    }
    files.extend(OVERLAYS.map(|o| bench.overlay(o)));
    for file in files.iter().chain([&preview]) {
        fs::write(file, "").expect("file");
    }
    let mut launch = bench.launch();
    launch.repo.root = text(&repo);

    let with_preview = launch.spawn().expect("complete").spawn.args;
    fs::remove_file(&preview).expect("remove");
    let without = launch
        .spawn()
        .expect("the preview may be absent")
        .spawn
        .args;
    assert_eq!(without.len() + 2, with_preview.len());
    assert!(!without.contains(&text(&preview)));

    for file in &files {
        fs::remove_file(file).expect("remove");
        let error = launch.spawn().expect_err("refused");
        if *file == gate {
            assert!(matches!(error, LaunchError::NoGate(_)), "{error}");
        } else {
            assert_eq!(error, LaunchError::Missing(file.clone()));
        }
        // A folder of that name is no file.
        fs::create_dir(file).expect("folder");
        launch.spawn().expect_err("refused");
        fs::remove_dir(file).expect("remove");
        fs::write(file, "").expect("file");
    }
    launch.repo.proven = false;
    assert!(matches!(launch.spawn(), Err(LaunchError::NoGate(_))));
}

#[test]
fn the_names_to_hide_are_sorted_and_named_once() {
    let bench = Bench::new(&json!({}), &json!({}));
    let mut launch = bench.launch();
    launch.redact = Redact::Names(["B", "A", "B"].map(String::from).into());
    launch.judge_bans = ["x/2", "x/1"].map(String::from).into();
    let env = launch.spawn().expect("complete").spawn.env;
    let value = |name: &str| {
        let found = env.iter().find(|(k, _)| k == name);
        found.map(|(_, v)| v.as_str())
    };
    assert_eq!(value("LUCID_VAULT_REDACT_NAMES"), Some("A,B"));
    assert_eq!(value("LUCID_JUDGE_BANS"), Some("x/2,x/1"));
}

#[test]
fn find_omp_takes_the_first_program_that_runs() {
    let bench = Bench::new(&json!({}), &json!({}));
    let omp = text(&bench.root.join("omp"));
    let home = text(&bench.root.join("home"));
    let (bun, own) = (bun(), bench.root.join("own"));
    let find = |bin: &str| find_omp(Some(bin), &home, Some(&bun), &own).expect("a folder");
    let found = find(&omp);
    assert_eq!(found.workspace, TellWorkspace::ByFlag);
    let found = found.resolution;
    assert_eq!((found.bin, found.proof), (omp.clone(), OmpProof::Proven));
    let probed = fs::read_to_string(bench.root.join("probed")).expect("probed");
    assert!(
        probed.starts_with(&text(&own.join("omp-start-"))),
        "{probed}"
    );
    assert_eq!(bench.start_folders(), 0);
    let absent = text(&bench.root.join("no-omp"));
    let next = find(&absent);
    assert_eq!(next.resolution.rejected[0], absent);
    let old = fs::read_to_string(&omp)
        .expect("omp")
        .replace("--cwd", "--dir");
    fs::write(&omp, old).expect("omp");
    assert_eq!(find(&omp).workspace, TellWorkspace::BySession);
}

#[test]
fn an_empty_list_of_names_to_hide_starts_nothing_unless_it_is_stated() {
    let bench = Bench::new(&json!({}), &json!({}));
    let mut launch = bench.launch();
    let blank = Redact::Nothing { reason: " ".into() };
    for redact in [Redact::Names(vec![]), blank] {
        launch.redact = redact;
        assert_eq!(
            launch.spawn().expect_err("refused"),
            LaunchError::RedactNotStated
        );
    }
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
    let file = bench.root.join("request.json");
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
    let request = |named: bool| -> Box<AnswerSandbox> {
        let file = file.clone();
        Box::new(move |_| {
            Ok(Sandbox::Wrapped {
                start: ContainedSpawn {
                    cmd: "/bin/true".into(),
                    args: named.then(|| text(&file)).into_iter().collect(),
                    env: vec![],
                    release: None,
                },
                carries: Carries::RequestFile(file.clone()),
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
        ("request file", request(true)),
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
    fs::write(&file, "{}").expect("request");
    refused("request file", request(false));
    assert_eq!(released.load(Ordering::SeqCst), 5, "one for each /bin/sh");
    assert_eq!(bench.pids(), [0_u64; 0]);
}

/// The model of each question asked under `rule`; None: refused.
fn models_under(rule: ModelRule, agent: &Value, asked: &[Option<&str>]) -> Vec<Option<String>> {
    let bench = Bench::new(agent, &json!({ "Q": [{ "chunk": "ok" }] }));
    let engine = bench.engine(Limits::default(), |host| host.rule = Some(rule));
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
fn a_managed_lock_takes_no_attestation_and_a_policy_that_cannot_be_understood_is_no_rule() {
    let enclave = [lucid_policy::lockdown_route::EnclaveProviderRef {
        omp_provider: "dgx".into(),
        enabled: true,
        enclave: Some(true),
        base_url: None,
    }];
    let offered = ["dgx/glm".to_owned()];
    let make = |managed: &Value, lockdown| {
        ModelRule::new(ModelFacts {
            managed: Managed::Config(managed),
            lockdown,
            local_providers: &enclave,
            offered: &offered,
            current: None,
        })
    };
    let user = make(&json!({}), Lockdown::On).expect("rule");
    assert_eq!(
        models_under(user, &json!({}), &[None]),
        [Some("dgx/glm".into())]
    );
    // The user's attestation counts for the user's lock only.
    let managed = make(&json!({ "asksageOnly": true }), Lockdown::On).expect("rule");
    assert_eq!(models_under(managed, &json!({}), &[None]), [None]);
    for wrong in [
        json!([]),
        json!({ "asksageOnly": "yes" }),
        json!({ "models": ["x/"] }),
        json!({ "models": { "allowed": "x/" } }),
        json!({ "models": { "denied": ["x/", 1] } }),
        json!({ "models": { "asksageOnly": 1 } }),
    ] {
        make(&wrong, Lockdown::Off).expect_err("no rule");
    }
}

#[test]
fn files_in_the_workspace_change_nothing_in_the_started_process() {
    let bench = Bench::new(&json!({}), &json!({ "Q": [{ "chunk": "ok" }] }));
    let ws = bench.root.join("ws");
    let loaded = bench.root.join("loaded");
    fs::write(ws.join(".env"), "FAKE_ACP_MARK=from-the-file\n").expect(".env");
    fs::write(ws.join("bunfig.toml"), "preload = [\"./preload.ts\"]\n").expect("bunfig");
    let preload = format!(
        "require('node:fs').writeFileSync({}, '');\n",
        json!(text(&loaded))
    );
    fs::write(ws.join("preload.ts"), preload).expect("preload");
    // These files do something, so the check below can fail.
    let seen = Command::new(bun())
        .args(["-e", "console.log(process.env.FAKE_ACP_MARK)"])
        .current_dir(&ws)
        .output()
        .expect("bun");
    assert_eq!(seen.stdout, b"from-the-file\n");
    fs::remove_file(&loaded).expect("the preload ran");

    let engine = bench.plain();
    assert_eq!(engine.ask(&question("Q"), |_| {}).text, "ok");
    assert!(!loaded.exists(), "the preload ran");
    let trace = bench.trace();
    let start = &trace[0]["start"];
    assert_eq!(start["mark"], Value::Null);
    let opened = trace.iter().find(|l| l["method"] == "session/new");
    assert_eq!(opened.expect("session")["params"]["cwd"], text(&ws));

    let own = fs::read_dir(bench.root.join("own")).expect("own");
    let folders: Vec<_> = own.map(|e| e.expect("entry").path()).collect();
    assert_eq!(folders.len(), 1);
    assert_eq!(start["cwd"], text(&folders[0]));
    let inside: Vec<_> = fs::read_dir(&folders[0]).expect("folder").collect();
    assert_eq!(inside.len(), 1);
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
    let first = launch.spawn().expect("complete").spawn.cwd;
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
    let start = launch.spawn().expect("complete");
    let cwd = &start.spawn.cwd;
    assert!(fs::symlink_metadata(cwd).expect("folder").is_dir());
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
        bench.root.join("absent"),
        bench.root.join("omp"),
    ] {
        launch.own_folder = wrong;
        let error = launch.spawn().expect_err("refused");
        assert!(matches!(error, LaunchError::StartFolder(_)), "{error}");
    }
    launch.own_folder.clone_from(&own);
    fs::set_permissions(&own, fs::Permissions::from_mode(0o777)).expect("chmod");
    launch.spawn().expect_err("everybody may write to it");
}

#[test]
fn bun_is_run_by_its_own_name_without_env_files() {
    let bench = Bench::new(&json!({}), &json!({}));
    let mut launch = bench.launch();
    let omp = launch.omp.clone();
    let args = |launch: &Launch| {
        let start = launch.spawn().expect("complete");
        (start.spawn.cmd, start.spawn.args[..4].to_vec())
    };
    let acp = "acp".to_owned();
    let through_bun = |script: &str| {
        (
            bun(),
            vec![
                "--config=/dev/null".into(),
                "--no-env-file".into(),
                script.into(),
                acp.clone(),
            ],
        )
    };
    assert_eq!(args(&launch), through_bun(&omp));

    // A Windows shim, in a project and global.
    for (shim, script) in [
        (
            "p/node_modules/.bin",
            "p/node_modules/@oh-my-pi/pi-coding-agent/dist",
        ),
        (
            "b/bin",
            "b/install/global/node_modules/@oh-my-pi/pi-coding-agent/dist",
        ),
    ] {
        let (shim, script) = (bench.root.join(shim), bench.root.join(script));
        fs::create_dir_all(&shim).expect("shim folder");
        for file in ["omp.exe", "omp.bunx"] {
            fs::write(shim.join(file), "MZ").expect("shim");
        }
        launch.omp = text(&shim.join("omp.exe"));
        let error = launch.spawn().expect_err("no script");
        assert!(matches!(error, LaunchError::Program(_)), "{error}");
        fs::create_dir_all(&script).expect("script folder");
        fs::write(script.join("cli.js"), "").expect("script");
        assert_eq!(args(&launch), through_bun(&text(&script.join("cli.js"))));
    }

    launch.omp.clone_from(&omp);
    launch.tell_workspace = TellWorkspace::ByFlag;
    let told = launch.spawn().expect("complete").spawn.args;
    assert_eq!(
        told[3..6],
        [acp.clone(), "--cwd".into(), launch.workspace.clone()]
    );
    for wrong in [None, Some("bun".to_owned())] {
        launch.bun = wrong;
        let error = launch.spawn().expect_err("refused");
        assert!(matches!(error, LaunchError::Program(_)), "{error}");
    }
    // A program of its own needs no Bun; a script of something else is not known.
    let other = bench.root.join("other");
    launch.omp = text(&other);
    fs::write(&other, "\x7fELF").expect("program");
    let start = launch.spawn().expect("complete").spawn;
    assert_eq!((start.cmd, &start.args[0]), (text(&other), &acp));
    fs::write(&other, "#!/bin/sh\nexec bun cli.js\n").expect("script");
    launch.spawn().expect_err("refused");
    launch.omp = "omp".into();
    launch.spawn().expect_err("refused");
}
