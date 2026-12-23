// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for blender_cli and creator_blender (see tests/differential.rs).
use lucid_media::blender_cli::{BlenderRenderInput, blender_render_argv, classify_blender_output};
use lucid_media::creator_blender::*;
use lucid_media::creator_jobs::JobIo;
use serde_json::{Value, json};

fn cases<'a>(f: &'a Value, name: &str) -> &'a Vec<Value> {
    f["creator_blender"][name]
        .as_array()
        .unwrap_or_else(|| panic!("missing cases {name}"))
}

/// Numbers compare by value: `creator_jobs` writes `3.0` where TS writes `3`.
fn by_value(v: &Value) -> Value {
    match v {
        Value::Number(n) => json!(n.as_f64()),
        Value::Array(a) => a.iter().map(by_value).collect(),
        Value::Object(o) => o.iter().map(|(k, v)| (k.clone(), by_value(v))).collect(),
        other => other.clone(),
    }
}

#[derive(Default)]
struct Ledger {
    lines: Vec<String>,
    ids: u32,
}

impl JobIo for Ledger {
    fn ensure_dir(&mut self, _path: &str) {}
    fn read_text(&mut self, _path: &str) -> String {
        self.lines.join("\n")
    }
    fn append_line(&mut self, _path: &str, line: &str) {
        self.lines.push(line.to_string());
    }
    fn now(&mut self) -> i64 {
        5
    }
    fn id(&mut self) -> String {
        self.ids += 1;
        format!("job{}", self.ids)
    }
}

struct Spawner {
    answer: Value,
    spawns: Vec<Value>,
}

impl BlenderSpawn for Spawner {
    fn spawn(&mut self, _argv: &[String], opts: &SpawnOptions<'_>) -> Result<SpawnResult, String> {
        let mut seen = json!({"timeoutMs": opts.timeout_ms});
        if let Some(cwd) = opts.cwd {
            seen["cwd"] = json!(cwd);
        }
        self.spawns.push(seen);
        if let Some(thrown) = self.answer["throws"].as_str() {
            return Err(thrown.to_string());
        }
        Ok(SpawnResult {
            code: self.answer["code"].as_i64(),
            stdout: self.answer["stdout"].as_str().expect("stdout").to_string(),
            stderr: self.answer["stderr"].as_str().expect("stderr").to_string(),
        })
    }
}

fn run_input(v: &Value) -> BlenderRunInput {
    let mut input: BlenderRunInput = serde_json::from_value(v.clone()).expect("run input");
    // The engine sets the verdict; a request body cannot.
    input.admission =
        serde_json::from_value(v.get("admission").cloned().unwrap_or_default()).expect("admission");
    input
}

fn check_argv(fixture: &Value) {
    for c in cases(fixture, "blenderRenderArgv") {
        let input: BlenderRenderInput = serde_json::from_value(c["in"].clone()).expect("input");
        let got = match blender_render_argv(&input) {
            Ok(built) => {
                let mut v = serde_json::to_value(built).expect("json");
                v["ok"] = json!(true);
                v
            }
            Err(error) => json!({"ok": false, "error": error}),
        };
        assert_eq!(got, c["out"], "{}", c["in"]);
    }
}

pub(crate) fn run(fixture: &Value) {
    check_argv(fixture);
    for c in cases(fixture, "classifyBlenderOutput") {
        let got = classify_blender_output(
            c["in"]["code"].as_i64(),
            c["in"]["stdout"].as_str().expect("stdout"),
            c["in"]["stderr"].as_str().expect("stderr"),
        );
        assert_eq!(
            serde_json::to_value(got).expect("json"),
            c["out"],
            "{}",
            c["in"]
        );
    }
    for c in cases(fixture, "blenderJobNeed") {
        let got = serde_json::to_value(blender_job_need(&run_input(&c["in"]))).expect("json");
        assert_eq!(by_value(&got), by_value(&c["out"]), "{}", c["in"]);
    }
    for c in cases(fixture, "runBlenderRender") {
        let case = &c["in"];
        let mut spawn = Spawner {
            answer: case["spawn"].clone(),
            spawns: Vec::new(),
        };
        let mut ledger = Ledger::default();
        let clock = std::cell::Cell::new(1000);
        let missing: Vec<&str> = case["missing"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let result = run_blender_render(
            &mut BlenderDeps {
                spawn: &mut spawn,
                job_io: &mut ledger,
                exists: &|p: &str| !missing.contains(&p),
                now: &|| {
                    clock.set(clock.get() + 250);
                    clock.get()
                },
            },
            "/b",
            &run_input(&case["input"]),
        );
        let lines: Vec<Value> = ledger
            .lines
            .iter()
            .map(|l| serde_json::from_str(l).expect("ledger line"))
            .collect();
        let got = json!({"result": result, "spawns": spawn.spawns, "ledger": lines});
        assert_eq!(by_value(&got), by_value(&c["out"]), "{case}");
    }
}
