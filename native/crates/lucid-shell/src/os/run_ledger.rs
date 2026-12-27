// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The run ledger, `<userData>/run-state-native.json` (P-RECOVER.1, ADR-0385; `desktop/run_ledger.ts`): did the previous run
//! exit cleanly, and which engine did it own? Written `clean:false` the moment this process holds the single-instance
//! lock, updated when the engine spawns, rewritten `clean:true` on a deliberate exit. A crash leaves `clean:false`.
//!
//! A file that cannot be parsed, has the wrong version or a malformed engine record makes NO claim. Writes are atomic
//! (tmp + rename). Same JSON shape (`version, mainPid, mainStartedAt, port, appVersion, engine, clean`) as the Electron
//! app, but its own file. Both apps can run at the same time and each has its own single-instance lock, so with one
//! shared file each would take the other for a crashed run and stop its engine.
//!
//! Two keys of its own, written only when there is something in them: `earlierEngines` (records like `engine`) and
//! `children` (`pid, startedAt, name`). An entry that cannot be read is skipped; the rest still counts.
//!
//! On Linux it also says when the main process and the engines started in clock ticks since boot (`mainStartTicks`,
//! `startTicks`), with the boot they count from (`bootId`). Unlike `startedAt` they stay when the clock is set, so they
//! decide where they are known. Without them, or on another boot, the start times decide.

use std::path::{Path, PathBuf};

use lucid_base::leftover_reaper::{ChildRecord, ProcRow, START_TOLERANCE_MS};
use lucid_base::processes::boot_id;
use lucid_base::run_ledger::EngineRecord;
use serde_json::{Map, Value};

use super::js_number;

/// The ledger's file name under userData. Electron's is `run-state.json`; see the module docs.
pub const RUN_LEDGER_FILE: &str = "run-state-native.json";

/// `<user_data>/run-state-native.json`.
pub fn run_ledger_path(user_data: &Path) -> PathBuf {
    user_data.join(RUN_LEDGER_FILE)
}

/// One run's record (`version` is always 1).
#[derive(Debug, Clone, PartialEq)]
pub struct RunLedger {
    /// The main process's pid.
    pub main_pid: u32,
    /// When the main process started, epoch ms.
    pub main_started_at: f64,
    /// The same in clock ticks since boot, for a process of this boot (Linux).
    pub main_start_ticks: Option<u64>,
    /// The port the engine binds.
    pub port: u16,
    /// The app version ("" when the file had none).
    pub app_version: String,
    /// The engine the run spawned, once it has.
    pub engine: Option<EngineRecord>,
    /// Engines of earlier runs, or of this one before a restart, that are not known to be gone.
    pub earlier: Vec<EngineRecord>,
    /// The engine's helpers when last seen, so that the next run can name those that are left.
    pub children: Vec<ChildRecord>,
    /// The run ended deliberately.
    pub clean: bool,
}

/// What the previous run left behind.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum PreviousRun {
    /// No ledger, or one that makes no trustworthy claim.
    None,
    /// It quit deliberately.
    Clean(RunLedger),
    /// It died.
    Unclean(RunLedger),
}

fn pid(v: Option<&Value>) -> Option<u32> {
    // isPid: a positive integer. JSON numbers past u32 are refused here (TS accepts any positive integer).
    super::js_whole(v)
        .filter(|&n| n > 0.0 && n <= f64::from(u32::MAX))
        .and_then(|n| u32::try_from(super::whole_to_i64(n)).ok())
}

fn time(v: Option<&Value>) -> Option<f64> {
    v.and_then(Value::as_f64)
        .filter(|t| t.is_finite() && *t > 0.0)
}

/// The engine field: `null`, a valid record, or malformed (which voids the whole ledger).
enum EngineField {
    Null,
    Record(EngineRecord),
    Malformed,
}

fn engine_record(e: &Map<String, Value>) -> Option<EngineRecord> {
    let exe = e.get("exe").and_then(Value::as_str);
    Some(EngineRecord {
        pid: u64::from(pid(e.get("pid"))?),
        started_at: time(e.get("startedAt"))?,
        start_ticks: e.get("startTicks").and_then(Value::as_u64),
        exe: exe.filter(|s| !s.is_empty())?.to_owned(),
    })
}

fn child_record(c: &Map<String, Value>) -> Option<ChildRecord> {
    Some(ChildRecord {
        pid: pid(c.get("pid"))?,
        started_at: time(c.get("startedAt")),
        name: c.get("name").and_then(Value::as_str)?.to_owned(),
    })
}

/// The entries of an optional list that `read` can read.
fn entries<T>(v: Option<&Value>, read: fn(&Map<String, Value>) -> Option<T>) -> Vec<T> {
    let items = v.and_then(Value::as_array).into_iter().flatten();
    items.filter_map(|i| i.as_object().and_then(read)).collect()
}

fn parse_engine(v: Option<&Value>) -> EngineField {
    match v {
        Some(Value::Null) => EngineField::Null,
        Some(Value::Object(e)) => {
            engine_record(e).map_or(EngineField::Malformed, EngineField::Record)
        }
        _ => EngineField::Malformed,
    }
}

impl RunLedger {
    /// The ledger a run writes the moment it owns the single-instance lock: nothing spawned, not clean.
    pub fn fresh(main_pid: u32, main_started_at: f64, port: u16, app_version: &str) -> Self {
        Self {
            main_pid,
            main_started_at,
            main_start_ticks: None,
            port,
            app_version: app_version.to_owned(),
            engine: None,
            earlier: Vec::new(),
            children: Vec::new(),
            clean: false,
        }
    }

    /// Strict parse. Anything off (including a malformed engine record) returns `None`: no claim.
    pub fn parse(text: &str) -> Option<Self> {
        let Value::Object(r) = serde_json::from_str::<Value>(text).ok()? else {
            return None;
        };
        if r.get("version").and_then(Value::as_f64) != Some(1.0) {
            return None;
        }
        let main_pid = pid(r.get("mainPid"))?;
        let main_started_at = time(r.get("mainStartedAt"))?;
        let clean = r.get("clean").and_then(Value::as_bool)?;
        let port = super::js_whole(r.get("port"))
            .filter(|p| *p > 0.0 && *p <= 65535.0)
            .map(super::whole_to_i64)?;
        let engine = match parse_engine(r.get("engine")) {
            EngineField::Null => None,
            EngineField::Record(e) => Some(e),
            EngineField::Malformed => return None,
        };
        let mut ledger = Self {
            main_pid,
            main_started_at,
            main_start_ticks: r.get("mainStartTicks").and_then(Value::as_u64),
            port: u16::try_from(port).ok()?,
            app_version: r
                .get("appVersion")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            engine,
            earlier: entries(r.get("earlierEngines"), engine_record),
            children: entries(r.get("children"), child_record),
            clean,
        };
        let boot = r.get("bootId").and_then(Value::as_str);
        if boot.is_none() || boot != boot_id().as_deref() {
            // Ticks of another boot say nothing about a process of this one.
            ledger.main_start_ticks = None;
            for engine in ledger.engine.iter_mut().chain(&mut ledger.earlier) {
                engine.start_ticks = None;
            }
        }
        Some(ledger)
    }

    /// The JSON object, keys in the TS order.
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("version".into(), 1.into());
        m.insert("mainPid".into(), self.main_pid.into());
        m.insert("mainStartedAt".into(), js_number(self.main_started_at));
        m.insert("port".into(), self.port.into());
        m.insert("appVersion".into(), self.app_version.clone().into());
        let engine = |e: &EngineRecord| {
            let mut o = Map::new();
            o.insert("pid".into(), e.pid.into());
            o.insert("startedAt".into(), js_number(e.started_at));
            if let Some(ticks) = e.start_ticks {
                o.insert("startTicks".into(), ticks.into());
            }
            o.insert("exe".into(), e.exe.clone().into());
            Value::Object(o)
        };
        m.insert(
            "engine".into(),
            self.engine.as_ref().map_or(Value::Null, engine),
        );
        m.insert("clean".into(), self.clean.into());
        if !self.earlier.is_empty() {
            let list = self.earlier.iter().map(engine).collect();
            m.insert("earlierEngines".into(), Value::Array(list));
        }
        if !self.children.is_empty() {
            let child = |c: &ChildRecord| {
                let mut o = Map::new();
                o.insert("pid".into(), c.pid.into());
                if let Some(at) = c.started_at {
                    o.insert("startedAt".into(), js_number(at));
                }
                o.insert("name".into(), c.name.clone().into());
                Value::Object(o)
            };
            let list = self.children.iter().map(child).collect();
            m.insert("children".into(), Value::Array(list));
        }
        let mut ticks = self.main_start_ticks;
        if let Some(ticks) = ticks {
            m.insert("mainStartTicks".into(), ticks.into());
        }
        for engine in self.engine.iter().chain(&self.earlier) {
            ticks = ticks.or(engine.start_ticks);
        }
        if let Some(id) = ticks.and_then(|_| boot_id()) {
            m.insert("bootId".into(), id.into());
        }
        Value::Object(m)
    }

    /// `JSON.stringify(l, null, 2)`.
    pub fn serialize(&self) -> String {
        serde_json::to_string_pretty(&self.to_json()).unwrap_or_default()
    }

    /// The same ledger with `engine` replaced (`withEngine`).
    #[must_use]
    pub fn with_engine(self, engine: Option<EngineRecord>) -> Self {
        Self { engine, ..self }
    }

    /// Whether the main process of this ledger still runs, so its engine is in use and not a leftover. A process that
    /// started after the ledger was written only has the same pid. An unknown start counts as running.
    pub fn main_is_running(&self, rows: &[ProcRow]) -> bool {
        let same = |r: &ProcRow| match (self.main_start_ticks, r.start_ticks, r.started_at) {
            (Some(then), Some(now), _) => then == now,
            (_, _, Some(now)) => now <= self.main_started_at + START_TOLERANCE_MS,
            _ => true,
        };
        rows.iter().any(|r| r.pid == self.main_pid && same(r))
    }

    /// The same ledger marked clean (`markClean`).
    #[must_use]
    pub fn mark_clean(self) -> Self {
        Self {
            clean: true,
            ..self
        }
    }
}

/// What the previous run left behind. A ledger naming `self_pid` is not a previous run.
pub fn assess_previous_run(text: Option<&str>, self_pid: u32) -> PreviousRun {
    match text.filter(|t| !t.is_empty()).and_then(RunLedger::parse) {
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

/// The raw ledger text, or `None` when there is none or it cannot be read.
pub fn read_ledger_text(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

/// Atomic write (`<path>.<pid>.tmp` + rename). Best-effort: `false` instead of an error, because the ledger must never
/// turn a launch or a quit into a failure.
pub fn write_ledger(path: &Path, l: &RunLedger) -> bool {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".{}.tmp", std::process::id()));
    std::fs::write(&tmp, l.serialize()).is_ok() && std::fs::rename(&tmp, path).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn previous_json(p: &PreviousRun) -> Value {
        match p {
            PreviousRun::None => serde_json::json!({ "verdict": "none" }),
            PreviousRun::Clean(l) => {
                serde_json::json!({ "verdict": "clean", "ledger": l.to_json() })
            }
            PreviousRun::Unclean(l) => {
                serde_json::json!({ "verdict": "unclean", "ledger": l.to_json() })
            }
        }
    }

    #[test]
    fn golden_ledger() {
        let rows: Value = serde_json::from_str(include_str!(
            "../../../../fixtures/lucid-shell/os/ledger.json"
        ))
        .expect("fixture");
        for row in rows.as_array().expect("array") {
            let text = row["text"].as_str();
            let self_pid = u32::try_from(row["self_pid"].as_u64().expect("pid")).expect("u32");
            assert_eq!(
                previous_json(&assess_previous_run(text, self_pid)),
                row["previous"],
                "{text:?}"
            );
        }
    }

    fn engine() -> EngineRecord {
        EngineRecord {
            pid: 4242,
            started_at: 1_700_000_000_500.0,
            start_ticks: None,
            exe: "/usr/bin/bun".into(),
        }
    }

    // run_ledger.test.ts "a run that never reached a clean quit is unclean and keeps its engine record"
    #[test]
    fn unclean_keeps_engine() {
        let l =
            RunLedger::fresh(10, 1_700_000_000_000.0, 5319, "1.0.0").with_engine(Some(engine()));
        assert_eq!(
            assess_previous_run(Some(&l.serialize()), 99),
            PreviousRun::Unclean(l)
        );
    }

    #[test]
    fn main_is_running_only_for_the_recorded_process() {
        let l = RunLedger::fresh(10, 1_700_000_000_000.0, 5319, "1");
        let row = |pid, started_at| ProcRow {
            pid,
            ppid: 1,
            name: "lucid-app".into(),
            exe: None,
            command: None,
            argv0: None,
            started_at,
            start_ticks: None,
            holder: false,
            cpu_ms: None,
            io_bytes: None,
        };
        assert!(!l.main_is_running(&[]));
        assert!(!l.main_is_running(&[row(11, Some(1_699_999_999_000.0))]));
        assert!(l.main_is_running(&[row(10, Some(1_699_999_999_000.0))]));
        assert!(l.main_is_running(&[row(10, None)]));
        // The pid was given to a program that started later.
        assert!(!l.main_is_running(&[row(10, Some(1_700_000_060_000.0))]));

        // The clock was set a minute forward since: the ticks still name the same process, and only it.
        let l = RunLedger {
            main_start_ticks: Some(7),
            ..l
        };
        let ticks = |ticks| ProcRow {
            start_ticks: Some(ticks),
            ..row(10, Some(1_700_000_060_000.0))
        };
        assert!(l.main_is_running(&[ticks(7)]));
        assert!(!l.main_is_running(&[ticks(8)]));
    }

    /// Ticks count from a boot: they read back on the same one only.
    #[cfg(target_os = "linux")]
    #[test]
    fn start_ticks_read_back_on_the_same_boot_only() {
        let with = |start_ticks| EngineRecord {
            start_ticks,
            ..engine()
        };
        let mut l = RunLedger::fresh(10, 1_700_000_000_000.0, 5319, "1");
        l.main_start_ticks = Some(6);
        l.engine = Some(with(Some(7)));
        l.earlier = vec![with(Some(8)), with(None)];
        let text = l.serialize();
        assert_eq!(RunLedger::parse(&text), Some(l.clone()));

        let id = boot_id().expect("a boot id");
        let mut without = l;
        without.main_start_ticks = None;
        without.engine = Some(engine());
        without.earlier = vec![engine(), engine()];
        for other in [text.replace(&id, "another"), text.replace("bootId", "x")] {
            assert_eq!(RunLedger::parse(&other), Some(without.clone()), "{other}");
        }
        assert!(!without.serialize().contains("bootId"));
    }

    #[test]
    fn earlier_engines_and_helpers_read_back_and_a_bad_entry_costs_only_itself() {
        let mut l = RunLedger::fresh(10, 1_700_000_000_000.0, 5319, "1");
        l.earlier = vec![engine()];
        let child = |pid, started_at| ChildRecord {
            pid,
            started_at,
            name: "omp".into(),
        };
        l.children = vec![child(7, Some(1_700_000_000_000.0)), child(8, None)];
        assert_eq!(RunLedger::parse(&l.serialize()), Some(l.clone()));
        let text = l.serialize().replace("\"pid\": 7", "\"pid\": \"7\"");
        let back = RunLedger::parse(&text).expect("still a ledger");
        assert_eq!(
            (back.earlier, back.children),
            (l.earlier, vec![child(8, None)])
        );
    }

    // "a ledger naming this very process is not a previous run"
    #[test]
    fn own_ledger_is_none() {
        let l = RunLedger::fresh(10, 1.0, 5319, "1");
        assert_eq!(
            assess_previous_run(Some(&l.serialize()), 10),
            PreviousRun::None
        );
    }

    // "the unclean-then-clean lifecycle reads back through the file"
    #[test]
    fn lifecycle_through_file() {
        let dir = crate::os::test_dir::TempDir::new();
        let p = run_ledger_path(&dir.0);
        let l = RunLedger::fresh(10, 1_700_000_000_000.0, 5319, "1.2.3");
        assert!(write_ledger(&p, &l));
        assert!(matches!(
            assess_previous_run(read_ledger_text(&p).as_deref(), 99),
            PreviousRun::Unclean(_)
        ));
        assert!(write_ledger(
            &p,
            &l.with_engine(Some(engine())).mark_clean()
        ));
        let PreviousRun::Clean(back) = assess_previous_run(read_ledger_text(&p).as_deref(), 99)
        else {
            panic!("clean")
        };
        assert_eq!(back.engine, Some(engine()));
        assert!(read_ledger_text(&p).expect("text").starts_with(
            "{\n  \"version\": 1,\n  \"mainPid\": 10,\n  \"mainStartedAt\": 1700000000000,"
        ));
    }

    // "an unwritable path reports failure instead of throwing"
    #[test]
    fn unwritable_path_reports_false() {
        let l = RunLedger::fresh(10, 1.0, 5319, "1");
        assert!(!write_ledger(
            Path::new("/nonexistent-dir-lucid/x/run-state.json"),
            &l
        ));
    }
}
