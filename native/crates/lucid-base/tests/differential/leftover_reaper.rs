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
        start_ticks: None,
        holder: false,
        cpu_ms: v["cpuMs"].as_f64(),
        io_bytes: v["ioBytes"].as_f64(),
    }
}

/// Compares a plan with the one the TypeScript on this branch makes. A live engine and its tree are the
/// same. For an engine that is gone the port has the rules of ADR-0848: what the fixture picks as its
/// orphans is reported, and nothing is stopped.
fn same_plan(plan: &LeftoverPlan, want: &Value) {
    assert_eq!(
        plan.engine_verdict.as_str(),
        want["engineVerdict"],
        "{want}"
    );
    let targets = want["targets"].as_array().expect("targets");
    if plan.engine_verdict == EngineVerdict::AliveOurs {
        assert_eq!(plan.targets.len(), targets.len(), "{want}");
        for (got, want) in plan.targets.iter().zip(targets) {
            let got = json!([got.row.pid, got.role, got.why]);
            assert_eq!(
                got,
                json!([want["pid"], want["role"], want["why"]]),
                "{want}"
            );
        }
        return;
    }
    assert_eq!(plan.targets, [], "{want}");
    for t in targets {
        let orphan = st(&t["why"]).starts_with("orphaned child");
        let reported = plan.unproven.iter().any(|u| u.row.pid == pid(&t["pid"]));
        assert!(reported || !orphan, "not reported: {t}");
    }
}

fn strict(rows: &[ProcRow], platform: &str) -> Value {
    let root = rows.first();
    let list = root.map(|root| strict_descendants(rows, root, platform));
    let pids: Vec<u32> = list.unwrap_or_default().iter().map(|r| r.pid).collect();
    json!(pids)
}

#[test]
fn diff_leftover_reaper_plan_leftovers() {
    let v: Value = serde_json::from_str(FIXTURE).expect("fixture parses");
    let records = v["plan_leftovers"].as_array().expect("section");
    assert!(records.len() >= 250, "only {}", records.len());
    for r in records {
        let i = &r["in"];
        let (rows, prev, platform) = (rows(&i["rows"]), record(&i["prev"]), st(&i["platform"]));
        let (own, tolerance) = (pid(&i["selfPid"]), i["toleranceMs"].as_f64());
        let far = f64::INFINITY;
        let plan = plan_leftovers(&rows, prev.as_ref(), own, platform, tolerance, far);
        same_plan(&plan, &r["out"]);
        assert_eq!(strict(&rows, platform), r["out"]["strict"], "{r}");
    }
}

/// Without the rows of a blank command: the port keeps them, as ADR-0848 does.
fn named(rows: Vec<ProcRow>) -> Vec<ProcRow> {
    let blank = |r: &ProcRow| r.command.as_deref() == Some("");
    rows.into_iter().filter(|r| !blank(r)).collect()
}

/// The arguments the TypeScript on this branch gives, but for the error rule of ADR-0848.
fn args(v: &Value) -> Vec<String> {
    let args = v.as_array().expect("args").iter();
    args.map(|a| st(a).replace("= 'SilentlyContinue'", "= 'Stop'"))
        .collect()
}

#[test]
fn diff_leftover_reaper_parse_process_list() {
    for (key, platform) in [("parse_win", "win32"), ("parse_ps", "linux")] {
        let v: Value = serde_json::from_str(FIXTURE).expect("fixture parses");
        for r in v[key].as_array().expect("section") {
            let got = named(parse_process_list(platform, st(&r["in"])));
            assert_eq!(got, named(rows(&r["out"])), "{r}");
        }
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
fn diff_leftover_reaper_process_list_spec() {
    let v: Value = serde_json::from_str(FIXTURE).expect("fixture parses");
    for r in v["list_spec"].as_array().expect("section") {
        let i = &r["in"];
        let one = i["pid"]
            .is_number()
            .then(|| NonZeroU32::new(pid(&i["pid"])).expect("pid"));
        let spec = process_list_spec(st(&i["platform"]), one, &HashMap::new());
        assert_eq!(spec.cmd, r["out"]["cmd"], "{r}");
        assert_eq!(spec.args, args(&r["out"]["args"]), "{r}");
    }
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
        let (own, far) = (pid(&c["selfPid"]), f64::INFINITY);
        let plan = plan_leftovers(&table, prev.as_ref(), own, platform, None, far);
        same_plan(&plan, want);
        assert_eq!(strict(&table, platform), c["strict"], "{c}");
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
        assert_eq!(got.args, args(&c["spec"]["args"]), "{c}");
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
        let got = named(parse_process_list(st(&c["platform"]), st(&c["stdout"])));
        assert_eq!(got, named(rows(&c["rows"])), "{c}");
    }
}
