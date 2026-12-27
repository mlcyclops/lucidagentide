// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Ports of desktop/leftover_reaper.test.ts, leftover_listing.test.ts and leftover_stop.test.ts (PR #1138 at
// 48d957b0a, ADR-0848) plus characterization tests. The only processes any test signals are children that
// the test itself spawned.
#![expect(missing_docs, reason = "test file: lints not enforced on tests")]

use std::collections::{HashMap, VecDeque};
use std::io;
use std::num::NonZeroU32;
use std::time::Duration;

use lucid_base::leftover_reaper::*;
use lucid_base::run_ledger::EngineRecord;

const T0: f64 = 1_790_000_000_000.0;
const HOUR: f64 = 3_600_000.0;
/// The listing of every table that does not say otherwise.
const LISTED: f64 = T0 + 48.0 * HOUR;
const ENGINE_EXE: &str =
    "C:\\Users\\u\\AppData\\Local\\Programs\\LucidAgentIDE\\resources\\repo\\bin\\lucid-engine.exe";
const BUN_EXE: &str = "C:\\Users\\u\\.bun\\bin\\bun.exe";
const NOTEPAD: &str = "C:\\Windows\\notepad.exe";
const POSIX_EXE: &str = "/opt/Lucid Agent/bin/lucid-engine";
const SELF: u32 = 7000;

fn row(pid: u32, parent: u32, name: &str, exe: Option<&str>, started_at: Option<f64>) -> ProcRow {
    ProcRow {
        pid,
        ppid: parent,
        name: name.into(),
        exe: exe.map(Into::into),
        command: None,
        argv0: None,
        started_at,
        start_ticks: None,
        holder: false,
        cpu_ms: None,
        io_bytes: None,
    }
}

fn win(pid: u32, parent: u32, name: &str, exe: &str, after: f64) -> ProcRow {
    row(pid, parent, name, Some(exe), Some(T0 + after))
}

fn posix(pid: u32, parent: u32, command: &str, after: f64) -> ProcRow {
    let first = command.split(' ').next().unwrap_or_default();
    let name = first.rsplit('/').next().unwrap_or_default();
    ProcRow {
        command: Some(command.into()),
        ..row(pid, parent, name, None, Some(T0 + after))
    }
}

fn record(exe: &str) -> EngineRecord {
    EngineRecord {
        pid: 100,
        started_at: T0,
        start_ticks: None,
        exe: exe.into(),
    }
}

fn prev() -> EngineRecord {
    record(ENGINE_EXE)
}

fn plan_on(platform: &str, rows: &[ProcRow]) -> LeftoverPlan {
    let prev = record(if platform == "win32" {
        ENGINE_EXE
    } else {
        POSIX_EXE
    });
    plan_leftovers(rows, Some(&prev), SELF, platform, None, LISTED)
}

fn plan(rows: &[ProcRow], prev: Option<&EngineRecord>) -> LeftoverPlan {
    plan_leftovers(rows, prev, SELF, "win32", None, LISTED)
}

fn sorted(targets: &[LeftoverTarget]) -> Vec<u32> {
    let mut p: Vec<u32> = targets.iter().map(|t| t.row.pid).collect();
    p.sort_unstable();
    p
}

fn pids(plan: &LeftoverPlan) -> Vec<u32> {
    sorted(&plan.targets)
}

fn unproven(plan: &LeftoverPlan) -> Vec<u32> {
    sorted(&plan.unproven)
}

fn target(plan: &LeftoverPlan, pid: u32) -> &LeftoverTarget {
    let mut all = plan.targets.iter().chain(&plan.unproven);
    all.find(|t| t.row.pid == pid).expect("target")
}

fn live_tree() -> Vec<ProcRow> {
    let whisper = "C:\\w\\whisper-server.exe";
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
        win(104, 100, "whisper-server.exe", whisper, 1200.0),
    ]
}

fn bystanders() -> Vec<ProcRow> {
    let app = "C:\\app\\LucidAgentIDE.exe";
    vec![
        win(SELF, 1, "LucidAgentIDE.exe", app, 60_000.0),
        win(SELF + 1, SELF, "lucid-engine.exe", ENGINE_EXE, 61_000.0),
        win(900, 1, "lucid-engine.exe", ENGINE_EXE, -HOUR),
        win(901, 1, "bun.exe", BUN_EXE, 2000.0),
    ]
}

// ---- desktop/leftover_reaper.test.ts ----

#[test]
fn ts_leftover_reaper_the_recorded_engine_and_its_whole_descendant_chain_are_selected_nothing_else()
{
    let p = plan(&[live_tree(), bystanders()].concat(), Some(&prev()));
    assert_eq!(p.engine_verdict, EngineVerdict::AliveOurs);
    assert_eq!(pids(&p), [100, 101, 102, 103, 104]);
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
    let mut rows = bystanders();
    rows.push(win(100, 50, "chrome.exe", chrome, 30_000.0));
    rows.push(win(150, 100, "chrome.exe", chrome, 31_000.0));
    let p = plan(&rows, Some(&prev()));
    assert_eq!(p.engine_verdict, EngineVerdict::PidReused);
    assert_eq!((pids(&p), unproven(&p)), (vec![], vec![]));
}

#[test]
fn ts_leftover_reaper_a_recycled_pid_with_the_same_image_but_a_different_start_time_is_not_ours() {
    let mut rows = bystanders();
    rows.push(win(100, 50, "lucid-engine.exe", ENGINE_EXE, 5_001.0));
    rows.push(win(151, 100, "bun.exe", BUN_EXE, 6_000.0));
    let p = plan(&rows, Some(&prev()));
    assert_eq!(p.engine_verdict, EngineVerdict::PidReused);
    assert_eq!((pids(&p), unproven(&p)), (vec![], vec![]));
    let inside = [win(100, 50, "lucid-engine.exe", ENGINE_EXE, -4_000.0)];
    let p = plan(&inside, Some(&prev()));
    assert_eq!(p.engine_verdict, EngineVerdict::AliveOurs);
}

#[test]
fn ts_leftover_reaper_a_stale_parent_process_id_older_than_the_engine_is_not_a_descendant() {
    let mut rows = live_tree();
    rows.push(win(160, 100, "notepad.exe", NOTEPAD, -10_000.0));
    rows.push(win(161, 160, "cmd.exe", "C:\\Windows\\cmd.exe", -9_000.0));
    let p = plan(&rows, Some(&prev()));
    assert_eq!(pids(&p), [100, 101, 102, 103, 104]);
}

#[test]
fn ts_leftover_reaper_the_current_main_and_its_descendants_are_never_selected_even_if_they_look_like_engine_children()
 {
    let app = "C:\\app\\LucidAgentIDE.exe";
    let mut rows = vec![
        win(SELF, 100, "LucidAgentIDE.exe", app, 60_000.0),
        win(SELF + 1, SELF, "lucid-engine.exe", ENGINE_EXE, 61_000.0),
        win(101, 100, "omp.exe", "C:\\x\\omp.exe", 900.0),
    ];
    let gone = plan(&rows, Some(&prev()));
    assert_eq!(gone.engine_verdict, EngineVerdict::Gone);
    assert_eq!((pids(&gone), unproven(&gone)), (vec![], vec![101]));
    rows.push(win(100, 50, "lucid-engine.exe", ENGINE_EXE, 40.0));
    let live = plan(&rows, Some(&prev()));
    assert_eq!(live.engine_verdict, EngineVerdict::AliveOurs);
    assert_eq!((pids(&live), unproven(&live)), (vec![100, 101], vec![]));
    let names_main = EngineRecord {
        pid: u64::from(SELF),
        ..record(BUN_EXE)
    };
    let own = plan(&[win(SELF, 1, "bun.exe", BUN_EXE, 0.0)], Some(&names_main));
    assert_eq!((own.targets, own.unproven), (Vec::new(), Vec::new()));
}

#[test]
fn ts_leftover_reaper_children_of_a_gone_engine_are_reported_as_unproven_and_not_selected() {
    let mut rows = bystanders();
    rows.extend([
        win(101, 100, "omp.exe", "C:\\x\\omp.exe", 900.0),
        win(102, 101, "bun.exe", BUN_EXE, 950.0),
        win(170, 100, "cmd.exe", "C:\\Windows\\cmd.exe", -1.0),
    ]);
    let p = plan(&rows, Some(&prev()));
    assert_eq!(p.engine_verdict, EngineVerdict::Gone);
    assert_eq!((pids(&p), unproven(&p)), (vec![], vec![101]));
    let left = target(&p, 101);
    assert_eq!(left.row.name, "omp.exe");
    assert_eq!(left.row.started_at, Some(T0 + 900.0));
}

#[test]
fn ts_leftover_reaper_when_another_program_holds_the_engine_pid_nothing_is_selected() {
    let rows = [
        win(100, 50, "chrome.exe", "C:\\chrome.exe", 20_000.0),
        win(101, 100, "omp.exe", "C:\\x\\omp.exe", 900.0),
        win(180, 100, "chrome.exe", "C:\\chrome.exe", 21_000.0),
    ];
    let p = plan(&rows, Some(&prev()));
    assert_eq!(p.engine_verdict, EngineVerdict::PidReused);
    assert_eq!((pids(&p), unproven(&p)), (vec![], vec![101]));
}

#[test]
fn ts_leftover_reaper_no_engine_record_means_no_claim_at_all() {
    let p = plan(&live_tree(), None);
    assert_eq!(p.engine_verdict, EngineVerdict::NoRecord);
    assert_eq!((p.targets, p.unproven), (Vec::new(), Vec::new()));
}

#[test]
fn ts_leftover_reaper_posix_matches_the_recorded_command_on_a_token_boundary_and_compares_start_times_in_seconds()
 {
    let rec = EngineRecord {
        started_at: T0 + 400.0,
        ..record(POSIX_EXE)
    };
    let linux = |rows: &[ProcRow]| plan_leftovers(rows, Some(&rec), SELF, "linux", None, LISTED);
    let ours = linux(&[
        posix(100, 1, POSIX_EXE, 0.0),
        posix(101, 100, "/home/u/.bun/bin/bun omp acp", 0.0),
    ]);
    assert_eq!(pids(&ours), [100, 101]);
    let other = linux(&[posix(100, 1, &format!("{POSIX_EXE}-old"), 0.0)]);
    assert_eq!(other.engine_verdict, EngineVerdict::PidReused);
}

/// The printed command has `?` or `M-` for what is not ASCII; the first argument has it as it was given.
#[test]
fn char_leftover_reaper_the_first_argument_names_an_engine_whose_path_is_not_ascii() {
    let exe = "/home/jos\u{e9}/lucid agent/lucid-engine";
    let engine = |argv0: &str| ProcRow {
        argv0: Some(argv0.into()),
        ..posix(100, 1, "/home/jos??/lucid agent/lucid-engine --port 1", 0.0)
    };
    let plan = |argv0, platform| {
        let rows = [engine(argv0)];
        plan_leftovers(&rows, Some(&record(exe)), SELF, platform, None, LISTED)
    };
    for platform in ["linux", "darwin"] {
        assert_eq!(pids(&plan(exe, platform)), [100], "{platform}");
        let other = plan("/home/jos\u{e8}/lucid agent/lucid-engine", platform);
        assert_eq!(other.engine_verdict, EngineVerdict::PidReused);
    }
    // The arguments can hold tokens, and a program may write all of them into the first one.
    assert!(!format!("{:?}", engine(exe)).contains("agent"));
}

/// Clock ticks since boot decide where the record and the listing have them; else the start times do.
#[test]
fn char_leftover_reaper_a_moved_clock_does_not_hide_the_recorded_engine() {
    let verdict = |then, now, after| {
        let rec = EngineRecord {
            start_ticks: then,
            ..record(POSIX_EXE)
        };
        let engine = ProcRow {
            start_ticks: now,
            ..posix(100, 1, POSIX_EXE, after)
        };
        plan_leftovers(&[engine], Some(&rec), SELF, "linux", None, LISTED).engine_verdict
    };
    let (ours, other) = (EngineVerdict::AliveOurs, EngineVerdict::PidReused);
    assert_eq!(verdict(Some(7), Some(7), 60_000.0), ours);
    assert_eq!(verdict(Some(7), Some(8), 0.0), other);
    for (then, now) in [(None, Some(7)), (Some(7), None), (None, None)] {
        assert_eq!(verdict(then, now, 0.0), ours);
        assert_eq!(verdict(then, now, 60_000.0), other);
    }
}

const PLATFORMS: [&str; 2] = ["win32", "linux"];
const DAY: f64 = 24.0 * HOUR;

/// The TypeScript's fixed process tables, one per engine state.
fn table(platform: &str, state: &str) -> Vec<ProcRow> {
    let omp = |pid, ppid| win(pid, ppid, "omp.exe", "C:\\x\\omp.exe", 900.0);
    let bun = |pid, ppid| posix(pid, ppid, "/home/u/.bun/bin/bun omp acp", 1000.0);
    let svchost = |pid, ppid, after| {
        let exe = "C:\\Windows\\System32\\svchost.exe";
        win(pid, ppid, "svchost.exe", exe, DAY + after)
    };
    let system = row(4, 0, "System", None, Some(T0 + DAY));
    let init = posix(1, 0, "/sbin/init", DAY);
    let mut rows = match (platform, state) {
        ("win32", "alive") => live_tree(),
        ("win32", "gone") => vec![omp(101, 100), win(102, 101, "bun.exe", BUN_EXE, 950.0)],
        ("win32", "held") => vec![
            win(100, 50, "notepad.exe", NOTEPAD, 20_000.0),
            omp(101, 100),
        ],
        ("win32", "reused-gone") => vec![
            omp(101, 100),
            win(105, 100, "notepad.exe", NOTEPAD, 30_000.0),
        ],
        ("win32", "restart") => vec![system, svchost(100, 4, 1000.0), svchost(101, 100, 2000.0)],
        ("win32", "restart-gone") => {
            vec![system, win(101, 100, "notepad.exe", NOTEPAD, DAY + 2000.0)]
        }
        (_, "alive") => vec![
            posix(100, 1, POSIX_EXE, 0.0),
            bun(101, 100),
            posix(102, 101, "/usr/bin/python3 scan.py", 5000.0),
        ],
        (_, "gone") => vec![
            bun(101, 1),
            bun(103, 100),
            posix(104, 103, "/usr/bin/python3 scan.py", 5000.0),
        ],
        (_, "held") => vec![
            posix(100, 1, "/usr/bin/vim notes.txt", 20_000.0),
            bun(103, 100),
        ],
        (_, "reused-gone") => vec![
            bun(103, 100),
            posix(105, 100, "/bin/sh -c sleep 60", 30_000.0),
        ],
        (_, "restart") => vec![
            init,
            posix(100, 1, "/usr/sbin/sshd -D", DAY + 1000.0),
            posix(103, 100, "/usr/sbin/sshd -D", DAY + 2000.0),
        ],
        (_, "restart-gone") => vec![init, posix(103, 100, "/bin/sh -c sleep 60", DAY + 2000.0)],
        _ => panic!("no table {state}"),
    };
    if platform == "win32" && !state.starts_with("restart") {
        rows.extend(bystanders());
    }
    rows
}

/// The child that names pid 100 in every table.
fn child(platform: &str) -> u32 {
    if platform == "win32" { 101 } else { 103 }
}

#[test]
fn ts_leftover_reaper_engine_alive_as_ours_it_and_its_strict_descendants_are_selected_nothing_is_unproven()
 {
    for p in PLATFORMS {
        let r = plan_on(p, &table(p, "alive"));
        assert_eq!(r.engine_verdict, EngineVerdict::AliveOurs, "{p}");
        let want: &[u32] = if p == "win32" {
            &[100, 101, 102, 103, 104]
        } else {
            &[100, 101, 102]
        };
        assert_eq!((pids(&r).as_slice(), unproven(&r)), (want, vec![]), "{p}");
    }
}

#[test]
fn ts_leftover_reaper_engine_gone_its_children_are_reported_as_unproven_with_name_pid_and_start_time_none_selected()
 {
    for p in PLATFORMS {
        let r = plan_on(p, &table(p, "gone"));
        assert_eq!(r.engine_verdict, EngineVerdict::Gone, "{p}");
        assert_eq!((pids(&r), unproven(&r)), (vec![], vec![child(p)]), "{p}");
        let left = &target(&r, child(p)).row;
        let want = if p == "win32" {
            ("omp.exe", Some(T0 + 900.0))
        } else {
            ("bun", Some(T0 + 1000.0))
        };
        assert_eq!((left.name.as_str(), left.started_at), want, "{p}");
    }
}

#[test]
fn ts_leftover_reaper_engine_pid_held_by_another_program_nothing_selected_the_old_engine_s_child_is_unproven()
 {
    for p in PLATFORMS {
        let r = plan_on(p, &table(p, "held"));
        assert_eq!(r.engine_verdict, EngineVerdict::PidReused, "{p}");
        assert_eq!((pids(&r), unproven(&r)), (vec![], vec![child(p)]), "{p}");
    }
}

#[test]
fn ts_leftover_reaper_engine_pid_reused_by_a_program_that_has_also_gone_nothing_selected() {
    for p in PLATFORMS {
        let r = plan_on(p, &table(p, "reused-gone"));
        assert_eq!(r.engine_verdict, EngineVerdict::Gone, "{p}");
        assert!(pids(&r).is_empty(), "{p}");
        assert!(unproven(&r).contains(&child(p)), "{p}: {r:?}");
    }
}

#[test]
fn ts_leftover_reaper_a_restart_of_the_machine_in_between_nothing_selected() {
    for p in PLATFORMS {
        let held = plan_on(p, &table(p, "restart"));
        assert_eq!(held.engine_verdict, EngineVerdict::PidReused, "{p}");
        assert!(pids(&held).is_empty(), "{p}");
        let gone = plan_on(p, &table(p, "restart-gone"));
        assert_eq!(gone.engine_verdict, EngineVerdict::Gone, "{p}");
        assert!(pids(&gone).is_empty(), "{p}");
        assert!(unproven(&gone).contains(&child(p)), "{p}: {gone:?}");
    }
}

#[test]
fn ts_leftover_reaper_an_unknown_start_time_never_matches_the_engine_and_is_never_selected() {
    for p in PLATFORMS {
        let mut rows = table(p, "alive");
        rows[0].started_at = None;
        let r = plan_on(p, &rows);
        assert_ne!(r.engine_verdict, EngineVerdict::AliveOurs, "{p}");
        assert!(pids(&r).is_empty(), "{p}");
        // The original reports the children in both cases.
        assert!(unproven(&r).contains(&101), "{p}: {r:?}");
        let mut rows = table(p, "gone");
        for r in &mut rows {
            r.started_at = None;
        }
        let r = plan_on(p, &rows);
        assert_eq!((pids(&r), unproven(&r)), (vec![], vec![child(p)]), "{p}");
    }
}

#[test]
fn ts_leftover_reaper_win32_json_one_object_or_an_array_null_creation_time_survives_as_null() {
    let exe = "C:\\a\\lucid-engine.exe";
    let json = serde_json::json!({"p": 100, "pp": 50, "n": "lucid-engine.exe", "x": exe, "c": T0});
    let one = parse_process_list("win32", &json.to_string());
    assert_eq!(one, [win(100, 50, "lucid-engine.exe", exe, 0.0)]);
    let many = serde_json::json!([
        {"p": 4, "pp": 0, "n": "System", "x": null, "c": null},
        {"p": 9, "pp": 4, "n": "x.exe", "x": "", "c": T0},
    ]);
    let want = [
        row(4, 0, "System", None, None),
        row(9, 4, "x.exe", None, Some(T0)),
    ];
    assert_eq!(parse_process_list("win32", &many.to_string()), want);
    assert_eq!(parse_process_list("win32", "not json"), []);
}

#[test]
fn ts_leftover_reaper_posix_ps_lstart_becomes_epoch_ms_and_the_command_keeps_its_spaces() {
    let out = "  4242     1 Wed Sep  3 10:04:05 2026 /opt/Lucid Agent/bin/lucid-engine --x\n";
    let rows = parse_process_list("linux", out);
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].pid, rows[0].ppid), (4242, 1));
    let command = rows[0].command.as_deref();
    assert_eq!(command, Some("/opt/Lucid Agent/bin/lucid-engine --x"));
    // The query sets TZ=UTC0, so this is 2026-09-03T10:04:05Z.
    assert_eq!(rows[0].started_at, Some(1_788_429_845_000.0));
}

#[test]
fn ts_leftover_reaper_a_target_with_an_unknown_start_time_is_not_signalled() {
    let known = row(10, 1, "x", None, Some(T0));
    let unknown = row(10, 1, "x", None, None);
    for platform in PLATFORMS {
        for now in [&known, &unknown] {
            let mut t = fake(vec![now.clone()]);
            let fate = stop_processes(&mut t, std::slice::from_ref(&unknown), platform, None, END);
            assert_eq!(fate, [(10, StopFate::StopFailed)], "{platform} {now:?}");
            assert_eq!(t.signals, [], "{platform} {now:?}");
        }
    }
    let mut t = fake(vec![unknown]);
    let fate = stop_processes(&mut t, &[known], "linux", None, END);
    assert_eq!(fate, [(10, StopFate::StopFailed)]);
    assert_eq!(t.signals, []);
}

#[test]
fn ts_leftover_reaper_a_single_pid_probe_refuses_a_non_integer_pid_it_is_interpolated_into_the_query()
 {
    // A non-integer pid cannot be expressed: the parameter is `NonZeroU32`, and 0 is not one.
    assert_eq!(NonZeroU32::new(0), None);
    let spec = process_list_spec("win32", NonZeroU32::new(42), &HashMap::new());
    let script = spec.args.last().expect("script");
    assert!(script.contains("-Filter 'ProcessId=42'"), "{script}");
}

// ---- desktop/leftover_listing.test.ts ----

fn ps_line(pid: u32, parent: u32, command: &str) -> String {
    format!("{pid:>6} {parent:>5} Tue Dec  1 12:00:00 2026 {command}\n")
}

fn ps_table() -> String {
    [
        ps_line(1, 0, "/sbin/init"),
        ps_line(SELF, 1, "/usr/bin/bun main.ts"),
        ps_line(77, 1, "/usr/bin/vim notes.txt"),
    ]
    .concat()
}

/// The pids of a finished query, `one` for a query about one pid.
fn check(platform: &str, one: Option<NonZeroU32>, stdout: &str) -> io::Result<Vec<u32>> {
    read_process_list(platform, one, SELF, Some(0), stdout)
        .map(|rows| rows.iter().map(|r| r.pid).collect())
}

#[test]
fn ts_leftover_listing_posix_a_complete_listing_with_this_process_in_it_is_accepted() {
    let got = check("linux", None, &ps_table()).expect("complete");
    assert_eq!(got, [1, SELF, 77]);
}

#[test]
fn ts_leftover_listing_posix_incomplete_or_unreadable_listings_are_an_error() {
    let good = ps_table();
    for (why, text) in [
        (
            "a listing without this process",
            [ps_line(1, 0, "/sbin/init"), ps_line(77, 1, "/usr/bin/vim")].concat(),
        ),
        (
            "a line that is not understood",
            format!("{good}something else"),
        ),
        (
            "a listing cut inside its last line",
            format!("{good}    78     1 Tue Dec"),
        ),
        (
            "an unknown month in the start time",
            format!("{good}    79     1 Tue Foo  1 12:00:00 2026 /bin/sh"),
        ),
        ("an empty full listing", String::new()),
    ] {
        assert!(check("linux", None, &text).is_err(), "{why}");
    }
}

#[test]
fn ts_leftover_listing_posix_a_one_pid_listing_may_be_empty_and_does_not_need_this_process() {
    let one = NonZeroU32::new(77);
    assert_eq!(check("linux", one, "").expect("empty"), Vec::<u32>::new());
    let line = ps_line(77, 1, "/usr/bin/vim");
    assert_eq!(check("linux", one, &line).expect("one"), [77]);
}

#[test]
fn ts_leftover_listing_win32() {
    let item = |pid: u32, ppid: u32, name: &str| serde_json::json!({"p": pid, "pp": ppid, "n": name, "x": format!("C:\\x\\{name}"), "c": T0});
    let (system, own) = (item(4, 0, "System"), item(SELF, 4, "LucidAgentIDE.exe"));
    let complete = serde_json::json!([system, own]).to_string();
    let got = check("win32", None, &complete).expect("complete");
    assert_eq!(got, [4, SELF]);
    for (why, text) in [
        ("not JSON", "not json".to_owned()),
        ("cut JSON", format!("[{own}")),
        (
            "an item without a pid or parent pid",
            format!(r#"[{own},{{"n":"x.exe"}}]"#),
        ),
        ("a listing without this process", format!("[{system}]")),
        ("nothing", String::new()),
    ] {
        assert!(check("win32", None, &text).is_err(), "{why}");
    }
}

#[test]
fn ts_leftover_listing_win32_the_query_does_not_hide_errors() {
    let script = process_list_spec("win32", None, &HashMap::new())
        .args
        .join(" ");
    assert!(!script.contains("SilentlyContinue"), "{script}");
    assert!(script.contains("$ErrorActionPreference = 'Stop'"));
}

#[test]
fn ts_leftover_listing_a_descendant_that_started_after_the_listing_is_reported_with_its_subtree() {
    let listed = 60_000.0;
    let late = listed + 2.0 * HOUR;
    let rows = [
        win(100, 1, "lucid-engine.exe", ENGINE_EXE, 0.0),
        win(101, 100, "omp.exe", "C:\\x\\omp.exe", 1000.0),
        win(102, 100, "bun.exe", BUN_EXE, listed + 3000.0),
        win(103, 100, "explorer.exe", "C:\\x\\explorer.exe", late),
        win(104, 103, "WINWORD.EXE", "C:\\x\\WINWORD.EXE", late + 500.0),
    ];
    let p = plan_leftovers(&rows, Some(&prev()), SELF, "win32", None, T0 + listed);
    assert_eq!(p.engine_verdict, EngineVerdict::AliveOurs);
    assert_eq!(
        (pids(&p), unproven(&p)),
        (vec![100, 101, 102], vec![103, 104])
    );
}

#[test]
fn ts_leftover_listing_a_process_with_a_blank_command_keeps_its_row_with_an_empty_name() {
    let text = [ps_line(81, 1, "  "), ps_table()].concat();
    let rows = read_process_list("linux", None, SELF, Some(0), &text).expect("complete");
    let blank = rows.iter().find(|r| r.pid == 81).expect("kept");
    assert_eq!((blank.ppid, blank.name.as_str()), (1, ""));
}

#[test]
fn ts_leftover_listing_ps_start_times_are_read_as_utc_whatever_the_local_zone() {
    let rows = parse_process_list("linux", &ps_line(SELF, 1, "/usr/bin/bun"));
    assert_eq!(rows[0].started_at, Some(1_796_126_400_000.0));
    let env = process_list_spec("linux", None, &HashMap::new()).env;
    assert_eq!(env, [("LC_ALL", "C"), ("TZ", "UTC0")]);
}

// ---- desktop/leftover_stop.test.ts ----

/// The engine, its agent and the agent's helper; this process is the engine's parent.
fn running_tree() -> Vec<ProcRow> {
    vec![
        win(100, SELF, "lucid-engine.exe", ENGINE_EXE, 0.0),
        win(101, 100, "omp.exe", "C:\\x\\omp.exe", 1000.0),
        win(102, 101, "bun.exe", BUN_EXE, 1500.0),
    ]
}

fn current(rows: &[ProcRow], running: Option<u32>) -> (Vec<u32>, Vec<u32>, bool) {
    let listed = T0 + 60_000.0;
    let (p, walked) = current_engine_targets(rows, running, Some(&prev()), SELF, "win32", listed);
    (pids(&p), unproven(&p), walked)
}

#[test]
fn ts_leftover_stop_an_engine_still_running_after_the_listing_it_and_its_strict_descendants() {
    let got = current(&running_tree(), Some(100));
    assert_eq!(got, (vec![100, 101, 102], vec![], true));
}

#[test]
fn ts_leftover_stop_an_engine_that_exited_during_the_listing_a_program_now_holding_its_pid_is_not_selected()
 {
    let rows = [
        win(100, 50, "notepad.exe", NOTEPAD, 30_000.0),
        win(105, 100, "child.exe", "C:\\x\\child.exe", 31_000.0),
    ];
    assert_eq!(current(&rows, None), (vec![], vec![], false));
}

#[test]
fn ts_leftover_stop_an_engine_with_an_unknown_start_time_nothing_selected_and_nothing_verified() {
    let mut rows = running_tree();
    rows[0].started_at = None;
    assert_eq!(current(&rows, Some(100)), (vec![], vec![101, 102], false));
}

#[test]
fn ts_leftover_stop_a_descendant_that_started_after_the_listing_is_reported_with_its_subtree() {
    let mut rows = running_tree();
    let late = 3.0 * HOUR;
    rows.push(win(103, 100, "explorer.exe", "C:\\x\\e.exe", late));
    rows.push(win(104, 103, "WINWORD.EXE", "C:\\x\\w.exe", late + 10.0));
    let got = current(&rows, Some(100));
    assert_eq!(got, (vec![100, 101, 102], vec![103, 104], true));
}

// ---- characterization ----

/// Far off: the time limit has its own test.
const END: Duration = Duration::from_secs(3600);

/// A table on a fake clock that records every signal.
struct Fake {
    rows: Vec<ProcRow>,
    /// The answers to the first listings, instead of the table; `None` is a listing that failed.
    script: VecDeque<Option<Vec<ProcRow>>>,
    /// The table from the first signal on.
    after_signal: Option<Vec<ProcRow>>,
    /// Pids that SIGTERM ends; SIGKILL ends any.
    dies: Vec<u32>,
    /// How many listings are answered; the ones after that take all the time they are given.
    answers: u32,
    /// The answer to the first listing after the first signal, instead of the table.
    once: Option<Vec<ProcRow>>,
    signals: Vec<(u32, Signal)>,
    clock: Duration,
}

impl ProcessOps for Fake {
    fn list(&mut self, _pid: Option<NonZeroU32>, limit: Duration) -> io::Result<Vec<ProcRow>> {
        if self.answers == 0 {
            self.clock += limit;
            return Err(io::ErrorKind::TimedOut.into());
        }
        self.answers -= 1;
        if let Some(answer) = self.script.pop_front() {
            return answer.ok_or_else(|| io::ErrorKind::TimedOut.into());
        }
        if !self.signals.is_empty()
            && let Some(rows) = self.once.take()
        {
            return Ok(rows);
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
        script: VecDeque::new(),
        after_signal: None,
        dies: Vec::new(),
        answers: u32::MAX,
        once: None,
        signals: Vec::new(),
        clock: Duration::ZERO,
    }
}

#[test]
fn char_leftover_reaper_a_child_without_a_start_time_is_reported_with_its_subtree() {
    let mut rows = live_tree();
    rows[1].started_at = None;
    let p = plan(&rows, Some(&prev()));
    assert_eq!(
        (pids(&p), unproven(&p)),
        (vec![100, 104], vec![101, 102, 103])
    );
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

/// The listing never answers from the start, or from after the first signal on.
#[test]
fn char_leftover_reaper_an_unobservable_stop_is_never_reported_as_stopped() {
    let targets = [row(10, 1, "x", None, Some(T0))];
    let end = Duration::from_secs(7);
    for (platform, answers, signals) in [
        ("win32", 0, vec![(10, Signal::Kill)]),
        ("linux", 0, vec![]),
        ("linux", 1, vec![(10, Signal::Term)]),
    ] {
        let mut t = fake(targets.to_vec());
        t.answers = answers;
        let fate = stop_processes(&mut t, &targets, platform, None, end);
        assert_eq!(fate, [(10, StopFate::StopFailed)], "{platform}");
        assert_eq!(t.signals, signals, "{platform}");
        assert!(t.clock <= end, "{platform}: {:?}", t.clock);
    }
    let late = list_until(&mut fake(Vec::new()), None, Duration::ZERO).expect_err("no time");
    assert_eq!(late.kind(), io::ErrorKind::TimedOut);
}

#[test]
fn char_leftover_reaper_a_pid_recycled_during_the_wait_gets_no_sigkill_and_is_not_seen_to_stop() {
    let targets = [row(10, 1, "x", None, Some(T0))];
    let stranger = row(10, 1, "stranger", None, Some(T0 + 1000.0));
    // Gone from a later listing or not: nobody saw how the target itself ended.
    for once in [None, Some(vec![stranger.clone()])] {
        let mut t = fake(targets.to_vec());
        t.after_signal = Some(if once.is_some() {
            Vec::new()
        } else {
            vec![stranger.clone()]
        });
        t.once = once;
        let fate = stop_processes(&mut t, &targets, "linux", None, END);
        assert_eq!(fate, [(10, StopFate::StopFailed)]);
        assert_eq!(t.signals, [(10, Signal::Term)]);
    }
}

/// ADR-0848 point 9: no SIGKILL without a SIGTERM before it.
#[test]
fn char_leftover_reaper_a_target_that_got_no_sigterm_gets_no_sigkill() {
    let targets = [10, 11].map(|pid| row(pid, 1, "x", None, Some(T0)));
    let mut t = fake(targets.to_vec());
    // The first listing misses pid 10, the later ones show it again.
    t.script.push_back(Some(vec![targets[1].clone()]));
    let fate = stop_processes(&mut t, &targets, "linux", None, END);
    assert_eq!(fate, [(10, StopFate::StopFailed), (11, StopFate::Stopped)]);
    assert_eq!(t.signals, [(11, Signal::Term), (11, Signal::Kill)]);
}

#[test]
fn char_leftover_reaper_a_pid_that_showed_another_start_time_is_never_seen_to_stop() {
    let targets = [10, 11].map(|pid| row(pid, 1, "x", None, Some(T0)));
    let moved = row(10, 1, "x", None, Some(T0 + 1000.0));
    // Pid 10 shows another start time once and is gone after that; pid 11 keeps the wait going.
    let mut t = fake(vec![targets[1].clone()]);
    t.script = [
        Some(targets.to_vec()),
        Some(vec![moved, targets[1].clone()]),
    ]
    .into();
    let fate = stop_processes(&mut t, &targets, "linux", None, END);
    assert_eq!(fate, [(10, StopFate::StopFailed), (11, StopFate::Stopped)]);
    assert_eq!(
        t.signals,
        [(10, Signal::Term), (11, Signal::Term), (11, Signal::Kill)]
    );
}

#[test]
fn char_leftover_reaper_a_failed_first_listing_ends_the_stop() {
    let targets = [row(10, 1, "x", None, Some(T0))];
    // The listings after it would show the target gone, but nothing was asked to end.
    let mut t = fake(Vec::new());
    t.script.push_back(None);
    let fate = stop_processes(&mut t, &targets, "linux", None, END);
    assert_eq!(fate, [(10, StopFate::StopFailed)]);
    assert_eq!(t.signals, []);
}

#[test]
fn char_leftover_reaper_a_live_engines_tree_leaves_out_held_lanes_and_this_process() {
    let mut rows = running_tree();
    rows[0].ppid = 1;
    let holder = ProcRow {
        holder: true,
        ..win(
            200,
            100,
            "lucid-holder.exe",
            "C:\\x\\lucid-holder.exe",
            2000.0,
        )
    };
    rows.extend([
        holder,
        win(201, 200, "omp.exe", "C:\\x\\omp.exe", 2500.0),
        win(SELF, 100, "app.exe", "C:\\x\\app.exe", 3000.0),
        win(SELF + 1, SELF, "child.exe", "C:\\x\\child.exe", 3500.0),
    ]);
    let got = current(&rows, Some(100));
    assert_eq!(got, (vec![100, 101, 102], vec![], true));
}

#[test]
fn char_leftover_reaper_a_system_pid_is_no_engine_to_stop() {
    let rows = [
        win(4, 1, "System", "C:\\x\\s.exe", 0.0),
        win(10, 4, "x.exe", "C:\\x\\x.exe", 100.0),
    ];
    let (selected, _, _) = current(&rows, Some(4));
    assert!(!selected.contains(&4), "{selected:?}");
}

/// While the handle says the engine runs, the ledger has no say, even when the listing misses it.
#[test]
fn char_leftover_reaper_a_running_engine_that_is_not_listed_gives_nothing_to_the_ledger_rules() {
    let rows = [win(101, 100, "omp.exe", "C:\\x\\omp.exe", 1000.0)];
    assert_eq!(current(&rows, Some(100)), (vec![], vec![], false));
    assert_eq!(current(&rows, None), (vec![], vec![101], false));
}

#[test]
fn char_leftover_reaper_the_exit_status_of_the_query_counts() {
    let one = NonZeroU32::new(5);
    let read = |platform, pid, code| read_process_list(platform, pid, SELF, code, "");
    assert_eq!(read("linux", one, Some(1)).expect("gone pid"), []);
    assert_eq!(read("win32", one, Some(0)).expect("gone pid"), []);
    assert!(read("linux", None, Some(1)).is_err());
    assert!(read("win32", one, Some(1)).is_err());
    assert!(read("linux", one, None).is_err());
}

#[test]
fn char_leftover_reaper_a_lone_surrogate_does_not_empty_the_windows_table() {
    let text = r#"{"p":9,"pp":4,"n":"a\ud800.exe","x":null,"c":1}"#;
    let rows = parse_process_list("win32", text);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].name, "a\u{FFFD}.exe");
}

#[test]
fn char_leftover_reaper_debug_never_prints_a_command_line() {
    let r = posix(10, 1, "lucid --token hunter2", 0.0);
    assert!(!format!("{r:?}").contains("hunter2"));
}

#[test]
fn char_leftover_reaper_missing_from_one_listing_is_not_stopped() {
    let targets = [row(10, 1, "x", None, Some(T0))];
    let mut t = fake(targets.to_vec());
    t.once = Some(vec![row(SELF, 1, "self", None, Some(T0))]);
    t.answers = 4;
    let fate = stop_processes(&mut t, &targets, "linux", Some(Duration::ZERO), END);
    assert_eq!(fate, [(10, StopFate::StopFailed)]);
}

/// Only for what is reported: a program stays on the list unless it is certainly another one.
#[test]
fn char_leftover_reaper_a_moved_clock_does_not_take_a_helper_off_the_list() {
    let ticks = |started_at, start_ticks| ProcRow {
        start_ticks: Some(start_ticks),
        ..row(10, 1, "x", None, Some(started_at))
    };
    assert!(may_be_same(&ticks(1.0, 7), &ticks(2.0, 7)));
    assert!(!may_be_same(&ticks(1.0, 7), &ticks(1.0, 8)));
    let at = |name, started_at| row(10, 1, name, None, started_at);
    assert!(may_be_same(&at("x", Some(1.0)), &at("x", Some(2.0))));
    assert!(may_be_same(&at("x", None), &at("y", Some(2.0))));
    assert!(!may_be_same(&at("x", Some(1.0)), &at("y", Some(2.0))));
}

/// A lane holder is known by its program file; a command line that names one hides nothing.
#[test]
fn char_leftover_reaper_only_the_program_file_makes_a_lane_holder() {
    let sh = "sh -c 'sleep 7301; : edit native/lucid-holder'";
    let mut rows = vec![
        posix(100, 1, POSIX_EXE, 0.0),
        posix(101, 100, sh, 1000.0),
        posix(102, 101, "sleep 7301", 1000.0),
        posix(103, 100, "/opt/lucid-holder serve", 1000.0),
        posix(104, 103, "bun omp acp", 2000.0),
    ];
    assert_eq!(pids(&plan_on("linux", &rows)), [100, 101, 102, 103, 104]);
    rows[3].holder = true;
    let p = plan_on("linux", &rows);
    assert_eq!((pids(&p), unproven(&p)), (vec![100, 101, 102], vec![]));
    let win = |exe: &str| {
        let item = serde_json::json!({"p": 9, "pp": 4, "n": "lucid-holder.exe", "x": exe});
        parse_process_list("win32", &item.to_string())[0].holder
    };
    assert!(win("C:\\Lucid\\bin\\Lucid-Holder.exe"));
    assert!(!win("C:\\Lucid\\bin\\other.exe") && !win(""));
}

#[test]
fn char_leftover_reaper_recorded_helpers_match_by_pid_name_and_start_time() {
    let child = |pid, name: &str, started_at| ChildRecord {
        pid,
        started_at,
        name: name.into(),
    };
    let at = |after| Some(T0 + after);
    let mut rows = vec![
        row(10, 1, "omp", None, at(0.0)),
        row(11, 1, "vim", None, at(0.0)),
        row(12, 1, "lucid-holder", None, at(0.0)),
        row(13, 12, "omp", None, at(0.0)),
        row(14, 1, "bash", None, at(DAY)),
        row(15, 1, "bash", None, at(0.0)),
        row(16, 1, "bash", None, None),
        row(SELF, 1, "lucid-app", None, at(0.0)),
        row(SELF + 1, SELF, "omp", None, at(0.0)),
    ];
    rows[2].holder = true;
    let recorded = [
        child(10, "omp", at(5000.0)),
        child(11, "bun", at(0.0)),
        child(12, "lucid-holder", at(0.0)),
        child(13, "omp", at(0.0)),
        child(14, "bash", at(0.0)),
        child(15, "bash", None),
        child(16, "bash", at(0.0)),
        child(SELF + 1, "omp", at(0.0)),
        child(99, "omp", at(0.0)),
    ];
    // Not the strangers, one of them a day younger, not a held lane, not our own.
    assert_eq!(
        sorted(&recorded_alive(&rows, &recorded, SELF)),
        [10, 15, 16]
    );
}

/// Real processes, all of them children of this test.
#[cfg(unix)]
#[expect(
    clippy::missing_assert_message,
    reason = "test helpers: the values name the failure"
)]
mod real {
    use super::*;
    use std::os::unix::process::ExitStatusExt as _;
    use std::process::{Command, Stdio};
    use std::sync::mpsc;
    use std::time::{Instant, SystemTime, UNIX_EPOCH};

    const PLATFORM: &str = if cfg!(target_os = "macos") {
        "darwin"
    } else {
        "linux"
    };
    const IGNORES_TERM: &str = "trap '' TERM; exec sleep 30";

    /// A child of this test, reaped by a waiter thread so it does not linger as a zombie.
    struct Sleeper {
        pid: u32,
        exited: mpsc::Receiver<std::process::ExitStatus>,
    }

    impl Sleeper {
        fn start(script: &str) -> Self {
            let mut child = Command::new("sh")
                .args(["-c", script])
                .stdin(Stdio::null())
                .spawn()
                .expect("spawn sh");
            let pid = child.id();
            let (tx, exited) = mpsc::channel();
            std::thread::spawn(move || tx.send(child.wait().expect("wait")));
            Self { pid, exited }
        }

        /// The row once the child has exec'd into `sleep`.
        fn row(&self) -> ProcRow {
            let mut ops = SystemProcesses::new();
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                let rows = ops
                    .list(NonZeroU32::new(self.pid), QUERY_LIMIT)
                    .expect("listed");
                let sleeps = |r: &ProcRow| {
                    let command = r.command.as_deref();
                    command.is_some_and(|c| c.starts_with("sleep "))
                };
                if let Some(r) = rows.into_iter().find(sleeps) {
                    return r;
                }
                assert!(Instant::now() < deadline, "{} never ran sleep", self.pid);
                std::thread::sleep(Duration::from_millis(20));
            }
        }

        /// The signal that ends it within `wait`.
        fn ended(&self, wait: Duration) -> Option<i32> {
            let status = self.exited.recv_timeout(wait).ok()?;
            Some(status.signal().expect("a signal"))
        }

        /// It still runs; ends it.
        fn still_runs(self, row: &ProcRow) {
            assert_eq!(self.ended(Duration::from_millis(300)), None);
            SystemProcesses::new().signal(row, Signal::Kill);
            assert_eq!(self.ended(Duration::from_secs(5)), Some(9));
        }
    }

    type Edit = fn(Vec<ProcRow>, u32) -> io::Result<Vec<ProcRow>>;

    /// The real system; `edit` changes every listing after the first.
    struct Later {
        real: SystemProcesses,
        pid: u32,
        listings: u32,
        edit: Edit,
    }

    impl ProcessOps for Later {
        fn list(&mut self, pid: Option<NonZeroU32>, limit: Duration) -> io::Result<Vec<ProcRow>> {
            let rows = self.real.list(pid, limit)?;
            self.listings += 1;
            if self.listings == 1 {
                return Ok(rows);
            }
            (self.edit)(rows, self.pid)
        }
        fn signal(&mut self, row: &ProcRow, signal: Signal) {
            self.real.signal(row, signal);
        }
        fn pause(&mut self, d: Duration) {
            self.real.pause(d);
        }
        fn now(&mut self) -> Duration {
            self.real.now()
        }
    }

    fn stop_failed_and_runs(later: Edit) {
        let child = Sleeper::start(IGNORES_TERM);
        let row = child.row();
        let mut ops = Later {
            real: SystemProcesses::new(),
            pid: child.pid,
            listings: 0,
            edit: later,
        };
        let grace = Some(Duration::from_millis(300));
        let fate = stop_processes(&mut ops, std::slice::from_ref(&row), PLATFORM, grace, END);
        assert_eq!(fate, [(child.pid, StopFate::StopFailed)]);
        assert!(ops.listings > 1);
        child.still_runs(&row);
    }

    #[test]
    fn ts_leftover_stop_no_sigkill_when_the_listing_after_sigterm_fails() {
        stop_failed_and_runs(|_, _| Err(io::Error::other("listing failed")));
    }

    #[test]
    fn ts_leftover_stop_a_start_time_that_moves_in_a_later_listing_reports_stop_failed_with_no_sigkill()
     {
        stop_failed_and_runs(|mut rows, pid| {
            for r in rows.iter_mut().filter(|r| r.pid == pid) {
                r.started_at = r.started_at.map(|s| s + 1000.0);
            }
            Ok(rows)
        });
    }

    #[test]
    fn ts_leftover_stop_a_target_whose_pid_now_shows_another_start_time_is_not_signalled() {
        let child = Sleeper::start("exec sleep 30");
        let row = child.row();
        let mut older = row.clone();
        older.started_at = row.started_at.map(|s| s - HOUR);
        let mut ops = SystemProcesses::new();
        let grace = Some(Duration::from_millis(300));
        let fate = stop_processes(&mut ops, &[older], PLATFORM, grace, END);
        assert_eq!(fate, [(child.pid, StopFate::StopFailed)]);
        child.still_runs(&row);
    }

    fn stop(script: &str) -> Option<i32> {
        let child = Sleeper::start(script);
        let started = child.row().started_at.expect("lstart parses");
        let now = SystemTime::now().duration_since(UNIX_EPOCH).expect("clock");
        let now = now.as_secs_f64() * 1000.0;
        assert!((now - started).abs() < 30_000.0, "{started} is not {now}");

        let mut ops = SystemProcesses::new();
        let rows = ops.list(None, QUERY_LIMIT).expect("listed");
        // A self pid that owns nothing here: the children under test are this process's own.
        let planned = |started_at| {
            let rec = EngineRecord {
                pid: u64::from(child.pid),
                started_at,
                start_ticks: None,
                exe: "sleep".into(),
            };
            plan_leftovers(&rows, Some(&rec), u32::MAX, PLATFORM, None, now)
        };
        // A start time outside the tolerance is someone else: nothing is selected.
        assert_eq!(planned(started - 60_000.0).targets, []);
        let p = planned(started);
        assert_eq!(p.engine_verdict, EngineVerdict::AliveOurs);
        assert_eq!(pids(&p), [child.pid], "only the child this test started");
        let targets: Vec<ProcRow> = p.targets.into_iter().map(|t| t.row).collect();
        let grace = Some(Duration::from_millis(600));
        let fate = stop_processes(&mut ops, &targets, PLATFORM, grace, END);
        assert_eq!(fate, [(child.pid, StopFate::Stopped)]);
        child.ended(Duration::from_secs(5))
    }

    #[test]
    fn char_leftover_reaper_stops_a_real_child_with_sigterm() {
        assert_eq!(stop("exec sleep 30"), Some(15));
    }

    #[test]
    fn char_leftover_reaper_sigkills_a_real_child_that_ignores_sigterm() {
        assert_eq!(stop(IGNORES_TERM), Some(9));
    }

    /// The pid now belongs to a process with another start: nobody is signalled.
    #[test]
    fn char_leftover_reaper_checks_who_a_pid_is_before_every_signal() {
        let child = Sleeper::start("exec sleep 30");
        let row = child.row();
        let mut other = row.clone();
        other.start_ticks = row.start_ticks.map(|t| t + 1);
        other.started_at = row.started_at.map(|s| s - 2000.0);
        SystemProcesses::new().signal(&other, Signal::Kill);
        child.still_runs(&row);
    }

    /// A copy of `sleep` with the holder's name is one; a script that names it is not.
    #[test]
    fn char_leftover_reaper_a_real_holder_is_known_by_its_file() {
        let dir = std::env::temp_dir().join(format!("lucid-holder-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let file = dir.join("lucid-holder");
        // By a program of its own: a file that this one has open for writing cannot be run.
        let copy = Command::new("cp").arg("/bin/sleep").arg(&file).status();
        assert!(copy.expect("cp").success());
        let mut ops = SystemProcesses::new();
        let mut holder = |command: &mut Command, starts: &str| {
            let mut child = command.spawn().expect("spawn");
            let from = Instant::now();
            let found = loop {
                let rows = ops.list(None, QUERY_LIMIT).expect("listed");
                let row = rows.into_iter().find(|r| r.pid == child.id());
                let named = |c: String| c.starts_with(starts);
                if let Some(r) = row
                    && r.command.is_some_and(named)
                {
                    break r.holder;
                }
                assert!(from.elapsed() < Duration::from_secs(10), "never ran");
            };
            child.kill().expect("kill");
            child.wait().expect("wait");
            found
        };
        // The files under /bin of macOS cannot run as a copy.
        if PLATFORM == "linux" {
            let path = file.display().to_string();
            assert!(holder(Command::new(&file).arg("30"), &path));
        }
        let mut sh = Command::new("sh");
        sh.args(["-c", "read x; : native/lucid-holder"]);
        assert!(!holder(sh.stdin(Stdio::piped()), "sh"));
        std::fs::remove_dir_all(&dir).expect("clean up");
    }

    /// A process whose first thread has ended while another one runs is still there.
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    #[test]
    fn char_leftover_reaper_a_process_without_its_first_thread_is_not_gone() {
        let script = "import ctypes, threading, time\n\
             threading.Thread(target=time.sleep, args=(30,)).start()\n\
             ctypes.CDLL(None).syscall(60, 0)";
        let Ok(mut child) = Command::new("python3").args(["-c", script]).spawn() else {
            return;
        };
        let stat = format!("/proc/{}/stat", child.id());
        let from = Instant::now();
        while !std::fs::read_to_string(&stat)
            .expect("stat")
            .contains(") Z ")
        {
            assert!(from.elapsed() < Duration::from_secs(10), "never ended");
            std::thread::sleep(Duration::from_millis(20));
        }
        let mut ops = SystemProcesses::new();
        let mut runs = |pid| {
            let rows = ops.list(None, QUERY_LIMIT).expect("listed");
            rows.iter().any(|r| r.pid == pid)
        };
        assert!(runs(child.id()), "its other thread runs");
        child.kill().expect("kill");
        let from = Instant::now();
        while runs(child.id()) {
            assert!(from.elapsed() < Duration::from_secs(10), "a real zombie");
        }
        child.wait().expect("wait");
    }
}
