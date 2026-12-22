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

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, UNIX_EPOCH};

use lucid_base::crash_dumps::{
    CRASH_DUMP_DIR_NAME, CRASH_DUMP_KEEP, CRASH_DUMP_MAX_AGE_MS, DumpFile, MAIN_PIDS_FILE,
    PruneOptions, RegData, crash_dump_dir_for, is_main_process_dump, next_main_pids,
    plan_dump_prune, prune_crash_dumps, reported_crash_dump_dir, wer_local_dumps,
};
use serde_json::{Value, json};

/// Numbers compare by value (JSON 5 and 5.0 are the same number).
fn same(a: &Value, b: &Value) -> bool {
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

fn opt_str(v: &Value) -> Option<&str> {
    v.as_str()
}

fn prune_opts(o: &Value, now: Option<f64>) -> PruneOptions {
    PruneOptions {
        keep: o["keep"].as_u64().map(|k| k as usize),
        max_age_ms: o["maxAgeMs"].as_f64(),
        now: now.or(o["now"].as_f64()),
    }
}

fn hex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let n = N.fetch_add(1, Ordering::SeqCst);
        let d = std::env::temp_dir().join(format!("lucid-diff-crash-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        Scratch(d)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn rel_sorted(dir: &Path, deleted: &[PathBuf]) -> Value {
    let mut v: Vec<String> = deleted
        .iter()
        .map(|p| {
            p.strip_prefix(dir)
                .unwrap()
                .components()
                .map(|c| c.as_os_str().to_str().unwrap())
                .collect::<Vec<_>>()
                .join("/")
        })
        .collect();
    v.sort();
    json!(v)
}

fn run(fn_name: &str, input: &Value) -> Value {
    match fn_name {
        "constants" => json!({
            "CRASH_DUMP_DIR_NAME": CRASH_DUMP_DIR_NAME,
            "CRASH_DUMP_KEEP": CRASH_DUMP_KEEP,
            "CRASH_DUMP_MAX_AGE_MS": CRASH_DUMP_MAX_AGE_MS,
            "MAIN_PIDS_FILE": MAIN_PIDS_FILE,
        }),
        "crashDumpDirFor" => json!(crash_dump_dir_for(
            opt_str(&input[0]),
            input[1].as_str().unwrap(),
            opt_str(&input[2])
        )),
        "reportedCrashDumpDir" => json!(reported_crash_dump_dir(opt_str(input))),
        "planDumpPrune" => {
            let files: Vec<DumpFile> = input["files"]
                .as_array()
                .unwrap()
                .iter()
                .map(|f| DumpFile {
                    path: f["path"].as_str().unwrap().to_string(),
                    mtime_ms: f["mtimeMs"].as_f64().unwrap(),
                    main: f["main"].as_bool().unwrap_or(false),
                })
                .collect();
            json!(plan_dump_prune(&files, &prune_opts(&input["opts"], None)))
        }
        "nextMainPids" => json!(next_main_pids(
            input[0].as_str().unwrap(),
            input[1].as_u64().unwrap() as u32
        )),
        "werLocalDumps" => {
            match wer_local_dumps(input[0].as_str().unwrap(), input[1].as_str().unwrap()) {
                Ok(w) => json!({
                    "key": w.key,
                    "values": w.values.iter().map(|v| json!({
                        "name": v.name,
                        "type": v.data.type_name(),
                        "data": match &v.data {
                            RegData::Dword(n) => json!(n),
                            RegData::ExpandSz(s) => json!(s),
                        },
                    })).collect::<Vec<_>>(),
                }),
                Err(e) => json!({ "error": e.to_string() }),
            }
        }
        "isMainProcessDump" => {
            let s = Scratch::new();
            let p = s.0.join(input["name"].as_str().unwrap());
            if let Some(h) = input["bytesHex"].as_str() {
                fs::write(&p, hex(h)).unwrap();
            }
            let pids: HashSet<String> = input["pids"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_string())
                .collect();
            json!(is_main_process_dump(&p, &pids))
        }
        "pruneCrashDumps" => {
            let s = Scratch::new();
            let now = input["now"].as_f64().unwrap();
            if input["missingDir"].as_bool() == Some(true) {
                let dir = s.0.join("nope");
                let deleted = prune_crash_dumps(&dir, &prune_opts(&input["opts"], Some(now)));
                return rel_sorted(&dir, &deleted);
            }
            for f in input["files"].as_array().unwrap() {
                let p = f["rel"]
                    .as_str()
                    .unwrap()
                    .split('/')
                    .fold(s.0.clone(), |acc, seg| acc.join(seg));
                fs::create_dir_all(p.parent().unwrap()).unwrap();
                let bytes = f["bytesHex"].as_str().map_or_else(|| b"MDMP".to_vec(), hex);
                fs::write(&p, bytes).unwrap();
                let secs = now / 1000.0 - f["ageS"].as_f64().unwrap();
                fs::File::options()
                    .write(true)
                    .open(&p)
                    .unwrap()
                    .set_modified(UNIX_EPOCH + Duration::from_secs_f64(secs))
                    .unwrap();
            }
            if let Some(pids) = input["mainPids"].as_str() {
                fs::write(s.0.join(MAIN_PIDS_FILE), pids).unwrap();
            }
            let deleted = prune_crash_dumps(&s.0, &prune_opts(&input["opts"], Some(now)));
            rel_sorted(&s.0, &deleted)
        }
        other => panic!("unknown fn {other}"),
    }
}

#[test]
fn diff_crash_dumps() {
    let fx = super::common::fixture();
    let cases = fx["crash_dumps"].as_array().expect("crash_dumps cases");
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
