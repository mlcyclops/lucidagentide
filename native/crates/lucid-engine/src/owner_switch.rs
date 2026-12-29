// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Moving a group from one engine to the other while the app runs.
//!
//! The TypeScript engine learns its part at its start and keeps it to its end. So a group moves between two runs of that
//! engine: the old one has ended before this program takes or gives a lock, and the new one starts after that. At no
//! moment do two programs own a group. What a client asks for in between is refused, and it is told so.
//!
//! A lock is for the state files of a group. A group without any is this program's without a lock, so other LUCIDs on the
//! data folder answer its routes as well. A group whose files stay sound when several processes write them is locked
//! shared, so every front door on the folder may own it; the lock of any other group belongs to one of them.
//!
//! The whole engine ends, whichever group moves, and its other work with it. So a wish waits until the engine is not busy.
//! This program's own work on a group is waited for as well: each of its requests holds a [`Guard`] of the group.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lucid_base::common_lock::{FileLock, group_lock, group_lock_shared, shut_group_file};
use tokio::sync::{OwnedRwLockReadGuard, OwnedRwLockWriteGuard, RwLock, watch};
use tokio::time::{Instant, timeout_at};

use crate::engine::OLD_ENGINE_WAIT;
use crate::log::{log, tell};
use crate::owners::{Group, Owner, OwnerTable};

/// Between two questions to an engine that is busy.
const BUSY_AGAIN: Duration = Duration::from_millis(500);

/// After this time a change that waits is worth telling the user.
const LONG_WAIT: Duration = Duration::from_secs(60);

/// How often the lock files of the held groups are looked after.
const SHUT_EVERY: Duration = Duration::from_secs(5);

/// Another program that only looks whether a lock is free holds it for no longer.
const MOMENT: Duration = Duration::from_millis(250);

/// The groups that every front door on a data folder may own at once, because their files stay sound when several
/// processes write them (`docs/parity/README.md`, "While both engines run"). All others belong to one at a time.
const SHARED: &[&str] = &["usage", "incidents"];

/// Held alone while a front door takes and gives the locks of groups. So of two that start at once one is first, and the
/// next one that finds a group shared knows that its holder has looked for TypeScript engines.
const SWITCH: &str = "owner-switch";

/// How long a shared group is waited for, all groups of one switch together: only a TypeScript engine that looks
/// whether it is free can have it alone, and that one can stand still.
const GROUP_WAIT: Duration = Duration::from_secs(5);

/// How long another front door may take for its switch: longer than it can itself wait while it holds [`SWITCH`], which
/// is [`GROUP_WAIT`] for groups and [`OLD_ENGINE_WAIT`] for an engine that ends, both counted from when it got the lock.
const SWITCH_WAIT: Duration = Duration::from_secs(12);

/// Between two tries to get [`SWITCH`].
const SWITCH_AGAIN: Duration = Duration::from_millis(20);

/// How long a request of a group may still be at work when the group is to go.
const GUARD_WAIT: Duration = Duration::from_secs(30);

/// The requests of this program that are at work on the files of a group. Each holds a [`Guard`] of its group, and the
/// [`OwnerSwitch`] they are from waits for all of them before it gives the group away.
#[derive(Debug, Clone, Default)]
pub struct Guards(Arc<Mutex<BTreeMap<String, Arc<RwLock<()>>>>>);

/// A request at work on a group, which stays this program's while this is held.
#[derive(Debug)]
pub struct Guard(#[expect(dead_code, reason = "held, not read")] OwnedRwLockReadGuard<()>);

/// The groups of which no guard is given out while their locks are here.
pub(crate) type Closed = BTreeMap<String, OwnedRwLockWriteGuard<()>>;

/// Refuses new guards of the groups `names`, and waits until `until` for those given out. They stay refused while
/// `closed` lives.
async fn close<'a>(
    guards: &Guards,
    names: impl Iterator<Item = &'a String>,
    until: Instant,
    closed: &mut Closed,
) -> Result<(), String> {
    for name in names {
        if closed.contains_key(name) {
            continue;
        }
        let lock = timeout_at(until, guards.group(name).write_owned()).await;
        let lock = lock.map_err(|_| {
            format!(
                "the group {name} is still at work on a request after {} s",
                GUARD_WAIT.as_secs()
            )
        })?;
        closed.insert(name.clone(), lock);
    }
    Ok(())
}

/// A wish that is not made, because a group of this program stayed at work.
#[derive(Debug)]
pub(crate) struct Refused {
    why: String,
    /// The receiver that has seen that wish.
    wanted: watch::Receiver<OwnerTable>,
}

impl Guards {
    /// The lock of a group: read by its requests, written by the switch that gives it away.
    fn group(&self, name: &str) -> Arc<RwLock<()>> {
        let mut groups = self.0.lock().expect("lock poisoned");
        if let Some(lock) = groups.get(name) {
            return Arc::clone(lock);
        }
        Arc::clone(groups.entry(name.to_owned()).or_default())
    }

    /// A guard of `group`, or `None` when `served`, the owners that count, does not give the group to this program or
    /// it is on its way to the TypeScript engine.
    pub fn take(&self, served: &watch::Receiver<OwnerTable>, group: &str) -> Option<Guard> {
        // Refused while a switch holds the lock or waits for it. Asked for the owner with the guard held, so that no
        // switch comes in between.
        let guard = self.group(group).try_read_owned().ok()?;
        let ours = served
            .borrow()
            .groups()
            .any(|g| g.name() == group && g.owner() == Owner::Rust);
        ours.then_some(Guard(guard))
    }
}

/// [`group_lock`] or [`group_lock_shared`].
type Take = fn(&Path, &str, Duration) -> io::Result<Option<FileLock>>;

/// Whether this program has to lock the group: it owns it, and only a group with state files has something to lock.
fn to_lock(group: &Group) -> bool {
    group.owner() == Owner::Rust && group.has_files()
}

/// `table` with the groups that `back` picks in TypeScript.
fn given_back(table: &OwnerTable, back: impl Fn(&Group) -> bool) -> OwnerTable {
    let back: BTreeMap<_, _> = table
        .groups()
        .filter(|g| back(g))
        .map(|g| (g.name(), Owner::Typescript))
        .collect();
    let back = serde_json::to_string(&back).expect("names and owners are JSON");
    table
        .with_owners(&back)
        .expect("its own groups, and none leaves the TypeScript engine")
}

/// Why the lock `name` in the data folder `folder` cannot be used, and what the user can do about it.
fn unusable(folder: &Path, name: &str, e: &io::Error) -> String {
    let (place, locks) = (folder.display(), folder.join("locks"));
    format!(
        "the lock {name} in {place} cannot be used: {e}; quit every LUCID that uses this folder, and if that does not \
         help, delete the folder {} before the start",
        locks.display()
    )
}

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
    /// The owners this program was built with, which count again when none have worked. A test names its own.
    builtin: OwnerTable,
    /// The last owners the engine came up with.
    worked: Option<OwnerTable>,
    /// Starts that failed with `goal`.
    failed: u8,
    /// What the user is told once the engine is up.
    news: Option<String>,
    guards: Guards,
    /// The groups closed for a change of owner: from before the engine is ended until it is back.
    closed: Closed,
    folder: PathBuf,
    held: BTreeMap<String, FileLock>,
}

impl OwnerSwitch {
    /// The locks lie in the data folder `folder`, where the TypeScript engine looks for them too. `wanted` says who is
    /// to own what. The second value says who does: no group with state files before it is settled and locked.
    pub fn new(
        folder: &Path,
        wanted: watch::Receiver<OwnerTable>,
    ) -> (Self, watch::Receiver<OwnerTable>) {
        let goal = wanted.borrow().clone();
        let (serving, served) = watch::channel(given_back(&goal, to_lock));
        let switch = Self {
            goal,
            builtin: OwnerTable::embedded(),
            worked: None,
            failed: 0,
            news: None,
            wanted,
            serving,
            guards: Guards::default(),
            closed: Closed::new(),
            folder: folder.to_owned(),
            held: BTreeMap::new(),
        };
        (switch, served)
    }

    /// The guards that the requests of this program's groups take, which this switch waits for.
    pub fn guards(&self) -> Guards {
        self.guards.clone()
    }

    /// Resolves when a new wish names other owners than the real ones, the engine is not `busy` and no request is at
    /// work on any group of this program, for [`Self::take_change`]: a request can have something to record in the
    /// engine, which therefore goes on until then. The user gets to know what a change waits for when the engine is busy
    /// long. The error is a wish for which a request stayed at work for too long.
    pub(crate) fn due<B, F, T>(
        &self,
        busy: B,
        tell: T,
    ) -> impl Future<Output = Result<Closed, Refused>> + use<B, F, T>
    where
        B: Fn() -> F,
        F: Future<Output = Option<String>>,
        T: Fn(String),
    {
        let (mut wanted, serving) = (self.wanted.clone(), self.serving.subscribe());
        let guards = self.guards.clone();
        let held: Vec<String> = self.held.keys().cloned().collect();
        async move {
            while wanted.changed().await.is_ok() {
                let began = Instant::now();
                let (mut logged, mut told) = (false, false);
                loop {
                    let same = wanted.borrow_and_update().same_owners(&serving.borrow());
                    if same {
                        break;
                    }
                    let Some(why) = busy().await else {
                        let mut closed = Closed::new();
                        let until = Instant::now() + GUARD_WAIT;
                        let shut = close(&guards, held.iter(), until, &mut closed).await;
                        // Another wish counts, and the engine may have taken up work meanwhile.
                        let changed = wanted.has_changed().unwrap_or(false);
                        match shut {
                            Ok(()) if !changed && (closed.is_empty() || busy().await.is_none()) => {
                                return Ok(closed);
                            }
                            Err(why) if !changed => return Err(Refused { why, wanted }),
                            _ => continue,
                        }
                    };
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
            std::future::pending().await
        }
    }

    /// Takes what [`Self::due`] resolved with. True when the change is to be made: what was closed for it stays closed
    /// until the engine is back. Else the wish is not made and not asked for again, the
    /// user is told why, and the engine goes on with the owners it has.
    pub(crate) fn take_change(&mut self, change: Result<Closed, Refused>) -> bool {
        match change {
            Ok(closed) => {
                self.closed = closed;
                true
            }
            Err(refused) => {
                self.wanted = refused.wanted;
                tell(&format!(
                    "The change to the engine was not made, so LUCID goes on without it. The reason: {}",
                    refused.why
                ));
                false
            }
        }
    }

    /// Whether the wish of this moment names other owners than the real ones. When not, the engine goes on, and what
    /// was closed for a wish that did opens again.
    pub(crate) fn wants_others(&mut self) -> bool {
        let others = !self.wanted.borrow().same_owners(&self.serving.borrow());
        if !others {
            self.closed.clear();
        }
        others
    }

    /// The engine has come up with the owners that were settled last, which can give this program less than was wished
    /// for. They are what counts from here on.
    pub(crate) fn worked(&mut self) {
        // What a request has to record there gets there again. Who was refused a guard of its own accord hears of it.
        if !std::mem::take(&mut self.closed).is_empty() {
            self.serving.send_modify(|_| {});
        }
        self.goal = self.serving.borrow().clone();
        self.worked = Some(self.goal.clone());
        if let Some(news) = self.news.take() {
            tell(&news);
        }
    }

    /// After a start that failed for `reason`. The second one in a row makes the last owners that worked the ones to
    /// settle next, until there is a new wish, or those this program was built with when none have worked yet.
    pub(crate) fn fall_back(&mut self, reason: &str) -> NextStart {
        // An engine that does not start holds nothing up: nobody knows how long it takes.
        self.closed.clear();
        let last = self.worked.as_ref().unwrap_or(&self.builtin).clone();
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

    /// Makes the wanted owners the real ones. Only while no TypeScript engine of this program runs. When it fails,
    /// nothing has changed. Given up, it has taken nothing and every guard is given out again. It waits for this
    /// program's requests on the groups that go, for another front door and for a TypeScript engine that is ending.
    ///
    /// A TypeScript engine of somebody else that owns groups keeps every other group from coming to this program. Until
    /// an engine of this program has [worked](Self::worked) that does not stop it: the groups go to TypeScript, and the
    /// engine starts.
    pub(crate) async fn settle(&mut self) -> Result<OwnerTable, String> {
        {
            let wish = self.wanted.borrow_and_update();
            if wish.has_changed() {
                self.goal = wish.clone();
                self.failed = 0;
                self.news = None;
            }
        }
        let mut table = self.goal.clone();
        // The groups that go are closed to new requests until the new owners are served, so this is dropped last. Their
        // requests are waited for before the switch lock is taken, which other front doors need.
        let mut closed = std::mem::take(&mut self.closed);
        let until = Instant::now() + GUARD_WAIT;
        let stays =
            |table: &OwnerTable, name: &str| table.groups().any(|g| g.name() == name && to_lock(g));
        // What [`Self::due`] did not close: a wish that changed since, or an engine that ended by itself. With the engine
        // away meanwhile, one refusal is enough: the last owners count at once.
        let going = self.held.keys().filter(|name| !stays(&table, name));
        let shut = close(&self.guards, going, until, &mut closed).await;
        shut.inspect_err(|_| self.failed = TRIES - 1)?;
        let place = self.folder.display();
        // Dropped after the locks taken here, when this fails.
        let _switching = if !self.held.is_empty() || table.groups().any(to_lock) {
            Some(self.switching().await?)
        } else {
            None
        };
        // From here on other front doors may wait for this one: its own waits end before theirs do.
        let holding = Instant::now();
        let mut taken = BTreeMap::new();
        // Whether a TypeScript engine may own one of the groups taken now.
        let mut ask_engines = false;
        for name in table.groups().filter(|g| to_lock(g)).map(Group::name) {
            if self.held.contains_key(name) {
                continue;
            }
            let lock = if SHARED.contains(&name) {
                let left = (holding + GROUP_WAIT).saturating_duration_since(Instant::now());
                lock_within(&self.folder, group_lock_shared, name, left).await?
            } else {
                self.lock(group_lock, name, MOMENT)?
            };
            let lock = lock.ok_or_else(|| {
                format!("another engine still holds the group {name} in {place}; quit every LUCID that uses this folder")
            })?;
            // Whoever had a shared group before this one has looked, and no engine can have taken it since.
            ask_engines |= !lock.joined();
            taken.insert(name.to_owned(), lock);
        }
        // Its own has ended. The engine of another LUCID keeps to its groups until its end, so nothing goes to this program
        // meanwhile. That engine takes its lock first and looks for the groups then, so one of the two sees the other.
        let ending = holding + OLD_ENGINE_WAIT;
        if ask_engines && let Some(why) = engine_that_runs(&self.folder, ending).await? {
            if self.worked.is_some() {
                return Err(why);
            }
            log(format_args!(
                "for this run the TypeScript engine has the groups with state files: {why}"
            ));
            // A shared group that a front door has stays where it is: no TypeScript engine can take it.
            table = given_back(&table, |g| {
                let name = g.name();
                let stays = taken.get(name).is_some_and(FileLock::joined)
                    || (SHARED.contains(&name) && self.held.contains_key(name));
                to_lock(g) && !stays
            });
        }
        // The first start can give the TypeScript engine more than was wished for.
        let going = self.held.keys().filter(|name| !stays(&table, name));
        let shut = close(&self.guards, going, until.min(ending), &mut closed).await;
        shut.inspect_err(|_| self.failed = TRIES - 1)?;
        // In a change no request of a group that comes here begins before the engine is back either.
        if self.worked.is_some() {
            let coming = taken.keys().filter(|name| stays(&table, name));
            close(&self.guards, coming, until, &mut closed).await?;
        }
        self.serving.send_replace(table.clone());
        // What is here now stays closed until the engine is back.
        closed.retain(|name, _| stays(&table, name));
        self.closed = closed;
        let mine = |name: &str| table.groups().any(|g| g.name() == name && to_lock(g));
        self.held.retain(|name, _| mine(name));
        taken.retain(|name, _| mine(name));
        self.held.append(&mut taken);
        Ok(table)
    }

    /// The lock under which one front door at a time takes and gives the locks of groups.
    async fn switching(&self) -> Result<FileLock, String> {
        let lock = lock_within(&self.folder, group_lock, SWITCH, SWITCH_WAIT).await?;
        lock.ok_or_else(|| {
            format!(
                "another LUCID still holds the lock {SWITCH} in {} after {} s; quit every LUCID that uses this folder",
                self.folder.display(),
                SWITCH_WAIT.as_secs()
            )
        })
    }

    /// The lock `name` in the data folder, or `None` while another still holds it after `wait`.
    fn lock(&self, take: Take, name: &str, wait: Duration) -> Result<Option<FileLock>, String> {
        take(&self.folder, name, wait).map_err(|e| unusable(&self.folder, name, &e))
    }
}

/// The lock `name` in `folder`, as `take` takes it, or `None` while another still holds it after `wait`. The wait is one
/// that can be given up.
async fn lock_within(
    folder: &Path,
    take: Take,
    name: &str,
    wait: Duration,
) -> Result<Option<FileLock>, String> {
    let began = Instant::now();
    loop {
        let lock = take(folder, name, Duration::ZERO).map_err(|e| unusable(folder, name, &e))?;
        if lock.is_some() || began.elapsed() >= wait {
            return Ok(lock);
        }
        tokio::time::sleep(SWITCH_AGAIN).await;
    }
}

/// Why this program may not take a group from the TypeScript engines in `folder`: one holds its lock, or its lock
/// cannot be looked at. `engine-<port>` is that of one behind a program in front (`takeGroups`), `alone-<n>` that of one
/// without a start line (`noGroupHeld`, both in `desktop/engine_owners.ts`). One behind a front door that is gone is
/// waited for until `ending`: it ends by itself.
async fn engine_that_runs(folder: &Path, ending: Instant) -> Result<Option<String>, String> {
    let locks = folder.join("locks");
    let unread = |e| format!("the folder {} cannot be read: {e}", locks.display());
    for file in std::fs::read_dir(&locks).map_err(unread)? {
        let file = file.map_err(unread)?;
        let name = file.file_name();
        let Some(group) = name.to_str().and_then(|n| n.strip_suffix(".lock")) else {
            continue;
        };
        let number = |n: &str| n.parse::<u32>().ok();
        let port = group.strip_prefix("engine-").and_then(number);
        if port.is_none() && group.strip_prefix("alone-").and_then(number).is_none() {
            continue;
        }
        // Only a regular file is somebody's lock, as `isFile` there has it.
        if !std::fs::metadata(file.path()).is_ok_and(|m| m.is_file()) {
            continue;
        }
        // One that cannot be opened may be held by anybody.
        match lock_within(folder, group_lock, group, Duration::ZERO).await {
            Ok(Some(_)) => continue,
            Ok(None) => {}
            Err(why) => return Ok(Some(why)),
        }
        let mut wait = MOMENT;
        if let Some(port) = port {
            let front_door = format!("front-door-{port}");
            let gone = lock_within(folder, group_lock, &front_door, Duration::ZERO).await;
            if matches!(gone, Ok(Some(_))) {
                wait = wait.max(ending.saturating_duration_since(Instant::now()));
            }
        }
        match lock_within(folder, group_lock, group, wait).await {
            Ok(Some(_)) => {}
            Ok(None) => {
                let which = port.map_or_else(
                    || "without a start line".to_owned(),
                    |port| format!("on port {port}"),
                );
                let place = folder.display();
                return Ok(Some(format!(
                    "another LUCID {which} uses the data folder {place}; quit it first"
                )));
            }
            Err(why) => return Ok(Some(why)),
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABLE: &str = r#"{ "version": 1, "groups": [
        { "name": "usage", "step": 1, "owner": "typescript", "routes": ["GET /u"],
          "files": [{ "file": "data:u.json", "by": ["u.ts"] }] },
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
        assert!(due.await.is_ok());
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
        switch.settle().await.expect("free");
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

    #[tokio::test(start_paused = true)]
    async fn a_group_is_locked_exactly_while_it_is_owned() {
        let folder = std::env::temp_dir().join(format!("los-{}", std::process::id()));
        let table = OwnerTable::from_json(TABLE).expect("a table");
        let (want, wanted) = watch::channel(table.clone());
        let (mut switch, served) = OwnerSwitch::new(&folder, wanted);
        let owner = |path: &str| served.borrow().owner_of("GET", path);
        switch.settle().await.expect("nothing to lock");
        switch.worked();
        assert!(!folder.join("locks").exists(), "nothing is locked");
        assert!(free(&folder, "a"), "it owns nothing");

        want.send_replace(table.with_owners(r#"{ "a": "rust" }"#).expect("owners"));
        assert_eq!(owner("/a"), Owner::Typescript, "not before it is settled");
        switch.settle().await.expect("free");
        assert!(!free(&folder, "a"), "locked");
        assert_eq!(owner("/a"), Owner::Rust);

        // Somebody else holds b: nothing changes, a stays with this program.
        let other = group_lock(&folder, "b", Duration::ZERO)
            .expect("a lock")
            .expect("free");
        want.send_replace(table.with_owners(r#"{ "b": "rust" }"#).expect("owners"));
        let why = switch.settle().await.expect_err("held");
        assert!(why.contains("still holds the group b"), "{why}");
        assert!(!free(&folder, "a"), "kept");
        assert_eq!((owner("/a"), owner("/b")), (Owner::Rust, Owner::Typescript));

        drop(other);
        // The engine of another LUCID runs: the same.
        let other = group_lock(&folder, "engine-5320", Duration::ZERO)
            .expect("a lock")
            .expect("free");
        let why = switch.settle().await.expect_err("somebody else is there");
        assert!(why.contains("another LUCID on port 5320"), "{why}");
        assert!(free(&folder, "b") && !free(&folder, "a"), "as before");

        drop(other);
        switch.settle().await.expect("free now");
        assert!(free(&folder, "a"), "given back");
        assert!(!free(&folder, "b"), "taken");
        drop(switch);
        assert!(free(&folder, "b"), "it goes with the program");
        std::fs::remove_dir_all(&folder).expect("it is ours");
    }

    #[tokio::test]
    async fn a_group_without_state_files_is_owned_beside_another_lucid() {
        let folder = std::env::temp_dir().join(format!("lnf-{}", std::process::id()));
        let table = OwnerTable::from_json(TABLE).expect("a table");
        let table = table.with_owners(r#"{ "c": "rust" }"#).expect("owners");
        let (_want, wanted) = watch::channel(table);
        let (mut switch, served) = OwnerSwitch::new(&folder, wanted);
        // The engine of another LUCID runs on the folder.
        let _other = group_lock(&folder, "engine-5320", Duration::ZERO)
            .expect("a lock")
            .expect("free");
        switch.settle().await.expect("nothing to lock");
        assert_eq!(served.borrow().owner_of("GET", "/c"), Owner::Rust);
        assert!(free(&folder, "c"), "the next LUCID owns it as well");
        std::fs::remove_dir_all(&folder).expect("it is ours");
    }

    #[tokio::test]
    async fn an_engine_without_a_start_line_keeps_its_groups() {
        let folder = std::env::temp_dir().join(format!("lal-{}", std::process::id()));
        let table = OwnerTable::from_json(TABLE).expect("a table");
        let (want, wanted) = watch::channel(table.clone());
        let (mut switch, served) = OwnerSwitch::new(&folder, wanted);
        switch.settle().await.expect("nothing to lock");
        switch.worked();
        let wish = r#"{ "a": "rust", "usage": "rust" }"#;
        want.send_replace(table.with_owners(wish).expect("owners"));
        // What `noGroupHeld` in desktop/engine_owners.ts holds for the whole run of such an engine.
        let other = group_lock(&folder, "alone-1", Duration::ZERO)
            .expect("a lock")
            .expect("free");
        let why = switch.settle().await.expect_err("somebody else is there");
        assert!(why.contains("another LUCID without a start line"), "{why}");
        assert!(free(&folder, "a") && free(&folder, "usage"), "not taken");
        assert_eq!(served.borrow().owner_of("GET", "/a"), Owner::Typescript);
        drop(other);
        switch.settle().await.expect("free now");
        assert!(!free(&folder, "a") && !free(&folder, "usage"), "taken");
        drop(switch);
        std::fs::remove_dir_all(&folder).expect("it is ours");
    }

    #[tokio::test]
    async fn until_an_engine_has_worked_a_typescript_engine_keeps_the_groups_with_files() {
        let folder = std::env::temp_dir().join(format!("lfs-{}", std::process::id()));
        let table = OwnerTable::from_json(TABLE).expect("a table");
        let wish = r#"{ "a": "rust", "c": "rust", "usage": "rust" }"#;
        let wish = table.with_owners(wish).expect("owners");
        let (want, wanted) = watch::channel(wish.clone());
        let (mut switch, served) = OwnerSwitch::new(&folder, wanted);
        let owners = |t: &OwnerTable| ["/a", "/u", "/c"].map(|p| t.owner_of("GET", p));
        let other = group_lock(&folder, "alone-0", Duration::ZERO)
            .expect("a lock")
            .expect("free");
        let without_files = [Owner::Typescript, Owner::Typescript, Owner::Rust];
        let started = switch.settle().await.expect("the program starts");
        assert_eq!(owners(&started), without_files);
        assert_eq!(owners(&served.borrow()), without_files);
        assert!(free(&folder, "a") && free(&folder, "usage"), "not taken");

        // Once it has worked, the engine that starts again gets the same, also when the other one has gone.
        switch.worked();
        drop(other);
        assert_eq!(
            owners(&switch.settle().await.expect("as before")),
            without_files
        );
        // Until there is a new wish.
        want.send_replace(wish);
        let settled = switch.settle().await.expect("free now");
        assert_eq!(owners(&settled), [Owner::Rust; 3]);
        assert!(!free(&folder, "a") && !free(&folder, "usage"), "taken");
        drop(switch);
        std::fs::remove_dir_all(&folder).expect("it is ours");
    }

    /// `usage` is this program's by the table it was built with, and a TypeScript engine is beside it: an engine that
    /// does not start is not started again and again with other owners, which would be the same.
    #[tokio::test]
    async fn a_start_that_fails_beside_a_typescript_engine_is_given_up() {
        let folder = std::env::temp_dir().join(format!("lgu-{}", std::process::id()));
        let table = OwnerTable::from_json(TABLE).expect("a table");
        let table = table.with_owners(r#"{ "usage": "rust" }"#).expect("owners");
        let (_want, wanted) = watch::channel(table.clone());
        let (mut switch, _served) = OwnerSwitch::new(&folder, wanted);
        switch.builtin = table;
        let _other = group_lock(&folder, "alone-0", Duration::ZERO)
            .expect("a lock")
            .expect("free");
        for start in 0..3 {
            let settled = switch.settle().await.expect("the program starts");
            assert_eq!(settled.owner_of("GET", "/u"), Owner::Typescript);
            let next = switch.fall_back("it ended with exit status: 1");
            assert_eq!(next, NextStart::Same, "{start}");
        }
        std::fs::remove_dir_all(&folder).expect("it is ours");
    }

    #[tokio::test]
    async fn a_lock_that_cannot_be_used_says_what_to_do() {
        let folder = std::env::temp_dir().join(format!("lun-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("locks/a.lock")).expect("a folder in its place");
        let table = OwnerTable::from_json(TABLE).expect("a table");
        let table = table.with_owners(r#"{ "a": "rust" }"#).expect("owners");
        let (_want, wanted) = watch::channel(table);
        let (mut switch, _served) = OwnerSwitch::new(&folder, wanted);
        let why = switch.settle().await.expect_err("a folder is no lock");
        let todo = format!("delete the folder {}", folder.join("locks").display());
        assert!(
            why.contains("quit every LUCID") && why.contains(&todo),
            "{why}"
        );
        std::fs::remove_dir_all(&folder).expect("it is ours");
    }

    #[tokio::test(start_paused = true)]
    async fn a_request_that_does_not_end_keeps_its_group() {
        let folder = std::env::temp_dir().join(format!("lgk-{}", std::process::id()));
        let table = OwnerTable::from_json(TABLE).expect("a table");
        let both = table.with_owners(r#"{ "a": "rust", "b": "rust" }"#);
        let (want, wanted) = watch::channel(both.expect("owners"));
        let (mut switch, served) = OwnerSwitch::new(&folder, wanted);
        switch.settle().await.expect("free");
        switch.worked();
        let guards = switch.guards();
        let at_work = guards.take(&served, "a").expect("ours");
        want.send_replace(table.with_owners(r#"{ "b": "rust" }"#).expect("owners"));
        let began = Instant::now();
        let (settled, meanwhile) = tokio::join!(switch.settle(), async {
            tokio::time::sleep(Duration::from_secs(1)).await;
            ["a", "b"].map(|group| guards.take(&served, group).is_some())
        });
        let why = settled.expect_err("at work");
        assert!(why.contains("the group a is still at work"), "{why}");
        assert!(began.elapsed() >= GUARD_WAIT, "{:?}", began.elapsed());
        assert_eq!(
            meanwhile,
            [false, true],
            "only the group that goes is closed"
        );
        assert_eq!(served.borrow().owner_of("GET", "/a"), Owner::Rust);
        assert!(!free(&folder, "a"), "kept");
        assert!(guards.take(&served, "a").is_some(), "open again");
        // With the engine away meanwhile there is no second try.
        assert_eq!(switch.fall_back(&why), NextStart::Others);
        switch.settle().await.expect("nothing goes");

        drop(at_work);
        want.send_replace(table.with_owners(r#"{ "b": "rust" }"#).expect("owners"));
        switch.settle().await.expect("nobody is at work");
        assert!(free(&folder, "a"), "given back");
        assert!(guards.take(&served, "a").is_none(), "not ours");
        std::fs::remove_dir_all(&folder).expect("it is ours");
    }

    /// A request can have something to record in the TypeScript engine: the engine is ended for a change only when none
    /// is at work, and none begins until the engine is back.
    #[tokio::test(start_paused = true)]
    async fn no_request_is_at_work_from_the_end_of_the_engine_until_it_is_back() {
        let folder = std::env::temp_dir().join(format!("leb-{}", std::process::id()));
        let table = OwnerTable::from_json(TABLE).expect("a table");
        let both = table.with_owners(r#"{ "a": "rust", "b": "rust" }"#);
        let (want, wanted) = watch::channel(both.expect("owners"));
        let (mut switch, served) = OwnerSwitch::new(&folder, wanted);
        switch.settle().await.expect("free");
        switch.worked();
        let guards = switch.guards();
        let taken = |group: &str| guards.take(&served, group).is_some();
        // On a group that stays.
        let at_work = guards.take(&served, "b").expect("ours");
        let idle = || std::future::ready(None);
        let due = switch.due(idle, |_| {});
        tokio::pin!(due);
        want.send_replace(table.with_owners(r#"{ "b": "rust" }"#).expect("owners"));
        let early = tokio::time::timeout(Duration::from_secs(5), &mut due).await;
        assert!(early.is_err(), "it waits for the request");
        drop(at_work);
        let change = due.await;
        assert!(switch.take_change(change));
        assert!(!taken("a") && !taken("b"), "the engine is about to end");
        switch.settle().await.expect("free");
        assert!(!taken("b"), "the engine is not back yet");
        switch.worked();
        assert!(taken("b") && !taken("a"), "back");
        // One that comes back here waits for the engine as well.

        // An engine that does not start with the change holds nothing up.
        let due = switch.due(idle, |_| {});
        want.send_replace(
            table
                .with_owners(r#"{ "a": "rust", "b": "rust" }"#)
                .expect("owners"),
        );
        let change = due.await;
        assert!(switch.take_change(change));
        switch.settle().await.expect("free");
        assert!(!taken("a") && !taken("b"));
        switch.fall_back("it ended with exit status: 1");
        assert!(
            taken("a") && taken("b"),
            "open while the engine is tried again"
        );
        std::fs::remove_dir_all(&folder).expect("it is ours");
    }

    /// While the engine runs, a wish whose group stays at work is refused: nothing ends and nothing is settled.
    #[tokio::test(start_paused = true)]
    async fn a_change_that_a_request_holds_up_too_long_is_refused_while_the_engine_runs() {
        let folder = std::env::temp_dir().join(format!("lrf-{}", std::process::id()));
        let table = OwnerTable::from_json(TABLE).expect("a table");
        let (want, wanted) =
            watch::channel(table.with_owners(r#"{ "a": "rust" }"#).expect("owners"));
        let (mut switch, served) = OwnerSwitch::new(&folder, wanted);
        switch.settle().await.expect("free");
        switch.worked();
        let guards = switch.guards();
        let at_work = guards.take(&served, "a").expect("ours");
        let idle = || std::future::ready(None);
        let due = switch.due(idle, |_| {});
        want.send_replace(table.clone());
        let began = Instant::now();
        let refused = due.await.expect_err("at work");
        assert!(began.elapsed() >= GUARD_WAIT, "{:?}", began.elapsed());
        assert!(
            refused.why.contains("the group a is still at work"),
            "{}",
            refused.why
        );
        assert!(!switch.take_change(Err(refused)));
        assert!(guards.take(&served, "a").is_some(), "open again");
        let again = tokio::time::timeout(GUARD_WAIT * 3, switch.due(idle, |_| {}));
        assert!(again.await.is_err(), "the same wish is not asked for again");
        // An engine that starts again for another reason has the same owners.
        switch.settle().await.expect("nothing goes");
        assert_eq!(served.borrow().owner_of("GET", "/a"), Owner::Rust);
        assert!(!free(&folder, "a"), "kept");

        // The next wish counts. What was closed for it stays closed until it is settled.
        drop(at_work);
        let due = switch.due(idle, |_| {});
        want.send_replace(table.clone());
        let closed = due.await.expect("nobody is at work");
        assert!(guards.take(&served, "a").is_none(), "closed");
        assert!(switch.take_change(Ok(closed)));
        switch.settle().await.expect("free");
        assert!(free(&folder, "a"), "given back");
        std::fs::remove_dir_all(&folder).expect("it is ours");
    }

    /// With `usage` in Rust by the table this program was built with there is no other table to go back to.
    #[tokio::test(start_paused = true)]
    async fn a_shared_group_that_never_comes_free_ends_the_start() {
        let folder = std::env::temp_dir().join(format!("lnv-{}", std::process::id()));
        let table = OwnerTable::from_json(TABLE).expect("a table");
        let table = table.with_owners(r#"{ "usage": "rust" }"#).expect("owners");
        let (_want, wanted) = watch::channel(table.clone());
        let (mut switch, _served) = OwnerSwitch::new(&folder, wanted);
        switch.builtin = table;
        let _other = group_lock(&folder, "usage", Duration::ZERO)
            .expect("a lock")
            .expect("free");
        let began = Instant::now();
        let why = switch.settle().await.expect_err("held");
        assert!(why.contains("still holds the group usage"), "{why}");
        assert!(began.elapsed() >= GROUP_WAIT, "{:?}", began.elapsed());
        assert_eq!(switch.fall_back(&why), NextStart::Same);
        std::fs::remove_dir_all(&folder).expect("it is ours");
    }

    /// Another front door waits for the switch lock meanwhile, so the groups have one deadline and not one each.
    #[tokio::test(start_paused = true)]
    async fn the_shared_groups_of_one_switch_are_waited_for_together() {
        const TWO: &str = r#"{ "version": 1, "groups": [
            { "name": "incidents", "step": 1, "owner": "rust", "routes": ["GET /i"],
              "files": [{ "file": "data:i.json", "by": ["i.ts"] }] },
            { "name": "usage", "step": 1, "owner": "rust", "routes": ["GET /u"],
              "files": [{ "file": "data:u.json", "by": ["u.ts"] }] }] }"#;
        let folder = std::env::temp_dir().join(format!("ltw-{}", std::process::id()));
        let table = OwnerTable::from_json(TWO).expect("a table");
        let (_want, wanted) = watch::channel(table);
        let (mut switch, _served) = OwnerSwitch::new(&folder, wanted);
        let hold = |group| {
            group_lock(&folder, group, Duration::ZERO)
                .expect("a lock")
                .expect("free")
        };
        let (first, second) = (hold("incidents"), hold("usage"));
        let began = Instant::now();
        let (settled, ()) = tokio::join!(switch.settle(), async {
            tokio::time::sleep(Duration::from_secs(4)).await;
            drop(first);
            tokio::time::sleep(Duration::from_secs(4)).await;
            drop(second);
        });
        let why = settled.expect_err("one deadline");
        assert!(why.contains("still holds the group usage"), "{why}");
        assert!(free(&folder, "incidents"), "nothing is kept");
        assert!(began.elapsed() >= Duration::from_secs(8));
        std::fs::remove_dir_all(&folder).expect("it is ours");
    }

    /// A lock of an engine that this user cannot open can be anybody's, so it counts as an engine that runs.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn an_engine_lock_that_cannot_be_opened_counts_as_an_engine() {
        // A file of root's, which no user writes to and no rights of which a user changes.
        const ROOTS: &str = "/proc/1/environ";
        if std::fs::OpenOptions::new().write(true).open(ROOTS).is_ok() {
            return; // run as root, who can open it
        }
        let folder = std::env::temp_dir().join(format!("lno-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("locks")).expect("made");
        std::os::unix::fs::symlink(ROOTS, folder.join("locks/alone-3.lock")).expect("linked");
        let table = OwnerTable::from_json(TABLE).expect("a table");
        let rust = table.with_owners(r#"{ "a": "rust" }"#).expect("owners");
        let (want, wanted) = watch::channel(rust.clone());
        let (mut switch, _served) = OwnerSwitch::new(&folder, wanted);
        let started = switch.settle().await.expect("the program starts");
        assert_eq!(started.owner_of("GET", "/a"), Owner::Typescript);
        switch.worked();
        want.send_replace(rust);
        let why = switch.settle().await.expect_err("it may be held");
        assert!(why.contains("the lock alone-3"), "{why}");
        assert!(why.contains("cannot be used"), "{why}");
        std::fs::remove_dir_all(&folder).expect("it is ours");
    }

    #[tokio::test(start_paused = true)]
    async fn a_switch_that_another_does_not_end_is_named() {
        let folder = std::env::temp_dir().join(format!("lsw-{}", std::process::id()));
        let table = OwnerTable::from_json(TABLE).expect("a table");
        let table = table.with_owners(r#"{ "a": "rust" }"#).expect("owners");
        let (_want, wanted) = watch::channel(table);
        let (mut switch, _served) = OwnerSwitch::new(&folder, wanted);
        let _other = group_lock(&folder, SWITCH, Duration::ZERO)
            .expect("a lock")
            .expect("free");
        let began = Instant::now();
        let why = switch.settle().await.expect_err("somebody else switches");
        assert!(why.contains("the lock owner-switch"), "{why}");
        assert!(began.elapsed() >= SWITCH_WAIT, "{:?}", began.elapsed());
        assert!(free(&folder, "a"), "not taken");
        std::fs::remove_dir_all(&folder).expect("it is ours");
    }
}
