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
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use common::Tmp;
use lucid_workspace::agent_folder::*;

fn s(p: &Path) -> String {
    p.to_str().unwrap().to_owned()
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
    ) -> io::Result<()> {
        self.step("state", || {
            if self.state_fails {
                return Err(io::ErrorKind::StorageFull.into());
            }
            let mut state = self.state.lock().unwrap();
            let (settings, jobs) = &mut *state;
            change(settings, jobs);
            Ok(())
        })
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
    fn audit(&self, _: &FolderAudit) {}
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
            let root = s(t.path());
            let _unlock = Unlock(root.clone());
            let (from, wt) = project(&root);
            let new = s(&t.path().join("new"));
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
            let recovered = recover_folder_change(&engine);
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
    let root = s(t.path());
    let _unlock = Unlock(root.clone());
    let (from, _) = project(&root);
    let to = format!("{root}/app2");
    let mut engine = Engine::in_folder(&from).on(|_, name| {
        assert!(name != "journal landing done", "killed here");
    });
    let ran = catch_unwind(AssertUnwindSafe(|| {
        change(&from, &to, FolderMode::Copy, &engine)
    }));
    assert!(ran.is_err());
    engine.on = None;
    fs::remove_file(format!("{}/folder/AGENTS.md", stage_for(&to))).unwrap();
    engine.journal.lock().unwrap().as_mut().unwrap().phase = JournalPhase::Copying;
    let done = recover_folder_change(&engine).unwrap().done;
    assert!(done.contains("copy was removed"), "{done}");
    assert!(!there(&stage_for(&to)) && !there(&to));
    assert!(whole(&from));
}

#[test]
fn steps_a_copy_that_no_longer_matches_is_not_what_lucid_points_at() {
    let t = Tmp::new("steps");
    let root = s(t.path());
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
    let done = recover_folder_change(&engine).unwrap().done;
    assert!(done.contains(&to), "{done}");
    assert_eq!(engine.workspace(), from);
    assert_eq!(engine.journal(), None);
    assert!(whole(&from) && whole(&to));
}

#[test]
fn steps_a_change_waits_for_the_recovery_of_an_earlier_one() {
    let t = Tmp::new("steps");
    let root = s(t.path());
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
    let root = s(t.path());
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
    let done = recover_folder_change(&engine).unwrap().done;
    assert_eq!(read(&stage, "mine.txt"), "mine");
    assert!(done.contains(&stage), "{done}");
    assert_eq!(engine.journal(), None);
}

// ── a failed step ─────────────────────────────────────────────────────────

#[test]
fn steps_a_failed_state_write_after_a_copy_leaves_lucid_on_the_original() {
    let t = Tmp::new("steps");
    let root = s(t.path());
    let _unlock = Unlock(root.clone());
    let (from, wt) = project(&root);
    let to = format!("{root}/deep/app2");
    let mut engine = Engine::in_folder(&from).across().state_fails();
    let error = change(&from, &to, FolderMode::Move, &engine).unwrap_err();
    assert!(error.contains("Nothing changed"), "{error}");
    engine.state_fails = false;
    recover_folder_change(&engine);
    assert_eq!(engine.workspace(), from);
    assert_eq!(engine.journal(), None);
    assert!(whole(&from));
    assert!(!there(&format!("{root}/deep")), "the copy is gone");
    assert!(git(&wt, &["status"]).is_ok());
}

#[test]
fn steps_a_copy_that_cannot_be_taken_back_is_named_and_not_used() {
    let t = Tmp::new("steps");
    let root = s(t.path());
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
    recover_folder_change(&engine);
    assert_eq!(engine.workspace(), from);
    assert!(whole(&from));
}

#[test]
fn steps_a_copy_that_cannot_land_is_removed_read_only_folders_included() {
    let t = Tmp::new("steps");
    let root = s(t.path());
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
    let root = s(t.path());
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
    let root = s(t.path());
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
    let root = s(t.path());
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
    assert_eq!(done.worktrees_left, ["planted"]);
    assert!(git(&wt, &["status"]).is_ok());
}

#[test]
fn steps_a_moved_worktree_changes_only_a_record_that_names_it() {
    let t = Tmp::new("steps");
    let root = s(t.path());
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
        let root = s(t.path());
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
    let root = s(t.path());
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
    let root = s(t.path());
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
    let root = s(t.path());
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
    let root = s(t.path());
    let _unlock = Unlock(root.clone());
    let (from, _) = project(&root);
    set_mode(&from, 0o755);
    let to = format!("{root}/app2");
    let stage = stage_for(&to);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let modes = Arc::clone(&seen);
    let engine = Engine::in_folder(&from).on(move |_, name| {
        if name == "journal landing" {
            modes.lock().unwrap().push(mode(&stage));
        }
    });
    change(&from, &to, FolderMode::Copy, &engine).unwrap();
    assert_eq!(*seen.lock().unwrap(), [0o700]);
    assert_eq!(mode(&to), 0o755);
}
