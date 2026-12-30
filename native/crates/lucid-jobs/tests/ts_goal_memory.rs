// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `desktop/goal_memory.test.ts`, one Rust test per TS test, then `char_` tests for the branches it
//! does not reach: the run log, size and type limits, traversal and the permanent-delete guard.

use lucid_jobs::goal_memory::{
    GoalStore, MAX_RUN_LOG_BYTES, append_goal_iteration, finish_goal_memory, parse_goal_memory,
    summarize_report,
};
use lucid_jobs::goal_verdict::GoalVerdict;
use lucid_jobs::loop_runlog::LoopRunRecord;
use lucid_jobs::report_store::Shelf;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, UNIX_EPOCH};

/// A workspace in a fresh temp folder, removed on drop.
struct Scratch {
    ws: PathBuf,
    store: GoalStore,
}

impl Scratch {
    fn new() -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let ws = std::env::temp_dir().join(format!(
            "lucid-jobs-goalmem-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&ws);
        fs::create_dir_all(&ws).expect("temp workspace");
        let store = GoalStore::new(&ws);
        Self { ws, store }
    }

    fn loops(&self) -> PathBuf {
        self.ws.join(".omp").join("loops")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.ws);
    }
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).expect("read")
}

fn slashes(s: &str) -> String {
    s.replace('\\', "/")
}

fn not_yet(reason: &str) -> GoalVerdict {
    GoalVerdict {
        done: false,
        reason: reason.to_owned(),
    }
}

fn met(reason: &str) -> GoalVerdict {
    GoalVerdict {
        done: true,
        ..not_yet(reason)
    }
}

fn set_mtime(path: &Path, secs: u64) {
    fs::File::options()
        .write(true)
        .open(path)
        .expect("open")
        .set_modified(UNIX_EPOCH + Duration::from_secs(secs))
        .expect("set mtime");
}

#[test]
fn ts_goal_memory_writes_a_durable_markdown_record_under_omp_loops() {
    let s = Scratch::new();
    let mem = s
        .store
        .start_memory(
            "abc123",
            "Make auth tests pass",
            "npm test exits 0",
            Some("npm test"),
        )
        .expect("memory");
    assert!(slashes(&mem.rel).contains(".omp/loops/"), "{}", mem.rel);
    assert!(mem.path.exists());

    append_goal_iteration(
        Some(&mem),
        1,
        "Fixed the token parser.",
        &not_yet("1 test still failing"),
    );
    append_goal_iteration(
        Some(&mem),
        2,
        "Fixed the expiry check.",
        &met("all tests pass"),
    );
    finish_goal_memory(Some(&mem), "Goal met in 2 iterations: all tests pass");

    let md = read(&mem.path);
    for want in [
        "# Goal loop: Make auth tests pass",
        "- verify: `npm test`",
        "## Iteration 1",
        "**checker:** not yet",
        "## Iteration 2",
        "**checker:** condition met",
        "## Result",
        "Goal met in 2 iterations",
    ] {
        assert!(md.contains(want), "missing {want}\n{md}");
    }
}

#[test]
fn ts_goal_memory_null_memory_is_a_safe_no_op() {
    append_goal_iteration(None, 1, "x", &not_yet("y"));
    finish_goal_memory(None, "z");
}

#[test]
fn ts_goal_memory_path_is_confined_to_the_loops_root_for_a_hostile_goal() {
    let s = Scratch::new();
    let mem = s
        .store
        .start_memory("id", "../../etc/passwd evil", "c", None)
        .expect("memory");
    let path = slashes(&mem.path.to_string_lossy());
    assert!(path.contains("/.omp/loops/"), "{path}");
    assert!(!path.contains(".."), "{path}");
}

#[test]
fn ts_goal_memory_parse_extracts_params_and_progress() {
    let s = Scratch::new();
    let mem = s
        .store
        .start_memory("p1", "Fix the build", "make exits 0", Some("make"))
        .expect("memory");
    append_goal_iteration(
        Some(&mem),
        1,
        "tweaked the Makefile",
        &not_yet("still failing"),
    );
    finish_goal_memory(Some(&mem), "stopped: hit the cap");
    let parsed = parse_goal_memory(&read(&mem.path)).expect("parsed");
    assert_eq!(parsed.goal, "Fix the build");
    assert_eq!(parsed.condition, "make exits 0");
    assert_eq!(parsed.command.as_deref(), Some("make"));
    assert_eq!(parsed.iterations, 1);
    assert!(!parsed.succeeded);
}

#[test]
fn ts_goal_memory_parse_a_met_goal_is_not_resumable_and_junk_is_none() {
    let met =
        parse_goal_memory("# Goal loop: x\n\n## Result\nGoal met in 2 iterations: all pass\n")
            .expect("parsed");
    assert!(met.succeeded);
    assert_eq!(parse_goal_memory("just some markdown, not a loop"), None);
}

#[test]
fn ts_goal_memory_list_resumable_returns_only_the_stopped_loop() {
    let s = Scratch::new();
    let done = s
        .store
        .start_memory("aaa", "Done one", "c", None)
        .expect("memory");
    finish_goal_memory(Some(&done), "Goal met in 1 iteration: ok");
    let open = s
        .store
        .start_memory("bbb", "Open one", "c", Some("npm test"))
        .expect("memory");
    finish_goal_memory(Some(&open), "stopped: hit the cap");
    let goals: Vec<String> = s
        .store
        .list_resumable()
        .into_iter()
        .map(|l| l.goal)
        .collect();
    assert_eq!(goals, ["Open one"]);
}

#[test]
fn ts_goal_memory_resume_marks_and_returns_the_prior_content_and_rejects_traversal() {
    let s = Scratch::new();
    let mem = s
        .store
        .start_memory("r1", "Resume me", "c", None)
        .expect("memory");
    let (again, prior) = s.store.resume(&mem.rel).expect("resumed");
    assert_eq!(again.rel, mem.rel);
    assert!(prior.contains("Resume me"));
    assert!(read(&mem.path).contains("## Resumed"));
    assert!(s.store.resume("../../../etc/passwd").is_err());
    assert!(s.store.resume(".omp/loops/nope.md").is_err());
}

#[test]
fn ts_goal_memory_save_report_writes_beside_the_memory_file() {
    let s = Scratch::new();
    let rel = s
        .store
        .save_report(
            "rep1",
            "Make auth tests pass",
            "# After-Action Report: x\n\nbody\n",
        )
        .expect("saved");
    assert_eq!(
        slashes(&rel),
        ".omp/loops/rep1-make-auth-tests-pass.report.md"
    );
    assert!(read(&s.ws.join(&rel)).contains("After-Action Report"));
}

#[test]
fn ts_goal_memory_save_report_shares_the_memory_stem() {
    let s = Scratch::new();
    let mem = s
        .store
        .start_memory("stem9", "Fix the build", "c", None)
        .expect("memory");
    let rel = s
        .store
        .save_report("stem9", "Fix the build", "report")
        .expect("saved");
    assert_eq!(slashes(&mem.rel), ".omp/loops/stem9-fix-the-build.md");
    assert_eq!(slashes(&rel), ".omp/loops/stem9-fix-the-build.report.md");
}

#[test]
fn ts_goal_memory_save_report_a_hostile_goal_cannot_escape() {
    let s = Scratch::new();
    let rel = s
        .store
        .save_report("id", "../../etc/passwd evil", "x")
        .expect("saved");
    assert!(!rel.contains(".."), "{rel}");
    assert!(slashes(&rel).contains(".omp/loops/"), "{rel}");
}

#[test]
fn ts_goal_memory_summarize_report_pulls_goal_and_outcome() {
    let met = summarize_report(
        "# After-Action Report: Fix the auth flow\n\n**✅ Goal met** - all tests pass\n\n## Scoreboard\n",
    );
    assert_eq!(
        (met.goal.as_str(), met.outcome.as_str()),
        ("Fix the auth flow", "✅ Goal met")
    );
    let stopped = summarize_report(
        "# After-Action Report: Big job\n\n**⏹️ Stopped** - hit the iteration cap\n",
    );
    assert_eq!(stopped.outcome, "⏹️ Stopped");
    assert_eq!(summarize_report("not a report").goal, "loop");
}

#[test]
fn ts_goal_memory_list_reports_and_read_one_back() {
    let s = Scratch::new();
    assert_eq!(s.store.list_reports(50, Shelf::Active), []);
    s.store
        .save_report(
            "aaa",
            "First goal",
            "# After-Action Report: First goal\n\n**✅ Goal met** - done\n",
        )
        .expect("saved");
    s.store
        .save_report(
            "bbb",
            "Second goal",
            "# After-Action Report: Second goal\n\n**🛑 Cancelled** - stopped by you\n",
        )
        .expect("saved");
    let reports = s.store.list_reports(50, Shelf::Active);
    let mut ids: Vec<&str> = reports.iter().map(|r| r.id.as_str()).collect();
    ids.sort_unstable();
    assert_eq!(ids, ["aaa", "bbb"]);
    let one = reports.iter().find(|r| r.id == "aaa").expect("aaa");
    assert_eq!(one.goal, "First goal");
    assert_eq!(one.outcome, "✅ Goal met");
    let md = s.store.read_report(&one.rel).expect("read");
    assert!(md.contains("After-Action Report: First goal"));
    assert!(s.store.read_report("../../../etc/passwd").is_err());
}

#[test]
fn ts_goal_memory_archive_restore_delete_never_touches_an_active_report() {
    let s = Scratch::new();
    let count = |shelf| s.store.list_reports(50, shelf).len();
    let first = |shelf| s.store.list_reports(50, shelf)[0].rel.clone();
    let rel = s
        .store
        .save_report(
            "aaa",
            "Some goal",
            "# After-Action Report: Some goal\n\n**✅ Goal met** - done\n",
        )
        .expect("saved");
    assert_eq!((count(Shelf::Active), count(Shelf::Archived)), (1, 0));

    assert!(s.store.delete_report(&rel).is_err());
    assert_eq!(count(Shelf::Active), 1);

    s.store.archive_report(&rel).expect("archive");
    assert_eq!((count(Shelf::Active), count(Shelf::Archived)), (0, 1));
    let archived = first(Shelf::Archived);
    assert!(slashes(&archived).contains(".omp/loops/archived/"));

    s.store.restore_report(&archived).expect("restore");
    assert_eq!((count(Shelf::Active), count(Shelf::Archived)), (1, 0));

    s.store
        .archive_report(&first(Shelf::Active))
        .expect("archive again");
    s.store
        .delete_report(&first(Shelf::Archived))
        .expect("delete");
    assert_eq!((count(Shelf::Active), count(Shelf::Archived)), (0, 0));
}

#[test]
fn char_goal_memory_delete_takes_only_a_report_in_the_archive_stricter_than_the_original() {
    let s = Scratch::new();
    let rel = s.store.save_report("a", "g", "x").expect("saved");
    fs::create_dir_all(s.loops().join("archived")).expect("dir");
    let sneaky = ".omp/loops/archived/../a-g.report.md";
    assert!(s.store.delete_report(sneaky).is_err());
    assert!(s.ws.join(rel).exists(), "the active report survives");
    assert!(
        s.store
            .delete_report(".omp/loops/archived/missing.report.md")
            .is_err()
    );
}

#[test]
fn char_goal_memory_move_and_delete_refuse_paths_outside_the_loops_folder() {
    let s = Scratch::new();
    fs::write(s.ws.join("keep.txt"), "x").expect("write");
    for rel in ["keep.txt", "../outside", "", ".omp/loops/../../keep.txt"] {
        assert!(s.store.archive_report(rel).is_err(), "{rel}");
        assert!(s.store.restore_report(rel).is_err(), "{rel}");
        assert!(s.store.read_report(rel).is_err(), "{rel}");
    }
    assert!(s.ws.join("keep.txt").exists());
}

#[test]
fn char_goal_memory_summary_is_cut_at_1200_units() {
    let s = Scratch::new();
    let mem = s.store.start_memory("c", "g", "c", None).expect("memory");
    let long = format!("  {}\u{1F600}tail", "a".repeat(1199));
    append_goal_iteration(Some(&mem), 1, &long, &not_yet("r"));
    append_goal_iteration(Some(&mem), 2, "", &met("r"));
    let md = read(&mem.path);
    assert!(md.contains(&format!("{}\n\n**checker:**", "a".repeat(1199))));
    assert!(md.contains("## Iteration 2\n(no summary)\n\n**checker:** condition met · r\n\n"));
}

#[test]
fn char_goal_memory_reports_list_newest_first_up_to_the_limit() {
    let s = Scratch::new();
    for (id, secs) in [("old", 10), ("new", 30), ("mid", 20)] {
        let rel = s.store.save_report(id, "g", "x").expect("saved");
        set_mtime(&s.ws.join(rel), secs);
    }
    fs::create_dir(s.loops().join("dir.report.md")).expect("a folder named like a report");
    let ids: Vec<String> = s
        .store
        .list_reports(2, Shelf::Active)
        .into_iter()
        .map(|r| r.id)
        .collect();
    assert_eq!(ids, ["new", "mid"]);
    assert_eq!(s.store.list_reports(0, Shelf::Active), []);
}

fn record(id: &str, ts: f64) -> LoopRunRecord {
    LoopRunRecord {
        ts,
        id: id.to_owned(),
        goal: "g".to_owned(),
        outcome: "met".to_owned(),
        outcome_reason: "ok".to_owned(),
        iterations: 1.0,
        max_iters: 6.0,
        duration_ms: 1.0,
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
fn char_goal_memory_run_log_appends_and_reads_newest_first() {
    let s = Scratch::new();
    assert_eq!(s.store.read_run_log(), []);
    for (id, ts) in [("a", 2.0), ("b", 3.0), ("c", 1.0)] {
        s.store.append_run_log(&record(id, ts)).expect("append");
    }
    let ids: Vec<String> = s.store.read_run_log().into_iter().map(|r| r.id).collect();
    assert_eq!(ids, ["b", "a", "c"]);
    assert_eq!(read(&s.loops().join("run-log.jsonl")).lines().count(), 3);
}

#[test]
fn char_goal_memory_an_oversized_run_log_keeps_its_newest_lines() {
    let s = Scratch::new();
    s.store
        .append_run_log(&record("oldest", 9.0))
        .expect("append");
    let path = s.loops().join("run-log.jsonl");
    let cap = usize::try_from(MAX_RUN_LOG_BYTES).expect("cap");
    let mut body = read(&path);
    body.push_str(&"junk\n".repeat(cap / 5));
    fs::write(&path, body).expect("write");
    s.store
        .append_run_log(&record("newest", 1.0))
        .expect("append");
    let ids: Vec<String> = s.store.read_run_log().into_iter().map(|r| r.id).collect();
    assert_eq!(ids, ["newest"]);
}

#[cfg(unix)]
#[test]
fn char_goal_memory_a_relative_workspace_is_not_joined_twice() {
    let s = Scratch::new();
    let up = std::env::current_dir().expect("cwd").components().count() - 1;
    let relative = Path::new(&"../".repeat(up)).join(s.ws.strip_prefix("/").expect("absolute"));
    let store = GoalStore::new(&relative);
    let mem = store.start_memory("r", "g", "c", None).expect("memory");
    let real = s.loops().canonicalize().expect("loops");
    assert_eq!(mem.path, real.join("r-g.md"));
    assert_eq!(store.list_resumable().len(), 1);
}

#[cfg(unix)]
#[test]
fn char_goal_memory_a_fifo_never_blocks_a_read_or_an_append() {
    let s = Scratch::new();
    fs::create_dir_all(s.loops()).expect("dir");
    for name in ["run-log.jsonl", "x.report.md", "y.md"] {
        let status = std::process::Command::new("mkfifo")
            .arg(s.loops().join(name))
            .status()
            .expect("mkfifo");
        assert!(status.success(), "mkfifo {name}");
    }
    assert_eq!(s.store.read_run_log(), []);
    assert!(s.store.append_run_log(&record("a", 1.0)).is_err());
    assert_eq!(s.store.list_reports(50, Shelf::Active), []);
    assert_eq!(s.store.list_resumable(), []);
    assert!(s.store.read_report(".omp/loops/x.report.md").is_err());
    assert!(s.store.resume(".omp/loops/y.md").is_err());
}

#[cfg(unix)]
#[test]
fn char_goal_memory_refuses_linked_folders() {
    use std::os::unix::fs::symlink;
    let kept = ".omp/loops/archived/sub/3-g.report.md";
    for linked in [
        ".omp",
        ".omp/loops",
        ".omp/loops/archived",
        ".omp/loops/archived/sub",
    ] {
        let other = Scratch::new();
        let sub = other.loops().join("archived").join("sub");
        fs::create_dir_all(&sub).expect("sub");
        fs::write(sub.join("3-g.report.md"), "# kept").expect("report");

        let s = Scratch::new();
        let link = s.ws.join(linked);
        fs::create_dir_all(link.parent().expect("parent")).expect("parents");
        symlink(other.ws.join(linked), &link).expect("link");

        assert!(s.store.read_report(kept).is_err(), "{linked}");
        assert!(s.store.restore_report(kept).is_err(), "{linked}");
        assert!(s.store.delete_report(kept).is_err(), "{linked}");
        assert!(s.store.resume(kept).is_err(), "{linked}");
        assert_eq!(read(&sub.join("3-g.report.md")), "# kept", "{linked}");
    }
}

#[cfg(unix)]
#[test]
fn char_goal_memory_writes_and_lists_nothing_through_a_linked_folder() {
    use std::os::unix::fs::symlink;
    for linked in [".omp", ".omp/loops"] {
        let other = Scratch::new();
        other
            .store
            .start_memory("1", "g", "c", None)
            .expect("memory");
        other.store.save_report("1", "g", "# old").expect("report");
        other
            .store
            .append_run_log(&record("a", 1.0))
            .expect("run log");
        let memory = read(&other.loops().join("1-g.md"));
        let log = read(&other.loops().join("run-log.jsonl"));

        let s = Scratch::new();
        let link = s.ws.join(linked);
        fs::create_dir_all(link.parent().expect("parent")).expect("parents");
        symlink(other.ws.join(linked), &link).expect("link");

        assert!(s.store.start_memory("2", "g", "c", None).is_err());
        assert!(s.store.save_report("2", "g", "x").is_err());
        assert!(s.store.save_preflight_report("2", "g", "x").is_err());
        assert!(s.store.append_run_log(&record("b", 2.0)).is_err());
        assert!(s.store.archive_report(".omp/loops/1-g.report.md").is_err());
        assert_eq!(s.store.read_run_log(), []);
        assert_eq!(s.store.list_reports(50, Shelf::Active), []);
        assert_eq!(s.store.list_resumable(), []);
        assert_eq!(
            fs::read_dir(other.loops()).expect("loops").count(),
            3,
            "{linked}"
        );
        assert_eq!(read(&other.loops().join("1-g.md")), memory);
        assert_eq!(read(&other.loops().join("run-log.jsonl")), log);
    }
}

#[cfg(unix)]
#[test]
fn char_goal_memory_refuses_linked_files_and_follows_a_linked_workspace() {
    use std::os::unix::fs::symlink;
    let s = Scratch::new();
    fs::create_dir_all(s.loops()).expect("loops");
    let outside = s.ws.join("outside");
    let memory = s.store.start_memory("1", "g", "c", None).expect("memory");
    fs::remove_file(&memory.path).expect("make room for the link");
    let text = "# Goal loop: g\n\n- condition: c\n";
    fs::write(&outside, text).expect("outside");
    for name in ["1-g.md", "1-g.report.md", "run-log.jsonl"] {
        symlink(&outside, s.loops().join(name)).expect("link");
    }
    assert!(s.store.read_report(".omp/loops/1-g.report.md").is_err());
    assert!(s.store.resume(".omp/loops/1-g.md").is_err());
    assert!(s.store.append_run_log(&record("a", 1.0)).is_err());
    assert_eq!(s.store.read_run_log(), []);
    assert_eq!(s.store.list_reports(50, Shelf::Active), []);
    assert_eq!(s.store.list_resumable(), []);
    finish_goal_memory(Some(&memory), "goal met");
    assert_eq!(read(&outside), text);

    // The workspace is the user's choice: it may itself be a link.
    let chosen = Scratch::new();
    let via = s.ws.join("via");
    symlink(&chosen.ws, &via).expect("link");
    let store = GoalStore::new(&via);
    let rel = store.save_report("1", "g", "# T").expect("saved");
    assert_eq!(store.read_report(&rel).expect("read"), "# T");
}

#[test]
fn char_goal_memory_archive_and_restore_never_replace_a_report() {
    let s = Scratch::new();
    let rel = s.store.save_report("1", "g", "old").expect("saved");
    s.store.archive_report(&rel).expect("archived");
    let archived = ".omp/loops/archived/1-g.report.md";
    s.store.save_report("1", "g", "new").expect("saved again");
    for refused in [
        s.store.archive_report(&rel),
        s.store.restore_report(archived),
    ] {
        let kind = refused.expect_err("the name is taken").kind();
        assert_eq!(kind, std::io::ErrorKind::AlreadyExists);
    }
    assert_eq!(s.store.read_report(&rel).expect("active"), "new");
    assert_eq!(s.store.read_report(archived).expect("archived"), "old");
}

#[test]
fn char_goal_memory_move_and_delete_take_only_reports() {
    let s = Scratch::new();
    s.store.append_run_log(&record("a", 1.0)).expect("run log");
    let memory = s.store.start_memory("1", "g", "c", None).expect("memory");
    assert!(s.store.archive_report(".omp/loops/run-log.jsonl").is_err());
    assert!(s.store.archive_report(&memory.rel).is_err());
    assert_eq!(s.store.read_run_log().len(), 1);
    assert!(memory.path.exists());

    let archive = s.loops().join("archived");
    fs::create_dir_all(&archive).expect("archive");
    fs::write(archive.join("run-log.jsonl"), "x").expect("file");
    let rel = ".omp/loops/archived/run-log.jsonl";
    assert!(s.store.restore_report(rel).is_err());
    assert!(s.store.delete_report(rel).is_err());
    assert_eq!(read(&archive.join("run-log.jsonl")), "x");
}

#[test]
fn char_goal_memory_debug_leaves_out_the_goal() {
    let s = Scratch::new();
    let memory = s
        .store
        .start_memory("9", "rotate secret", "c", None)
        .expect("memory");
    let shown = format!("{memory:?}");
    assert!(!shown.contains("secret"), "{shown}");
}
