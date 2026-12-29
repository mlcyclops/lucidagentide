// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What a folder change leaves when it is stopped after any of its steps, when a step fails, and when
//! something else writes meanwhile. Real folders and real git, in temp folders.
#![cfg(unix)]
#![expect(clippy::unwrap_used, reason = "test helpers")]
mod common;

use std::fs;
use std::io;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use common::Tmp;
use lucid_workspace::agent_folder::*;

fn s(p: &Path) -> String {
    p.to_str().unwrap().to_owned()
}
/// The system's temp folder may be behind a link (macOS); git answers with real paths.
fn real(p: &Path) -> String {
    s(&fs::canonicalize(p).unwrap())
}
fn put(root: &str, rel: &str, text: &str) {
    let p = Path::new(root).join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}
fn read(root: &str, rel: &str) -> String {
    fs::read_to_string(Path::new(root).join(rel)).unwrap()
}
fn there(p: &str) -> bool {
    fs::symlink_metadata(p).is_ok()
}
fn mode(p: &str) -> u32 {
    fs::metadata(p).unwrap().permissions().mode() & 0o777
}
fn set_mode(p: &str, mode: u32) {
    fs::set_permissions(p, fs::Permissions::from_mode(mode)).unwrap();
}
fn git(cwd: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        // No maintenance that goes on in the background after a commit.
        .args(["-c", "maintenance.auto=false", "-c", "gc.auto=0"])
        .args(["-c", "user.email=t@t", "-c", "user.name=t"])
        .args(args)
        .current_dir(cwd)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    let text = |b: Vec<u8>| String::from_utf8(b).unwrap().trim().to_owned();
    if out.status.success() {
        Ok(text(out.stdout))
    } else {
        Err(text(out.stderr))
    }
}

/// Makes every folder of the test writable again, so the temp folder can be removed.
struct Unlock(String);
impl Drop for Unlock {
    fn drop(&mut self) {
        let _ = Command::new("chmod")
            .args(["-R", "u+rwX", &self.0])
            .status();
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Job(String);
impl FolderJob for Job {
    fn cwd(&self) -> &str {
        &self.0
    }
    fn move_to(&mut self, cwd: String) {
        self.0 = cwd;
    }
}

type On = Box<dyn Fn(&Engine, &str) + Send + Sync>;

/// The engine's edges in memory. `on` is called with the name of each host call before it runs
/// (`journal copying`) and after it has (`journal copying done`).
#[derive(Default)]
struct Engine {
    state: Mutex<(FolderState, Vec<Job>)>,
    journal: Mutex<Option<FolderJournal>>,
    lanes: Mutex<Vec<FolderLane>>,
    on: Option<On>,
    /// The new folder is on another volume.
    across: bool,
    state_fails: bool,
    /// The file all engines of the user lock; `None`: this engine is alone.
    lock: Option<PathBuf>,
}

impl Engine {
    fn in_folder(folder: &str) -> Engine {
        let engine = Engine::default();
        engine.set_state(folder);
        engine
    }
    fn set_state(&self, folder: &str) {
        let mut state = self.state.lock().unwrap();
        state.0.workspace = Some(folder.to_owned());
        state.0.recent_workspaces = Some(vec![folder.to_owned()]);
        state.1 = vec![Job(folder.to_owned())];
    }
    fn on(mut self, f: impl Fn(&Engine, &str) + Send + Sync + 'static) -> Engine {
        self.on = Some(Box::new(f));
        self
    }
    fn across(mut self) -> Engine {
        self.across = true;
        self
    }
    fn state_fails(mut self) -> Engine {
        self.state_fails = true;
        self
    }
    fn step<T>(&self, name: &str, run: impl FnOnce() -> T) -> T {
        let tell = |name: &str| {
            if let Some(on) = &self.on {
                on(self, name);
            }
        };
        tell(name);
        let out = run();
        tell(&format!("{name} done"));
        out
    }
    fn workspace(&self) -> String {
        self.state.lock().unwrap().0.workspace.clone().unwrap()
    }
    fn recents(&self) -> Vec<String> {
        let state = self.state.lock().unwrap();
        state.0.recent_workspaces.clone().unwrap()
    }
    fn journal(&self) -> Option<FolderJournal> {
        self.journal.lock().unwrap().clone()
    }
}

impl FolderHost for Engine {
    type Job = Job;
    fn lanes(&self) -> io::Result<Vec<FolderLane>> {
        self.step("lanes", || Ok(self.lanes.lock().unwrap().clone()))
    }
    fn main_folder(&self) -> io::Result<String> {
        Ok(self.workspace())
    }
    fn main_busy(&self) -> io::Result<Option<String>> {
        Ok(None)
    }
    fn hold_main(&self, work: &mut dyn FnMut()) -> io::Result<()> {
        work();
        Ok(())
    }
    fn restart_main(&self) {}
    fn load_settings(&self) -> io::Result<FolderState> {
        Ok(self.state.lock().unwrap().0.clone())
    }
    // state-begin
    fn update_state(
        &self,
        change: &mut dyn FnMut(&mut FolderState, &mut Vec<Job>),
    ) -> Result<(), SaveError> {
        self.step("state", || {
            if self.state_fails {
                return Err(io::ErrorKind::StorageFull.into());
            }
            let mut state = self.state.lock().unwrap();
            let (settings, jobs) = &mut *state;
            change(settings, jobs);
            Ok(())
        })
        .map_err(SaveError::NotStored)
    }
    // state-end
    fn rekey_sessions(&self, _: &dyn Fn(&str) -> Option<String>) -> io::Result<usize> {
        self.step("sessions", || Ok(0))
    }
    fn relocate_ledger(&self, _: &dyn Fn(&str) -> Option<String>) -> io::Result<()> {
        Ok(())
    }
    fn read_journal(&self) -> io::Result<Option<FolderJournal>> {
        Ok(self.journal())
    }
    fn write_journal(&self, journal: Option<&FolderJournal>) -> io::Result<()> {
        let phase = journal.map_or("clear", |j| j.phase.as_str());
        self.step(&format!("journal {phase}"), || {
            *self.journal.lock().unwrap() = journal.cloned();
            Ok(())
        })
    }
    fn places(&self) -> Option<Places> {
        let mut places = Places::host()?;
        places.temp = real(&std::env::temp_dir());
        Some(places)
    }
    fn lock(&self) -> io::Result<Option<FolderLock>> {
        match &self.lock {
            Some(file) => lock_folder_changes(file),
            None => fs::File::open("/dev/null").map(|f| Some(f.into())),
        }
    }
    fn audit(&self, _: &FolderAudit) {}
    fn job_folders(&self) -> io::Result<Vec<String>> {
        Ok(self
            .state
            .lock()
            .unwrap()
            .1
            .iter()
            .map(|j| j.0.clone())
            .collect())
    }
    fn set_journal_aside(&self) -> io::Result<()> {
        Ok(())
    }
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        let own = [from, to].iter().any(|p| s(p).contains(".lucid-"));
        if self.across && !own {
            return Err(io::ErrorKind::CrossesDevices.into());
        }
        self.step("rename", || fs::rename(from, to))
    }
}

fn change(
    from: &str,
    to: &str,
    mode: FolderMode,
    engine: &Engine,
) -> Result<FolderChangeView, String> {
    let request = FolderChangeRequest {
        from: from.to_owned(),
        to: to.to_owned(),
        mode,
        rewrite: true,
    };
    FolderChanges::default()
        .run(&request, engine)
        .map_err(|e| e.to_string())
}

/// A project with a git repository, a read-only folder and a linked worktree beside it.
fn project(root: &str) -> (String, String) {
    let from = s(&Path::new(root).join("old/app"));
    put(&from, "AGENTS.md", &format!("Work in {from}\n"));
    put(&from, "src/main.rs", "fn main() {}\n");
    put(&from, "cache/mod/lib.go", "package mod\n");
    git(&from, &["init", "-q", "-b", "main"]).unwrap();
    git(&from, &["add", "-A"]).unwrap();
    git(&from, &["commit", "-qm", "init"]).unwrap();
    let wt = s(&Path::new(root).join("side"));
    git(&from, &["worktree", "add", "-q", "-b", "side", &wt]).unwrap();
    set_mode(&s(&Path::new(&from).join("cache/mod")), 0o555);
    (from, wt)
}

fn whole(folder: &str) -> bool {
    ["AGENTS.md", "src/main.rs", "cache/mod/lib.go", ".git/HEAD"]
        .iter()
        .all(|rel| Path::new(folder).join(rel).is_file())
}

/// Everything beside the old and the new folder, by name.
fn names_in(dir: &str) -> Vec<String> {
    let Ok(all) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = all
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

// ── a stop after every step ───────────────────────────────────────────────

#[test]
fn steps_a_stop_anywhere_leaves_a_whole_folder_that_lucid_points_at() {
    for (kind, across) in [
        (FolderMode::Move, false),
        (FolderMode::Move, true),
        (FolderMode::Copy, false),
    ] {
        let mut stops = 0;
        for stop in 0.. {
            let t = Tmp::new("steps");
            let root = real(t.path());
            let _unlock = Unlock(root.clone());
            let (from, wt) = project(&root);
            let new = format!("{root}/new");
            let to = format!("{new}/app");
            let count = AtomicUsize::new(0);
            let last = Arc::new(Mutex::new(String::new()));
            let at = Arc::clone(&last);
            let mut engine = Engine::in_folder(&from).on(move |_, name| {
                name.clone_into(&mut at.lock().unwrap());
                assert!(count.fetch_add(1, Ordering::SeqCst) != stop, "killed here");
            });
            engine.across = across;
            let ran = catch_unwind(AssertUnwindSafe(|| change(&from, &to, kind, &engine)));
            if let Ok(done) = ran {
                done.unwrap();
                break;
            }
            stops += 1;
            let step = format!(
                "{} across {across}, stopped at: {}",
                kind.as_str(),
                last.lock().unwrap()
            );
            // The next start may be stopped as well: what recovery does can run twice.
            let count = AtomicUsize::new(0);
            engine.on = Some(Box::new(move |_, _| {
                assert!(
                    count.fetch_add(1, Ordering::SeqCst) != stop % 7,
                    "killed here"
                );
            }));
            let _ = catch_unwind(AssertUnwindSafe(|| recover_folder_change(&engine)));
            engine.on = None;
            let recovered = restart(&engine);
            let uses = engine.workspace();
            assert!(uses == from || uses == to, "{step}: {uses}");
            assert!(whole(&uses), "{step}: {uses} is not whole");
            if kind == FolderMode::Copy {
                assert_eq!(uses, from, "{step}");
            }
            if there(&to) {
                assert!(whole(&to), "{step}: a partial copy at the new folder");
            }
            assert_eq!(engine.journal(), None, "{step}");
            assert_eq!(engine.recents(), std::slice::from_ref(&uses), "{step}");
            assert!(
                names_in(&new).iter().all(|n| n == "app"),
                "{step}: {:?}",
                names_in(&new)
            );
            // The worktree belongs to the repository LUCID uses.
            let trees = git(&uses, &["worktree", "list"]).unwrap();
            assert!(trees.contains("[side]"), "{step}: {trees}");
            let common = git(&wt, &["rev-parse", "--git-common-dir"]);
            assert_eq!(common, Ok(format!("{uses}/.git")), "{step}");
            if kind == FolderMode::Copy && there(&to) && recovered.is_some() {
                assert_eq!(git(&to, &["worktree", "list"]).unwrap().lines().count(), 1);
            }
            // An old folder that is still on disk is named.
            if kind == FolderMode::Move && uses == to {
                let old: Vec<String> = names_in(&format!("{root}/old"));
                if let (Some(done), Some(old)) = (&recovered, old.first()) {
                    assert!(
                        done.done.contains(&format!("{root}/old/{old}")),
                        "{step}: {done:?}"
                    );
                }
            }
        }
        assert!(stops >= 12, "only {stops} stops");
    }
}

/// The stage folder as a stop in the middle of the copy leaves it.
#[test]
fn steps_a_stop_during_the_copy_removes_the_partial_copy_read_only_folders_included() {
    let t = Tmp::new("steps");
    let root = real(t.path());
    let _unlock = Unlock(root.clone());
    let (from, _) = project(&root);
    let to = format!("{root}/app2");
    let mut engine = Engine::in_folder(&from).on(|_, name| {
        assert!(name != "rename", "killed here");
    });
    let ran = catch_unwind(AssertUnwindSafe(|| {
        change(&from, &to, FolderMode::Copy, &engine)
    }));
    assert!(ran.is_err());
    engine.on = None;
    fs::remove_file(format!("{}/folder/AGENTS.md", stage_for(&to))).unwrap();
    engine.journal.lock().unwrap().as_mut().unwrap().phase = JournalPhase::Copying;
    let done = restart(&engine).unwrap().done;
    assert!(done.contains("copy was removed"), "{done}");
    assert!(!there(&stage_for(&to)) && !there(&to));
    assert!(whole(&from));
}

#[test]
fn steps_a_copy_that_no_longer_matches_is_not_what_lucid_points_at() {
    let t = Tmp::new("steps");
    let root = real(t.path());
    let _unlock = Unlock(root.clone());
    let (from, _) = project(&root);
    let to = format!("{root}/app2");
    let mut engine = Engine::in_folder(&from)
        .across()
        .on(|_, name| assert!(name != "journal commit done", "killed here"));
    let ran = catch_unwind(AssertUnwindSafe(|| {
        change(&from, &to, FolderMode::Move, &engine)
    }));
    assert!(ran.is_err());
    engine.on = None;
    put(&from, "later.txt", "work done after the stop");
    let done = restart(&engine).unwrap().done;
    assert!(done.contains(&to), "{done}");
    assert_eq!(engine.workspace(), from);
    assert_eq!(engine.journal(), None);
    assert!(whole(&from) && whole(&to));
}

#[test]
fn steps_a_change_waits_for_the_recovery_of_an_earlier_one() {
    let t = Tmp::new("steps");
    let root = real(t.path());
    let _unlock = Unlock(root.clone());
    let (from, _) = project(&root);
    let mut engine =
        Engine::in_folder(&from).on(|_, name| assert!(name != "rename done", "killed here"));
    let ran = catch_unwind(AssertUnwindSafe(|| {
        change(&from, &format!("{root}/moved"), FolderMode::Move, &engine)
    }));
    assert!(ran.is_err());
    engine.on = None;
    let before = engine.journal();
    let other = format!("{root}/other");
    put(&other, "x", "x");
    let refused = change(&other, &format!("{root}/other2"), FolderMode::Copy, &engine);
    assert!(refused.unwrap_err().contains("earlier folder change"));
    assert_eq!(engine.journal(), before);
    assert!(before.is_some());
}

// ── what is LUCID's to delete ─────────────────────────────────────────────

#[test]
fn steps_recovery_keeps_a_stage_folder_lucid_did_not_make() {
    let t = Tmp::new("steps");
    let root = real(t.path());
    let _unlock = Unlock(root.clone());
    let (from, _) = project(&root);
    let to = format!("{root}/app2");
    let stage = stage_for(&to);
    put(&stage, "mine.txt", "mine");
    let mut engine = Engine::in_folder(&from).on(|_, name| {
        assert!(name != "journal copying done", "killed here");
    });
    let ran = catch_unwind(AssertUnwindSafe(|| {
        change(&from, &to, FolderMode::Copy, &engine)
    }));
    assert!(ran.is_err());
    engine.on = None;
    let done = restart(&engine).unwrap().done;
    assert_eq!(read(&stage, "mine.txt"), "mine");
    assert!(done.contains(&stage), "{done}");
    assert_eq!(engine.journal(), None);
}

// ── a failed step ─────────────────────────────────────────────────────────

#[test]
fn steps_a_failed_state_write_after_a_copy_leaves_lucid_on_the_original() {
    let t = Tmp::new("steps");
    let root = real(t.path());
    let _unlock = Unlock(root.clone());
    let (from, wt) = project(&root);
    let to = format!("{root}/deep/app2");
    let mut engine = Engine::in_folder(&from).across().state_fails();
    let error = change(&from, &to, FolderMode::Move, &engine).unwrap_err();
    assert!(error.contains("Nothing changed"), "{error}");
    engine.state_fails = false;
    restart(&engine);
    assert_eq!(engine.workspace(), from);
    assert_eq!(engine.journal(), None);
    assert!(whole(&from));
    assert!(!there(&format!("{root}/deep")), "the copy is gone");
    assert!(git(&wt, &["status"]).is_ok());
}

#[test]
fn steps_a_copy_that_cannot_be_taken_back_is_named_and_not_used() {
    let t = Tmp::new("steps");
    let root = real(t.path());
    let _unlock = Unlock(root.clone());
    let (from, _) = project(&root);
    let to = format!("{root}/app2");
    let landed = to.clone();
    // Somebody writes into the new folder before the state is saved: it is not only ours any more.
    let mut engine = Engine::in_folder(&from)
        .across()
        .state_fails()
        .on(move |_, name| {
            if name == "state" {
                put(&landed, "theirs.txt", "theirs");
            }
        });
    let error = change(&from, &to, FolderMode::Move, &engine).unwrap_err();
    engine.on = None;
    let stage = stage_for(&to);
    assert!(error.contains(&stage), "{error}");
    assert!(error.contains("still uses"), "{error}");
    assert_eq!(read(&stage, "folder/theirs.txt"), "theirs");
    engine.state_fails = false;
    restart(&engine);
    assert_eq!(engine.workspace(), from);
    assert!(whole(&from));
}

#[test]
fn steps_a_copy_that_cannot_land_is_removed_read_only_folders_included() {
    let t = Tmp::new("steps");
    let root = real(t.path());
    let _unlock = Unlock(root.clone());
    let (from, _) = project(&root);
    let to = format!("{root}/chosen");
    fs::create_dir(&to).unwrap();
    let chosen = to.clone();
    let engine = Engine::in_folder(&from).on(move |_, name| {
        if name == "journal copying done" {
            put(&chosen, "theirs.txt", "theirs");
        }
    });
    let error = change(&from, &to, FolderMode::Copy, &engine).unwrap_err();
    assert!(error.contains("the partial copy was removed"), "{error}");
    assert!(!there(&stage_for(&to)));
    assert_eq!(names_in(&to), ["theirs.txt"]);
    assert!(whole(&from));
}

// ── one change at a time, one state update ────────────────────────────────

#[test]
fn steps_a_second_change_of_other_folders_waits_its_turn() {
    let t = Tmp::new("steps");
    let root = real(t.path());
    let (a, b) = (format!("{root}/a"), format!("{root}/b"));
    put(&a, "x", "a");
    put(&b, "x", "b");
    let changes = Arc::new(FolderChanges::default());
    let request = |from: &str, to: String| FolderChangeRequest {
        from: from.to_owned(),
        to,
        mode: FolderMode::Move,
        rewrite: false,
    };
    let second = Arc::new(Mutex::new(None));
    let (inner, answer) = (Arc::clone(&changes), Arc::clone(&second));
    let other = request(&b, format!("{root}/b2"));
    let engine = Engine::in_folder(&a).on(move |_, name| {
        if name == "journal renaming done" {
            let got = inner.run(&other, &Engine::in_folder(&other.from));
            *answer.lock().unwrap() = Some(got.map(|_| ()).map_err(|e| e.to_string()));
        }
    });
    changes
        .run(&request(&a, format!("{root}/a2")), &engine)
        .unwrap();
    let second = second.lock().unwrap().take().unwrap();
    assert!(
        second
            .unwrap_err()
            .contains("Another folder change is running")
    );
    assert_eq!(read(&b, "x"), "b");
}

#[test]
fn steps_a_settings_write_of_another_part_of_the_engine_is_kept() {
    let t = Tmp::new("steps");
    let root = real(t.path());
    let a = format!("{root}/a");
    put(&a, "x", "a");
    let engine = Engine::in_folder(&a).on(|engine, name| {
        if name == "state" {
            let mut state = engine.state.lock().unwrap();
            let recents = state.0.recent_workspaces.as_mut().unwrap();
            recents.push("/written/meanwhile".to_owned());
        }
    });
    let to = format!("{root}/a2");
    change(&a, &to, FolderMode::Move, &engine).unwrap();
    assert_eq!(engine.recents(), [to, "/written/meanwhile".to_owned()]);
}

// ── git worktrees ─────────────────────────────────────────────────────────

#[test]
fn steps_a_worktree_record_that_names_another_folder_writes_nothing_there() {
    let t = Tmp::new("steps");
    let root = real(t.path());
    let _unlock = Unlock(root.clone());
    let (from, wt) = project(&root);
    let planted = format!("{root}/planted");
    git(&from, &["worktree", "add", "-q", "-b", "planted", &planted]).unwrap();
    let victim = format!("{root}/victim");
    put(&victim, "x", "x");
    put(
        &from,
        ".git/worktrees/planted/gitdir",
        &format!("{victim}/.git\n"),
    );
    let to = format!("{root}/moved");
    let done = change(&from, &to, FolderMode::Move, &Engine::in_folder(&from)).unwrap();
    assert_eq!(names_in(&victim), ["x"]);
    assert_eq!(done.worktrees, Some(Worktrees::Repaired));
    assert!(
        git(&wt, &["status"]).is_ok(),
        "the real worktree is repaired"
    );

    // One that has a repository of its own keeps it, and the user is told.
    git(&victim, &["init", "-q"]).unwrap();
    let own = git(&victim, &["rev-parse", "--absolute-git-dir"]).unwrap();
    fs::rename(&own, format!("{root}/victim.git")).unwrap();
    let line = format!("gitdir: {root}/victim.git\n");
    put(&victim, ".git", &line);
    let again = format!("{root}/again");
    let done = change(&to, &again, FolderMode::Move, &Engine::in_folder(&to)).unwrap();
    assert_eq!(read(&victim, ".git"), line);
    assert_eq!(done.worktrees_left, std::slice::from_ref(&victim));
    assert!(git(&wt, &["status"]).is_ok());
}

#[test]
fn steps_a_moved_worktree_changes_only_a_record_that_names_it() {
    let t = Tmp::new("steps");
    let root = real(t.path());
    let _unlock = Unlock(root.clone());
    let (_, wt) = project(&root);
    let (other, _) = project(&format!("{root}/two"));
    let record = format!("{other}/.git/worktrees/side");
    let before = read(&record, "gitdir");
    put(&wt, ".git", &format!("gitdir: {record}\n"));
    change(
        &wt,
        &format!("{root}/side2"),
        FolderMode::Move,
        &Engine::in_folder(&wt),
    )
    .unwrap();
    assert_eq!(read(&record, "gitdir"), before);
}

#[test]
fn steps_worktrees_with_relative_paths_or_inside_the_folder_are_repaired() {
    for across in [false, true] {
        let t = Tmp::new("steps");
        let root = real(t.path());
        let _unlock = Unlock(root.clone());
        let (from, wt) = project(&root);
        let inside = format!("{from}/wt/inner");
        git(&from, &["worktree", "add", "-q", "-b", "inner", &inside]).unwrap();
        put(
            &from,
            ".git/worktrees/side/gitdir",
            "../../../../../side/.git\n",
        );
        put(
            &wt,
            ".git",
            "gitdir: ../side/../old/app/.git/worktrees/side\n",
        );
        assert!(git(&wt, &["status"]).is_ok(), "the fixture works");
        let to = format!("{root}/a/b/c");
        let mut engine = Engine::in_folder(&from);
        engine.across = across;
        let done = change(&from, &to, FolderMode::Move, &engine).unwrap();
        assert_eq!(done.leftover, None);
        assert_eq!(done.worktrees_left, Vec::<String>::new());
        for (tree, branch) in [(wt, "side"), (format!("{to}/wt/inner"), "inner")] {
            let head = git(&tree, &["rev-parse", "--abbrev-ref", "HEAD"]);
            assert_eq!(head.as_deref(), Ok(branch));
            let list = git(&to, &["worktree", "list"]).unwrap();
            assert!(list.contains(&tree), "{list}");
        }
        assert!(!there(&from));
    }
}

// ── the old folder of a move by copy ──────────────────────────────────────

#[test]
fn steps_a_link_is_not_moved_in_place_of_its_folder() {
    let t = Tmp::new("steps");
    let root = real(t.path());
    put(&format!("{root}/real"), "x", "x");
    let link = format!("{root}/link");
    symlink("real", &link).unwrap();
    let to = format!("{root}/sub/new");
    let engine = Engine::in_folder(&link);
    let error = change(&link, &to, FolderMode::Move, &engine).unwrap_err();
    assert!(error.contains("is a link"), "{error}");
    assert!(there(&link) && !there(&to));
    assert_eq!(engine.workspace(), link);
    change(&link, &to, FolderMode::Copy, &engine).unwrap();
    assert_eq!(read(&to, "x"), "x");
}

/// Moves by copy while `meanwhile` runs at host call `at`; the old folder must be kept.
fn kept_when(
    at: &'static str,
    meanwhile: impl Fn(&Engine, &str) + Send + Sync + 'static,
) -> String {
    let t = Tmp::new("steps");
    let root = real(t.path());
    let _unlock = Unlock(root.clone());
    let (from, _) = project(&root);
    symlink("src", format!("{from}/link")).unwrap();
    let to = format!("{root}/app2");
    let old = from.clone();
    let landed = to.clone();
    let once = AtomicUsize::new(0);
    let engine = Engine::in_folder(&from).across().on(move |engine, name| {
        if name == at && whole(&landed) && once.fetch_add(1, Ordering::SeqCst) == 0 {
            meanwhile(engine, &old);
        }
    });
    let done = change(&from, &to, FolderMode::Move, &engine).unwrap();
    assert!(whole(&from), "the old folder is kept under its name");
    assert!(!done.removed_old, "the answer says it was removed");
    assert_eq!(
        names_in(&format!("{root}/old")),
        ["app"],
        "nothing is left beside it"
    );
    done.leftover.unwrap().replace(&root, "")
}

#[test]
fn steps_the_old_folder_is_kept_when_a_lane_starts_in_it_during_the_copy() {
    let starts = |engine: &Engine, old: &str| {
        *engine.lanes.lock().unwrap() = vec![FolderLane {
            name: "L1".to_owned(),
            cwd: old.to_owned(),
            status: LaneStatus::Starting,
        }];
    };
    // Before the old folder is looked at, and as it is set aside.
    for at in ["sessions", "rename"] {
        let why = kept_when(at, starts);
        assert!(
            why.contains("lane") && why.contains("/old/app"),
            "{at}: {why}"
        );
    }
}

#[test]
fn steps_the_old_folder_is_kept_when_anything_in_it_changed() {
    let changes: [fn(&Engine, &str); 4] = [
        |_, old| put(old, "late.txt", "saved late"),
        |_, old| {
            fs::remove_file(format!("{old}/link")).unwrap();
            symlink("cache", format!("{old}/link")).unwrap();
        },
        |_, old| put(old, "src/.git", "gitdir: elsewhere\n"),
        |_, old| fs::remove_file(format!("{old}/link")).unwrap(),
    ];
    for change in changes {
        // The last moment: just before the old folder is set aside for its check.
        for at in ["sessions", "rename"] {
            let why = kept_when(at, change);
            assert!(why.contains("changed while it was copied"), "{at}: {why}");
        }
    }
}

#[test]
fn steps_a_move_by_copy_removes_read_only_folders_too() {
    let t = Tmp::new("steps");
    let root = real(t.path());
    let _unlock = Unlock(root.clone());
    let (from, _) = project(&root);
    let to = format!("{root}/app2");
    let done = change(
        &from,
        &to,
        FolderMode::Move,
        &Engine::in_folder(&from).across(),
    )
    .unwrap();
    assert_eq!(done.leftover, None);
    assert!(done.removed_old);
    assert_eq!(names_in(&format!("{root}/old")), Vec::<String>::new());
    assert_eq!(mode(&format!("{to}/cache/mod")), 0o555);
}

// ── privacy while the copy runs ───────────────────────────────────────────

#[test]
fn steps_the_folder_a_copy_is_built_in_is_private() {
    let t = Tmp::new("steps");
    let root = real(t.path());
    let _unlock = Unlock(root.clone());
    let (from, _) = project(&root);
    set_mode(&from, 0o755);
    let to = format!("{root}/app2");
    let stage = stage_for(&to);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let modes = Arc::clone(&seen);
    let engine = Engine::in_folder(&from).on(move |_, name| {
        if name == "rename" {
            modes.lock().unwrap().push(mode(&stage));
        }
    });
    change(&from, &to, FolderMode::Copy, &engine).unwrap();
    assert_eq!(*seen.lock().unwrap(), [0o700]);
    assert_eq!(mode(&to), 0o755);
}

// ── a stop, a drive that is away, and what recovery says ──────────────────

/// A repository with one commit at `folder`.
fn repo(folder: &str) {
    put(folder, "a.txt", "a\n");
    git(folder, &["init", "-q", "-b", "main"]).unwrap();
    git(folder, &["add", "-A"]).unwrap();
    git(folder, &["commit", "-qm", "init"]).unwrap();
}

/// Runs a change that is killed at the `nth` host call `at`, and gives the engine to start again with.
fn killed(
    from: &str,
    to: &str,
    mode: FolderMode,
    engine: Engine,
    (at, nth): (&'static str, usize),
) -> Engine {
    let seen = AtomicUsize::new(0);
    let mut engine = engine.on(move |_, name| {
        assert!(
            name != at || seen.fetch_add(1, Ordering::SeqCst) + 1 != nth,
            "killed here"
        );
    });
    let ran = catch_unwind(AssertUnwindSafe(|| change(from, to, mode, &engine)));
    assert!(ran.is_err(), "{at} {nth} was not reached");
    engine.on = None;
    engine.state_fails = false;
    assert!(engine.journal().is_some(), "killed without a journal");
    engine
}

/// Modes stop nobody who is root.
fn is_root() -> bool {
    let id = Command::new("id").arg("-u").output().unwrap();
    id.stdout == b"0\n"
}

/// The next start, whose answer the user sees.
fn restart(engine: &Engine) -> Option<Recovered> {
    let answer = recover_folder_change(engine);
    if let Some(answer) = &answer {
        recovery_shown(engine, answer).unwrap();
    }
    answer
}

fn recover(engine: &Engine) -> String {
    restart(engine).unwrap().done
}

#[test]
fn steps_a_worktree_made_in_the_new_folder_survives_recovery() {
    for (at, finished) in [("journal clear", true), ("journal commit done", false)] {
        let t = Tmp::new("steps");
        let root = real(t.path());
        let _unlock = Unlock(root.clone());
        let (from, _) = project(&root);
        let to = format!("{root}/new");
        let engine = killed(
            &from,
            &to,
            FolderMode::Copy,
            Engine::in_folder(&from),
            (at, 1),
        );
        assert_eq!(names_in(&format!("{to}/.git/worktrees")), [""; 0], "{at}");
        let mine = format!("{root}/mine");
        git(&to, &["worktree", "add", "-q", "--detach", &mine]).unwrap();
        // Without a commit nothing but the records differs.
        if finished {
            git(&mine, &["commit", "-q", "--allow-empty", "-m", "only here"]).unwrap();
        }
        let head = git(&mine, &["rev-parse", "HEAD"]).unwrap();
        let done = recover(&engine);
        assert!(done.contains("finished"), "{at}: {done}");
        assert_eq!(git(&mine, &["rev-parse", "HEAD"]), Ok(head), "{at}");
        assert_eq!(engine.journal(), None);
    }
}

#[test]
fn steps_recovery_waits_for_a_folder_that_may_be_on_a_drive_that_is_away() {
    // (mode, killed at, the copy goes to another volume, the folder whose drive is away)
    let cases = [
        (FolderMode::Move, ("rename done", 1), false, "vol"),
        (
            FolderMode::Move,
            ("journal committed done", 1),
            false,
            "vol",
        ),
        (FolderMode::Copy, ("rename", 1), false, "vol/new"),
        (
            FolderMode::Copy,
            ("journal copying done", 1),
            false,
            "vol/new",
        ),
        (FolderMode::Copy, ("rename", 1), false, "vol/old"),
        (
            FolderMode::Move,
            ("journal commit done", 1),
            true,
            "vol/new",
        ),
        (
            FolderMode::Move,
            ("journal commit done", 1),
            true,
            "vol/old",
        ),
        (
            FolderMode::Move,
            ("journal committed done", 1),
            true,
            "vol/new",
        ),
    ];
    for (mode, at, across, drive) in cases {
        let t = Tmp::new("steps");
        let root = real(t.path());
        let from = format!("{root}/vol/old/app");
        let to = format!("{root}/vol/new/app");
        repo(&from);
        fs::create_dir(format!("{root}/vol/new")).unwrap();
        let case = format!("{} {at:?} {across} {drive}", mode.as_str());
        let mut engine = Engine::in_folder(&from);
        engine.across = across;
        let engine = killed(&from, &to, mode, engine, at);
        let (drive, away) = (format!("{root}/{drive}"), format!("{root}/away"));
        let journal = engine.journal();
        let workspace = engine.workspace();
        fs::rename(&drive, &away).unwrap();
        let said = recover(&engine);
        assert!(said.contains("cannot find"), "{case}: {said}");
        assert!(said.contains(&from) && said.contains(&to), "{case}: {said}");
        assert_eq!(engine.journal(), journal, "{case}");
        assert_eq!(engine.workspace(), workspace, "{case}");
        let refused = change(&from, &to, mode, &engine).unwrap_err();
        assert!(!refused.is_empty(), "{case}");
        fs::rename(&away, &drive).unwrap();
        recover(&engine);
        assert_eq!(engine.journal(), None, "{case}");
        assert_eq!(read(&engine.workspace(), "a.txt"), "a\n", "{case}");
        assert!(!there(&stage_for(&to)), "{case}");
    }
}

#[test]
fn steps_a_folder_that_is_gone_for_good_does_not_block_changes_forever() {
    let t = Tmp::new("steps");
    let root = real(t.path());
    let (from, to) = (format!("{root}/old"), format!("{root}/new"));
    repo(&from);
    let engine = killed(
        &from,
        &to,
        FolderMode::Move,
        Engine::in_folder(&from),
        ("rename done", 1),
    );
    fs::remove_dir_all(&to).unwrap();
    let said = recover(&engine);
    assert!(said.contains(&format!("empty folder at {from}")), "{said}");
    fs::create_dir(&from).unwrap();
    recover(&engine);
    assert_eq!(engine.journal(), None);
}

#[test]
fn steps_an_interrupted_undo_does_not_wait_for_folders_it_removed() {
    // The state write fails, the copy is taken back, and the engine dies as it forgets the change.
    for across in [false, true] {
        let t = Tmp::new("steps");
        let root = real(t.path());
        let (from, to) = (format!("{root}/old"), format!("{root}/deep/er/new"));
        repo(&from);
        let mut engine = Engine::in_folder(&from).state_fails();
        engine.across = across;
        let engine = killed(&from, &to, FolderMode::Move, engine, ("journal clear", 1));
        let done = recover(&engine);
        assert!(!done.contains("cannot find"), "{done}");
        assert_eq!(engine.journal(), None);
        assert_eq!(engine.workspace(), from);
        assert_eq!(read(&from, "a.txt"), "a\n");
    }
}

#[test]
fn steps_a_stage_without_its_mark_is_named_whatever_the_step() {
    let t = Tmp::new("steps");
    let root = real(t.path());
    let (from, to) = (format!("{root}/old"), format!("{root}/new"));
    repo(&from);
    // Killed after the copy went back into the stage; the mark is gone.
    let engine = killed(
        &from,
        &to,
        FolderMode::Move,
        Engine::in_folder(&from).across().state_fails(),
        ("rename done", 2),
    );
    let stage = stage_for(&to);
    assert_eq!(engine.journal().unwrap().phase, JournalPhase::Commit);
    fs::remove_file(format!("{stage}/.lucid-folder-change")).unwrap();
    let done = recover(&engine);
    assert!(done.contains(&stage), "{done}");
    assert_eq!(read(&stage, "folder/a.txt"), "a\n");
    assert_eq!(engine.journal(), None);
}

#[test]
fn steps_a_stage_folder_that_cannot_be_removed_is_named() {
    let t = Tmp::new("steps");
    let root = real(t.path());
    let _unlock = Unlock(root.clone());
    let (from, to) = (format!("{root}/old"), format!("{root}/new"));
    repo(&from);
    let stage = stage_for(&to);
    let locks = stage.clone();
    let mut engine = Engine::in_folder(&from).on(move |_, name| {
        if name == "journal commit done" {
            set_mode(&locks, 0o500);
        }
    });
    if is_root() {
        return; // root may remove anything
    }
    let done = change(&from, &to, FolderMode::Copy, &engine).unwrap();
    assert_eq!(done.stage_left, Some(stage.clone()));
    engine.on = None;
    set_mode(&stage, 0o700);
    fs::remove_dir_all(&stage).unwrap();

    // The same at the next start.
    let to = format!("{root}/other");
    let engine = killed(
        &from,
        &to,
        FolderMode::Copy,
        engine,
        ("journal commit done", 1),
    );
    set_mode(&stage_for(&to), 0o500);
    let done = recover(&engine);
    assert!(done.contains(&stage_for(&to)), "{done}");
}

#[test]
fn steps_recovery_names_the_worktrees_and_files_it_could_not_change() {
    let t = Tmp::new("steps");
    let root = real(t.path());
    let _unlock = Unlock(root.clone());
    let (from, wt) = project(&root);
    put(&from, "locked/AGENTS.md", &format!("Work in {from}\n"));
    set_mode(&format!("{from}/locked"), 0o555);
    let to = format!("{root}/new");
    let engine = killed(
        &from,
        &to,
        FolderMode::Move,
        Engine::in_folder(&from),
        ("rename done", 1),
    );
    fs::rename(&wt, format!("{root}/away")).unwrap();
    let done = recover(&engine);
    assert!(done.contains(&wt), "{done}");
    if !is_root() {
        assert!(done.contains("locked/AGENTS.md"), "{done}");
    }
    assert_eq!(engine.workspace(), to);
}

#[test]
fn steps_a_drive_with_coarse_times_still_holds_the_same_copy() {
    // The seconds a file of the copy is off by, beyond the lost fraction.
    for (off, same) in [(0, true), (3, false)] {
        let t = Tmp::new("steps");
        let root = real(t.path());
        let (from, to) = (format!("{root}/old"), format!("{root}/new"));
        repo(&from);
        let engine = killed(
            &from,
            &to,
            FolderMode::Move,
            Engine::in_folder(&from).across(),
            ("journal commit done", 1),
        );
        let file = fs::OpenOptions::new()
            .write(true)
            .open(format!("{to}/a.txt"))
            .unwrap();
        let at = file.metadata().unwrap().modified().unwrap();
        let since = at.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(since + off))
            .unwrap();
        drop(file);
        let done = recover(&engine);
        let uses = if same { &to } else { &from };
        assert_eq!(&engine.workspace(), uses, "off by {off}: {done}");
        assert!(done.contains(&from) && done.contains(&to), "{done}");
    }
}

// ── worktrees and submodules, wherever they are ───────────────────────────

#[test]
fn steps_a_copy_that_would_share_a_worktree_is_refused() {
    let t = Tmp::new("steps");
    let root = real(t.path());
    let (from, to) = (format!("{root}/old"), format!("{root}/new"));
    repo(&from);
    let inner = format!("{from}/trees/y");
    git(&from, &["worktree", "add", "-q", "-b", "y", &inner]).unwrap();
    let engine = Engine::in_folder(&from);
    let refused = change(&from, &to, FolderMode::Copy, &engine).unwrap_err();
    assert!(refused.contains("trees/y"), "{refused}");
    // As git writes it with worktree.useRelativePaths.
    put(&inner, ".git", "gitdir: ../../.git/worktrees/y\n");
    assert!(git(&inner, &["status"]).is_ok(), "the fixture works");
    let refused = change(&from, &to, FolderMode::Copy, &engine).unwrap_err();
    assert!(refused.contains("trees/y"), "{refused}");
    // A link to a repository elsewhere.
    fs::remove_file(format!("{inner}/.git")).unwrap();
    symlink(format!("{from}/.git"), format!("{inner}/.git")).unwrap();
    let refused = change(&from, &to, FolderMode::Copy, &engine).unwrap_err();
    assert!(refused.contains("trees/y"), "{refused}");
    assert_eq!(names_in(&root), ["old"]);
    assert_eq!(engine.journal(), None);
    // What leads nowhere shares nothing.
    fs::remove_file(format!("{inner}/.git")).unwrap();
    put(&inner, ".git", "gitdir: gone\n");
    change(&from, &to, FolderMode::Copy, &engine).unwrap();
}

/// A repository at `folder` with a submodule at `sub`.
fn with_submodule(root: &str, folder: &str) {
    let lib = format!("{root}/lib");
    if !there(&lib) {
        repo(&lib);
    }
    repo(folder);
    let file = "protocol.file.allow=always";
    git(
        folder,
        &["-c", file, "submodule", "--quiet", "add", &lib, "sub"],
    )
    .unwrap();
}

#[test]
fn steps_a_submodule_moves_and_copies_with_its_repository_but_not_alone() {
    let t = Tmp::new("steps");
    let root = real(t.path());
    let from = format!("{root}/super");
    with_submodule(&root, &from);
    let sub = format!("{from}/sub");
    let alone = change(
        &sub,
        &format!("{root}/deep/er/alone"),
        FolderMode::Move,
        &Engine::in_folder(&sub),
    );
    assert!(alone.unwrap_err().contains("submodule"));
    assert!(git(&sub, &["status"]).is_ok());

    let copy = format!("{root}/copy");
    change(&from, &copy, FolderMode::Copy, &Engine::in_folder(&from)).unwrap();
    let own = git(&format!("{copy}/sub"), &["rev-parse", "--absolute-git-dir"]);
    assert_eq!(own, Ok(format!("{copy}/.git/modules/sub")));

    let to = format!("{root}/moved");
    let done = change(&from, &to, FolderMode::Move, &Engine::in_folder(&from)).unwrap();
    assert_eq!(done.worktrees_left, [""; 0]);
    assert!(git(&format!("{to}/sub"), &["status"]).is_ok());

    // A folder of the repository that holds the submodule: it is named.
    let holder = format!("{root}/holder");
    with_submodule(&root, &holder);
    git(&holder, &["mv", "sub", "libs"]).unwrap();
    fs::create_dir(format!("{holder}/in")).unwrap();
    git(&holder, &["mv", "libs", "in/sub"]).unwrap();
    let part = format!("{holder}/in");
    let to = format!("{root}/part/of/it");
    let done = change(&part, &to, FolderMode::Move, &Engine::in_folder(&part)).unwrap();
    assert_eq!(done.worktrees_left, [format!("{to}/sub")]);
}

#[test]
fn steps_a_worktree_that_is_away_during_a_move_is_named() {
    let t = Tmp::new("steps");
    let root = real(t.path());
    let (from, to) = (format!("{root}/old"), format!("{root}/new"));
    repo(&from);
    let (usb, away) = (format!("{root}/usb"), format!("{root}/away"));
    let wt = format!("{usb}/wt");
    git(&from, &["worktree", "add", "-q", "-b", "x", &wt]).unwrap();
    git(&from, &["worktree", "lock", &wt]).unwrap();
    fs::rename(&usb, &away).unwrap();
    let done = change(&from, &to, FolderMode::Move, &Engine::in_folder(&from)).unwrap();
    assert_eq!(done.worktrees_left, std::slice::from_ref(&wt));
    // What the answer tells the user to do works.
    fs::rename(&away, &usb).unwrap();
    assert!(git(&wt, &["status"]).is_err());
    git(&to, &["worktree", "repair", &wt]).unwrap();
    assert!(git(&wt, &["status"]).is_ok());

    // The other way round: the worktree moves while its repository is away.
    fs::rename(&to, &away).unwrap();
    let moved = format!("{root}/wt2");
    let done = change(&wt, &moved, FolderMode::Move, &Engine::in_folder(&wt)).unwrap();
    assert_eq!(done.worktrees_left, [moved]);
}

#[test]
fn steps_worktrees_deeper_in_a_moved_folder_are_repaired() {
    for across in [false, true] {
        let t = Tmp::new("steps");
        let root = real(t.path());
        let main = format!("{root}/main");
        repo(&main);
        // A worktree in a worktree, a repository beside its worktree, a bare one with its worktrees
        // and one whose worktree stays outside.
        let ws = format!("{root}/ws");
        git(&main, &["worktree", "add", "-q", "-b", "x", &ws]).unwrap();
        let add = |repo: &str, branch: &str, at: &str| {
            git(repo, &["worktree", "add", "-q", "-b", branch, at]).unwrap();
        };
        add(&ws, "y", &format!("{ws}/trees/y"));
        repo(&format!("{ws}/a"));
        add(&format!("{ws}/a"), "z", &format!("{ws}/a-z"));
        add(&format!("{ws}/a"), "out", &format!("{root}/out"));
        let bare = format!("{ws}/b/.bare");
        git(&ws, &["clone", "-q", "--bare", &main, &bare]).unwrap();
        put(&ws, "b/.git", "gitdir: ./.bare\n");
        add(&bare, "w", &format!("{ws}/b/w"));

        let to = format!("{root}/ws2");
        let mut engine = Engine::in_folder(&ws);
        engine.across = across;
        let done = change(&ws, &to, FolderMode::Move, &engine).unwrap();
        assert_eq!(done.leftover, None);
        assert_eq!(done.worktrees, Some(Worktrees::Repaired));
        assert_eq!(done.worktrees_left, [""; 0]);
        for repo in [main, format!("{to}/a"), format!("{to}/b/.bare")] {
            git(&repo, &["worktree", "prune", "--expire=now"]).unwrap();
        }
        for (tree, branch) in [
            (to.clone(), "x"),
            (format!("{to}/trees/y"), "y"),
            (format!("{to}/a-z"), "z"),
            (format!("{root}/out"), "out"),
            (format!("{to}/b/w"), "w"),
        ] {
            let head = git(&tree, &["rev-parse", "--abbrev-ref", "HEAD"]);
            assert_eq!(head.as_deref(), Ok(branch), "{tree}");
        }
    }
}

#[test]
fn steps_a_worktree_with_an_odd_name_is_repaired() {
    for name in ["with space", "tail ", "uni-ü", r"we\ird", "quo\"te"] {
        let t = Tmp::new("steps");
        let root = real(t.path());
        let (from, to) = (format!("{root}/old"), format!("{root}/{name}2/new"));
        repo(&from);
        let inside = format!("{from}/{name}");
        let beside = format!("{root}/{name}");
        git(&from, &["worktree", "add", "-q", "-b", "in", &inside]).unwrap();
        git(&from, &["worktree", "add", "-q", "-b", "out", &beside]).unwrap();
        let done = change(&from, &to, FolderMode::Move, &Engine::in_folder(&from)).unwrap();
        assert_eq!(done.worktrees_left, [""; 0], "{name}");
        for tree in [format!("{to}/{name}"), beside] {
            assert!(git(&tree, &["status"]).is_ok(), "{tree}");
        }
    }
}

// ── other engines ─────────────────────────────────────────────────────────

#[test]
fn steps_the_lock_is_held_from_the_first_step_to_the_last_and_during_recovery() {
    for (mode, across) in [
        (FolderMode::Move, false),
        (FolderMode::Move, true),
        (FolderMode::Copy, false),
    ] {
        let t = Tmp::new("steps");
        let root = real(t.path());
        let (from, to) = (format!("{root}/old"), format!("{root}/new"));
        repo(&from);
        let file = folder_lock_path(t.path());
        let held = file.clone();
        let started = AtomicUsize::new(0);
        let on = move |_: &Engine, name: &str| {
            if name.starts_with("journal") {
                started.store(1, Ordering::SeqCst);
            }
            if started.load(Ordering::SeqCst) == 1 {
                let free = lock_folder_changes(&held).unwrap().is_some();
                assert!(!free, "{name}: the lock is free");
            }
        };
        let mut engine = Engine::in_folder(&from).on(on);
        engine.across = across;
        engine.lock = Some(file.clone());
        change(&from, &to, mode, &engine).unwrap();
        assert!(lock_folder_changes(&file).unwrap().is_some(), "freed");
    }
}

/// While an engine moves a folder, every other one starts and takes the journal for its own.
#[test]
fn steps_an_engine_that_starts_during_a_change_leaves_it_alone() {
    let t = Tmp::new("steps");
    let root = real(t.path());
    let (from, to) = (format!("{root}/old"), format!("{root}/new"));
    repo(&from);
    let file = folder_lock_path(t.path());
    let other = file.clone();
    let (elsewhere, busy) = (format!("{root}/b"), Arc::new(AtomicUsize::new(0)));
    repo(&elsewhere);
    let seen = Arc::clone(&busy);
    let mut engine = Engine::in_folder(&from).across().on(move |engine, name| {
        let Some(journal) = engine.journal() else {
            return;
        };
        let mut second = Engine::in_folder(&elsewhere);
        second.lock = Some(other.clone());
        // Its own data root: it sees no journal, and must still wait.
        let error = change(
            &elsewhere,
            &format!("{elsewhere}2"),
            FolderMode::Copy,
            &second,
        )
        .unwrap_err();
        assert!(error.contains("Another LUCID"), "{name}: {error}");
        *second.journal.lock().unwrap() = Some(journal.clone());
        let answer = recover_folder_change(&second).unwrap();
        assert!(
            answer.done.contains("Nothing was changed"),
            "{name}: {answer:?}"
        );
        recovery_shown(&second, &answer).unwrap();
        assert_eq!(second.journal(), Some(journal), "{name}");
        seen.fetch_add(1, Ordering::SeqCst);
    });
    engine.lock = Some(file);
    let done = change(&from, &to, FolderMode::Move, &engine).unwrap();
    assert!(done.removed_old, "{done:?}");
    assert_eq!(read(&to, "a.txt"), "a\n");
    assert!(busy.load(Ordering::SeqCst) > 8, "too few looks");
}

/// Real threads: recoveries start all the time while folders are moved.
#[test]
fn steps_recoveries_that_race_a_move_lose_no_file() {
    const FILES: usize = 200;
    for _ in 0..10 {
        let t = Tmp::new("steps");
        let root = real(t.path());
        let (from, to) = (format!("{root}/old"), format!("{root}/new"));
        for n in 0..FILES {
            put(&from, &format!("d{}/f{n}", n % 7), "work");
        }
        let file = folder_lock_path(t.path());
        let journal = t.path().join("journal.json");
        let stored = journal.clone();
        // Both engines have the journal in one file.
        let mut a = Engine::in_folder(&from).across().on(move |engine, _| {
            write_folder_journal(engine.journal().as_ref(), &stored).unwrap();
        });
        a.lock = Some(file.clone());
        let over = AtomicUsize::new(0);
        let done = std::thread::scope(|scope| {
            scope.spawn(|| {
                while over.load(Ordering::SeqCst) == 0 {
                    let mut b = Engine::in_folder(&from);
                    b.lock = Some(file.clone());
                    // Read under no lock, as late as can be.
                    *b.journal.lock().unwrap() = read_folder_journal(&journal).unwrap();
                    if a.journal().is_some() {
                        recover_folder_change(&b);
                    }
                }
            });
            let done = change(&from, &to, FolderMode::Move, &a);
            over.store(1, Ordering::SeqCst);
            done
        });
        // The two may only have refused each other.
        let whole = if done.is_ok() { &to } else { &from };
        let count: usize = names_in(whole)
            .iter()
            .map(|d| names_in(&format!("{whole}/{d}")).len())
            .sum();
        assert_eq!(count, FILES, "{done:?}");
    }
}

/// Something removes files from the new folder after the copy has landed, at any moment.
#[test]
fn steps_the_old_folder_stays_while_the_new_one_is_not_whole() {
    let mut kept = 0;
    for nth in 0.. {
        let t = Tmp::new("steps");
        let root = real(t.path());
        let _unlock = Unlock(root.clone());
        let (from, _) = project(&root);
        let to = format!("{root}/app2");
        let landed = to.clone();
        let count = AtomicUsize::new(0);
        let at = Arc::new(Mutex::new(String::new()));
        let when = Arc::clone(&at);
        let engine = Engine::in_folder(&from).across().on(move |_, name| {
            if there(&landed) && count.fetch_add(1, Ordering::SeqCst) == nth {
                name.clone_into(&mut when.lock().unwrap());
                fs::remove_file(format!("{landed}/src/main.rs")).unwrap();
            }
        });
        let done = change(&from, &to, FolderMode::Move, &engine).unwrap();
        let at = at.lock().unwrap().clone();
        if at == "journal clear" {
            break; // the old folder went before
        }
        kept += 1;
        assert!(whole(&from), "{at}: {done:?}");
        assert!(!done.removed_old, "{at}");
        let why = done.leftover.unwrap();
        assert!(
            why.contains("not whole") && why.contains(&from),
            "{at}: {why}"
        );
        assert!(!why.contains("delete it yourself"), "{at}: {why}");
        assert_eq!(names_in(&format!("{root}/old")), ["app"], "{at}");
    }
    assert!(kept >= 10, "only {kept} moments");
}

#[test]
fn steps_a_file_written_into_the_old_folder_after_its_check_is_kept() {
    let t = Tmp::new("steps");
    let root = real(t.path());
    let (from, to) = (format!("{root}/old/app"), format!("{root}/new"));
    repo(&from);
    put(&from, "sub/b.txt", "b");
    let old = format!("{root}/old");
    let asked = AtomicUsize::new(0);
    let engine = Engine::in_folder(&from).across().on(move |_, name| {
        let aside = names_in(&old).into_iter().find(|n| n.contains("moved"));
        // The last question before the delete.
        if let ("lanes done", Some(aside)) = (name, aside) {
            asked.fetch_add(1, Ordering::SeqCst);
            put(&format!("{old}/{aside}"), "sub/late.txt", "late");
        }
    });
    let why = change(&from, &to, FolderMode::Move, &engine)
        .unwrap()
        .leftover
        .unwrap();
    let aside = names_in(&format!("{root}/old")).remove(0);
    assert!(why.contains(&aside), "{why}");
    let late = format!("{root}/old/{aside}/sub/late.txt");
    assert_eq!(fs::read_to_string(late).unwrap(), "late");
}

/// A process that runs until the test is over.
struct Sleeper(std::process::Child);
impl Sleeper {
    fn start() -> Sleeper {
        Sleeper(Command::new("sleep").arg("600").spawn().unwrap())
    }
}
impl Drop for Sleeper {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn steps_the_change_of_a_process_that_still_runs_is_left_alone() {
    let t = Tmp::new("steps");
    let root = real(t.path());
    let (from, to) = (format!("{root}/old"), format!("{root}/new"));
    repo(&from);
    let engine = killed(
        &from,
        &to,
        FolderMode::Copy,
        Engine::in_folder(&from),
        ("rename", 1),
    );
    let ours = engine.journal().unwrap();
    assert_eq!(ours.pid, Some(std::process::id()));
    assert!(ours.pid_started_at.is_some());
    let maker = Sleeper::start();
    let mut theirs = ours;
    theirs.pid = Some(maker.0.id());
    theirs.pid_started_at = None;
    *engine.journal.lock().unwrap() = Some(theirs.clone());
    let said = recover(&engine);
    assert!(said.contains("Another LUCID"), "{said}");
    let refused = change(&from, &to, FolderMode::Copy, &engine).unwrap_err();
    assert!(refused.contains("Another LUCID"), "{refused}");
    assert_eq!(engine.journal(), Some(theirs.clone()));
    assert!(there(&stage_for(&to)));
    // No process can be asked about: it cannot be told.
    theirs.pid = Some(0);
    *engine.journal.lock().unwrap() = Some(theirs.clone());
    let said = recover(&engine);
    assert!(said.contains("could not tell"), "{said}");
    assert_eq!(engine.journal(), Some(theirs.clone()));
    assert!(there(&stage_for(&to)));
    // Another process has the number now.
    theirs.pid = Some(maker.0.id());
    theirs.pid_started_at = Some(1_000_000);
    *engine.journal.lock().unwrap() = Some(theirs);
    let said = recover(&engine);
    assert!(said.contains("undone"), "{said}");
    assert!(!there(&stage_for(&to)));
    assert_eq!(engine.journal(), None);
}

#[test]
fn steps_a_journal_of_another_change_is_not_overwritten() {
    let t = Tmp::new("steps");
    let root = real(t.path());
    let (from, to) = (format!("{root}/old"), format!("{root}/new"));
    repo(&from);
    let engine = Engine::in_folder(&from).on(|engine, name| {
        if name == "rename" {
            engine.journal.lock().unwrap().as_mut().unwrap().id = Some("00000000000000ff".into());
        }
    });
    change(&from, &to, FolderMode::Copy, &engine).unwrap();
    let left = engine.journal().unwrap();
    assert_eq!(left.id.as_deref(), Some("00000000000000ff"));
    assert_eq!(left.phase, JournalPhase::Copying);
}

// ── recovery can be stopped, and its answer is not lost ───────────────────

#[test]
fn steps_recovery_can_run_again_until_its_answer_was_shown() {
    for at in [("journal commit done", 1), ("rename done", 1)] {
        let t = Tmp::new("steps");
        let root = real(t.path());
        let _unlock = Unlock(root.clone());
        let (from, wt) = project(&root);
        let to = format!("{root}/new");
        let engine = killed(
            &from,
            &to,
            FolderMode::Move,
            Engine::in_folder(&from).across(),
            at,
        );
        let first = recover_folder_change(&engine).unwrap();
        assert_eq!(engine.workspace(), to, "{at:?}: {first:?}");
        assert!(first.done.contains(&from), "{first:?}");
        let common = git(&wt, &["rev-parse", "--git-common-dir"]);
        assert_eq!(common, Ok(format!("{to}/.git")), "{at:?}");
        // The engine dies before the user has seen it.
        let again = recover_folder_change(&engine).unwrap();
        assert_eq!(again.done, first.done, "{at:?}");
        recovery_shown(&engine, &again).unwrap();
        assert_eq!(recover_folder_change(&engine), None);
    }
}

#[test]
fn steps_a_move_that_may_have_happened_names_both_folders() {
    let t = Tmp::new("steps");
    let root = real(t.path());
    let (from, to) = (format!("{root}/old"), format!("{root}/new"));
    repo(&from);
    let engine = killed(
        &from,
        &to,
        FolderMode::Move,
        Engine::in_folder(&from),
        ("rename done", 1),
    );
    put(&from, ".vscode/settings.json", "{}");
    let said = recover(&engine);
    assert!(said.contains(&from) && said.contains(&to), "{said}");
    assert!(!said.contains("as it was"), "{said}");
    assert_eq!(read(&to, "a.txt"), "a\n");
    assert_eq!(engine.workspace(), from);

    // Before the rename there is at most the empty folder the user chose.
    let (from, to) = (to, format!("{root}/empty"));
    fs::create_dir(&to).unwrap();
    let engine = killed(
        &from,
        &to,
        FolderMode::Move,
        Engine::in_folder(&from),
        ("rename", 1),
    );
    let away = format!("{root}/away");
    fs::rename(&from, &away).unwrap();
    let said = recover(&engine);
    assert!(said.contains("cannot find"), "{said}");
    assert_eq!(engine.workspace(), from);
    fs::rename(&away, &from).unwrap();
    let said = recover(&engine);
    assert!(said.contains("had not started"), "{said}");
}

#[test]
fn steps_a_stopped_recovery_asks_for_no_folder_to_be_deleted() {
    let t = Tmp::new("steps");
    let root = real(t.path());
    let (from, to) = (format!("{root}/old"), format!("{root}/new"));
    repo(&from);
    put(&from, "b.txt", "b");
    // (killed at, what `b.txt` in the new folder is by then)
    let cases = [
        ("journal commit done", None),
        ("journal commit done", Some("written after the stop")),
        ("journal committed done", None),
    ];
    for (at, text) in cases {
        let engine = Engine::in_folder(&from).across();
        let engine = killed(&from, &to, FolderMode::Move, engine, (at, 1));
        match text {
            Some(text) => put(&to, "b.txt", text),
            None => fs::remove_file(format!("{to}/b.txt")).unwrap(),
        }
        let said = recover(&engine);
        assert!(said.contains(&from) && said.contains(&to), "{said}");
        assert!(!said.contains("delete it yourself"), "{at}: {said}");
        fs::remove_dir_all(&to).unwrap();
    }
}

#[test]
fn steps_recovery_deletes_nothing_the_user_put_beside_or_into_the_copy() {
    // (killed at, what the user writes, below the stage folder)
    let cases = [
        ("journal commit done", "mine/notes.txt"),
        ("journal commit done", "notes.txt"),
        ("rename", "folder/notes.txt"),
        ("rename", "folder/a.txt"),
    ];
    for (at, rel) in cases {
        let t = Tmp::new("steps");
        let root = real(t.path());
        let (from, to) = (format!("{root}/old"), format!("{root}/new"));
        repo(&from);
        let engine = killed(
            &from,
            &to,
            FolderMode::Copy,
            Engine::in_folder(&from),
            (at, 1),
        );
        let stage = stage_for(&to);
        put(&stage, rel, "mine, and longer than the original");
        let said = recover(&engine);
        assert!(said.contains(&stage), "{rel}: {said}");
        assert_eq!(read(&stage, rel), "mine, and longer than the original");
        assert_eq!(read(&from, "a.txt"), "a\n");
    }
}

#[test]
fn steps_recovery_removes_the_temp_files_of_a_stopped_rewrite() {
    let t = Tmp::new("steps");
    let root = real(t.path());
    let _unlock = Unlock(root.clone());
    let (from, wt) = project(&root);
    let to = format!("{root}/new");
    let engine = killed(
        &from,
        &to,
        FolderMode::Move,
        Engine::in_folder(&from),
        ("journal committed done", 1),
    );
    let id = engine.journal().unwrap().id.unwrap();
    let tmp = |file: String| format!("{file}.lucid-repoint-{id}");
    let left = [tmp(format!("{to}/AGENTS.md")), tmp(format!("{wt}/.git"))];
    for file in &left {
        fs::write(file, "half").unwrap();
    }
    recover(&engine);
    for file in &left {
        assert!(!there(file), "{file}");
    }
    assert!(read(&to, "AGENTS.md").contains(&to));
    assert_eq!(git(&wt, &["status", "--porcelain"]).as_deref(), Ok(""));
}

// ── what may be copied and moved ──────────────────────────────────────────

#[test]
fn steps_a_copy_whose_git_would_work_elsewhere_is_refused() {
    let t = Tmp::new("steps");
    let root = real(t.path());
    let from = format!("{root}/old");
    repo(&from);
    repo(&format!("{from}/nested"));
    let settings = [
        (from.clone(), "config", from.clone()),
        (from.clone(), "config", "../../elsewhere".to_owned()),
        (format!("{from}/nested"), "config", format!("{from}/nested")),
        (from.clone(), "config.worktree", from.clone()),
    ];
    for (n, (repo, file, value)) in settings.iter().enumerate() {
        let path = format!("{repo}/.git/{file}");
        let before = fs::read_to_string(&path).ok();
        let set = ["config", "-f", &path, "core.worktree", value];
        git(&root, &set).unwrap();
        let to = format!("{root}/new{n}");
        let engine = Engine::in_folder(&from);
        let error = change(&from, &to, FolderMode::Copy, &engine).unwrap_err();
        assert!(error.contains("core.worktree"), "{n}: {error}");
        assert!(!there(&to) && !there(&stage_for(&to)), "{n}");
        match before {
            Some(text) => fs::write(&path, text).unwrap(),
            None => fs::remove_file(&path).unwrap(),
        }
    }
    // One that stays in the folder is the copy's own there.
    git(&from, &["config", "core.worktree", ".."]).unwrap();
    let to = format!("{root}/new");
    change(&from, &to, FolderMode::Copy, &Engine::in_folder(&from)).unwrap();
    put(&from, "a.txt", "unsaved");
    git(&to, &["reset", "-q", "--hard"]).unwrap();
    assert_eq!(read(&from, "a.txt"), "unsaved");
}

#[test]
fn steps_a_link_is_not_taken_as_the_new_folder() {
    let t = Tmp::new("steps");
    let root = real(t.path());
    let (from, real) = (format!("{root}/old"), format!("{root}/real"));
    repo(&from);
    fs::create_dir(&real).unwrap();
    let link = format!("{root}/link");
    symlink(&real, &link).unwrap();
    for (mode, across) in [
        (FolderMode::Move, false),
        (FolderMode::Move, true),
        (FolderMode::Copy, false),
    ] {
        let mut engine = Engine::in_folder(&from);
        engine.across = across;
        let error = change(&from, &link, mode, &engine).unwrap_err();
        assert!(
            error.contains("is a link") && error.contains("real"),
            "{error}"
        );
        // The user hears it before the change starts.
        let request = FolderChangeRequest {
            from: from.clone(),
            to: link.clone(),
            mode,
            rewrite: true,
        };
        let early = check_folder_change(&request, engine.places().as_ref());
        assert_eq!(early, Some(error));
    }
    // One that appears after the checks.
    let late = format!("{root}/late");
    let (target, name) = (real.clone(), late.clone());
    let engine = Engine::in_folder(&from).on(move |_, call| {
        if call == "journal copying done" {
            symlink(&target, &name).unwrap();
        }
    });
    let error = change(&from, &late, FolderMode::Copy, &engine).unwrap_err();
    assert!(error.contains("is a link"), "{error}");
    assert_eq!(names_in(&real), [""; 0]);
    assert!(there(&link) && there(&late));
}

#[test]
fn steps_a_folder_that_may_not_be_moved_says_which_rights_are_missing() {
    if is_root() {
        return;
    }
    let t = Tmp::new("steps");
    let root = real(t.path());
    let _unlock = Unlock(root.clone());
    let from = format!("{root}/shut/old");
    repo(&from);
    set_mode(&format!("{root}/shut"), 0o555);
    let to = format!("{root}/new");
    let error = change(&from, &to, FolderMode::Move, &Engine::in_folder(&from)).unwrap_err();
    assert!(error.contains("the right to write"), "{error}");
    assert!(!error.contains("Windows"), "{error}");
    assert_eq!(read(&from, "a.txt"), "a\n");
}

/// The journal holds real paths and the names the user gave; state under either follows.
#[test]
fn steps_recovery_follows_the_folder_under_both_of_its_names() {
    let t = Tmp::new("steps");
    let root = real(t.path());
    fs::create_dir(format!("{root}/real")).unwrap();
    symlink("real", format!("{root}/link")).unwrap();
    let (from, to) = (format!("{root}/link/old"), format!("{root}/link/new"));
    repo(&from);
    let real = format!("{root}/real/old");
    put(&from, "AGENTS.md", &format!("{from} and {real}\n"));
    for relinked in [false, true] {
        let engine = Engine::in_folder(&from);
        engine.state.lock().unwrap().0.recent_workspaces = Some(vec![from.clone(), real.clone()]);
        let engine = killed(&from, &to, FolderMode::Move, engine, ("rename done", 1));
        let journal = engine.journal().unwrap();
        assert_eq!(journal.from, real);
        assert_eq!(journal.typed.as_ref(), Some(&from));
        assert_eq!(journal.typed_to.as_ref(), Some(&to));
        if relinked {
            // The name leads somewhere else by now; the folder is where it was.
            fs::remove_file(format!("{root}/link")).unwrap();
            fs::create_dir_all(format!("{root}/other/new/precious")).unwrap();
            symlink("other", format!("{root}/link")).unwrap();
        }
        recover(&engine);
        let now = format!("{root}/real/new");
        assert_eq!(engine.workspace(), to);
        assert_eq!(engine.recents(), [to.clone(), now.clone()]);
        assert_eq!(read(&now, "AGENTS.md"), format!("{to} and {now}\n"));
        if !relinked {
            fs::rename(&now, &real).unwrap();
            put(&from, "AGENTS.md", &format!("{from} and {real}\n"));
        }
    }
}
