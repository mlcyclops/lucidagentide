// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Ports of desktop/leftover_reaper.test.ts plus characterization tests. The only processes any test
// signals are children that the test itself spawned.
#![expect(missing_docs, reason = "test file: lints not enforced on tests")]

use std::collections::HashMap;
use std::io;
use std::num::NonZeroU32;
use std::time::Duration;

use lucid_base::leftover_reaper::*;
use lucid_base::run_ledger::EngineRecord;

const T0: f64 = 1_790_000_000_000.0;
const ENGINE_EXE: &str =
    "C:\\Users\\u\\AppData\\Local\\Programs\\LucidAgentIDE\\resources\\repo\\bin\\lucid-engine.exe";
const BUN_EXE: &str = "C:\\Users\\u\\.bun\\bin\\bun.exe";
const SELF: u32 = 7000;

fn row(pid: u32, parent: u32, name: &str, exe: Option<&str>, started_at: Option<f64>) -> ProcRow {
    ProcRow {
        pid,
        ppid: parent,
        name: name.into(),
        exe: exe.map(Into::into),
        command: None,
        started_at,
        start_ticks: None,
        cpu_ms: None,
        io_bytes: None,
    }
}

fn win(pid: u32, parent: u32, name: &str, exe: &str, after: f64) -> ProcRow {
    row(pid, parent, name, Some(exe), Some(T0 + after))
}

fn prev() -> EngineRecord {
    EngineRecord {
        pid: 100,
        started_at: T0,
        exe: ENGINE_EXE.into(),
    }
}

fn plan(rows: &[ProcRow], prev: Option<&EngineRecord>) -> LeftoverPlan {
    plan_leftovers(rows, prev, SELF, "win32", None)
}

fn pids(plan: &LeftoverPlan) -> Vec<u32> {
    let mut p: Vec<u32> = plan.targets.iter().map(|t| t.row.pid).collect();
    p.sort_unstable();
    p
}

/// Proven or not: without the engine's job, Rust ends only the engine on Windows (see the module docs).
fn picked(plan: &LeftoverPlan) -> Vec<u32> {
    let mut p = [pids(plan), unproven(plan)].concat();
    p.sort_unstable();
    p
}

fn target(plan: &LeftoverPlan, pid: u32) -> &LeftoverTarget {
    plan.targets
        .iter()
        .chain(&plan.unproven)
        .find(|t| t.row.pid == pid)
        .expect("target")
}

fn live_tree() -> Vec<ProcRow> {
    vec![
        win(
            100,
            50,
            "lucid-engine.exe",
            &ENGINE_EXE.to_uppercase(),
            40.0,
        ),
        win(101, 100, "omp.exe", "C:\\x\\omp.exe", 900.0),
        win(102, 101, "bun.exe", BUN_EXE, 950.0),
        win(103, 102, "python.exe", "C:\\py\\python.exe", 5000.0),
        win(
            104,
            100,
            "whisper-server.exe",
            "C:\\w\\whisper-server.exe",
            1200.0,
        ),
    ]
}

fn bystanders() -> Vec<ProcRow> {
    vec![
        win(
            SELF,
            1,
            "LucidAgentIDE.exe",
            "C:\\app\\LucidAgentIDE.exe",
            60_000.0,
        ),
        win(SELF + 1, SELF, "lucid-engine.exe", ENGINE_EXE, 61_000.0),
        win(900, 1, "lucid-engine.exe", ENGINE_EXE, -3_600_000.0),
        win(901, 1, "bun.exe", BUN_EXE, 2000.0),
    ]
}

#[test]
fn ts_leftover_reaper_the_recorded_engine_and_its_whole_descendant_chain_are_selected_nothing_else()
{
    let p = plan(&[live_tree(), bystanders()].concat(), Some(&prev()));
    assert_eq!(p.engine_verdict, EngineVerdict::AliveOurs);
    assert_eq!(pids(&p), [100]);
    assert_eq!(picked(&p), [100, 101, 102, 103, 104]);
    assert_eq!(p.targets[0].row.pid, 100);
    assert_eq!(target(&p, 100).role, "engine");
    assert_eq!(target(&p, 102).role, "agent (omp)");
    assert_eq!(target(&p, 103).role, "scanner");
    assert_eq!(target(&p, 104).role, "speech (whisper)");
}

#[test]
fn ts_leftover_reaper_a_recycled_pid_running_a_different_image_is_not_ours_and_neither_are_its_children()
 {
    let chrome = "C:\\Program Files\\Google\\Chrome\\chrome.exe";
    let rows = [
        vec![
            win(100, 50, "chrome.exe", chrome, 30_000.0),
            win(150, 100, "chrome.exe", chrome, 31_000.0),
        ],
        bystanders(),
    ]
    .concat();
    let p = plan(&rows, Some(&prev()));
    assert_eq!(p.engine_verdict, EngineVerdict::PidReused);
    assert_eq!(p.targets, []);
}

#[test]
fn ts_leftover_reaper_a_recycled_pid_with_the_same_image_but_a_different_start_time_is_not_ours() {
    let rows = [
        vec![
            win(100, 50, "lucid-engine.exe", ENGINE_EXE, 5_001.0),
            win(151, 100, "bun.exe", BUN_EXE, 6_000.0),
        ],
        bystanders(),
    ]
    .concat();
    let p = plan(&rows, Some(&prev()));
    assert_eq!(
        (p.engine_verdict, p.targets),
        (EngineVerdict::PidReused, Vec::new())
    );
    let inside = [win(100, 50, "lucid-engine.exe", ENGINE_EXE, -4_000.0)];
    assert_eq!(
        plan(&inside, Some(&prev())).engine_verdict,
        EngineVerdict::AliveOurs
    );
}

#[test]
fn ts_leftover_reaper_a_stale_parent_process_id_older_than_the_engine_is_not_a_descendant() {
    let mut rows = live_tree();
    rows.push(win(
        160,
        100,
        "notepad.exe",
        "C:\\Windows\\notepad.exe",
        -10_000.0,
    ));
    rows.push(win(161, 160, "cmd.exe", "C:\\Windows\\cmd.exe", -9_000.0));
    let p = plan(&rows, Some(&prev()));
    assert_eq!(picked(&p), [100, 101, 102, 103, 104]);
}

#[test]
fn ts_leftover_reaper_the_current_main_and_its_descendants_are_never_selected_even_if_they_look_like_engine_children()
 {
    let rows = [
        win(
            SELF,
            100,
            "LucidAgentIDE.exe",
            "C:\\app\\LucidAgentIDE.exe",
            60_000.0,
        ),
        win(SELF + 1, SELF, "lucid-engine.exe", ENGINE_EXE, 61_000.0),
        win(101, 100, "omp.exe", "C:\\x\\omp.exe", 900.0),
    ];
    let p = plan(&rows, Some(&prev()));
    assert_eq!(p.engine_verdict, EngineVerdict::Gone);
    // Rust returns the orphans of a gone engine as unproven (see PORTING.md).
    assert_eq!(p.targets, []);
    assert_eq!(unproven(&p), [101]);
    let names_main = EngineRecord {
        pid: u64::from(SELF),
        started_at: T0,
        exe: BUN_EXE.into(),
    };
    let own = plan(&[win(SELF, 1, "bun.exe", BUN_EXE, 0.0)], Some(&names_main));
    assert_eq!((own.targets, own.unproven), (Vec::new(), Vec::new()));
}

#[test]
fn ts_leftover_reaper_orphaned_children_of_the_dead_engine_are_selected_with_their_descendants() {
    let rows = [
        vec![
            win(101, 100, "omp.exe", "C:\\x\\omp.exe", 900.0),
            win(102, 101, "bun.exe", BUN_EXE, 950.0),
            win(170, 100, "cmd.exe", "C:\\Windows\\cmd.exe", -1.0),
        ],
        bystanders(),
    ]
    .concat();
    let p = plan(&rows, Some(&prev()));
    assert_eq!(p.engine_verdict, EngineVerdict::Gone);
    // Rust returns the orphans of a gone engine as unproven (see PORTING.md).
    assert_eq!(p.targets, []);
    assert_eq!(unproven(&p), [101, 102]);
    assert!(p.unproven[0].why.contains("orphaned child"));
}

#[test]
fn ts_leftover_reaper_when_a_stranger_now_holds_the_engine_pid_only_orphans_created_before_the_stranger_are_ours()
 {
    let rows = [
        win(100, 50, "chrome.exe", "C:\\chrome.exe", 20_000.0),
        win(101, 100, "omp.exe", "C:\\x\\omp.exe", 900.0),
        win(180, 100, "chrome.exe", "C:\\chrome.exe", 21_000.0),
    ];
    let p = plan(&rows, Some(&prev()));
    // Rust returns them as unproven (see PORTING.md).
    assert_eq!(p.targets, []);
    assert_eq!(unproven(&p), [101]);
}

#[test]
fn ts_leftover_reaper_no_engine_record_means_no_claim_at_all() {
    let p = plan(&live_tree(), None);
    assert_eq!(
        (p.engine_verdict, p.targets),
        (EngineVerdict::NoRecord, Vec::new())
    );
}

#[test]
fn ts_leftover_reaper_posix_matches_the_recorded_command_on_a_token_boundary_and_compares_start_times_in_seconds()
 {
    let start = (T0 / 1000.0).floor() * 1000.0;
    let p = |pid, ppid, command: &str| ProcRow {
        command: Some(command.into()),
        ..row(pid, ppid, "", None, Some(start))
    };
    let rec = EngineRecord {
        pid: 100,
        started_at: T0 + 400.0,
        exe: "/opt/Lucid Agent/bin/lucid-engine".into(),
    };
    let linux = |rows: &[ProcRow]| plan_leftovers(rows, Some(&rec), SELF, "linux", None);
    let ours = linux(&[
        p(100, 1, "/opt/Lucid Agent/bin/lucid-engine"),
        p(101, 100, "/home/u/.bun/bin/bun omp acp"),
    ]);
    assert_eq!(pids(&ours), [100, 101]);
    let other = linux(&[p(100, 1, "/opt/Lucid Agent/bin/lucid-engine-old")]);
    assert_eq!(other.engine_verdict, EngineVerdict::PidReused);
}

#[test]
fn ts_leftover_reaper_win32_json_one_object_or_an_array_null_creation_time_survives_as_null() {
    let one = parse_process_list(
        "win32",
        &format!(
            r#"{{"p":100,"pp":50,"n":"lucid-engine.exe","x":"C:\\a\\lucid-engine.exe","c":{T0}}}"#
        ),
    );
    assert_eq!(
        one,
        [row(
            100,
            50,
            "lucid-engine.exe",
            Some("C:\\a\\lucid-engine.exe"),
            Some(T0)
        )]
    );
    let many = parse_process_list(
        "win32",
        &format!(
            r#"[{{"p":4,"pp":0,"n":"System","x":null,"c":null}},{{"p":9,"pp":4,"n":"x.exe","x":"","c":{T0}}}]"#
        ),
    );
    assert_eq!(
        many,
        [
            row(4, 0, "System", None, None),
            row(9, 4, "x.exe", None, Some(T0))
        ]
    );
    assert_eq!(parse_process_list("win32", "not json"), []);
}

#[test]
fn ts_leftover_reaper_posix_ps_lstart_becomes_epoch_ms_and_the_command_keeps_its_spaces() {
    let out = "  4242     1 Wed Sep  3 10:04:05 2026 /opt/Lucid Agent/bin/lucid-engine --x\n";
    let rows = parse_process_list("linux", out);
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].pid, rows[0].ppid), (4242, 1));
    assert_eq!(
        rows[0].command.as_deref(),
        Some("/opt/Lucid Agent/bin/lucid-engine --x")
    );
    // The query sets TZ=UTC0, so this is 2026-09-03T10:04:05Z.
    assert_eq!(rows[0].started_at, Some(1_788_429_845_000.0));
}

#[test]
fn ts_leftover_reaper_a_single_pid_probe_refuses_a_non_integer_pid_it_is_interpolated_into_the_query()
 {
    // A non-integer pid cannot be expressed: the parameter is `NonZeroU32`, and 0 is not one.
    assert_eq!(NonZeroU32::new(0), None);
    let spec = process_list_spec("win32", NonZeroU32::new(42), &HashMap::new());
    assert!(
        spec.args
            .last()
            .expect("script")
            .contains("-Filter 'ProcessId=42'")
    );
}

// ---- characterization ----

/// Far off: the time limit has its own test.
const END: Duration = Duration::from_secs(3600);

/// A table on a fake clock that records every signal.
struct Fake {
    rows: Vec<ProcRow>,
    /// The table from the first signal on.
    after_signal: Option<Vec<ProcRow>>,
    /// Pids that SIGTERM ends; SIGKILL ends any.
    dies: Vec<u32>,
    list_fails: bool,
    /// A listing takes all the time it is given.
    hangs: bool,
    /// The answer to the next listing after the first signal, instead of the table.
    once: Option<Vec<ProcRow>>,
    signals: Vec<(u32, Signal)>,
    clock: Duration,
}

impl ProcessOps for Fake {
    fn list(&mut self, _pid: Option<NonZeroU32>, limit: Duration) -> io::Result<Vec<ProcRow>> {
        if self.hangs {
            self.clock += limit;
            return Err(io::ErrorKind::TimedOut.into());
        }
        if let Some(rows) = self.once.take() {
            return Ok(rows);
        }
        if self.list_fails {
            return Err(io::Error::other("ps failed"));
        }
        Ok(self.rows.clone())
    }
    fn signal(&mut self, row: &ProcRow, signal: Signal) {
        let pid = row.pid;
        self.signals.push((pid, signal));
        if let Some(rows) = self.after_signal.take() {
            self.rows = rows;
        }
        if signal == Signal::Kill || self.dies.contains(&pid) {
            self.rows.retain(|r| r.pid != pid);
        }
    }
    fn pause(&mut self, d: Duration) {
        self.clock += d;
    }
    fn now(&mut self) -> Duration {
        self.clock
    }
}

fn fake(rows: Vec<ProcRow>) -> Fake {
    Fake {
        rows,
        after_signal: None,
        dies: Vec::new(),
        list_fails: false,
        hangs: false,
        once: None,
        signals: Vec::new(),
        clock: Duration::ZERO,
    }
}

fn unproven(plan: &LeftoverPlan) -> Vec<u32> {
    plan.unproven.iter().map(|t| t.row.pid).collect()
}

/// Windows keeps the parent pid of a program that has exited, so naming the engine's old pid and being
/// younger than the record proves nothing once the engine is gone.
#[test]
fn char_leftover_reaper_orphans_of_a_gone_engine_are_never_selected_for_stopping() {
    let explorer = "C:\\Windows\\explorer.exe";
    let rows = [
        win(2100, 100, "explorer.exe", explorer, 80_000_000.0),
        win(2200, 2100, "WINWORD.EXE", "C:\\WINWORD.EXE", 80_100_000.0),
        win(
            SELF,
            2100,
            "lucid-app.exe",
            "C:\\lucid-app.exe",
            80_200_000.0,
        ),
    ];
    let p = plan(&rows, Some(&prev()));
    assert_eq!(p.engine_verdict, EngineVerdict::Gone);
    assert_eq!(p.targets, []);
    assert_eq!(unproven(&p), [2100, 2200]);
}

#[test]
fn char_leftover_reaper_a_stranger_on_the_engine_pid_proves_no_older_orphan() {
    let rows = [
        win(2100, 100, "explorer.exe", "C:\\explorer.exe", 80_000_000.0),
        win(100, 900, "notepad.exe", "C:\\notepad.exe", 90_000_000.0),
    ];
    let p = plan(&rows, Some(&prev()));
    assert_eq!(p.engine_verdict, EngineVerdict::PidReused);
    assert_eq!(p.targets, []);
    assert_eq!(unproven(&p), [2100]);
}

#[test]
fn char_leftover_reaper_an_unknown_start_time_never_gets_sigkill_nor_counts_as_stopped() {
    let known = row(10, 1, "x", None, Some(T0));
    let unknown = row(10, 1, "x", None, None);
    for (target, now) in [(&unknown, &unknown), (&unknown, &known), (&known, &unknown)] {
        let mut t = fake(vec![now.clone()]);
        let fate = stop_processes(&mut t, std::slice::from_ref(target), "linux", None, END);
        assert_eq!(fate, [(10, StopFate::StopFailed)], "{target:?} {now:?}");
        assert_eq!(t.signals, [(10, Signal::Term)], "{target:?} {now:?}");
    }
    // Gone from the table is gone, whatever its start time was.
    let mut t = fake(vec![unknown.clone()]);
    t.dies = vec![10];
    let fate = stop_processes(&mut t, &[unknown], "linux", None, END);
    assert_eq!(fate, [(10, StopFate::Stopped)]);
}

#[test]
fn char_leftover_reaper_sigkill_waits_for_the_grace_period() {
    let targets = [10, 11].map(|pid| row(pid, 1, "x", None, Some(T0)));
    let mut t = fake(targets.to_vec());
    t.dies = vec![10];
    let fate = stop_processes(&mut t, &targets, "linux", None, END);
    assert_eq!(fate, [(10, StopFate::Stopped), (11, StopFate::Stopped)]);
    assert_eq!(
        t.signals,
        [(10, Signal::Term), (11, Signal::Term), (11, Signal::Kill)]
    );
    assert_eq!(t.clock, Duration::from_millis(3300));
}

#[test]
fn char_leftover_reaper_an_unobservable_stop_is_never_reported_as_stopped() {
    let targets = [row(10, 1, "x", None, Some(T0))];
    for platform in ["win32", "linux"] {
        let mut t = fake(Vec::new());
        t.list_fails = true;
        let fate = stop_processes(&mut t, &targets, platform, Some(Duration::ZERO), END);
        assert_eq!(fate, [(10, StopFate::StopFailed)], "{platform}");
        assert!(
            t.signals.len() == 1 && (platform == "win32" || t.signals == [(10, Signal::Term)]),
            "SIGKILL without a listing that shows the target"
        );
    }
}

#[test]
fn char_leftover_reaper_a_pid_recycled_during_the_wait_is_not_still_ours_and_gets_no_sigkill() {
    let targets = [row(10, 1, "x", None, Some(T0))];
    let mut t = fake(targets.to_vec());
    t.after_signal = Some(vec![row(10, 1, "stranger", None, Some(T0 + 1000.0))]);
    let fate = stop_processes(&mut t, &targets, "linux", Some(Duration::ZERO), END);
    assert_eq!(fate, [(10, StopFate::Stopped)]);
    assert_eq!(t.signals, [(10, Signal::Term)]);
}

#[test]
fn char_leftover_reaper_a_full_listing_that_cannot_be_read_is_an_error_not_an_empty_table() {
    for (platform, stdout) in [("win32", ""), ("win32", "not json"), ("linux", "junk\n")] {
        assert!(
            read_process_list(platform, None, SELF, Some(0), stdout).is_err(),
            "{platform} {stdout:?}"
        );
    }
    let one = NonZeroU32::new(5);
    assert_eq!(
        read_process_list("linux", one, SELF, Some(1), "").expect("gone pid"),
        []
    );
    assert_eq!(
        read_process_list("win32", one, SELF, Some(0), "").expect("gone pid"),
        []
    );
    assert!(read_process_list("linux", None, SELF, Some(1), "").is_err());
    assert!(read_process_list("win32", one, SELF, Some(1), "").is_err());
    assert!(read_process_list("linux", one, SELF, None, "").is_err());
}

#[test]
fn char_leftover_reaper_a_lone_surrogate_does_not_empty_the_windows_table() {
    let rows = parse_process_list(
        "win32",
        r#"{"p":9,"pp":4,"n":"a\ud800.exe","x":null,"c":1}"#,
    );
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].name, "a\u{FFFD}.exe");
}

#[test]
fn char_leftover_reaper_debug_never_prints_a_command_line() {
    let r = ProcRow {
        command: Some("lucid --token hunter2".into()),
        ..row(10, 1, "lucid", None, None)
    };
    assert!(!format!("{r:?}").contains("hunter2"));
}

#[test]
fn char_leftover_reaper_a_listing_with_a_gap_is_an_error() {
    let own = format!("{SELF} 1 Wed Sep  3 10:04:05 2026 lucid-app\n");
    let other = "4242 1 Wed Sep  3 10:04:05 2026 /opt/bun x\n";
    let read = |text: &str| read_process_list("linux", None, SELF, Some(0), text);
    assert_eq!(read(&format!("{own}{other}")).expect("complete").len(), 2);
    assert!(read(other).is_err(), "this process is missing");
    assert!(read(&format!("{own}4242 1 Wed Sep")).is_err(), "cut short");
    // A process with an empty command line is there all the same.
    let blank = read(&format!("{own}4243 1 Wed Sep  3 10:04:05 2026 \n")).expect("complete");
    assert_eq!(blank.last().map(|r| r.pid), Some(4243));
    let win = |text: &str| read_process_list("win32", None, SELF, Some(0), text);
    let own = format!(r#"{{"p":{SELF},"pp":1,"n":"a","c":5}}"#);
    assert_eq!(win(&format!("[{own}]")).expect("complete").len(), 1);
    assert!(win(&format!(r#"[{own},{{"p":null,"pp":1}}]"#)).is_err());
    assert!(win(r#"[{"p":9,"pp":1,"n":"a","c":5}]"#).is_err());
}

#[test]
fn char_leftover_reaper_missing_from_one_listing_is_not_stopped() {
    let targets = [row(10, 1, "x", None, Some(T0))];
    let mut t = fake(targets.to_vec());
    t.once = Some(vec![row(SELF, 1, "self", None, Some(T0))]);
    let fate = stop_processes(&mut t, &targets, "linux", Some(Duration::ZERO), END);
    assert_eq!(fate, [(10, StopFate::StopFailed)]);
}

#[test]
fn char_leftover_reaper_setting_the_clock_is_not_a_stop() {
    let targets = [row(10, 1, "x", None, Some(T0))];
    let mut t = fake(vec![row(10, 1, "x", None, Some(T0 + 1000.0))]);
    let fate = stop_processes(&mut t, &targets, "linux", None, END);
    assert_eq!(fate, [(10, StopFate::StopFailed)]);
    assert_eq!(t.signals, [(10, Signal::Term)], "it cannot be told apart");
    // Clock ticks since boot can tell.
    let ticks = |started_at, start_ticks| ProcRow {
        start_ticks: Some(start_ticks),
        ..row(10, 1, "x", None, Some(started_at))
    };
    assert_eq!(identity(&ticks(1.0, 7), &ticks(2.0, 7)), Identity::Same);
    assert_eq!(identity(&ticks(1.0, 7), &ticks(1.0, 8)), Identity::Other);
}

#[test]
fn char_leftover_reaper_an_engine_with_another_start_time_is_reported() {
    let rows = [win(100, 50, "lucid-engine.exe", ENGINE_EXE, 3_600_000.0)];
    let p = plan(&rows, Some(&prev()));
    assert_eq!(p.engine_verdict, EngineVerdict::PidReused);
    assert_eq!((pids(&p), unproven(&p)), (vec![], vec![100]));
}

#[test]
fn char_leftover_reaper_a_listing_that_never_answers_ends_with_the_time_given() {
    let targets = [row(10, 1, "x", None, Some(T0))];
    let mut t = fake(targets.to_vec());
    t.hangs = true;
    let end = Duration::from_secs(7);
    let fate = stop_processes(&mut t, &targets, "linux", None, end);
    assert_eq!(fate, [(10, StopFate::StopFailed)]);
    assert!(t.clock <= end, "{:?}", t.clock);
    let late = list_until(&mut t, None, Duration::ZERO).expect_err("no time");
    assert_eq!(late.kind(), io::ErrorKind::TimedOut);
}

#[test]
fn char_leftover_reaper_recorded_helpers_match_by_pid_and_name() {
    let child = |pid, name: &str| ChildRecord {
        pid,
        started_at: None,
        name: name.into(),
    };
    let rows = [
        row(10, 1, "omp", None, Some(T0)),
        row(11, 1, "vim", None, Some(T0)),
        row(12, 1, "lucid-holder", None, Some(T0)),
        row(13, 12, "omp", None, Some(T0)),
        row(SELF, 1, "lucid-app", None, Some(T0)),
        row(SELF + 1, SELF, "omp", None, Some(T0)),
    ];
    let recorded = [
        child(10, "omp"),
        child(11, "bun"),
        child(12, "lucid-holder"),
        child(13, "omp"),
        child(SELF + 1, "omp"),
        child(99, "omp"),
    ];
    let alive = recorded_alive(&rows, &recorded, SELF);
    // Not the stranger, not a held lane, not our own.
    assert_eq!(alive.iter().map(|t| t.row.pid).collect::<Vec<_>>(), [10]);
}

/// Real processes, all of them children of this test.
#[cfg(unix)]
#[expect(
    clippy::missing_assert_message,
    reason = "test helpers: the values name the failure"
)]
mod real {
    use super::*;
    use std::process::{Command, Stdio};
    use std::sync::mpsc;
    use std::time::{Instant, SystemTime, UNIX_EPOCH};

    /// A child of this test, reaped by a waiter thread so it does not linger as a zombie.
    struct Sleeper {
        pid: u32,
        exited: mpsc::Receiver<std::process::ExitStatus>,
    }

    fn sleeper(script: &str) -> Sleeper {
        let mut child = Command::new("sh")
            .args(["-c", script])
            .stdin(Stdio::null())
            .spawn()
            .expect("spawn sh");
        let pid = child.id();
        let (tx, exited) = mpsc::channel();
        std::thread::spawn(move || tx.send(child.wait().expect("wait")));
        Sleeper { pid, exited }
    }

    /// The row once the child has exec'd into `sleep`.
    fn sleeping_row(ops: &mut SystemProcesses, pid: u32) -> ProcRow {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let rows = ops.list(NonZeroU32::new(pid), QUERY_LIMIT).expect("ps");
            if let Some(r) = rows.into_iter().find(|r| {
                r.command
                    .as_deref()
                    .is_some_and(|c| c.starts_with("sleep "))
            }) {
                return r;
            }
            assert!(Instant::now() < deadline, "child {pid} never ran sleep");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn planned(ops: &mut SystemProcesses, row: &ProcRow, started_at: f64) -> LeftoverPlan {
        let rec = EngineRecord {
            pid: u64::from(row.pid),
            started_at,
            exe: "sleep".into(),
        };
        let rows = ops.list(None, QUERY_LIMIT).expect("ps");
        // A self pid that owns nothing here: the children under test are this process's own.
        plan_leftovers(&rows, Some(&rec), u32::MAX, "linux", None)
    }

    fn stop(script: &str) -> std::process::ExitStatus {
        let mut ops = SystemProcesses::new("linux");
        let child = sleeper(script);
        let row = sleeping_row(&mut ops, child.pid);
        let started = row.started_at.expect("lstart parses");
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_secs_f64()
            * 1000.0;
        assert!(
            (now - started).abs() < 30_000.0,
            "start {started} is not near {now}"
        );

        // A start time outside the tolerance is someone else: nothing is selected.
        let stranger = planned(&mut ops, &row, started - 60_000.0);
        assert_eq!(stranger.engine_verdict, EngineVerdict::PidReused);
        assert_eq!(stranger.targets, []);

        let p = planned(&mut ops, &row, started);
        assert_eq!(p.engine_verdict, EngineVerdict::AliveOurs);
        assert_eq!(pids(&p), [child.pid], "only the child this test started");
        let targets: Vec<ProcRow> = p.targets.into_iter().map(|t| t.row).collect();
        let fate = stop_processes(
            &mut ops,
            &targets,
            "linux",
            Some(Duration::from_millis(600)),
            END,
        );
        assert_eq!(fate, [(child.pid, StopFate::Stopped)]);
        child
            .exited
            .recv_timeout(Duration::from_secs(5))
            .expect("child exited")
    }

    #[test]
    fn char_leftover_reaper_stops_a_real_child_with_sigterm() {
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(stop("exec sleep 30").signal(), Some(15));
    }

    /// The pid now belongs to a process with another start: nobody is signalled.
    #[test]
    fn char_leftover_reaper_checks_who_a_pid_is_before_every_signal() {
        let mut ops = SystemProcesses::new("linux");
        let child = sleeper("exec sleep 30");
        let row = sleeping_row(&mut ops, child.pid);
        let mut other = row.clone();
        other.start_ticks = row.start_ticks.map(|t| t + 1);
        other.started_at = row.started_at.map(|s| s - 2000.0);
        ops.signal(&other, Signal::Kill);
        let wait = child.exited.recv_timeout(Duration::from_millis(300));
        assert!(wait.is_err(), "a stranger was ended");
        ops.signal(&row, Signal::Kill);
        child
            .exited
            .recv_timeout(Duration::from_secs(5))
            .expect("the right process ended");
    }

    #[test]
    fn char_leftover_reaper_sigkills_a_real_child_that_ignores_sigterm() {
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(stop("trap '' TERM; exec sleep 30").signal(), Some(9));
    }
}
