// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The process list, `pid_alive` and `has_ended`, against real processes. The only processes any test
// signals are children that the test itself spawned.
#![expect(missing_docs, reason = "test file: lints not enforced on tests")]
#![cfg(any(target_os = "linux", target_os = "macos"))]

use std::collections::HashMap;
use std::io::ErrorKind;
use std::num::NonZeroU32;
use std::os::unix::process::CommandExt as _;
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use lucid_base::leftover_reaper::{
    EngineVerdict, ProcRow, ProcessOps as _, QUERY_LIMIT, SystemProcesses,
    engine_record_from_probe, plan_leftovers, process_list_spec, read_process_list,
};
use lucid_base::processes::{has_ended, pid_alive};
use lucid_base::run_ledger::EngineRecord;

const LINUX: bool = cfg!(target_os = "linux");
const PLATFORM: &str = if LINUX { "linux" } else { "darwin" };

fn rows(pid: Option<u32>) -> Vec<ProcRow> {
    let pid = pid.map(|pid| NonZeroU32::new(pid).expect("a pid"));
    SystemProcesses::new()
        .list(pid, QUERY_LIMIT)
        .expect("listed")
}

/// Ended and reaped when the test is over.
struct Kid(Child);

impl Drop for Kid {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Kid {
    fn start(command: &mut Command) -> Self {
        Self(command.spawn().expect("spawn"))
    }

    /// Its row once it runs what it was started as, which its command then ends with.
    fn row(&self, ends: &str) -> ProcRow {
        let from = Instant::now();
        loop {
            let row = rows(Some(self.0.id())).pop();
            if let Some(row) = row
                && row.command.as_deref().is_some_and(|c| c.ends_with(ends))
            {
                return row;
            }
            assert!(from.elapsed() < Duration::from_secs(10), "never ran");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

fn now_ms() -> f64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.expect("clock").as_secs_f64() * 1000.0
}

#[test]
fn this_process_and_its_child_are_listed_with_parent_and_start() {
    let kid = Kid::start(Command::new("sleep").arg("30"));
    let row = kid.row("sleep 30");
    assert_eq!(
        (row.pid, row.ppid, row.name.as_str()),
        (kid.0.id(), std::process::id(), "sleep")
    );
    assert_eq!(row.command.as_deref(), Some("sleep 30"));
    assert_eq!(row.exe, None);
    let started = row.started_at.expect("a start");
    assert!((now_ms() - started).abs() < 30_000.0, "{started}");
    assert!(
        started.rem_euclid(1000.0).abs() < f64::EPSILON,
        "{started}: whole seconds, as ps"
    );
    assert_eq!(row.start_ticks.is_some(), LINUX);

    let all = rows(None);
    let found = |pid| all.iter().find(|r| r.pid == pid);
    assert_eq!(found(kid.0.id()), Some(&row));
    let own = found(std::process::id()).expect("this process");
    assert!(own.started_at.is_some_and(|s| s <= started), "{own:?}");
    // Another user's: with what the system gives.
    let first = found(1).expect("pid 1");
    assert!(first.ppid == 0 && first.started_at.is_some(), "{first:?}");
    assert!(
        first.command.as_deref().is_some_and(|c| !c.is_empty()),
        "{first:?}"
    );
}

/// As `ps` prints it with `LC_ALL=C`.
#[test]
fn arguments_read_as_ps_shows_them() {
    let kid = Kid::start(Command::new("sleep").arg0("a \u{e9}\tb\nc ").arg("30"));
    let row = kid.row(" 30");
    let want = if LINUX {
        "a ???b c  30"
    } else {
        "a M-CM-)\\011b\\012c  30"
    };
    assert_eq!(
        (row.command.as_deref(), row.name.as_str()),
        (Some(want), "a")
    );
}

/// The record that a run writes about an engine in such a folder names it to the next run.
#[test]
fn an_engine_whose_path_is_not_ascii_is_known() {
    let name = format!("lucid-jos\u{e9} \u{65e5}-{}", std::process::id());
    let dir = std::env::temp_dir().join(name);
    std::fs::create_dir_all(&dir).expect("dir");
    // A link: macOS runs no copies of its programs.
    let exe = dir.join("sleep");
    std::os::unix::fs::symlink("/bin/sleep", &exe).expect("link");
    let kid = Kid::start(Command::new(&exe).arg("30"));
    let row = kid.row(" 30");
    let (pid, path) = (kid.0.id(), exe.display().to_string());
    let mut record = engine_record_from_probe(PLATFORM, pid, Some(&row), &path, now_ms());
    let all = rows(None);
    // A self pid that owns nothing here: the child is this process's own.
    let plan = |record: &EngineRecord| {
        plan_leftovers(&all, Some(record), u32::MAX, PLATFORM, None, now_ms())
    };
    let found = plan(&record);
    assert_eq!(found.engine_verdict, EngineVerdict::AliveOurs, "{row:?}");
    assert_eq!(found.targets.first().map(|t| t.row.pid), Some(pid));
    record.exe = path.replace('\u{e9}', "e");
    assert_eq!(plan(&record).engine_verdict, EngineVerdict::PidReused);
    drop(kid);
    std::fs::remove_dir_all(&dir).expect("clean up");
}

/// Only an empty first argument: `ps` of Linux shows a dash.
#[cfg(target_os = "linux")]
#[test]
fn a_process_with_an_empty_command_line_is_a_dash() {
    let kid = Kid::start(Command::new("cat").arg0("").stdin(Stdio::piped()));
    assert_eq!(kid.row("-").command.as_deref(), Some("-"));
}

#[test]
fn a_reaped_child_is_gone_and_a_zombie_is_as_ps_and_kill_see_it() {
    let mut kid = Command::new("sleep").arg("30").spawn().expect("spawn");
    let pid = kid.id();
    assert!(!has_ended(pid.into()));
    kid.kill().expect("kill");
    // Until it is a zombie: nobody waited for it yet.
    let from = Instant::now();
    loop {
        let row = rows(Some(pid)).pop();
        // Linux leaves a zombie out, macOS names it, as before.
        let ended = match &row {
            None => LINUX,
            Some(r) => r.command.as_deref() == Some("<defunct>"),
        };
        if ended {
            break;
        }
        assert!(from.elapsed() < Duration::from_secs(10), "{row:?}");
    }
    assert!(pid_alive(pid.into()), "a zombie still has its number");
    assert!(has_ended(pid.into()), "and has ended");
    assert_eq!(rows(None).iter().any(|r| r.pid == pid), !LINUX);
    kid.wait().expect("wait");
    assert!(!pid_alive(pid.into()) && has_ended(pid.into()));
    assert_eq!(rows(Some(pid)), []);
}

#[test]
fn only_no_such_process_is_dead() {
    assert!(pid_alive(std::process::id().into()));
    // Another user's: not permitted to signal is not dead.
    assert!(pid_alive(1));
    // Above the largest pid of Linux and macOS.
    assert!(!pid_alive((1 << 22) + 7));
    assert!(!pid_alive(i64::from(u32::MAX)));
    assert!(!pid_alive(i64::MAX));
    for (pid, ended) in [
        (std::process::id().into(), false),
        (1, false),
        (i64::MAX, true),
    ] {
        assert_eq!(has_ended(pid), ended, "{pid}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_thread_is_no_process() {
    let (tell, told) = std::sync::mpsc::channel();
    let (end, ended) = std::sync::mpsc::channel::<()>();
    let thread = std::thread::spawn(move || {
        tell.send(std::fs::read_link("/proc/thread-self").expect("self"))
            .expect("told");
        let _ = ended.recv();
    });
    let link = told.recv().expect("its number");
    let tid = link.file_name().and_then(|n| n.to_str());
    let tid: u32 = tid.and_then(|n| n.parse().ok()).expect("a number");
    assert_ne!(tid, std::process::id());
    assert_eq!(rows(Some(tid)), []);
    assert!(!rows(None).iter().any(|r| r.pid == tid));
    drop(end);
    thread.join().expect("joined");
}

/// Runs the test `name` of this file again as `script` starts it ("$@"), in namespaces that `flags` name. The second
/// one finds `INSIDE` set. `false` where the system gives this user no namespaces, and it did not run.
#[cfg(target_os = "linux")]
fn in_namespaces(name: &str, flags: &str, script: &str) -> bool {
    let run = |command: &[&str]| {
        let mut unshare = Command::new("unshare");
        unshare
            .args([flags, "sh", "-c", script, "sh"])
            .args(command);
        unshare.env(INSIDE, "1").stdin(Stdio::null()).output()
    };
    if !run(&["true"]).is_ok_and(|out| out.status.success()) {
        return false;
    }
    let this = std::env::current_exe().expect("this program");
    let this = this.to_str().expect("a path");
    let out = run(&[this, "--exact", name, "--nocapture"]).expect("unshare");
    let said = [out.stdout, out.stderr].concat();
    let said = String::from_utf8_lossy(&said);
    assert!(out.status.success() && said.contains("1 passed"), "{said}");
    true
}

#[cfg(target_os = "linux")]
const INSIDE: &str = "LUCID_TEST_INSIDE";

/// `/proc` leaves out what this user may not see (`hidepid`). Asked about alone, that is no "it is gone".
#[cfg(target_os = "linux")]
#[test]
fn a_process_that_may_not_be_seen_is_not_gone() {
    const TEST: &str = "a_process_that_may_not_be_seen_is_not_gone";
    match std::env::var(INSIDE).as_deref() {
        Err(_) => {
            let ran = in_namespaces(
                TEST,
                "-Urpfm",
                "mount -t proc -o hidepid=2 proc /proc && exec setpriv --bounding-set=-all --inh-caps=-all \"$@\"",
            );
            if !ran {
                println!("not run: no namespaces here");
            }
        }
        // The process nobody may see, and its child, which looks.
        Ok("1") => {
            let this = std::env::current_exe().expect("this program");
            let hidden = rustix::process::DumpableBehavior::NotDumpable;
            rustix::process::set_dumpable_behavior(hidden).expect("hidden");
            let mut looks = Command::new(this);
            looks.args(["--exact", TEST, "--nocapture"]);
            assert!(looks.env(INSIDE, "2").status().expect("runs").success());
        }
        Ok(_) => {
            let hidden = std::os::unix::process::parent_id();
            assert!(pid_alive(hidden.into()) && !has_ended(hidden.into()));
            let one = |pid| SystemProcesses::new().list(NonZeroU32::new(pid), QUERY_LIMIT);
            let answer = one(hidden).map_err(|e| e.kind());
            assert_eq!(answer, Err(ErrorKind::PermissionDenied));
            // A number that no process has, and the whole table without the hidden one.
            assert_eq!(one((1 << 22) + 7).expect("an answer"), []);
            let all = rows(None);
            assert!(all.iter().all(|r| r.pid != hidden));
        }
    }
}

/// In a pid namespace of its own that still has the `/proc` of the outer one, the numbers there are not
/// those of this process: no list, and nobody is taken for ended by what is read there.
#[cfg(target_os = "linux")]
#[test]
fn the_proc_of_another_pid_namespace_is_not_read() {
    if std::env::var(INSIDE).is_err() {
        let test = "the_proc_of_another_pid_namespace_is_not_read";
        if !in_namespaces(test, "-Upf", "exec \"$@\"") {
            println!("not run: no namespaces here");
        }
        return;
    }
    let own = std::process::id();
    let mut processes = SystemProcesses::new();
    for pid in [None, NonZeroU32::new(own)] {
        let answer = processes.list(pid, QUERY_LIMIT);
        assert!(answer.is_err(), "{:?}", answer.map(|rows| rows.len()));
    }
    assert!(!has_ended(own.into()));
    assert_eq!(lucid_base::processes::own_start_ticks(), None);
}

fn ps(pid: Option<NonZeroU32>) -> std::io::Result<Output> {
    let spec = process_list_spec(PLATFORM, pid, &HashMap::new());
    let mut command = Command::new(&spec.cmd);
    command.args(&spec.args).envs(spec.env.iter().copied());
    command.stdin(Stdio::null()).output()
}

fn ps_rows(pid: Option<NonZeroU32>) -> Vec<ProcRow> {
    let out = ps(pid).expect("ps");
    let text = String::from_utf8_lossy(&out.stdout);
    read_process_list(PLATFORM, pid, std::process::id(), out.status.code(), &text)
        .expect("ps answers")
}

/// Whether `ps` and the list say the same of a process.
///
/// Two texts may differ. A kernel worker of Linux is renamed after the work it does. On macOS `ps` runs
/// as root and reads the arguments of other users' processes, where the system gives the list only
/// `(name)`; the test's own children are compared in full.
fn agrees(theirs: Option<&ProcRow>, ours: &ProcRow) -> bool {
    let Some(theirs) = theirs else {
        return false;
    };
    let shown = ours.command.as_deref().unwrap_or_default();
    let free = if LINUX {
        shown.starts_with("[kworker/")
    } else {
        shown.starts_with('(') && shown.ends_with(')')
    };
    (theirs.ppid, theirs.started_at) == (ours.ppid, ours.started_at)
        && (free
            || (theirs.command.as_deref().map(plain), plain(&theirs.name))
                == (ours.command.as_deref().map(plain), plain(&ours.name)))
}

/// procps 4.0.4 shows a control character as `.`, later versions as `?`.
fn plain(text: &str) -> String {
    if LINUX {
        text.replace('?', ".")
    } else {
        text.to_owned()
    }
}

/// A program may rewrite its title at any moment: asked about alone, again and again, `ps` and the list
/// must agree once, or the process end.
fn settles(pid: u32) -> bool {
    let one = NonZeroU32::new(pid);
    (0..100).any(|_| {
        let before = rows(Some(pid)).pop();
        let theirs = ps_rows(one).pop();
        let after = rows(Some(pid)).pop();
        std::thread::sleep(Duration::from_millis(5));
        after.is_none()
            || [before, after]
                .iter()
                .flatten()
                .any(|r| agrees(theirs.as_ref(), r))
    })
}

/// The list next to the one of `ps`, while processes come and go. `LUCID_PS_ROUNDS` repeats it.
#[test]
fn like_ps_for_every_process_that_stays() {
    let rounds: u32 = std::env::var("LUCID_PS_ROUNDS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(3);
    // Where ps may not run there is nothing to compare with.
    if let Err(e) = ps(None)
        && matches!(e.kind(), ErrorKind::PermissionDenied | ErrorKind::NotFound)
    {
        println!("not compared: ps cannot run here ({e})");
        return;
    }
    // Names and arguments that are not plain words.
    let odd = [
        "\u{e9} (x) y",
        "a  b ",
        "t\tn\ncr\r\u{1}\u{7f}",
        "[not a thread]",
        "quo\"te\\",
        " lead",
    ];
    let _odd: Vec<Kid> = odd
        .iter()
        .map(|name| Kid::start(Command::new("sleep").arg0(name).arg("60")))
        .collect();

    let stop = AtomicBool::new(false);
    let compared = std::thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| {
                while !stop.load(Ordering::Relaxed) {
                    let _ = Command::new("true").status();
                }
            });
        }
        let compared = std::panic::catch_unwind(|| {
            let mut compared = 0;
            for round in 0..rounds {
                let before = rows(None);
                let listed = ps_rows(None);
                let after = rows(None);
                compared += compare(round, &before, &listed, &after);
            }
            compared
        });
        stop.store(true, Ordering::Relaxed);
        compared
    });
    let compared = compared.unwrap_or_else(|e| std::panic::resume_unwind(e));
    println!("{compared} rows compared in {rounds} rounds");
    // The odd children, this process and pid 1 stay in every round.
    assert!(compared >= u64::from(rounds) * 8, "{compared}");
}

/// Checks every process that did not change between `before` and `after` against `ps`, and returns how
/// many there were.
fn compare(round: u32, before: &[ProcRow], ps: &[ProcRow], after: &[ProcRow]) -> u64 {
    let by_pid = |rows: &[ProcRow]| -> HashMap<u32, ProcRow> {
        rows.iter().map(|r| (r.pid, r.clone())).collect()
    };
    let (before, ps_rows, after) = (by_pid(before), by_pid(ps), by_pid(after));
    let mut compared = 0;
    for (pid, row) in &after {
        // It changed while `ps` ran: there is no one answer to compare with.
        let same = |b: &ProcRow| {
            (b.ppid, b.started_at, &b.command) == (row.ppid, row.started_at, &row.command)
        };
        if !before.get(pid).is_some_and(same) {
            continue;
        }
        let theirs = ps_rows.get(pid);
        assert!(
            agrees(theirs, row) || settles(*pid),
            "round {round}, pid {pid}: ps {theirs:?}, listed {row:?}"
        );
        compared += 1;
    }
    // Nothing that ps shows and that still runs is missing: `after` was read later.
    let zombie = |r: &ProcRow| {
        r.command
            .as_deref()
            .is_some_and(|c| c.ends_with("<defunct>"))
    };
    let ended = |pid: u32| has_ended(pid.into());
    for theirs in ps {
        if zombie(theirs) || after.contains_key(&theirs.pid) || ended(theirs.pid) {
            continue;
        }
        let reused = rows(Some(theirs.pid))
            .pop()
            .is_some_and(|r| r.started_at != theirs.started_at);
        assert!(
            reused || ended(theirs.pid),
            "round {round}: pid {} is not listed",
            theirs.pid
        );
    }
    compared
}
