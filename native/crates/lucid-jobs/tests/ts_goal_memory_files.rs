// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `desktop/goal_memory_files.test.ts` and the ADR-0845 tests of `desktop/goal_memory.test.ts`: which files count as
//! loop files and how they are read, written and moved. The three moves without hard links are in `src/plain_dir.rs`,
//! where the link call can be replaced. Then a folder that changes while the store works, and a linked home folder.

use lucid_jobs::goal_memory::{GoalStore, MAX_RUN_LOG_BYTES};
use lucid_jobs::loop_runlog::LoopRunRecord;
use lucid_jobs::report_store::Shelf;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

const REPORT: &str = "# After-Action Report: Some goal\n\n**✅ Goal met** - done\n";
const MEMORY: &str = "# Goal loop: Some goal\n\n- condition: c\n- status: running\n\n";

/// A workspace with both shelves, and a folder outside it.
struct Scratch {
    base: PathBuf,
    ws: PathBuf,
    out: PathBuf,
    loops: PathBuf,
    store: GoalStore,
}

impl Scratch {
    fn new() -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let base = std::env::temp_dir().join(format!(
            "lucid-jobs-loops-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&base);
        let (ws, out) = (base.join("ws"), base.join("out"));
        let loops = ws.join(".omp").join("loops");
        fs::create_dir_all(loops.join("archived")).expect("shelves");
        fs::create_dir(&out).expect("outside");
        let store = GoalStore::new(&ws);
        Self {
            base,
            ws,
            out,
            loops,
            store,
        }
    }

    fn active(&self, name: &str, text: &str) {
        fs::write(self.loops.join(name), text).expect("write");
    }

    fn archived(&self, name: &str, text: &str) {
        fs::write(self.loops.join("archived").join(name), text).expect("write");
    }

    fn rels(&self, which: Shelf) -> Vec<String> {
        self.store
            .list_reports(50, which)
            .into_iter()
            .map(|r| r.rel.replace('\\', "/"))
            .collect()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).expect("read")
}

fn record(id: &str, ts: f64) -> LoopRunRecord {
    LoopRunRecord {
        ts,
        id: id.to_owned(),
        goal: "g".to_owned(),
        outcome: "met".to_owned(),
        outcome_reason: String::new(),
        iterations: 1.0,
        max_iters: 0.0,
        duration_ms: 0.0,
        tools: 0.0,
        tools_by_type: Vec::new(),
        added: 0.0,
        removed: 0.0,
        has_loc: false,
        errors: 0.0,
        websites: 0.0,
        spend_usd: 0.0,
        has_spend: false,
        command: None,
    }
}

#[test]
fn ts_goal_memory_delete_removes_only_a_report_directly_in_archived() {
    let s = Scratch::new();
    s.active("aaa-x.report.md", REPORT);
    s.archived("notes.md", "n");
    let sub = s.loops.join("archived").join("sub");
    fs::create_dir(&sub).expect("sub");
    fs::write(sub.join("bbb-x.report.md"), REPORT).expect("nested");
    for rel in [
        ".omp/loops/archived/../aaa-x.report.md",
        ".omp/loops/archived/notes.md",
        ".omp/loops/archived/sub/bbb-x.report.md",
        ".omp/loops/archived/sub",
    ] {
        assert!(s.store.delete_report(rel).is_err(), "{rel}");
    }
    assert!(s.loops.join("aaa-x.report.md").exists());
    assert!(s.loops.join("archived").join("notes.md").exists());
    assert!(sub.join("bbb-x.report.md").exists());
}

#[test]
fn ts_goal_memory_archive_and_restore_move_only_reports_from_the_matching_shelf() {
    let s = Scratch::new();
    s.active("m1-some-goal.md", MEMORY);
    s.active("run-log.jsonl", "");
    s.active("aaa-x.report.md", REPORT);
    s.archived("bbb-x.report.md", REPORT);
    for rel in [
        ".omp/loops/m1-some-goal.md",
        ".omp/loops/run-log.jsonl",
        ".omp/loops/archived/bbb-x.report.md",
    ] {
        assert!(s.store.archive_report(rel).is_err(), "{rel}");
    }
    assert!(
        s.store
            .restore_report(".omp/loops/aaa-x.report.md")
            .is_err()
    );
    assert!(s.loops.join("m1-some-goal.md").exists());
    assert!(s.loops.join("run-log.jsonl").exists());
    assert_eq!(s.rels(Shelf::Active), [".omp/loops/aaa-x.report.md"]);
    assert_eq!(
        s.rels(Shelf::Archived),
        [".omp/loops/archived/bbb-x.report.md"]
    );
}

#[test]
fn ts_goal_memory_archive_and_restore_keep_an_existing_file_of_the_same_name() {
    let s = Scratch::new();
    s.active("aaa-x.report.md", "active");
    s.archived("aaa-x.report.md", "archived");
    assert!(
        s.store
            .archive_report(".omp/loops/aaa-x.report.md")
            .is_err()
    );
    assert!(
        s.store
            .restore_report(".omp/loops/archived/aaa-x.report.md")
            .is_err()
    );
    assert_eq!(read(&s.loops.join("aaa-x.report.md")), "active");
    assert_eq!(
        read(&s.loops.join("archived").join("aaa-x.report.md")),
        "archived"
    );
}

#[test]
fn ts_goal_memory_a_report_or_memory_over_the_cap_is_refused() {
    let s = Scratch::new();
    let big = |name: &str, head: &str| {
        s.active(name, head);
        let file = fs::File::options()
            .write(true)
            .open(s.loops.join(name))
            .expect("open");
        file.set_len(9 * 1024 * 1024).expect("grow");
    };
    big("aaa-big.report.md", REPORT);
    big("m2-big.md", MEMORY);
    assert!(s.store.read_report(".omp/loops/aaa-big.report.md").is_err());
    assert_eq!(s.rels(Shelf::Active).len(), 0);
    assert!(s.store.resume(".omp/loops/m2-big.md").is_err());
    assert_eq!(s.store.list_resumable().len(), 0);
}

#[test]
fn ts_goal_memory_resume_takes_only_a_goal_memory_file() {
    let s = Scratch::new();
    s.active("notes.md", "plain notes\n");
    for name in ["run-log.jsonl", "aaa-a.report.md", "aaa-a.preflight.md"] {
        s.active(name, MEMORY);
    }
    s.archived("m1-a.md", MEMORY);
    for name in [
        "run-log.jsonl",
        "aaa-a.report.md",
        "aaa-a.preflight.md",
        "notes.md",
        "archived/m1-a.md",
    ] {
        assert!(
            s.store.resume(&format!(".omp/loops/{name}")).is_err(),
            "{name}"
        );
        let there = s.ws.join(".omp").join("loops").join(name);
        assert!(!read(&there).contains("## Resumed"), "{name}");
    }
}

#[test]
fn ts_goal_memory_only_goal_memory_files_are_offered_to_resume() {
    let s = Scratch::new();
    for name in ["aaa-a.report.md", "aaa-a.preflight.md", "m1-a.md"] {
        s.active(name, MEMORY);
    }
    let rels: Vec<String> = s
        .store
        .list_resumable()
        .into_iter()
        .map(|l| l.rel.replace('\\', "/"))
        .collect();
    assert_eq!(rels, [".omp/loops/m1-a.md"]);
}

#[test]
fn ts_goal_memory_a_run_log_record_after_a_cut_off_line_starts_on_its_own_line() {
    let s = Scratch::new();
    s.active("run-log.jsonl", r#"{"ts":1,"id":"a""#);
    s.store.append_run_log(&record("b", 2.0)).expect("append");
    let ids: Vec<String> = s.store.read_run_log().into_iter().map(|r| r.id).collect();
    assert_eq!(ids, ["b"]);
}

#[test]
fn ts_goal_memory_an_oversized_run_log_is_read_from_its_first_full_line_and_still_grows() {
    let s = Scratch::new();
    let line = |ts: u8| {
        format!(
            "{{\"ts\":{ts},\"id\":\"r{ts}\",\"goal\":\"g\",\"outcome\":\"met\",\"iterations\":1}}\n"
        )
    };
    let pad = "x".repeat(usize::try_from(MAX_RUN_LOG_BYTES).expect("cap") + 1024 * 1024);
    s.active(
        "run-log.jsonl",
        &format!("{}{{\"pad\":\"{pad}\"}}\n{}", line(1), line(2)),
    );
    let ids = || -> Vec<String> { s.store.read_run_log().into_iter().map(|r| r.id).collect() };
    assert_eq!(ids(), ["r2"]);
    s.store.append_run_log(&record("r3", 3.0)).expect("append");
    assert_eq!(ids(), ["r3", "r2"]);
}

#[test]
fn ts_goal_memory_a_report_on_both_shelves_is_listed_once_in_the_archive() {
    let s = Scratch::new();
    s.archived("aaa-a.report.md", REPORT);
    s.archived("bbb-b.report.md", REPORT);
    s.active("bbb-b.report.md", "another file");
    let one = s.loops.join("aaa-a.report.md");
    fs::hard_link(s.loops.join("archived").join("aaa-a.report.md"), &one).expect("link");
    assert_eq!(s.rels(Shelf::Archived).len(), 2);
    assert_eq!(s.rels(Shelf::Active), [".omp/loops/bbb-b.report.md"]);
    assert!(one.exists(), "listing changes no file");
    let kept = s.store.read_report(".omp/loops/archived/aaa-a.report.md");
    assert_eq!(kept.expect("kept"), REPORT);
}

#[test]
fn char_goal_memory_a_memory_file_that_is_gone_is_not_made_again() {
    use lucid_jobs::goal_memory::finish_goal_memory;
    let s = Scratch::new();
    let mem = s.store.start_memory("m1", "g", "c", None).expect("memory");
    fs::remove_file(&mem.path).expect("gone");
    finish_goal_memory(Some(&mem), "z");
    assert!(!mem.path.exists());
}

#[test]
fn char_goal_memory_names_with_folders_dots_or_a_length_no_system_takes_write_nothing() {
    let s = Scratch::new();
    let long = "x".repeat(4096);
    for id in [
        "../x",
        "a/b",
        "a\\b",
        "archived/x",
        "/x",
        "a/../b",
        "a\0b",
        &long,
    ] {
        assert!(
            s.store.start_memory(id, "g", "c", None).is_err(),
            "{id:.20}"
        );
        assert!(s.store.save_report(id, "g", "x").is_err(), "{id:.20}");
        assert!(s.store.save_preflight_report(id, "g", "x").is_err());
    }
    let names: Vec<_> = fs::read_dir(&s.loops).expect("loops").collect();
    assert_eq!(names.len(), 1, "only the archive, no temp file left");
    assert_eq!(s.rels(Shelf::Archived).len(), 0);
}

#[test]
fn ts_goal_memory_a_file_with_a_second_name_is_not_written() {
    let s = Scratch::new();
    for (name, text) in [
        ("run-log.jsonl", ""),
        ("aaa-some-goal.report.md", "keep"),
        ("m1-some-goal.md", MEMORY),
    ] {
        fs::write(s.out.join(name), text).expect("outside");
        fs::hard_link(s.out.join(name), s.loops.join(name)).expect("link");
    }
    assert!(s.store.append_run_log(&record("a", 1.0)).is_err());
    assert!(s.store.save_report("aaa", "Some goal", REPORT).is_err());
    assert!(
        s.store
            .archive_report(".omp/loops/aaa-some-goal.report.md")
            .is_err()
    );
    assert!(s.store.resume(".omp/loops/m1-some-goal.md").is_err());
    assert_eq!(read(&s.out.join("run-log.jsonl")), "");
    assert_eq!(read(&s.out.join("aaa-some-goal.report.md")), "keep");
    assert_eq!(read(&s.out.join("m1-some-goal.md")), MEMORY);
}

#[cfg(unix)]
mod links {
    use super::*;
    use lucid_jobs::goal_memory::{append_goal_iteration, finish_goal_memory};
    use lucid_jobs::goal_verdict::GoalVerdict;
    use std::os::unix::fs::symlink;

    fn verdict() -> GoalVerdict {
        GoalVerdict {
            done: false,
            reason: "y".to_owned(),
        }
    }

    #[test]
    fn ts_goal_memory_a_linked_report_is_not_read_or_listed() {
        let s = Scratch::new();
        fs::write(s.out.join("x.report.md"), REPORT).expect("outside");
        symlink(s.out.join("x.report.md"), s.loops.join("aaa-x.report.md")).expect("link");
        assert!(s.store.read_report(".omp/loops/aaa-x.report.md").is_err());
        assert_eq!(s.rels(Shelf::Active).len(), 0);
    }

    #[test]
    fn ts_goal_memory_a_linked_loops_folder_is_not_read_listed_or_written() {
        let s = Scratch::new();
        fs::remove_dir_all(&s.loops).expect("remove");
        fs::write(s.out.join("aaa-x.report.md"), REPORT).expect("report");
        fs::write(s.out.join("m1-some-goal.md"), MEMORY).expect("memory");
        symlink(&s.out, &s.loops).expect("link");
        assert!(s.store.read_report(".omp/loops/aaa-x.report.md").is_err());
        assert_eq!(s.rels(Shelf::Active).len(), 0);
        assert_eq!(s.store.list_resumable().len(), 0);
        assert!(s.store.save_report("bbb", "Other", REPORT).is_err());
        assert_eq!(fs::read_dir(&s.out).expect("outside").count(), 2);
    }

    #[test]
    fn ts_goal_memory_a_linked_omp_folder_is_not_written() {
        let s = Scratch::new();
        fs::remove_dir_all(s.ws.join(".omp")).expect("remove");
        symlink(&s.out, s.ws.join(".omp")).expect("link");
        assert!(s.store.start_memory("m1", "Some goal", "c", None).is_err());
        assert!(!s.out.join("loops").exists());
    }

    #[test]
    fn char_goal_memory_a_linked_omp_folder_is_allowed_in_the_home_folder() {
        let s = Scratch::new();
        fs::remove_dir_all(s.ws.join(".omp")).expect("remove");
        symlink(&s.out, s.ws.join(".omp")).expect("link");
        let other = s.store.clone().with_home(&s.out);
        assert!(other.save_report("a", "g", REPORT).is_err(), "not the home");
        // The home folder may itself be reached through a link.
        let alias = s.base.join("alias");
        symlink(&s.ws, &alias).expect("alias");
        let store = s.store.clone().with_home(&alias);
        let mem = store.start_memory("m1", "g", "c", None).expect("memory");
        finish_goal_memory(Some(&mem), "z");
        assert!(read(&s.out.join("loops").join("m1-g.md")).ends_with("## Result\nz\n"));
        // Below `.omp` a link is refused there too.
        fs::rename(s.out.join("loops"), s.out.join("moved")).expect("move");
        symlink(s.out.join("moved"), s.out.join("loops")).expect("link");
        assert!(store.save_report("a", "g", REPORT).is_err());
    }

    #[test]
    fn ts_goal_memory_reports_are_not_written_through_a_link() {
        let s = Scratch::new();
        fs::write(s.out.join("keep.txt"), "keep").expect("outside");
        for name in ["aaa-some-goal.report.md", "aaa-some-goal.preflight.md"] {
            symlink(s.out.join("keep.txt"), s.loops.join(name)).expect("link");
        }
        assert!(s.store.save_report("aaa", "Some goal", REPORT).is_err());
        assert!(
            s.store
                .save_preflight_report("aaa", "Some goal", "p")
                .is_err()
        );
        assert_eq!(read(&s.out.join("keep.txt")), "keep");
    }

    #[test]
    fn ts_goal_memory_resume_refuses_a_linked_memory_file() {
        let s = Scratch::new();
        fs::write(s.out.join("m.md"), MEMORY).expect("outside");
        symlink(s.out.join("m.md"), s.loops.join("m1-some-goal.md")).expect("link");
        assert!(s.store.resume(".omp/loops/m1-some-goal.md").is_err());
        assert_eq!(read(&s.out.join("m.md")), MEMORY);
        assert_eq!(s.store.list_resumable().len(), 0);
    }

    #[test]
    fn ts_goal_memory_the_run_log_is_not_read_or_appended_through_a_link() {
        let s = Scratch::new();
        fs::write(s.out.join("log.jsonl"), "").expect("outside");
        let log = s.loops.join("run-log.jsonl");
        symlink(s.out.join("log.jsonl"), &log).expect("link");
        assert!(s.store.append_run_log(&record("a", 1.0)).is_err());
        assert_eq!(s.store.read_run_log().len(), 0);
        // A link to nothing is not made into a file either.
        fs::remove_file(&log).expect("remove");
        symlink(s.out.join("new.jsonl"), &log).expect("link");
        assert!(s.store.append_run_log(&record("a", 1.0)).is_err());
        assert!(!s.out.join("new.jsonl").exists());
        assert_eq!(read(&s.out.join("log.jsonl")), "");
    }

    #[test]
    fn ts_goal_memory_a_workspace_reached_through_a_link_works() {
        let s = Scratch::new();
        let alias = s.out.join("alias");
        symlink(&s.ws, &alias).expect("link");
        let store = GoalStore::new(&alias);
        let rel = store
            .save_report("aaa", "Some goal", REPORT)
            .expect("saved");
        assert_eq!(store.read_report(&rel).expect("read"), REPORT);
    }

    #[test]
    fn ts_goal_memory_a_linked_archive_is_not_listed_filled_or_emptied() {
        let s = Scratch::new();
        fs::remove_dir(s.loops.join("archived")).expect("remove");
        fs::write(s.out.join("bbb-x.report.md"), REPORT).expect("outside");
        symlink(&s.out, s.loops.join("archived")).expect("link");
        s.active("aaa-x.report.md", REPORT);
        assert_eq!(s.rels(Shelf::Archived).len(), 0);
        assert!(
            s.store
                .archive_report(".omp/loops/aaa-x.report.md")
                .is_err()
        );
        let outside = ".omp/loops/archived/bbb-x.report.md";
        assert!(s.store.restore_report(outside).is_err());
        assert!(s.store.delete_report(outside).is_err());
        assert_eq!(fs::read_dir(&s.out).expect("outside").count(), 1);
    }

    #[test]
    fn ts_goal_memory_iterations_are_not_written_through_a_swapped_file() {
        let s = Scratch::new();
        let mem = s
            .store
            .start_memory("m1", "Some goal", "c", None)
            .expect("memory");
        fs::write(s.out.join("keep.txt"), "keep").expect("outside");
        for hard in [false, true] {
            fs::remove_file(&mem.path).expect("remove");
            if hard {
                fs::hard_link(s.out.join("keep.txt"), &mem.path).expect("link");
            } else {
                symlink(s.out.join("keep.txt"), &mem.path).expect("link");
            }
            append_goal_iteration(Some(&mem), 1, "x", &verdict());
            finish_goal_memory(Some(&mem), "z");
            assert_eq!(read(&s.out.join("keep.txt")), "keep", "hard: {hard}");
        }
    }

    #[test]
    fn ts_goal_memory_iterations_are_not_written_once_the_loops_folder_is_a_link() {
        let s = Scratch::new();
        let mem = s
            .store
            .start_memory("m1", "Some goal", "c", None)
            .expect("memory");
        let moved = s.base.join("moved");
        fs::rename(&s.loops, &moved).expect("move");
        fs::write(moved.join("m1-some-goal.md"), "keep").expect("outside");
        symlink(&moved, &s.loops).expect("link");
        append_goal_iteration(Some(&mem), 1, "x", &verdict());
        finish_goal_memory(Some(&mem), "z");
        assert_eq!(read(&moved.join("m1-some-goal.md")), "keep");
    }

    #[test]
    fn char_goal_memory_a_socket_or_folder_is_no_loop_file() {
        let s = Scratch::new();
        // macOS allows about a hundred bytes for a socket's path.
        #[cfg(target_os = "linux")]
        let _socket =
            std::os::unix::net::UnixListener::bind(s.loops.join("s.report.md")).expect("socket");
        fs::create_dir(s.loops.join("d.report.md")).expect("folder");
        for name in ["s.report.md", "d.report.md"] {
            if !s.loops.join(name).exists() {
                continue;
            }
            let rel = format!(".omp/loops/{name}");
            assert!(s.store.read_report(&rel).is_err(), "{name}");
            assert!(s.store.archive_report(&rel).is_err(), "{name}");
            assert!(s.loops.join(name).exists(), "{name}");
        }
        assert_eq!(s.rels(Shelf::Active).len(), 0);
    }

    /// Everything under `dir`, with its text.
    fn tree(dir: &Path) -> Vec<(PathBuf, String)> {
        let mut all = Vec::new();
        for entry in fs::read_dir(dir).expect("folder") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                all.extend(tree(&path));
            } else {
                all.push((path.clone(), read(&path)));
            }
        }
        all.sort();
        all
    }

    /// Set when dropped, so a failed assertion ends the other thread too.
    struct Done(std::sync::atomic::AtomicBool);

    struct OnDrop<'a>(&'a Done);

    impl Drop for OnDrop<'_> {
        fn drop(&mut self) {
            self.0.0.store(true, Ordering::Relaxed);
        }
    }

    /// One folder on the way turns into a link and back while every call runs.
    #[test]
    fn char_goal_memory_a_folder_swapped_in_the_middle_leads_nowhere_else() {
        use std::time::{Duration, Instant};
        for swapped in [".omp", ".omp/loops", ".omp/loops/archived"] {
            let s = Scratch::new();
            // Outside, the same names with other texts.
            let there = s.out.join(".omp").join("loops");
            fs::create_dir_all(there.join("archived")).expect("outside");
            for (name, text) in [
                ("a-g.report.md", "OUTSIDE"),
                ("m-g.md", "# Goal loop: OUTSIDE\n"),
                ("run-log.jsonl", "OUTSIDE\n"),
                ("archived/a-g.report.md", "OUTSIDE"),
                ("archived/z-g.report.md", "OUTSIDE"),
            ] {
                fs::write(there.join(name), text).expect("outside file");
            }
            let before = tree(&s.out);
            let mem = s.store.start_memory("m", "g", "c", None).expect("memory");

            let done = Done(false.into());
            let swaps = AtomicU32::new(0);
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    let here = s.ws.join(swapped);
                    let aside = s.base.join("aside");
                    while !done.0.load(Ordering::Relaxed) {
                        if fs::rename(&here, &aside).is_err() {
                            continue;
                        }
                        if symlink(s.out.join(swapped), &here).is_ok() {
                            swaps.fetch_add(1, Ordering::Relaxed);
                            std::hint::spin_loop();
                            fs::remove_file(&here).expect("the link");
                        }
                        // The store may have made the folder anew in the gap.
                        let _ = fs::remove_dir_all(&here);
                        while fs::rename(&aside, &here).is_err() {
                            let _ = fs::remove_dir_all(&here);
                        }
                    }
                });
                let _done = OnDrop(&done);
                let until = Instant::now() + Duration::from_millis(400);
                let mut ok = 0;
                while Instant::now() < until {
                    let report = ".omp/loops/a-g.report.md";
                    let archived = ".omp/loops/archived/a-g.report.md";
                    ok += u32::from(s.store.save_report("a", "g", "inside").is_ok());
                    append_goal_iteration(Some(&mem), 1, "x", &verdict());
                    let _ = s.store.append_run_log(&record("a", 1.0));
                    let _ = s.store.resume(".omp/loops/m-g.md").map(|(_, prior)| {
                        assert!(!prior.contains("OUTSIDE"));
                    });
                    for rel in [report, archived] {
                        let text = s.store.read_report(rel).unwrap_or_default();
                        assert!(!text.contains("OUTSIDE"), "{swapped}");
                    }
                    let _ = s.store.archive_report(report);
                    for which in [Shelf::Active, Shelf::Archived] {
                        assert!(s.store.list_reports(9, which).iter().all(|r| r.id != "z"));
                    }
                    let _ = s.store.restore_report(archived);
                    let _ = s.store.delete_report(".omp/loops/archived/z-g.report.md");
                    let _ = s.store.delete_report(archived);
                }
                assert!(ok > 0, "{swapped}: some calls got through");
            });
            assert!(swaps.load(Ordering::Relaxed) > 0, "{swapped}");
            assert_eq!(tree(&s.out), before, "{swapped}");
        }
    }
}

/// Links on Windows. A junction needs no privilege; a link to a file does, and is made where the user has it.
#[cfg(windows)]
mod junctions {
    use super::*;
    use std::os::windows::fs::symlink_file;

    fn junction(link: &Path, target: &Path) {
        // `cmd` takes a forward slash for a switch; the parts join with backslashes.
        let [link, target] = [link, target].map(|p| p.components().collect::<PathBuf>());
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .args([link, target])
            .output()
            .expect("cmd");
        assert!(made.status.success(), "{made:?}");
    }

    #[test]
    fn char_goal_memory_a_junction_on_the_way_is_refused() {
        for swapped in [".omp", ".omp/loops", ".omp/loops/archived"] {
            let s = Scratch::new();
            let there = s.out.join(".omp").join("loops");
            fs::create_dir_all(there.join("archived")).expect("outside");
            fs::write(there.join("a-g.report.md"), REPORT).expect("report");
            fs::write(there.join("m-g.md"), MEMORY).expect("memory");
            fs::write(there.join("archived").join("b-g.report.md"), REPORT).expect("archived");
            s.active("c-g.report.md", REPORT);
            fs::remove_dir_all(s.ws.join(swapped)).expect("remove");
            junction(&s.ws.join(swapped), &s.out.join(swapped));

            assert!(s.store.read_report(".omp/loops/a-g.report.md").is_err());
            assert!(s.store.resume(".omp/loops/m-g.md").is_err());
            assert_eq!(s.rels(Shelf::Archived).len(), 0, "{swapped}");
            for rel in [".omp/loops/a-g.report.md", ".omp/loops/c-g.report.md"] {
                assert!(s.store.archive_report(rel).is_err(), "{swapped}");
            }
            let archived = ".omp/loops/archived/b-g.report.md";
            assert!(s.store.restore_report(archived).is_err(), "{swapped}");
            assert!(s.store.delete_report(archived).is_err(), "{swapped}");
            if swapped != ".omp/loops/archived" {
                assert!(s.store.save_report("n", "g", "x").is_err(), "{swapped}");
                assert!(s.store.append_run_log(&record("a", 1.0)).is_err());
            }
            let count = |dir: &Path| fs::read_dir(dir).expect("outside").count();
            assert_eq!((count(&there), count(&there.join("archived"))), (3, 1));
        }
    }

    #[test]
    fn char_goal_memory_a_junction_named_like_a_loop_file_is_none() {
        let s = Scratch::new();
        for name in ["a-g.report.md", "run-log.jsonl"] {
            junction(&s.loops.join(name), &s.out);
        }
        assert!(s.store.read_report(".omp/loops/a-g.report.md").is_err());
        assert!(s.store.save_report("a", "g", "x").is_err());
        assert!(s.store.archive_report(".omp/loops/a-g.report.md").is_err());
        assert!(s.store.append_run_log(&record("a", 1.0)).is_err());
        assert_eq!(s.rels(Shelf::Active).len(), 0);
        assert_eq!(fs::read_dir(&s.out).expect("outside").count(), 0);
    }

    #[test]
    fn char_goal_memory_a_linked_omp_folder_is_allowed_in_the_home_folder() {
        let s = Scratch::new();
        fs::remove_dir_all(s.ws.join(".omp")).expect("remove");
        junction(&s.ws.join(".omp"), &s.out);
        assert!(
            s.store.save_report("a", "g", REPORT).is_err(),
            "not the home"
        );
        let store = s.store.clone().with_home(&s.ws);
        store.save_report("a", "g", REPORT).expect("saved");
        assert_eq!(read(&s.out.join("loops").join("a-g.report.md")), REPORT);
    }

    #[test]
    fn char_goal_memory_a_linked_file_is_not_opened() {
        let s = Scratch::new();
        let (log, report) = (s.out.join("log"), s.out.join("report"));
        fs::write(&log, "").expect("outside");
        fs::write(&report, REPORT).expect("outside");
        if symlink_file(&log, s.loops.join("run-log.jsonl")).is_err() {
            return; // no privilege to make one
        }
        symlink_file(&report, s.loops.join("a-g.report.md")).expect("link");
        symlink_file(s.out.join("new"), s.loops.join("n-g.report.md")).expect("link");
        assert!(s.store.append_run_log(&record("a", 1.0)).is_err());
        assert!(s.store.save_report("a", "g", "x").is_err());
        assert!(s.store.save_report("n", "g", "x").is_err());
        assert!(s.store.read_report(".omp/loops/a-g.report.md").is_err());
        assert!(s.store.archive_report(".omp/loops/a-g.report.md").is_err());
        assert_eq!(s.rels(Shelf::Active).len(), 0);
        assert_eq!(
            (read(&log), read(&report)),
            (String::new(), REPORT.to_owned())
        );
        assert!(!s.out.join("new").exists());
    }
}
