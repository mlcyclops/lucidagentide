// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

#![expect(
    clippy::as_conversions,
    reason = "test fixture numbers and indices are small and exact"
)]
#![expect(
    clippy::assert_is_empty,
    reason = "the TS asserts emptiness directly (toEqual([]) / toBe(0)); kept 1:1 in the port test"
)]
#![expect(
    clippy::cast_possible_truncation,
    reason = "test fixture numbers and indices are small and exact"
)]
#![expect(
    clippy::unwrap_used,
    reason = "test code: a panic is the assertion, fixtures are known-good"
)]

use lucid_base::run_ledger::{
    EngineRecord, PreviousRun, RUN_LEDGER_FILE, RunLedger, assess_previous_run, fresh_ledger,
    mark_clean, parse_ledger, read_ledger_text, serialize_ledger, with_engine, write_ledger,
};
use serde_json::{Value, json};

/// Numbers compare by value (JSON 1 and 1.0 are the same number).
pub(crate) fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same(v, w)))
        }
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(v, w)| same(v, w))
        }
        _ => a == b,
    }
}

fn dec_engine(v: &Value) -> Option<EngineRecord> {
    (!v.is_null()).then(|| EngineRecord {
        pid: v["pid"].as_u64().unwrap(),
        started_at: v["startedAt"].as_f64().unwrap(),
        start_ticks: None,
        exe: v["exe"].as_str().unwrap().to_string(),
    })
}

fn dec(v: &Value) -> RunLedger {
    RunLedger {
        main_pid: v["mainPid"].as_u64().unwrap(),
        main_started_at: v["mainStartedAt"].as_f64().unwrap(),
        port: v["port"].as_u64().unwrap() as u16,
        app_version: v["appVersion"].as_str().unwrap().to_string(),
        engine: dec_engine(&v["engine"]),
        clean: v["clean"].as_bool().unwrap(),
    }
}

fn enc(l: &RunLedger) -> Value {
    json!({
        "version": 1,
        "mainPid": l.main_pid,
        "mainStartedAt": l.main_started_at,
        "port": l.port,
        "appVersion": l.app_version,
        "engine": l.engine.as_ref().map(|e| json!({ "pid": e.pid, "startedAt": e.started_at, "exe": e.exe })),
        "clean": l.clean,
    })
}

fn scratch() -> std::path::PathBuf {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let d = std::env::temp_dir().join(format!("lucid-diff-ledger-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn run(f: &str, input: &Value) -> Value {
    match f {
        "RUN_LEDGER_FILE" => json!(RUN_LEDGER_FILE),
        "parseLedger" => json!(parse_ledger(input.as_str()).as_ref().map(enc)),
        "serializeLedger" => json!(serialize_ledger(&dec(input))),
        "markClean" => enc(&mark_clean(&dec(input))),
        "withEngine" => enc(&with_engine(
            &dec(&input["ledger"]),
            dec_engine(&input["engine"]),
        )),
        "freshLedger" => enc(&fresh_ledger(
            input["mainPid"].as_u64().unwrap(),
            input["mainStartedAt"].as_f64().unwrap(),
            input["port"].as_u64().unwrap() as u16,
            input["appVersion"].as_str().unwrap(),
        )),
        "assessPreviousRun" => {
            match assess_previous_run(input[0].as_str(), input[1].as_u64().unwrap()) {
                PreviousRun::None => json!({ "verdict": "none" }),
                PreviousRun::Clean(l) => json!({ "verdict": "clean", "ledger": enc(&l) }),
                PreviousRun::Unclean(l) => json!({ "verdict": "unclean", "ledger": enc(&l) }),
            }
        }
        "writeLedger" => {
            let dir = scratch();
            let l = dec(&input["ledger"]);
            let parent = if input["parentIsFile"].as_bool().unwrap() {
                std::fs::write(dir.join("file"), "x").unwrap();
                dir.join("file")
            } else {
                dir.join("l")
            };
            if !parent.exists() {
                std::fs::create_dir(&parent).unwrap();
            }
            let path = parent.join(RUN_LEDGER_FILE);
            let before = read_ledger_text(&path);
            let wrote = write_ledger(&path, &l);
            let after = read_ledger_text(&path);
            let _ = std::fs::remove_dir_all(&dir);
            json!({ "before": before, "wrote": wrote, "after": after })
        }
        other => panic!("unknown fn {other}"),
    }
}

#[test]
fn diff_run_ledger() {
    let fx = super::common::fixture();
    let cases = fx["run_ledger"].as_array().expect("run_ledger cases");
    assert!(!cases.is_empty());
    let mut failures = Vec::new();
    for c in cases {
        let f = c["fn"].as_str().unwrap();
        let got = run(f, &c["input"]);
        if !same(&got, &c["output"]) {
            failures.push(format!("{f}({}) = {got}, TS = {}", c["input"], c["output"]));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
