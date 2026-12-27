// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for creator_jobs (see tests/differential.rs).
use std::collections::BTreeMap;

use lucid_media::creator_jobs::{
    CreateJobInput, CreatorJob, CreatorJobState, JobAdmissionSnapshot, JobIo, JobOutcome,
    can_transition, create_job, finish_job, fold_jobs, job_duration_ms, job_stats, jobs_dir,
    jobs_ledger, list_jobs, record_job_artifact, request_job_cancel, start_job,
};
use serde::Deserialize;
use serde_json::{Value, json};

/// JSON numbers compare by value: TS writes `22`, serde may write `22.0`.
fn norm(v: Value) -> Value {
    match v {
        Value::Number(n) => serde_json::Number::from_f64(n.as_f64().expect("JSON number is f64"))
            .map(Value::Number)
            .expect("JSON number is finite"),
        Value::Array(a) => Value::Array(a.into_iter().map(norm).collect()),
        Value::Object(o) => Value::Object(o.into_iter().map(|(k, v)| (k, norm(v))).collect()),
        v => v,
    }
}

fn check(name: &str, i: usize, input: &Value, got: Value, want: &Value) {
    assert_eq!(
        norm(got),
        norm(want.clone()),
        "creator_jobs.{name}[{i}] in={input}"
    );
}

fn de<T: for<'a> Deserialize<'a>>(v: &Value) -> T {
    serde_json::from_value(v.clone()).unwrap_or_else(|e| panic!("bad fixture input {v}: {e}"))
}

/// Ledger files compare line by line as parsed JSON (key order and number spelling are not checked).
fn files_value(files: &BTreeMap<String, String>) -> Value {
    Value::Object(
        files
            .iter()
            .map(|(k, v)| {
                let lines: Vec<Value> = v
                    .lines()
                    .map(|l| serde_json::from_str(l).unwrap_or(Value::String(l.into())))
                    .collect();
                (k.clone(), Value::Array(lines))
            })
            .collect(),
    )
}

struct FakeIo {
    seq: u32,
    clock: i64,
    raw: BTreeMap<String, String>,
}

impl JobIo for FakeIo {
    fn ensure_dir(&mut self, _dir: &str) {}
    fn read_text(&mut self, path: &str) -> String {
        self.raw.get(path).cloned().unwrap_or_default()
    }
    fn append_line(&mut self, path: &str, line: &str) {
        let e = self.raw.entry(path.to_string()).or_default();
        e.push_str(line);
        e.push('\n');
    }
    fn now(&mut self) -> i64 {
        self.clock += 1000;
        self.clock
    }
    fn id(&mut self) -> String {
        self.seq += 1;
        format!("job{}", self.seq)
    }
}

fn scenario(input: &Value) -> Value {
    let base = input["base"].as_str().expect("scenario base");
    let mut io = FakeIo {
        seq: 0,
        clock: 1_700_000_000_000,
        raw: BTreeMap::new(),
    };
    let mut results = Vec::new();
    for op in input["ops"].as_array().expect("scenario ops") {
        let id = op["id"].as_str().unwrap_or_default();
        let r = match op["fn"].as_str().expect("op fn") {
            "createJob" => json!(create_job(
                &mut io,
                base,
                &de::<CreateJobInput>(&op["input"])
            )),
            "startJob" => {
                let adm: Option<JobAdmissionSnapshot> = op.get("admission").map(de);
                json!(start_job(&mut io, base, id, adm.as_ref()))
            }
            "recordJobArtifact" => json!(record_job_artifact(
                &mut io,
                base,
                id,
                op["artifactId"].as_str().expect("artifactId")
            )),
            "finishJob" => json!(finish_job(
                &mut io,
                base,
                id,
                de::<JobOutcome>(&op["state"]),
                op["error"].as_str().expect("error")
            )),
            "requestJobCancel" => json!(request_job_cancel(&mut io, base, id)),
            "listJobs" => json!(list_jobs(&mut io, base)),
            other => panic!("unknown op {other}"),
        };
        results.push(r);
    }
    json!({ "results": results, "files": io.raw })
}

pub(crate) fn run(fixture: &Value) {
    let m = fixture["creator_jobs"]
        .as_object()
        .expect("creator_jobs fixture");
    for (name, cases) in m {
        for (i, c) in cases.as_array().expect("cases array").iter().enumerate() {
            let input = &c["in"];
            let want = &c["out"];
            if name == "scenario" {
                let got = scenario(input);
                check(name, i, input, got["results"].clone(), &want["results"]);
                let got_files: BTreeMap<String, String> = de(&got["files"]);
                let want_files: BTreeMap<String, String> = de(&want["files"]);
                check(
                    name,
                    i,
                    input,
                    files_value(&got_files),
                    &files_value(&want_files),
                );
                continue;
            }
            let got = match name.as_str() {
                "jobsDir" => json!(jobs_dir(input.as_str().expect("base"))),
                "jobsLedger" => json!(jobs_ledger(input.as_str().expect("base"))),
                "canTransition" => json!(can_transition(
                    de::<CreatorJobState>(&input["from"]),
                    de::<CreatorJobState>(&input["to"])
                )),
                "foldJobs" => json!(fold_jobs(input.as_str().expect("jsonl"))),
                "jobStats" => json!(job_stats(&de::<Vec<CreatorJob>>(input))),
                "jobDurationMs" => {
                    json!(job_duration_ms(
                        &de::<CreatorJob>(&input["job"]),
                        input["now"].as_i64().expect("now")
                    ))
                }
                other => panic!("creator_jobs: no Rust mapping for fixture fn {other}"),
            };
            check(name, i, input, got, want);
        }
    }
}
