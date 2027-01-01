// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What a lane's view and transcript say about its tool calls (steps, open calls, line counts,
//! repository), against `desktop/fleet_lanes.ts` itself: both managers run the same scripted omp,
//! or, on demand, the same real omp with an offline model:
//! `LUCID_TEST_OMP=<.../pi-coding-agent/dist/cli.js> cargo test -p lucid-features --test lane_view -- --ignored`

#![cfg(unix)]

#[path = "../../lucid-models/tests/support/omp.rs"]
mod omp;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use lucid_features::lanes::manager::{
    LaneConfig, LaneHost, LaneManager, LaneRef, Sink, SpawnOptions,
};
use lucid_features::turn_progress::DurationHistory;
use lucid_models::omp_start::{Isolation, Ready, Sandbox, Session};
use lucid_session::agent_turn::{Decision, Judge, Meaning, Question, Request, Verdict};
use lucid_workspace::write_claims::WriteClaims;
use serde_json::{Value, json};

struct Allow;

impl Judge for Allow {
    fn judge(&self, _request: Request<'_>) -> Verdict {
        Verdict::Allow {
            reason: "the test allows".into(),
        }
    }
    fn denied_now(&self, _: &lucid_session::agent_turn::Command) -> bool {
        false
    }
    fn remember(&self, _: &Question, _: Meaning) -> Result<(), String> {
        Ok(())
    }
    fn record(&self, _decision: &Decision) {}
}

struct Host {
    root: PathBuf,
    turn: Turn,
    /// Every call the repository tracker was shown.
    seen: Mutex<Vec<Value>>,
}

impl LaneHost for Host {
    fn ready(&self, lane: &LaneRef, _running: bool) -> Result<Ready, String> {
        let chat = Session::Chat {
            instructions: "Be brief.".into(),
            code_graph: false,
            secrets: BTreeMap::new(),
        };
        let mut launch = omp::launch(&self.root, chat);
        launch.workspace.clone_from(&lane.cwd);
        if let Turn::Real { omp } = &self.turn {
            launch.omp.clone_from(omp);
            let data = omp::text(&self.root.join("obs.duckdb"));
            launch.base.environment.lucid = [("LUCID_AGENT_DB".to_owned(), data)].into();
        }
        let checked = launch.check().map_err(|e| e.to_string())?;
        let sandbox = Sandbox::Unavailable {
            reason: "no sandbox backend exists for this test".into(),
            isolation: Isolation::NotRequired,
        };
        checked.contain(sandbox).map_err(|e| e.to_string())
    }
    fn judge(&self, _lane: &LaneRef) -> Box<dyn Judge> {
        Box::new(Allow)
    }
    fn master_model(&self) -> String {
        self.turn.model().into()
    }
    fn observe_call(&self, session_id: Option<&str>, call: &Value, cwd: &str) {
        let seen = json!([session_id, call["title"], cwd]);
        self.seen.lock().expect("seen").push(seen);
    }
    fn repo(&self, session_id: Option<&str>, cwd: &str) -> Option<Value> {
        Some(json!({ "session": session_id, "cwd": cwd }))
    }
}

/// Which omp runs the turn, and where the turn waits to be looked at.
#[derive(Clone)]
enum Turn {
    /// The scripted one, following [`steps`].
    Scripted,
    /// A real one, asking `diff/lane_view_model.ts`.
    Real { omp: String },
}

impl Turn {
    fn model(&self) -> &'static str {
        match self {
            Self::Scripted => "p/chat",
            Self::Real { .. } => "fake/fake-1",
        }
    }
    /// The calls open, and the calls made, when the turn is at its pause.
    fn pause(&self) -> (usize, usize) {
        match self {
            Self::Scripted => (4, 6),
            Self::Real { .. } => (1, 2),
        }
    }
}

/// A tool call of every shape the view counts, some left open until the file `go` is there.
fn steps() -> Value {
    let call = |id: &str, kind: &str, title: &str, status: &str, input: Value| {
        json!({ "update": { "sessionUpdate": "tool_call", "toolCallId": id, "kind": kind,
            "title": title, "status": status, "rawInput": input } })
    };
    let end = |id: &str, status: &str| json!({ "update": { "sessionUpdate": "tool_call_update", "toolCallId": id, "status": status } });
    let edit = json!({ "path": "src/a.ts", "edits": [{ "old_text": "one\ntwo", "new_text": "one\nTWO\nthree" }] });
    let write = json!({ "path": "notes.md", "content": "x\ny\nz\n" });
    let patch = json!({ "input": "[src/b.ts#1A2B]\nSWAP 1.=1:\n+new\n+more\n" });
    json!({ "work": [
        call("a", "edit", "edit src/a.ts", "pending", edit),
        call("b", "edit", "write notes.md", "pending", write),
        call("c", "read", "read README.md", "completed", json!({ "path": "README.md" })),
        call("d", "execute", "bash false", "failed", json!({ "command": "false", "i": "Failing on purpose" })),
        call("e", "edit", "patch src/b.ts", "pending", patch),
        call("f", "execute", "bash sleep 1", "pending", json!({ "command": "sleep 1" })),
        { "chunk": "working" },
        { "file": "go" },
        end("a", "completed"),
        end("b", "failed"),
        end("e", "completed"),
        end("f", "completed"),
        { "chunk": " done" },
    ] })
}

/// Without what depends on the clock, and the open calls in one order.
fn without_times(v: &Value) -> Value {
    match v {
        Value::Object(fields) => fields
            .iter()
            .filter(|(key, _)| !key.ends_with("Ms"))
            .map(|(key, value)| {
                let mut value = without_times(value);
                if key == "stepsOpen"
                    && let Some(steps) = value.as_array_mut()
                {
                    steps.sort_by_key(ToString::to_string);
                }
                (key.clone(), value)
            })
            .collect::<serde_json::Map<_, _>>()
            .into(),
        Value::Array(items) => items.iter().map(without_times).collect(),
        other => other.clone(),
    }
}

fn typescript(root: &Path, turn: &Turn) -> Value {
    let repo = omp::repo();
    let at = |rel: &str| json!(omp::text(&repo.join(rel)));
    let cwd = json!(omp::text(&root.join("ws")));
    let go = json!(omp::text(&root.join("signals/go")));
    let out = root.join("typescript.json");
    let argv = match turn {
        Turn::Scripted => json!([
            omp::text(&repo.join("harness/mcp/testing/fake_acp_agent.ts")),
            "--append-system-prompt=Be brief."
        ]),
        Turn::Real { omp } => json!([omp, "acp", "--append-system-prompt=Be brief."]),
    };
    let (open, calls) = turn.pause();
    let script = format!(
        r#"const {{ FleetLaneManager }} = await import({lanes});
const seen = [];
const manager = new FleetLaneManager({{
  argv: () => ({{ cmd: {bun}, args: {argv} }}),
  masterModel: () => {model},
  sample: async () => ({{ cpuModel: "t", cores: 8, speedMHz: 4000, cpuBusyPct: 10, memTotalMB: 16000, memFreeMB: 12000 }}),
  repo: {{ observe: (s, u, cwd) => seen.push([s, u.title, cwd]), peek: (session, cwd) => ({{ session, cwd }}) }},
}});
const made = await manager.spawn({{ cwd: {cwd} }});
if (!made.ok) throw new Error(made.reason);
manager.setAuto(made.lane.id, true); // a real omp asks before it runs a command
const view = async () => (await manager.status()).lanes[0];
const turn = manager.prompt(made.lane.id, "work", () => {{}});
const end = Date.now() + 60000;
for (;;) {{
  const v = await view();
  if (v.openCalls === {open} && seen.length === {calls}) break;
  if (Date.now() > end) throw new Error("the turn did not get to its pause: " + JSON.stringify(v));
  await Bun.sleep(10);
}}
const pick = (v) => ({{ openCalls: v.openCalls, progress: v.progress ?? null, repo: v.repo ?? null }});
const during = pick(await view());
await Bun.write({go}, "");
await Promise.race([turn, Bun.sleep(60000).then(() => {{ throw new Error("the turn did not end"); }})]);
const out = {{ during, after: pick(await view()), tools: manager.laneTranscript(made.lane.id).at(-1).tools, seen }};
await Bun.write({out}, JSON.stringify(out));
manager.stopAll();
process.exit(0);
"#,
        lanes = at("desktop/fleet_lanes.ts"),
        model = json!(turn.model()),
        bun = json!(omp::bun()),
        out = json!(omp::text(&out)),
    );
    let file = root.join("typescript.ts");
    fs::write(&file, script).expect("script");
    let mut run = Command::new(omp::bun());
    run.arg(&file).env("HOME", root.join("home"));
    for (name, path) in [
        ("FAKE_ACP_STEPS", "steps.json"),
        ("FAKE_ACP_TRACE", "trace"),
        ("FAKE_ACP_DIR", "signals"),
    ] {
        run.env(name, root.join(path));
    }
    let ran = run
        .env("FAKE_ACP_MODE", "steps")
        .output()
        .expect("bun runs");
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    serde_json::from_slice(&fs::read(out).expect("answers")).expect("json")
}

fn rust(root: &Path, turn: &Turn) -> Value {
    let host = Arc::new(Host {
        root: root.to_owned(),
        turn: turn.clone(),
        seen: Mutex::new(Vec::new()),
    });
    let history = Arc::new(Mutex::new(DurationHistory::default()));
    let config = LaneConfig::new(None, Arc::new(WriteClaims::new()), history);
    let dynamic: Arc<dyn LaneHost> = Arc::<Host>::clone(&host);
    let manager = LaneManager::new(dynamic, config);
    let cwd = omp::text(&root.join("ws"));
    let id = manager
        .spawn(SpawnOptions::in_folder(cwd))
        .expect("a lane")
        .id;
    let prompted = thread::spawn({
        let (manager, id) = (manager.clone(), id.clone());
        move || {
            let sink: Sink = Arc::new(|_| {});
            manager.prompt(&id, "work", &sink, Vec::new());
        }
    });
    let view = || {
        let v = serde_json::to_value(&manager.lane_views()[0]).expect("a view");
        json!({ "openCalls": v["openCalls"], "progress": v["progress"], "repo": v["repo"] })
    };
    let end = Instant::now() + Duration::from_secs(60);
    let (open, calls) = turn.pause();
    while view()["openCalls"] != open || host.seen.lock().expect("seen").len() != calls {
        assert!(
            Instant::now() < end,
            "the turn did not get to its pause: {}",
            view()
        );
        thread::sleep(Duration::from_millis(10));
    }
    let during = view();
    fs::write(root.join("signals/go"), "").expect("signal");
    prompted.join().expect("the turn");
    let tools = manager
        .lane_transcript(&id)
        .last()
        .expect("a turn")
        .tools
        .clone();
    let seen = host.seen.lock().expect("seen").clone();
    let after = view();
    manager.shutdown();
    json!({ "during": during, "after": after, "tools": tools, "seen": seen })
}

fn bench(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("lucid-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).expect("bench folder");
    let root = fs::canonicalize(root).expect("bench folder");
    omp::stand_in(&root, &json!({ "chat": true, "prompts": steps() }));
    root
}

/// Both managers in `root`, one after the other, and that they answer alike.
fn compare(root: &Path, turn: &Turn) -> Value {
    let theirs = typescript(root, turn);
    fs::remove_file(root.join("signals/go")).expect("signal gone");
    let ours = rust(root, turn);
    // A real omp names its session anew for each manager.
    let shown = |side: &Value, part: &str| {
        let text = without_times(&side[part]).to_string();
        let text = match side["during"]["repo"]["session"].as_str() {
            Some(session) => text.replace(session, "SESSION"),
            None => text,
        };
        let mut value = serde_json::from_str::<Value>(&text).expect("JSON");
        // A real omp numbers its calls on from one run to the next.
        if part == "tools" {
            for call in value.as_array_mut().expect("calls") {
                if let Some(id) = call["id"].as_str()
                    && id.starts_with('c')
                {
                    call["id"] = json!("ID");
                }
            }
        }
        value
    };
    for part in ["during", "after", "tools", "seen"] {
        assert_eq!(shown(&ours, part), shown(&theirs, part), "{part}");
    }
    theirs
}

#[test]
fn a_lane_shows_its_calls_as_typescript_shows_them() {
    let root = bench("lane-view");
    let theirs = compare(&root, &Turn::Scripted);
    // The answers are the ones meant, so that two empty ones do not pass for a match.
    assert_eq!(theirs["during"]["progress"]["stepsDone"], 2, "{theirs}");
    assert_eq!(theirs["tools"][0]["add"], 2, "{theirs}");
    assert_eq!(theirs["seen"].as_array().expect("seen").len(), 6);
    let _ = fs::remove_dir_all(&root);
}

#[test]
#[ignore = "needs a real omp in LUCID_TEST_OMP"]
fn a_lane_with_a_real_omp_shows_its_calls_as_typescript_shows_them() {
    let cli = std::env::var("LUCID_TEST_OMP").expect("omp");
    let root = bench("lane-view-real");
    let url = root.join("url");
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("diff/lane_view_model.ts");
    let mut model = Command::new(omp::bun())
        .arg(script)
        .arg(root.join("signals/go"))
        .arg(&url)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .expect("the model");
    let end = Instant::now() + Duration::from_secs(30);
    let url = loop {
        if let Ok(url) = fs::read_to_string(&url)
            && !url.is_empty()
        {
            break url;
        }
        assert!(Instant::now() < end, "the model did not start");
        thread::sleep(Duration::from_millis(10));
    };
    let agent = root.join("home/.omp/agent");
    fs::write(
        agent.join("models.yml"),
        format!(
            "providers:\n  fake:\n    baseUrl: {url}/v1\n    api: openai-completions\n    apiKey: none\n    models:\n      - id: fake-1\n        name: Fake\n        contextWindow: 200000\n        maxTokens: 8000\n"
        ),
    )
    .expect("models");
    fs::write(
        agent.join("config.yml"),
        "modelRoles:\n  default: fake/fake-1\n  smol: fake/fake-1\n  slow: fake/fake-1\n  task: fake/fake-1\n",
    )
    .expect("config");

    let theirs = compare(&root, &Turn::Real { omp: cli });
    assert_eq!(theirs["during"]["progress"]["stepsDone"], 1, "{theirs}");
    assert_eq!(theirs["tools"][0]["add"], 3, "{theirs}");
    drop(model.stdin.take());
    let _ = model.wait();
    let _ = fs::remove_dir_all(&root);
}
