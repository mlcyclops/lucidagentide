// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Replays fixtures/diff_leftover_reaper.json (from diff/cases_leftover_reaper.ts, the original
// desktop/leftover_reaper.ts) and the shell's golden cases through the Rust port.

use std::collections::HashMap;
use std::num::NonZeroU32;

use lucid_base::leftover_reaper::*;
use lucid_base::run_ledger::EngineRecord;
use serde_json::{Map, Value, json};

use crate::run_ledger::same;

const FIXTURE: &str = include_str!("../fixtures/diff_leftover_reaper.json");
const SHELL_FIXTURE: &str = include_str!("../../../../fixtures/lucid-shell/engine/reaper.json");

/// Runs `f` over every {in, out} record of `FIXTURE[key]`; needs at least `min` records.
fn replay(key: &str, min: usize, f: impl Fn(&Value) -> Value) {
    let v: Value = serde_json::from_str(FIXTURE).expect("fixture parses");
    let records = v[key].as_array().expect("section");
    assert!(records.len() >= min, "{key}: only {}", records.len());
    for r in records {
        let got = f(&r["in"]);
        assert!(same(&got, &r["out"]), "{key}\ngot: {got}\nrecord: {r}");
    }
}

fn st(v: &Value) -> &str {
    v.as_str().unwrap_or_else(|| panic!("not a string: {v}"))
}

fn pid(v: &Value) -> u32 {
    u32::try_from(v.as_u64().expect("pid")).expect("pid")
}

fn row(v: &Value) -> ProcRow {
    let text = |k: &str| v[k].as_str().map(str::to_owned);
    ProcRow {
        pid: pid(&v["pid"]),
        ppid: pid(&v["ppid"]),
        name: st(&v["name"]).to_owned(),
        exe: text("exe"),
        command: text("command"),
        started_at: v["startedAt"].as_f64(),
        cpu_ms: v["cpuMs"].as_f64(),
        io_bytes: v["ioBytes"].as_f64(),
    }
}

/// The TS object: `cpuMs` / `ioBytes` only when reported.
fn plain(r: &ProcRow) -> Value {
    let mut o = Map::new();
    for (k, v) in [
        ("pid", json!(r.pid)),
        ("ppid", json!(r.ppid)),
        ("name", json!(r.name)),
        ("exe", json!(r.exe)),
        ("command", json!(r.command)),
        ("startedAt", json!(r.started_at)),
    ] {
        o.insert(k.into(), v);
    }
    for (k, v) in [("cpuMs", r.cpu_ms), ("ioBytes", r.io_bytes)] {
        if let Some(v) = v {
            o.insert(k.into(), json!(v));
        }
    }
    Value::Object(o)
}

/// What the TS puts in `targets`. Ours differ in one way: the orphans of a dead engine are unproven.
fn ts_targets(plan: &LeftoverPlan) -> &[LeftoverTarget] {
    let (picked, empty) = if plan.engine_verdict == EngineVerdict::AliveOurs {
        (&plan.targets, &plan.unproven)
    } else {
        (&plan.unproven, &plan.targets)
    };
    assert_eq!(empty.as_slice(), [], "only one list is ever filled");
    picked
}

#[test]
fn diff_leftover_reaper_plan_leftovers() {
    replay("plan_leftovers", 250, |i| {
        let rows: Vec<ProcRow> = i["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .map(row)
            .collect();
        let prev = i["prev"].is_object().then(|| EngineRecord {
            pid: u64::from(pid(&i["prev"]["pid"])),
            started_at: i["prev"]["startedAt"].as_f64().expect("at"),
            exe: st(&i["prev"]["exe"]).to_owned(),
        });
        let platform = st(&i["platform"]);
        let plan = plan_leftovers(
            &rows,
            prev.as_ref(),
            pid(&i["selfPid"]),
            platform,
            i["toleranceMs"].as_f64(),
        );
        let targets: Vec<Value> = ts_targets(&plan)
            .iter()
            .map(|t| json!({"pid": t.row.pid, "role": t.role, "why": t.why}))
            .collect();
        let strict: Vec<u32> = rows.first().map_or_else(Vec::new, |root| {
            strict_descendants(&rows, root, platform)
                .iter()
                .map(|r| r.pid)
                .collect()
        });
        json!({"engineVerdict": plan.engine_verdict.as_str(), "targets": targets, "strict": strict})
    });
}

#[test]
fn diff_leftover_reaper_parse_process_list() {
    for (key, platform) in [("parse_win", "win32"), ("parse_ps", "linux")] {
        replay(key, 10, |i| {
            Value::Array(
                parse_process_list(platform, st(i))
                    .iter()
                    .map(plain)
                    .collect(),
            )
        });
    }
}

#[test]
fn diff_leftover_reaper_role_of() {
    replay("role_of", 15, |i| json!(role_of(st(i))));
}

#[test]
fn diff_leftover_reaper_engine_record_from_probe() {
    replay("record", 8, |i| {
        let r = i["row"].is_object().then(|| row(&i["row"]));
        let rec = engine_record_from_probe(st(&i["platform"]), 5, r.as_ref(), "spawned cmd", 123.5);
        json!({"pid": rec.pid, "startedAt": rec.started_at, "exe": rec.exe})
    });
}

#[test]
fn diff_leftover_reaper_process_list_spec_and_taskkill_args() {
    replay("list_spec", 9, |i| {
        let one = i["pid"]
            .is_number()
            .then(|| NonZeroU32::new(pid(&i["pid"])).expect("pid"));
        let spec = process_list_spec(st(&i["platform"]), one, &HashMap::new());
        json!({"cmd": spec.cmd, "args": spec.args})
    });
    replay("taskkill_args", 3, |i| {
        let pids: Vec<u32> = i.as_array().expect("pids").iter().map(pid).collect();
        json!(taskkill_args(&pids))
    });
}

fn rows(v: &Value) -> Vec<ProcRow> {
    v.as_array().expect("rows").iter().map(row).collect()
}

fn record(v: &Value) -> Option<EngineRecord> {
    v.is_object().then(|| EngineRecord {
        pid: v["pid"].as_u64().expect("pid"),
        started_at: v["startedAt"].as_f64().expect("at"),
        exe: st(&v["exe"]).to_owned(),
    })
}

fn cases(key: &str) -> Vec<Value> {
    let v: Value = serde_json::from_str(SHELL_FIXTURE).expect("fixture parses");
    let cases = v[key].as_array().expect("section").clone();
    assert!(!cases.is_empty(), "{key} is empty");
    cases
}

#[test]
fn golden_leftover_reaper_roles_and_plans() {
    for c in cases("roleOf") {
        assert_eq!(role_of(st(&c["name"])), c["role"], "{c}");
    }
    for c in cases("plans") {
        let (table, platform, want) = (rows(&c["rows"]), st(&c["platform"]), &c["plan"]);
        let prev = record(&c["prev"]);
        let plan = plan_leftovers(&table, prev.as_ref(), pid(&c["selfPid"]), platform, None);
        assert_eq!(plan.engine_verdict.as_str(), want["engineVerdict"], "{c}");
        let targets = want["targets"].as_array().expect("targets");
        assert_eq!(ts_targets(&plan).len(), targets.len(), "{c}");
        for (got, want) in ts_targets(&plan).iter().zip(targets) {
            assert_eq!(got.row, row(want), "{c}");
            assert_eq!(got.role, want["role"], "{c}");
            assert_eq!(got.why, st(&want["why"]), "{c}");
        }
        let strict: Vec<u32> = table.first().map_or_else(Vec::new, |root| {
            strict_descendants(&table, root, platform)
                .iter()
                .map(|r| r.pid)
                .collect()
        });
        assert_eq!(json!(strict), c["strict"], "{c}");
    }
}

#[test]
fn golden_leftover_reaper_records_queries_and_parsing() {
    for c in cases("record") {
        let probe = c["row"].is_object().then(|| row(&c["row"]));
        let at = c["at"].as_f64().expect("at");
        let got =
            engine_record_from_probe(st(&c["platform"]), 5, probe.as_ref(), st(&c["cmd"]), at);
        assert_eq!(Some(got), record(&c["record"]), "{c}");
    }
    for c in cases("listSpec") {
        let one = c["pid"]
            .is_number()
            .then(|| NonZeroU32::new(pid(&c["pid"])).expect("pid"));
        let platform = st(&c["platform"]);
        let got = process_list_spec(platform, one, &HashMap::new());
        assert_eq!(got.cmd, c["spec"]["cmd"], "{c}");
        assert_eq!(json!(got.args), c["spec"]["args"], "{c}");
        // `TZ` is ours (see PORTING.md); the rest is the TS environment.
        let mut env = c["spec"]["env"].as_object().cloned().unwrap_or_default();
        if platform != "win32" {
            env.insert("TZ".into(), "UTC0".into());
        }
        let got: Map<String, Value> = got
            .env
            .iter()
            .map(|(k, v)| ((*k).to_owned(), json!(v)))
            .collect();
        assert_eq!(got, env, "{c}");
    }
    for c in cases("parse") {
        let got = parse_process_list(st(&c["platform"]), st(&c["stdout"]));
        assert_eq!(got, rows(&c["rows"]), "{c}");
    }
    assert_eq!(
        json!(taskkill_args(&[1, 22, 333])),
        json!(cases("taskkill"))
    );
}
