// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Moving a group from one engine to the other while the app runs.
//!
//! The TypeScript engine learns its part at its start and keeps it to its end. So a group moves between two runs of that
//! engine: the old one has ended before this program takes or gives a lock, and the new one starts after that. At no
//! moment do two programs own a group. What a client asks for in between is refused, and it is told so.
//!
//! A lock is for the state files of a group. A group without any is this program's without a lock, so other LUCIDs on the
//! data folder answer its routes as well.
//!
//! The whole engine ends, whichever group moves, and its other work with it. So a wish waits until the engine is not busy.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use lucid_base::common_lock::{FileLock, group_lock, shut_group_file};
use tokio::sync::watch;
use tokio::time::Instant;

use crate::log::{log, tell};
use crate::owners::{Owner, OwnerTable};

/// Between two questions to an engine that is busy.
const BUSY_AGAIN: Duration = Duration::from_millis(500);

/// After this time a change that waits is worth telling the user.
const LONG_WAIT: Duration = Duration::from_secs(60);

/// How often the lock files of the held groups are looked after.
const SHUT_EVERY: Duration = Duration::from_secs(5);

/// Another program that only looks whether a lock is free holds it for no longer.
const MOMENT: Duration = Duration::from_millis(250);

/// Starts with new owners before the last ones count again.
const TRIES: u8 = 2;

/// What follows from a start that failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NextStart {
    /// It has the same owners. No others are left to try.
    Same,
    /// It has the same owners once more: the first failure can have another reason, such as a program that ended the
    /// engine.
    Again,
    /// It has other owners.
    Others,
}

/// Which groups this program owns, and their locks.
#[derive(Debug)]
pub struct OwnerSwitch {
    wanted: watch::Receiver<OwnerTable>,
    serving: watch::Sender<OwnerTable>,
    /// What [`Self::settle`] makes real: the last wish, or what [`Self::fall_back`] chose when the engine did not start
    /// with that.
    goal: OwnerTable,
    /// The last owners the engine came up with.
    worked: Option<OwnerTable>,
    /// Starts that failed with `goal`.
    failed: u8,
    /// What the user is told once the engine is up.
    news: Option<String>,
    folder: PathBuf,
    held: BTreeMap<String, FileLock>,
}

impl OwnerSwitch {
    /// The locks lie in the data folder `folder`, where the TypeScript engine looks for them too. `wanted` says who is
    /// to own what. The second value says who does.
    pub fn new(
        folder: &Path,
        wanted: watch::Receiver<OwnerTable>,
    ) -> (Self, watch::Receiver<OwnerTable>) {
        let (serving, served) = watch::channel(wanted.borrow().clone());
        let goal = wanted.borrow().clone();
        let switch = Self {
            goal,
            worked: None,
            failed: 0,
            news: None,
            wanted,
            serving,
            folder: folder.to_owned(),
            held: BTreeMap::new(),
        };
        (switch, served)
    }

    /// Resolves when a new wish names other owners than the real ones and the engine is not `busy`. The user gets to know
    /// what a change waits for when that takes long.
    pub(crate) fn due<B, F, T>(&self, busy: B, tell: T) -> impl Future<Output = ()> + use<B, F, T>
    where
        B: Fn() -> F,
        F: Future<Output = Option<String>>,
        T: Fn(String),
    {
        let (mut wanted, serving) = (self.wanted.clone(), self.serving.subscribe());
        async move {
            while wanted.changed().await.is_ok() {
                let began = Instant::now();
                let (mut logged, mut told) = (false, false);
                loop {
                    let same = wanted.borrow_and_update().same_owners(&serving.borrow());
                    if same {
                        break;
                    }
                    let Some(why) = busy().await else { return };
                    if !logged {
                        logged = true;
                        log(format_args!("a group waits for its new owner: {why}"));
                    }
                    if !told && began.elapsed() >= LONG_WAIT {
                        told = true;
                        tell(format!(
                            "A change to the engine waits, because {why}. It is made as soon as the engine has nothing to \
                             do, or at the next start of LUCID."
                        ));
                    }
                    tokio::time::sleep(BUSY_AGAIN).await;
                }
            }
            // Nobody can want anything else any more.
            std::future::pending::<()>().await;
        }
    }

    /// Whether the wish of this moment names other owners than the real ones.
    pub(crate) fn wants_others(&self) -> bool {
        !self.wanted.borrow().same_owners(&self.serving.borrow())
    }

    /// The engine has come up with the owners that were settled last.
    pub(crate) fn worked(&mut self) {
        self.worked = Some(self.goal.clone());
        if let Some(news) = self.news.take() {
            tell(&news);
        }
    }

    /// After a start that failed for `reason`. The second one in a row makes the last owners that worked the ones to
    /// settle next, until there is a new wish, or those this program was built with when none have worked yet.
    pub(crate) fn fall_back(&mut self, reason: &str) -> NextStart {
        let last = self.worked.clone().unwrap_or_else(OwnerTable::embedded);
        if last.same_owners(&self.goal) {
            return NextStart::Same;
        }
        self.failed += 1;
        if self.failed < TRIES {
            return NextStart::Again;
        }
        self.goal = last;
        self.news = Some(format!(
            "The engine did not start with the changed settings, so LUCID goes on without the change. The reason: {reason}"
        ));
        NextStart::Others
    }

    /// Never resolves. While this program holds groups, it looks after the access rights of their lock files.
    pub(crate) fn keep_shut(&self) -> impl Future<Output = ()> + use<> {
        let folder = self.folder.clone();
        let held: Vec<String> = self.held.keys().cloned().collect();
        async move {
            while !held.is_empty() {
                tokio::time::sleep(SHUT_EVERY).await;
                for group in &held {
                    shut_group_file(&folder, group);
                }
            }
            std::future::pending::<()>().await;
        }
    }

    /// Makes the wanted owners the real ones. Only while no TypeScript engine runs. When it fails, nothing has changed.
    pub(crate) fn settle(&mut self) -> Result<OwnerTable, String> {
        let wish = self.wanted.borrow_and_update();
        if wish.has_changed() {
            self.goal = wish.clone();
            self.failed = 0;
            self.news = None;
        }
        drop(wish);
        let table = self.goal.clone();
        let mut taken = BTreeMap::new();
        // Only a group with state files has something to lock.
        let mine = |name: &str| {
            let mut groups = table.groups();
            groups.any(|g| g.name() == name && g.owner() == Owner::Rust && g.has_files())
        };
        for group in table.groups().filter(|g| mine(g.name())) {
            if self.held.contains_key(group.name()) {
                continue;
            }
            let place = self.folder.display();
            let lock = group_lock(&self.folder, group.name(), MOMENT)
                .map_err(|e| {
                    let name = group.name();
                    format!("the lock of the group {name} in {place} cannot be used: {e}")
                })?
                .ok_or_else(|| {
                    let name = group.name();
                    format!("another engine still holds the group {name} in {place}; quit every LUCID that uses this folder")
                })?;
            taken.insert(group.name().to_owned(), lock);
        }
        // Its own has ended. The engine of another LUCID keeps to its groups until its end, so nothing goes to this program
        // meanwhile. That engine takes its lock first and looks for the groups then, so one of the two sees the other.
        if !taken.is_empty()
            && let Some(which) = engine_that_runs(&self.folder)?
        {
            let place = self.folder.display();
            return Err(format!(
                "another LUCID {which} uses the data folder {place}; quit it first"
            ));
        }
        self.serving.send_replace(table.clone());
        self.held.retain(|name, _| mine(name));
        self.held.append(&mut taken);
        Ok(table)
    }
}

/// Which TypeScript engine holds its lock in `folder`: `engine-<port>` for one behind a program in front (`takeGroups`),
/// `alone-<n>` for one without a start line (`noGroupHeld`, both in `desktop/engine_owners.ts`).
fn engine_that_runs(folder: &Path) -> Result<Option<String>, String> {
    let locks = folder.join("locks");
    let unread = |e| format!("the folder {} cannot be read: {e}", locks.display());
    for file in std::fs::read_dir(&locks).map_err(unread)? {
        let name = file.map_err(unread)?.file_name();
        let group = name.to_str().and_then(|n| n.strip_suffix(".lock"));
        let which = group.and_then(|g| {
            let number = |n: &str| n.parse::<u32>().ok();
            if let Some(port) = g.strip_prefix("engine-") {
                number(port).map(|p| format!("on port {p}"))
            } else {
                number(g.strip_prefix("alone-")?).map(|_| "without a start line".to_owned())
            }
        });
        let (Some(group), Some(which)) = (group, which) else {
            continue;
        };
        let lock = group_lock(folder, group, MOMENT).map_err(|e| {
            format!(
                "the lock {group} in {} cannot be used: {e}",
                locks.display()
            )
        })?;
        if lock.is_none() {
            return Ok(Some(which));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABLE: &str = r#"{ "version": 1, "groups": [
        { "name": "a", "step": 1, "owner": "typescript", "routes": ["GET /a"],
          "files": [{ "file": "data:a.json", "by": ["a.ts"] }] },
        { "name": "b", "step": 1, "owner": "typescript", "routes": ["GET /b"],
          "files": [{ "file": "data:b.json", "by": ["b.ts"] }] },
        { "name": "c", "step": 1, "owner": "typescript", "routes": ["GET /c"], "files": [] }] }"#;

    fn free(folder: &Path, group: &str) -> bool {
        group_lock(folder, group, Duration::ZERO)
            .expect("a lock")
            .is_some()
    }

    #[tokio::test(start_paused = true)]
    async fn the_user_hears_once_what_a_change_waits_for() {
        let table = OwnerTable::from_json(TABLE).expect("a table");
        let (want, wanted) = watch::channel(table.clone());
        let (switch, _served) = OwnerSwitch::new(&std::env::temp_dir(), wanted);
        let (began, heard) = (Instant::now(), std::cell::RefCell::new(Vec::new()));
        let busy = || {
            let busy = began.elapsed() < LONG_WAIT * 3;
            std::future::ready(busy.then(|| "a test runs".to_owned()))
        };
        let due = switch.due(busy, |text| {
            heard.borrow_mut().push((began.elapsed().as_secs(), text));
        });
        want.send_replace(table.with_owners(r#"{ "a": "rust" }"#).expect("owners"));
        due.await;
        let heard = heard.into_inner();
        assert_eq!(heard.len(), 1, "{heard:?}");
        assert_eq!(heard[0].0, LONG_WAIT.as_secs());
        assert!(heard[0].1.contains("because a test runs"), "{heard:?}");
    }

    #[cfg(unix)]
    #[tokio::test(start_paused = true)]
    async fn the_holder_looks_after_the_rights_of_its_lock_file() {
        use std::os::unix::fs::PermissionsExt as _;
        let folder = std::env::temp_dir().join(format!("lks-{}", std::process::id()));
        let table = OwnerTable::from_json(TABLE).expect("a table");
        let table = table.with_owners(r#"{ "a": "rust" }"#).expect("owners");
        let (_want, wanted) = watch::channel(table);
        let (mut switch, _served) = OwnerSwitch::new(&folder, wanted);
        switch.settle().expect("free");
        let file = folder.join("locks/a.lock");
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).expect("chmod");
        let _ = tokio::time::timeout(SHUT_EVERY * 2, switch.keep_shut()).await;
        let mode = std::fs::metadata(&file)
            .expect("there")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0);
        assert!(!free(&folder, "a"));
        std::fs::remove_dir_all(&folder).expect("it is ours");
    }

    #[test]
    fn a_group_is_locked_exactly_while_it_is_owned() {
        let folder = std::env::temp_dir().join(format!("los-{}", std::process::id()));
        let table = OwnerTable::from_json(TABLE).expect("a table");
        let (want, wanted) = watch::channel(table.clone());
        let (mut switch, served) = OwnerSwitch::new(&folder, wanted);
        let owner = |path: &str| served.borrow().owner_of("GET", path);
        switch.settle().expect("nothing to lock");
        assert!(free(&folder, "a"), "it owns nothing");

        want.send_replace(table.with_owners(r#"{ "a": "rust" }"#).expect("owners"));
        assert_eq!(owner("/a"), Owner::Typescript, "not before it is settled");
        switch.settle().expect("free");
        assert!(!free(&folder, "a"), "locked");
        assert_eq!(owner("/a"), Owner::Rust);

        // Somebody else holds b: nothing changes, a stays with this program.
        let other = group_lock(&folder, "b", Duration::ZERO)
            .expect("a lock")
            .expect("free");
        want.send_replace(table.with_owners(r#"{ "b": "rust" }"#).expect("owners"));
        let why = switch.settle().expect_err("held");
        assert!(why.contains("still holds the group b"), "{why}");
        assert!(!free(&folder, "a"), "kept");
        assert_eq!((owner("/a"), owner("/b")), (Owner::Rust, Owner::Typescript));

        drop(other);
        // The engine of another LUCID runs: the same.
        let other = group_lock(&folder, "engine-5320", Duration::ZERO)
            .expect("a lock")
            .expect("free");
        let why = switch.settle().expect_err("somebody else is there");
        assert!(why.contains("another LUCID on port 5320"), "{why}");
        assert!(free(&folder, "b") && !free(&folder, "a"), "as before");

        drop(other);
        switch.settle().expect("free now");
        assert!(free(&folder, "a"), "given back");
        assert!(!free(&folder, "b"), "taken");
        drop(switch);
        assert!(free(&folder, "b"), "it goes with the program");
        std::fs::remove_dir_all(&folder).expect("it is ours");
    }

    #[test]
    fn a_group_without_state_files_is_owned_beside_another_lucid() {
        let folder = std::env::temp_dir().join(format!("lnf-{}", std::process::id()));
        let table = OwnerTable::from_json(TABLE).expect("a table");
        let table = table.with_owners(r#"{ "c": "rust" }"#).expect("owners");
        let (_want, wanted) = watch::channel(table);
        let (mut switch, served) = OwnerSwitch::new(&folder, wanted);
        // The engine of another LUCID runs on the folder.
        let _other = group_lock(&folder, "engine-5320", Duration::ZERO)
            .expect("a lock")
            .expect("free");
        switch.settle().expect("nothing to lock");
        assert_eq!(served.borrow().owner_of("GET", "/c"), Owner::Rust);
        assert!(free(&folder, "c"), "the next LUCID owns it as well");
        std::fs::remove_dir_all(&folder).expect("it is ours");
    }

    #[test]
    fn an_engine_without_a_start_line_keeps_its_groups() {
        let folder = std::env::temp_dir().join(format!("lal-{}", std::process::id()));
        let table = OwnerTable::from_json(TABLE).expect("a table");
        let (want, wanted) = watch::channel(table.clone());
        let (mut switch, served) = OwnerSwitch::new(&folder, wanted);
        want.send_replace(table.with_owners(r#"{ "a": "rust" }"#).expect("owners"));
        // What `noGroupHeld` in desktop/engine_owners.ts holds for the whole run of such an engine.
        let other = group_lock(&folder, "alone-1", Duration::ZERO)
            .expect("a lock")
            .expect("free");
        let why = switch.settle().expect_err("somebody else is there");
        assert!(why.contains("another LUCID without a start line"), "{why}");
        assert!(free(&folder, "a"), "not taken");
        assert_eq!(served.borrow().owner_of("GET", "/a"), Owner::Typescript);
        drop(other);
        switch.settle().expect("free now");
        assert!(!free(&folder, "a"), "taken");
        drop(switch);
        std::fs::remove_dir_all(&folder).expect("it is ours");
    }
}
