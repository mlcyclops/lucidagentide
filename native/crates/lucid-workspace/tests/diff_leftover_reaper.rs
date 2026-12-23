// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Replays fixtures/diff_leftover_reaper.json (from diff/cases_leftover_reaper.ts, the original
// desktop/leftover_reaper.ts) through the Rust port.
#![expect(missing_docs, reason = "test file: lints not enforced on tests")]
mod common;

use std::collections::HashMap;
use std::num::NonZeroU32;

use common::replay;
use lucid_base::run_ledger::EngineRecord;
use lucid_workspace::leftover_reaper::*;
use serde_json::{Map, Value, json};

const FIXTURE: &str = include_str!("fixtures/diff_leftover_reaper.json");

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

#[test]
fn diff_leftover_reaper_plan_leftovers() {
    replay(FIXTURE, "plan_leftovers", 250, |i| {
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
        let targets: Vec<Value> = plan
            .targets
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
        replay(FIXTURE, key, 10, |i| {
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
    replay(FIXTURE, "role_of", 15, |i| json!(role_of(st(i))));
}

#[test]
fn diff_leftover_reaper_engine_record_from_probe() {
    replay(FIXTURE, "record", 8, |i| {
        let r = i["row"].is_object().then(|| row(&i["row"]));
        let rec = engine_record_from_probe(st(&i["platform"]), 5, r.as_ref(), "spawned cmd", 123.5);
        json!({"pid": rec.pid, "startedAt": rec.started_at, "exe": rec.exe})
    });
}

#[test]
fn diff_leftover_reaper_process_list_spec_and_taskkill_args() {
    replay(FIXTURE, "list_spec", 9, |i| {
        let one = i["pid"]
            .is_number()
            .then(|| NonZeroU32::new(pid(&i["pid"])).expect("pid"));
        let spec = process_list_spec(st(&i["platform"]), one, &HashMap::new());
        json!({"cmd": spec.cmd, "args": spec.args})
    });
    replay(FIXTURE, "taskkill_args", 3, |i| {
        let pids: Vec<u32> = i.as_array().expect("pids").iter().map(pid).collect();
        json!(taskkill_args(&pids))
    });
}
