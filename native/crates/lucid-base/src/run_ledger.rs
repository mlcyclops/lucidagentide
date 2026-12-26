// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The run ledger (port of `desktop/run_ledger.ts)`: what the previous launch left behind, so the next
//! launch can tell a clean quit from a crash.

use std::path::{Path, PathBuf};

use serde_json::Value;

/// Ledger file name inside the user-data dir (TS `RUN_LEDGER_FILE`).
pub const RUN_LEDGER_FILE: &str = "run-state.json";

/// Full ledger path under `user_data` (TS `runLedgerPath`).
pub fn run_ledger_path(user_data: &Path) -> PathBuf {
    user_data.join(RUN_LEDGER_FILE)
}

/// The engine the run spawned. `started_at` is the OS-reported creation time (epoch ms) when it could be
/// read, else the spawn time.
#[derive(Debug, Clone, PartialEq)]
pub struct EngineRecord {
    /// Engine process id.
    pub pid: u64,
    /// Process creation time, epoch ms.
    pub started_at: f64,
    /// The same in clock ticks since boot, for a process of this boot (Linux). Not in this file; the shell's
    /// ledger has it.
    pub start_ticks: Option<u64>,
    /// Engine executable path.
    pub exe: String,
}

/// The TS `version: 1` is a constant, so it is not a field: serialization always writes it.
#[derive(Debug, Clone, PartialEq)]
pub struct RunLedger {
    /// Main process id.
    pub main_pid: u64,
    /// Main process start time, epoch ms.
    pub main_started_at: f64,
    /// Engine port the run used.
    pub port: u16,
    /// App version string ("" when absent).
    pub app_version: String,
    /// Spawned engine, or None (TS `null`).
    pub engine: Option<EngineRecord>,
    /// True once the run quit cleanly.
    pub clean: bool,
}

/// Verdict on the previous launch (TS `assessPreviousRun` result).
#[derive(Debug, Clone, PartialEq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirrored from the TS union"
)]
pub enum PreviousRun {
    /// No ledger, or one that makes no trustworthy claim.
    None,
    /// Previous run quit cleanly.
    Clean(RunLedger),
    /// Previous run did not mark itself clean (crash or kill).
    Unclean(RunLedger),
}

/// An integer-valued JSON number > 0 that fits a u64.
fn as_pid(v: Option<&Value>) -> Option<u64> {
    let v = v?;
    if let Some(u) = v.as_u64() {
        return (u > 0).then_some(u);
    }
    let f = v.as_f64()?;
    // Guarded above to an exact integer in u64 range, so the cast is exact (TS keeps the Number).
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "f is a checked positive integer below 2^64, so the cast is exact"
    )]
    let pid = f as u64;
    (f.fract() == 0.0 && f > 0.0 && f < 18_446_744_073_709_551_616.0).then_some(pid)
}

fn as_time(v: Option<&Value>) -> Option<f64> {
    v?.as_f64().filter(|f| f.is_finite() && *f > 0.0)
}

/// `Some(None)` for an explicit null, `Some(Some)` for a good record, `None` for anything off.
#[expect(
    clippy::option_option,
    reason = "mirrors TS undefined (bad) vs null (no engine)"
)]
fn parse_engine(v: Option<&Value>) -> Option<Option<EngineRecord>> {
    match v? {
        Value::Null => Some(None),
        Value::Object(e) => {
            let exe = e.get("exe")?.as_str().filter(|s| !s.is_empty())?;
            Some(Some(EngineRecord {
                pid: as_pid(e.get("pid"))?,
                started_at: as_time(e.get("startedAt"))?,
                start_ticks: None,
                exe: exe.to_string(),
            }))
        }
        _ => None,
    }
}

/// Strict parse. Anything off returns None: no claim.
pub fn parse_ledger(text: Option<&str>) -> Option<RunLedger> {
    let text = text.filter(|t| !t.is_empty())?;
    let Value::Object(r) = serde_json::from_str::<Value>(text).ok()? else {
        return None;
    };
    if r.get("version")?.as_f64() != Some(1.0) {
        return None;
    }
    let main_pid = as_pid(r.get("mainPid"))?;
    let main_started_at = as_time(r.get("mainStartedAt"))?;
    let clean = r.get("clean")?.as_bool()?;
    let port_f = r
        .get("port")?
        .as_f64()
        .filter(|p| p.fract() == 0.0 && *p >= 1.0 && *p <= 65535.0)?;
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "port_f is a checked integer in 1..=65535, so the cast is exact"
    )]
    let port = port_f as u16;
    let engine = parse_engine(r.get("engine"))?;
    Some(RunLedger {
        main_pid,
        main_started_at,
        port,
        app_version: r
            .get("appVersion")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        engine,
        clean,
    })
}

/// JS `String(number)` for the finite values a ledger holds.
fn js_num(n: f64) -> String {
    format!("{n}")
}

fn js_str(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_default()
}

/// `JSON.stringify(ledger, null, 2)`.
pub fn serialize_ledger(l: &RunLedger) -> String {
    let engine = match &l.engine {
        None => "null".to_string(),
        Some(e) => format!(
            "{{\n    \"pid\": {},\n    \"startedAt\": {},\n    \"exe\": {}\n  }}",
            e.pid,
            js_num(e.started_at),
            js_str(&e.exe)
        ),
    };
    format!(
        "{{\n  \"version\": 1,\n  \"mainPid\": {},\n  \"mainStartedAt\": {},\n  \"port\": {},\n  \"appVersion\": {},\n  \"engine\": {},\n  \"clean\": {}\n}}",
        l.main_pid,
        js_num(l.main_started_at),
        l.port,
        js_str(&l.app_version),
        engine,
        l.clean
    )
}

/// The ledger a run writes the moment it owns the single-instance lock: nothing spawned, not clean.
pub fn fresh_ledger(
    main_pid: u64,
    main_started_at: f64,
    port: u16,
    app_version: &str,
) -> RunLedger {
    RunLedger {
        main_pid,
        main_started_at,
        port,
        app_version: app_version.to_string(),
        engine: None,
        clean: false,
    }
}

/// Copy of `l` with `engine` set (TS `withEngine`).
pub fn with_engine(l: &RunLedger, engine: Option<EngineRecord>) -> RunLedger {
    RunLedger {
        engine,
        ..l.clone()
    }
}

/// Copy of `l` marked clean (TS `markClean`).
pub fn mark_clean(l: &RunLedger) -> RunLedger {
    RunLedger {
        clean: true,
        ..l.clone()
    }
}

/// What the previous run left behind. A record naming this very process is not a previous run.
pub fn assess_previous_run(text: Option<&str>, self_pid: u64) -> PreviousRun {
    match parse_ledger(text) {
        Some(l) if l.main_pid != self_pid => {
            if l.clean {
                PreviousRun::Clean(l)
            } else {
                PreviousRun::Unclean(l)
            }
        }
        _ => PreviousRun::None,
    }
}

/// The raw previous ledger text, or None when there is none or it cannot be read.
pub fn read_ledger_text(path: &Path) -> Option<String> {
    std::fs::read(path)
        .ok()
        .map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// Atomic write (tmp + rename). Best effort: false instead of an error, because the ledger must never
/// turn a launch or a quit into a failure.
pub fn write_ledger(path: &Path, l: &RunLedger) -> bool {
    let mut name = path.as_os_str().to_owned();
    name.push(format!(".{}.tmp", std::process::id()));
    let tmp = PathBuf::from(name);
    std::fs::write(&tmp, serialize_ledger(l))
        .and_then(|()| std::fs::rename(&tmp, path))
        .is_ok()
}
