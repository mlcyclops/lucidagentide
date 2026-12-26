// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/run_ledger.test.ts`.
#![expect(
    clippy::unwrap_used,
    reason = "test code: a panic is the assertion, fixtures are known-good"
)]

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use lucid_base::run_ledger::{
    EngineRecord, PreviousRun, RunLedger, assess_previous_run, fresh_ledger, mark_clean,
    read_ledger_text, run_ledger_path, serialize_ledger, with_engine, write_ledger,
};

const SELF: u64 = 5000;

fn base() -> RunLedger {
    fresh_ledger(4000, 1_790_000_000_000.0, 5319, "2.3.0")
}

fn engine() -> EngineRecord {
    EngineRecord {
        pid: 4100,
        started_at: 1_790_000_001_234.0,
        start_ticks: None,
        exe: "C:\\app\\bin\\lucid-engine.exe".into(),
    }
}

/// The TS `bad(patch)`: JSON.stringify({ ...base, ...patch }), keys in base order.
fn bad(key: &str, value: serde_json::Value) -> String {
    let mut v: serde_json::Value = serde_json::from_str(&serialize_ledger(&base())).unwrap();
    v[key] = value;
    v.to_string()
}

/// Unique scratch folder removed on drop (the TS afterEach rmSync).
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let n = N.fetch_add(1, Ordering::SeqCst);
        let d = std::env::temp_dir().join(format!("run-ledger-{}-{n}", std::process::id()));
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

// ---------------------------------------------------------------------------------------------
// assessPreviousRun

#[test]
fn ts_run_ledger_a_run_that_never_reached_a_clean_quit_is_unclean_and_keeps_its_engine_record() {
    let r = assess_previous_run(
        Some(&serialize_ledger(&with_engine(&base(), Some(engine())))),
        SELF,
    );
    match r {
        PreviousRun::Unclean(ledger) => assert_eq!(ledger.engine, Some(engine())),
        other => panic!("expected unclean, got {other:?}"),
    }
}

#[test]
fn ts_run_ledger_a_run_that_quit_normally_is_clean() {
    let r = assess_previous_run(
        Some(&serialize_ledger(&mark_clean(&with_engine(
            &base(),
            Some(engine()),
        )))),
        SELF,
    );
    assert!(matches!(r, PreviousRun::Clean(_)));
}

#[test]
fn ts_run_ledger_a_crash_before_the_engine_spawned_is_unclean_with_no_engine_to_claim() {
    let r = assess_previous_run(Some(&serialize_ledger(&base())), SELF);
    assert_eq!(r, PreviousRun::Unclean(base()));
}

#[test]
fn ts_run_ledger_missing_corrupt_foreign_version_or_malformed_ledgers_make_no_claim() {
    use serde_json::json;
    let texts: Vec<Option<String>> = vec![
        None,
        Some(String::new()),
        Some("{\"version\":1,\"mainPid\":".into()), // torn write
        Some(bad("version", json!(2))),
        Some(bad("clean", json!("false"))),
        Some(bad("mainPid", json!(-1))),
        Some(bad(
            "engine",
            json!({ "pid": 0, "startedAt": 1, "exe": "x" }),
        )),
        Some(bad(
            "engine",
            json!({ "pid": 4100, "startedAt": 1_790_000_001_234_i64, "exe": "" }),
        )),
        Some(bad("engine", json!("lucid-engine"))),
    ];
    for text in texts {
        assert_eq!(
            assess_previous_run(text.as_deref(), SELF),
            PreviousRun::None,
            "{text:?}"
        );
    }
}

#[test]
fn ts_run_ledger_a_ledger_naming_this_very_process_is_not_a_previous_run() {
    let b = base();
    assert_eq!(
        assess_previous_run(Some(&serialize_ledger(&b)), b.main_pid),
        PreviousRun::None
    );
}

// ---------------------------------------------------------------------------------------------
// ledger file

#[test]
fn ts_run_ledger_the_unclean_then_clean_lifecycle_reads_back_through_the_file() {
    let s = Scratch::new();
    let path = run_ledger_path(&s.0);
    assert_eq!(path, s.0.join("run-state.json"));
    assert_eq!(read_ledger_text(&path), None);
    assert!(write_ledger(&path, &with_engine(&base(), Some(engine()))));
    assert!(matches!(
        assess_previous_run(read_ledger_text(&path).as_deref(), SELF),
        PreviousRun::Unclean(_)
    ));
    assert!(write_ledger(
        &path,
        &mark_clean(&with_engine(&base(), Some(engine())))
    ));
    assert!(matches!(
        assess_previous_run(read_ledger_text(&path).as_deref(), SELF),
        PreviousRun::Clean(_)
    ));
}

#[test]
fn ts_run_ledger_an_unwritable_path_reports_failure_instead_of_throwing() {
    let s = Scratch::new();
    fs::write(s.0.join("file"), "x").unwrap();
    assert!(!write_ledger(
        &s.0.join("file").join("run-state.json"),
        &base()
    ));
}
