// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! One report moved, listed and moved again by several threads and by two processes at once: it is never lost. The
//! second process is this test program again, working as this store does or as a store that moves a file with other
//! calls.

use lucid_jobs::goal_memory::GoalStore;
use lucid_jobs::loop_runlog::parse_run_log;
use lucid_jobs::report_store::Shelf;
use std::collections::VecDeque;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Barrier;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// A move on Windows is a whole copy, over ten times as slow: 20,000 rounds took 18 minutes there.
const ROUNDS: u32 = if cfg!(windows) { 2_000 } else { 20_000 };
const TEXT: &str = "# After-Action Report: G\n\n**✅ Goal met** - done\n";
const NAME: &str = "a-g.report.md";
const ACTIVE: &str = ".omp/loops/a-g.report.md";
const ARCHIVED: &str = ".omp/loops/archived/a-g.report.md";
const PEER: &str = "LUCID_JOBS_RACE_PEER";
const WORKSPACE: &str = "LUCID_JOBS_RACE_WORKSPACE";

/// A workspace with one active report.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let ws =
            std::env::temp_dir().join(format!("lucid-jobs-race-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&ws);
        fs::create_dir_all(ws.join(".omp/loops/archived")).expect("shelves");
        fs::write(ws.join(ACTIVE), TEXT).expect("report");
        Self(ws)
    }

    /// macOS can go on resolving a name that the link and unlink of the other process removed, though no folder lists
    /// it: both moves then find the new name taken, for good. Renaming the file away and back makes it forget. A name
    /// that a folder does list is left alone, so two copies stay two.
    fn forget_removed_name(&self) {
        let (active, archived) = (self.0.join(ACTIVE), self.0.join(ARCHIVED));
        if !cfg!(target_os = "macos") || !active.exists() || !archived.exists() {
            return;
        }
        let listed = |path: &Path| {
            let entries = fs::read_dir(path.parent().expect("shelf")).expect("listed");
            entries.flatten().any(|entry| entry.file_name() == NAME)
        };
        let there = match (listed(&active), listed(&archived)) {
            (true, false) => active,
            (false, true) => archived,
            _ => return,
        };
        let aside = there.with_extension("aside");
        if fs::rename(&there, &aside).is_ok() {
            fs::rename(&aside, &there).expect("back");
        }
    }

    /// Exactly one name, whole, and nothing left beside it. A move that stopped half way counts as one.
    fn assert_kept(&self) {
        self.forget_removed_name();
        if two_names(&self.0.join(ACTIVE), &self.0.join(ARCHIVED)) {
            fs::remove_file(self.0.join(ACTIVE)).expect("second name");
        }
        let read = |rel: &str| fs::read_to_string(self.0.join(rel)).ok();
        let kept: Vec<String> = [ACTIVE, ARCHIVED].into_iter().filter_map(read).collect();
        assert_eq!(kept, [TEXT], "one whole report");
        let entries = |rel: &str| fs::read_dir(self.0.join(rel)).expect("shelf").count();
        let all = entries(".omp/loops") + entries(".omp/loops/archived");
        assert_eq!(all, 2, "the archive folder and the report");
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The last calls of one process and their results, for a report that is lost.
struct Trace<'a> {
    calls: VecDeque<(SystemTime, &'static str, String)>,
    names: [&'a Path; 2],
}

impl<'a> Trace<'a> {
    fn new(active: &'a Path, archived: &'a Path) -> Self {
        Self {
            calls: VecDeque::new(),
            names: [active, archived],
        }
    }

    /// Notes a call, and whether it went through.
    fn note(&mut self, call: &'static str, done: &std::io::Result<()>) -> bool {
        let ok = done.is_ok();
        self.calls
            .push_back((SystemTime::now(), call, format!("{done:?}")));
        if self.calls.len() > 12 {
            self.calls.pop_front();
        }
        ok
    }

    /// No name for a tenth of a second: then the last calls.
    fn lost(&self) -> Option<String> {
        for _ in 0..20 {
            if self
                .names
                .iter()
                .any(|name| fs::symlink_metadata(name).is_ok())
            {
                return None;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let lines = self.calls.iter().map(|(at, call, done)| {
            let at = at
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_micros();
            format!("{at} {call} {done}\n")
        });
        Some(lines.collect())
    }
}

/// Sets the flag when dropped, so a failed assertion ends the other threads too.
struct Stop<'a>(&'a AtomicBool);

impl Drop for Stop<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

#[test]
fn char_goal_memory_listing_while_a_report_moves_loses_nothing() {
    let s = Scratch::new("threads");
    let store = GoalStore::new(&s.0);
    let stop = AtomicBool::new(false);
    std::thread::scope(|scope| {
        for which in [Shelf::Active, Shelf::Archived] {
            let (store, stop) = (&store, &stop);
            scope.spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    store.list_reports(50, which);
                }
            });
        }
        let _stop = Stop(&stop);
        for round in 0..ROUNDS {
            store
                .archive_report(ACTIVE)
                .unwrap_or_else(|e| panic!("archive {round}: {e}"));
            assert!(s.0.join(ARCHIVED).exists(), "archive {round}");
            store
                .restore_report(ARCHIVED)
                .unwrap_or_else(|e| panic!("restore {round}: {e}"));
            assert!(s.0.join(ACTIVE).exists(), "restore {round}");
        }
    });
    s.assert_kept();
}

#[test]
fn char_goal_memory_first_records_written_at_once_are_all_kept() {
    let s = Scratch::new("first");
    let store = GoalStore::new(&s.0);
    let line = r#"{"ts":1,"id":"a","goal":"g","outcome":"met","iterations":1}"#;
    let record = parse_run_log(line).remove(0);
    let log = s.0.join(".omp/loops/run-log.jsonl");
    for round in 0..300 {
        let start = Barrier::new(4);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    start.wait();
                    store.append_run_log(&record).expect("appended");
                });
            }
        });
        assert_eq!(store.read_run_log().len(), 4, "round {round}");
        fs::remove_file(&log).expect("again");
    }
}

/// The second process moves and lists with its own calls until this one has done its rounds.
fn against(peer: &str) {
    let s = Scratch::new(peer);
    let store = GoalStore::new(&s.0);
    let mut other = Command::new(std::env::current_exe().expect("this program"))
        .args(["--exact", "peer_process", "--ignored", "--nocapture"])
        .env(PEER, peer)
        .env(WORKSPACE, &s.0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("second process");
    // It has started once a move of it shows.
    let mut moved = 0;
    let (active, archived) = (s.0.join(ACTIVE), s.0.join(ARCHIVED));
    let mut trace = Trace::new(&active, &archived);
    let mut lost = None;
    // Rounds in a row with no move: a name macOS has not forgotten stops both processes for good.
    let mut stalled = 0;
    for round in 0..ROUNDS {
        let away = trace.note("archive", &store.archive_report(ACTIVE));
        let back = trace.note("restore", &store.restore_report(ARCHIVED));
        moved += u32::from(away) + u32::from(back);
        stalled = if away || back { 0 } else { stalled + 1 };
        if stalled % 100 == 99 {
            s.forget_removed_name();
        }
        lost = trace.lost();
        if lost.is_some() {
            break;
        }
        if round % 10 == 0 {
            store.list_reports(50, Shelf::Active);
            store.list_reports(50, Shelf::Archived);
        }
    }
    drop(other.stdin.take()); // tells it to end
    let mut said = String::new();
    let out = other.stdout.take().expect("its output");
    { out }.read_to_string(&mut said).expect("text");
    assert!(other.wait().expect("end").success(), "{said}");
    if let Some(calls) = lost {
        panic!("lost after these calls:\n{calls}and of the other process:\n{said}");
    }
    let theirs = said
        .lines()
        .find_map(|l| l.split_once("moved=")?.1.trim().parse::<u32>().ok());
    assert!(
        theirs.is_some_and(|n| n > 0),
        "the other process moved it too: {said}"
    );
    assert!(moved > 0, "this process moved it too");
    s.assert_kept();
}

#[test]
fn char_goal_memory_two_processes_with_this_store_lose_nothing() {
    against("same");
}

#[test]
fn char_goal_memory_a_process_that_moves_with_link_and_unlink_loses_nothing() {
    against("link");
}

#[test]
fn char_goal_memory_a_process_that_moves_with_rename_loses_nothing() {
    against("rename");
}

/// Moves `name` by a second name and the removal of the first; a failed removal takes the second name back.
fn link_move(from: &Path, to: &Path) -> std::io::Result<()> {
    if !fs::symlink_metadata(from)?.is_file() || !single(from) {
        return Err(std::io::Error::other("not a file with one name"));
    }
    fs::hard_link(from, to)?;
    fs::remove_file(from).inspect_err(|_| {
        let _ = fs::remove_file(to);
    })
}

/// Removes the active one of two names, at once, as the listing of such a store does.
fn link_list(active: &Path, archived: &Path) {
    if two_names(active, archived) {
        let _ = fs::remove_file(active);
    }
}

#[cfg(unix)]
fn single(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    fs::symlink_metadata(path).is_ok_and(|m| m.nlink() == 1)
}

#[cfg(unix)]
fn two_names(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let stat = |p| fs::symlink_metadata(p).ok().filter(|m| m.nlink() == 2);
    matches!((stat(a), stat(b)), (Some(a), Some(b)) if a.ino() == b.ino() && a.dev() == b.dev())
}

#[cfg(windows)]
fn about(path: &Path) -> Option<(u64, u64)> {
    let file = fs::File::open(path).ok()?;
    let about = winapi_util::file::information(&file).ok()?;
    Some((about.number_of_links(), about.file_index()))
}

#[cfg(windows)]
fn single(path: &Path) -> bool {
    about(path).is_some_and(|(links, _)| links == 1)
}

#[cfg(windows)]
fn two_names(a: &Path, b: &Path) -> bool {
    matches!((about(a), about(b)), (Some((2, a)), Some((2, b))) if a == b)
}

/// The second process of [`against`]: no test of its own.
#[test]
#[ignore = "started by the tests above"]
fn peer_process() {
    let (Ok(peer), Some(ws)) = (std::env::var(PEER), std::env::var_os(WORKSPACE)) else {
        return;
    };
    let ws = PathBuf::from(ws);
    let store = GoalStore::new(&ws);
    let loops = ws.join(".omp").join("loops");
    let (active, archived) = (loops.join(NAME), loops.join("archived").join(NAME));
    let stop = AtomicBool::new(false);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            // Ends when the first process closes the pipe, also by its own end.
            let _ = std::io::stdin().read_to_end(&mut Vec::new());
            stop.store(true, Ordering::Relaxed);
        });
        let mut moved = 0_u32;
        let mut trace = Trace::new(&active, &archived);
        while !stop.load(Ordering::Relaxed) {
            for (from, to) in [(&active, &archived), (&archived, &active)] {
                let (call, done) = match (peer.as_str(), from == &active) {
                    ("same", true) => ("archive", store.archive_report(ACTIVE)),
                    ("same", false) => ("restore", store.restore_report(ARCHIVED)),
                    ("link", true) => ("link archive", link_move(from, to)),
                    ("link", false) => ("link restore", link_move(from, to)),
                    (_, true) => ("rename archive", fs::rename(from, to)),
                    (_, false) => ("rename restore", fs::rename(from, to)),
                };
                moved += u32::from(trace.note(call, &done));
                match peer.as_str() {
                    "same" => drop(store.list_reports(50, Shelf::Active)),
                    "link" => link_list(&active, &archived),
                    _ => drop(fs::read_to_string(&active)),
                }
            }
            if let Some(calls) = trace.lost() {
                println!("{calls}");
                break;
            }
        }
        println!("moved={moved}");
    });
}
