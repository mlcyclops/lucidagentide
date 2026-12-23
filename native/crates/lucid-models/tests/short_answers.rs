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

use lucid_base::repo_root::RepoResolution;
use lucid_models::acp::AbortSignal;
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
        for dir in ["home/.omp", "ws", "signals"] {
            fs::create_dir_all(root.join(dir)).expect("bench folder");
        }
        let bench = Self {
            root: fs::canonicalize(root).expect("bench folder"),
        };
        let at = |name: &str| text(&bench.root.join(name));
        let steps = json!({ "agent": agent, "prompts": prompts });
        fs::write(at("steps.json"), steps.to_string()).expect("steps");
        let script = format!(
            "#!/bin/sh\n[ \"$1\" = --version ] && exit 0\nexport FAKE_ACP_MODE=steps FAKE_ACP_STEPS='{}' FAKE_ACP_TRACE='{}' FAKE_ACP_DIR='{}'\nexec bun '{}' \"$@\"\n",
            at("steps.json"),
            at("trace"),
            at("signals"),
            text(&repo().join("harness/mcp/testing/fake_acp_agent.ts")),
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
            model: "p/chat".into(),
            identity: "<host>".into(),
            identity_source: "workstation".into(),
            judge_local_providers: vec![],
            judge_bans: vec![],
            redact_names: vec![],
            windows_hide: true,
        }
    }

    fn engine(&self, limits: Limits, change: impl FnOnce(&mut TestHost)) -> ShortAnswers {
        let mut host = TestHost {
            launch: Ok(self.launch()),
            rule: Some(ModelRule::Any),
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

    /// What the original's run recorded, from this trace.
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
        let recorded = json!({ "starts": all("start"), "sent": sent, "replies": all("reply") });
        let tidy = recorded
            .to_string()
            .replace(&text(&self.root), "<root>")
            .replace(&text(&repo()), "<repo>");
        serde_json::from_str(&tidy).expect("tidy")
    }

    fn assert_nothing_runs(&self) {
        for pid in self.pids() {
            let alive = Command::new("/bin/sh")
                .args(["-c", &format!("kill -0 {pid} 2>/dev/null")])
                .status()
                .expect("sh")
                .success();
            assert!(!alive, "omp {pid} is still there");
        }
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

struct TestHost {
    launch: Result<Launch, String>,
    rule: Option<ModelRule>,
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
        if let Some(allowed) = case["allowed"].as_array() {
            host.rule = Some(ModelRule::Only {
                allowed: allowed.iter().filter_map(string).collect(),
                current: string(&case["active"]),
            });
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

    let with_preview = launch.spawn().expect("complete").args;
    fs::remove_file(&preview).expect("remove");
    let without = launch.spawn().expect("the preview may be absent").args;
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
    launch.redact_names = ["B", "A", "B"].map(String::from).into();
    launch.judge_bans = ["x/2", "x/1"].map(String::from).into();
    let env = launch.spawn().expect("complete").env;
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
    let found = find_omp(Some(&omp), &home);
    assert_eq!((found.bin, found.proof), (omp, OmpProof::Proven));
    let absent = text(&bench.root.join("no-omp"));
    let next = find_omp(Some(&absent), &home);
    assert_eq!(next.rejected[0], absent);
}
