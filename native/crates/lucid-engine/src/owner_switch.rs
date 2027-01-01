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
//! The whole engine ends, whichever group moves, and its other work with it. So a wish waits until the engine is not busy,
//! and until this program is not: each of its requests on a group with state files holds a [`Guard`], and a change is made
//! only while none is out.

use std::collections::BTreeMap;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use lucid_base::common_lock::{FileLock, group_lock, group_lock_shared, shut_group_file};
use tokio::sync::{OwnedRwLockReadGuard, OwnedRwLockWriteGuard, RwLock, watch};
use tokio::time::{Instant, timeout};

use crate::engine::OLD_ENGINE_WAIT;
use crate::internal::EndNow;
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
const SHARED: &[&str] = &[
    "usage",
    "incidents",
    "skills",
    "voice",
    "reports",
    "settings",
    "fleet-boards",
    "code-graph",
    "network-rules",
    "attachments",
    "agent-builder",
    "personal",
    "plugins",
    "image-edit",
    "browser-relay",
    "left-out",
];

/// Held alone while a front door takes and gives the locks of groups. So of two that start at once one is first, and the
/// next one that finds a group shared knows that its holder has looked for TypeScript engines.
const SWITCH: &str = "owner-switch";

/// How long a shared group is waited for, all groups of one switch together: only a TypeScript engine that looks
/// whether it is free can have it alone, and that one can stand still.
const GROUP_WAIT: Duration = Duration::from_secs(5);

/// How long another front door may take for its switch: longer than it can itself wait while it holds [`SWITCH`], which
/// is [`GROUP_WAIT`] for groups and [`HOLD_WAIT`] for its own requests.
const SWITCH_WAIT: Duration = Duration::from_secs(12);

/// Between two tries to get [`SWITCH`].
const SWITCH_AGAIN: Duration = Duration::from_millis(20);

/// How long a change holds the guards back at its first try to see that none is out. Without that everything goes on.
const HOLD_WAIT: Duration = Duration::from_secs(1);

/// The same at each later try: whoever comes meanwhile is held back for less.
const HOLD_AGAIN: Duration = Duration::from_millis(100);

/// What the requests of this program take while they work on the files of its groups, and what a change of owner holds
/// so that none does.
#[derive(Clone, Default)]
pub struct Guards {
    requests: Arc<RwLock<()>>,
    /// Work that goes on with no request waiting for it, and that a change of owner must not cut off.
    busy: Arc<Mutex<Vec<Busy>>>,
}

/// What of this program is at work, in the user's words; `None` when nothing is.
type Busy = Box<dyn Fn() -> Option<String> + Send>;

impl fmt::Debug for Guards {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Guards").finish_non_exhaustive()
    }
}

/// A request at work: no change of owner is made while this is held.
#[derive(Debug)]
pub struct Guard(#[expect(dead_code, reason = "held, not read")] OwnedRwLockReadGuard<()>);

/// While this is held, nothing of this program is at work on its groups and nothing begins.
pub type Hold = OwnedRwLockWriteGuard<()>;

impl Guards {
    /// A guard for work on `group`. While a change of owner holds them back it waits, for up to `wait`. `None` when
    /// that is over, or when `served`, the owners that count, does not give the group to this program.
    pub async fn take(
        &self,
        served: &watch::Receiver<OwnerTable>,
        group: &str,
        wait: Duration,
    ) -> Option<Guard> {
        let guard = timeout(wait, Arc::clone(&self.requests).read_owned())
            .await
            .ok()?;
        // Asked with the guard held, so that no change comes in between.
        let ours = served.borrow().is_ours(group);
        ours.then_some(Guard(guard))
    }

    /// The hold, when every guard is back within `wait` and no work of [`Self::also_busy`] goes on. Until then, and
    /// while it is held, no further guard is given out: work that marks itself and then takes one is seen or waits.
    pub async fn hold(&self, wait: Duration) -> Option<Hold> {
        let hold = timeout(wait, Arc::clone(&self.requests).write_owned())
            .await
            .ok()?;
        self.busy_here().is_none().then_some(hold)
    }

    /// Has a change of owner wait while `probe` names something.
    pub fn also_busy(&self, probe: impl Fn() -> Option<String> + Send + 'static) {
        let mut probes = self.busy.lock().unwrap_or_else(PoisonError::into_inner);
        probes.push(Box::new(probe));
    }

    fn busy_here(&self) -> Option<String> {
        let probes = self.busy.lock().unwrap_or_else(PoisonError::into_inner);
        probes.iter().find_map(|probe| probe())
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

/// How the last [`OwnerSwitch::settle`] ended.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum LastSettle {
    /// It failed, or none has run.
    #[default]
    Failed,
    /// It failed because a request was at work.
    AtWork,
    /// The owners it settled are those that are served.
    Done,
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
    last_settle: LastSettle,
    /// What the user is told once the engine is up.
    news: Option<String>,
    guards: Guards,
    /// [`Self::settle`] has put a wish off, which counts again once the engine is up.
    later: bool,
    /// An engine left behind by a killed front door did not end in time: it is not waited for again.
    orphan_stays: bool,
    folder: PathBuf,
    held: BTreeMap<String, FileLock>,
    /// The locks of the groups the last settle gave up, until this program is [done](Self::left) with their files.
    leaving: Vec<FileLock>,
    on_leave: Vec<(&'static str, Leave)>,
}

/// Lets go of what a group of this program keeps between requests.
#[derive(Clone)]
struct Leave(Arc<dyn Fn() + Send + Sync>);

impl fmt::Debug for Leave {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Leave")
    }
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
            last_settle: LastSettle::Failed,
            news: None,
            wanted,
            serving,
            guards: Guards::default(),
            later: false,
            orphan_stays: false,
            folder: folder.to_owned(),
            held: BTreeMap::new(),
            leaving: Vec::new(),
            on_leave: Vec::new(),
        };
        (switch, served)
    }

    /// The owners that count when none have worked: `table` and not the one this program was built with.
    #[must_use]
    pub fn falling_back_to(mut self, table: OwnerTable) -> Self {
        self.builtin = table;
        self
    }

    /// Calls `leave` each time `group` stops being this program's, before a TypeScript engine starts with it.
    pub fn on_leave(&mut self, group: &'static str, leave: impl Fn() + Send + Sync + 'static) {
        self.on_leave.push((group, Leave(Arc::new(leave))));
    }

    /// The guards that the requests of this program's groups take, which this switch waits for.
    pub fn guards(&self) -> Guards {
        self.guards.clone()
    }

    /// Resolves when a new wish names other owners than the real ones and nothing is in the way: the engine is not `busy`
    /// and no request of this program is at work, with the hold that keeps it so. The engine goes on until then, so a
    /// request can record there what it did. `None` for an engine that cannot say whether it is busy: it is ended as it
    /// is. The user gets to know what a change waits for when that takes long.
    pub(crate) fn due<B, F, T>(
        &self,
        busy: B,
        tell: T,
    ) -> impl Future<Output = Option<Hold>> + use<B, F, T>
    where
        B: Fn() -> F,
        F: Future<Output = EndNow>,
        T: Fn(String),
    {
        let (mut wanted, serving) = (self.wanted.clone(), self.serving.subscribe());
        let guards = self.guards.clone();
        async move {
            while wanted.changed().await.is_ok() {
                let began = Instant::now();
                let (mut logged, mut told) = (false, false);
                let mut wait = HOLD_WAIT;
                loop {
                    let same = wanted.borrow_and_update().same_owners(&serving.borrow());
                    if same {
                        break;
                    }
                    let here = guards.busy_here();
                    let why = match busy().await {
                        EndNow::NoAnswer => return None,
                        _ if here.is_some() => here.unwrap_or_default(),
                        EndNow::Busy(why) => why,
                        EndNow::Free => match guards.hold(wait).await {
                            // Another wish may count by now.
                            Some(_) if wanted.has_changed().unwrap_or(false) => continue,
                            Some(hold) => return Some(hold),
                            None => {
                                wait = HOLD_AGAIN;
                                "a request to LUCID is still at work".to_owned()
                            }
                        },
                    };
                    if !logged {
                        logged = true;
                        log(format_args!("a group waits for its new owner: {why}"));
                    }
                    if !told && began.elapsed() >= LONG_WAIT {
                        told = true;
                        tell(format!(
                            "A change to the engine waits, because {why}. It is made as soon as that is over, or at the \
                             next start of LUCID."
                        ));
                    }
                    tokio::time::sleep(BUSY_AGAIN).await;
                }
            }
            // Nobody can want anything else any more.
            std::future::pending().await
        }
    }

    /// Whether the wish of this moment names other owners than the real ones.
    pub(crate) fn wants_others(&self) -> bool {
        !self.wanted.borrow().same_owners(&self.serving.borrow())
    }

    /// The engine has come up with the owners that were settled last, which can give this program less than was wished
    /// for. They are what counts from here on.
    pub(crate) fn worked(&mut self) {
        if std::mem::take(&mut self.later) {
            self.wanted.mark_changed();
        }
        self.goal = self.serving.borrow().clone();
        self.worked = Some(self.goal.clone());
        if let Some(news) = self.news.take() {
            tell(&news);
        }
    }

    /// After a start that failed for `reason`. The second one in a row makes the last owners that worked the ones to
    /// settle next, until there is a new wish, or those this program was built with when none have worked yet. When
    /// there are no others to try and the start was settled with less than the goal, because a TypeScript engine was in
    /// the way, it is tried once more.
    pub(crate) fn fall_back(&mut self, reason: &str) -> NextStart {
        let last_settle = std::mem::take(&mut self.last_settle);
        // A request at work says nothing about the owners: the same ones are tried again.
        if last_settle == LastSettle::AtWork {
            return NextStart::Again;
        }
        let last = self.worked.as_ref().unwrap_or(&self.builtin).clone();
        if last.same_owners(&self.goal) {
            // Another front door can have taken a shared group after this one gave `owner-switch` back, and the engine
            // then ends because it finds it held. Settled anew, this program sees who has the groups now.
            let less =
                last_settle == LastSettle::Done && !self.serving.borrow().same_owners(&self.goal);
            if less && self.failed == 0 {
                self.failed = 1;
                return NextStart::Again;
            }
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

    /// Nothing of this program writes a file of a group it gave up any more: their locks are let go.
    pub(crate) fn left(&mut self) {
        self.leaving.clear();
    }

    /// Makes the wanted owners the real ones. Only while no TypeScript engine of this program runs. When it fails,
    /// nothing has changed. Given up, it has taken nothing. It waits for another front door and for a TypeScript engine
    /// that is ending. Before a group goes, it needs `hold`, which it takes when the caller has none yet. The locks of
    /// groups it gives up stay until [`Self::left`].
    ///
    /// A TypeScript engine of somebody else that owns groups keeps every other group from coming to this program. Until
    /// an engine of this program has [worked](Self::worked) that does not stop it: the groups go to TypeScript, and the
    /// engine starts.
    pub(crate) async fn settle(&mut self, hold: &mut Option<Hold>) -> Result<OwnerTable, String> {
        self.last_settle = LastSettle::Failed;
        let wish = {
            let wish = self.wanted.borrow_and_update();
            wish.has_changed().then(|| wish.clone())
        };
        if let Some(wish) = wish {
            // A request can be at work on a group the wish takes, for as long as it takes, and the engine does not stay
            // away for that: it starts with the owners it had. The wish counts again once that engine is up, for
            // [`Self::due`]: before, it would end the engine that does not answer yet.
            let held_up = self.hold_for(&wish, hold).await;
            self.later = held_up.is_err();
            if let Err(why) = held_up {
                log(format_args!(
                    "{why}, so the engine starts without the change for now"
                ));
            } else {
                self.goal = wish;
                self.failed = 0;
                self.news = None;
                self.orphan_stays = false;
            }
        }
        let mut table = self.goal.clone();
        let held_up = self.hold_for(&table, hold).await;
        held_up.inspect_err(|_| self.last_settle = LastSettle::AtWork)?;
        // Before anything is held that another front door waits for.
        let new = |g: &Group| to_lock(g) && !self.held.contains_key(g.name());
        if table.groups().any(new) {
            self.let_orphans_end().await;
        }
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
        if ask_engines && let Some(why) = engine_that_runs(&self.folder)? {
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
        let held_up = self.hold_for(&table, hold).await;
        held_up.inspect_err(|_| self.last_settle = LastSettle::AtWork)?;
        let gone: Vec<Leave> = {
            let before = self.serving.borrow();
            let left = |name: &str| before.is_ours(name) && !table.is_ours(name);
            let leaving = self.on_leave.iter().filter(|(group, _)| left(group));
            leaving.map(|(_, leave)| leave.clone()).collect()
        };
        self.serving.send_replace(table.clone());
        for leave in gone {
            // A hook that panics has said so itself; the change of owner goes on.
            let _ = tokio::task::spawn_blocking(move || (leave.0)()).await;
        }
        let mine = |name: &str| table.groups().any(|g| g.name() == name && to_lock(g));
        let had = std::mem::take(&mut self.held);
        let (kept, given): (BTreeMap<_, _>, BTreeMap<_, _>) =
            had.into_iter().partition(|(name, _)| mine(name));
        self.held = kept;
        self.leaving.extend(given.into_values());
        taken.retain(|name, _| mine(name));
        self.held.append(&mut taken);
        self.last_settle = LastSettle::Done;
        Ok(table)
    }

    /// Before a group of this program goes with `table`, nothing of this program is at work: takes `hold` for that,
    /// unless the caller has it already.
    async fn hold_for(&self, table: &OwnerTable, hold: &mut Option<Hold>) -> Result<(), String> {
        let stays = |name: &str| table.groups().any(|g| g.name() == name && to_lock(g));
        if hold.is_some() || self.held.keys().all(|name| stays(name)) {
            return Ok(());
        }
        let taken = self.guards.hold(HOLD_WAIT).await;
        *hold = Some(taken.ok_or("a request to LUCID is still at work on a group that is to go")?);
        Ok(())
    }

    /// Waits for the engines that killed front doors have left behind, which end by themselves a moment later. One that
    /// did not end in time is not waited for again until the owners change.
    async fn let_orphans_end(&mut self) {
        let until = Instant::now() + OLD_ENGINE_WAIT;
        while !self.orphan_stays && orphan(&self.folder) {
            if Instant::now() >= until {
                self.orphan_stays = true;
            } else {
                tokio::time::sleep(SWITCH_AGAIN).await;
            }
        }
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

/// Whether an engine of a front door that is gone still holds the lock of its port. The lock of the front door is
/// waited for like any other: another front door that asks the same holds it for a moment.
fn orphan(folder: &Path) -> bool {
    let Ok(files) = std::fs::read_dir(folder.join("locks")) else {
        return false;
    };
    let lock = |name: String, wait| group_lock(folder, &name, wait);
    files.flatten().any(|file| {
        let name = file.file_name();
        let port = name.to_str().and_then(|n| {
            let port = n.strip_prefix("engine-")?.strip_suffix(".lock")?;
            port.parse::<u32>().ok()
        });
        port.is_some_and(|port| {
            file.path().is_file()
                && matches!(lock(format!("engine-{port}"), Duration::ZERO), Ok(None))
                && matches!(lock(format!("front-door-{port}"), MOMENT), Ok(Some(_)))
        })
    })
}

/// Why this program may not take a group from the TypeScript engines in `folder`: one holds its lock, or its lock
/// cannot be looked at. `engine-<port>` is that of one behind a program in front (`takeGroups`), `alone-<n>` that of one
/// without a start line (`noGroupHeld`, both in `desktop/engine_owners.ts`).
fn engine_that_runs(folder: &Path) -> Result<Option<String>, String> {
    let locks = folder.join("locks");
    let unread = |e| format!("the folder {} cannot be read: {e}", locks.display());
    for file in std::fs::read_dir(&locks).map_err(unread)? {
        let file = file.map_err(unread)?;
        let name = file.file_name();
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
        // Only a regular file is somebody's lock, as `isFile` there has it.
        if !file.path().is_file() {
            continue;
        }
        match group_lock(folder, group, MOMENT) {
            Ok(Some(_)) => {}
            Ok(None) => {
                let place = folder.display();
                return Ok(Some(format!(
                    "another LUCID {which} uses the data folder {place}; quit it first"
                )));
            }
            // One that cannot be opened may be held by anybody.
            Err(e) => return Ok(Some(unusable(folder, group, &e))),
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
            std::future::ready(if busy {
                EndNow::Busy("a test runs".to_owned())
            } else {
                EndNow::Free
            })
        };
        let due = switch.due(busy, |text| {
            heard.borrow_mut().push((began.elapsed().as_secs(), text));
        });
        want.send_replace(table.with_owners(r#"{ "a": "rust" }"#).expect("owners"));
        assert!(due.await.is_some());
        let heard = heard.into_inner();
        assert_eq!(heard.len(), 1, "{heard:?}");
        assert_eq!(heard[0].0, LONG_WAIT.as_secs());
        assert!(heard[0].1.contains("because a test runs"), "{heard:?}");
    }

    #[test]
    fn an_orphan_shows_while_another_front_door_looks_at_its_port() {
        let folder = std::env::temp_dir().join(format!("lor-{}", std::process::id()));
        let hold = |name: &str| {
            let lock = group_lock(&folder, name, Duration::ZERO).expect("a lock");
            lock.expect("free")
        };
        let engine = hold("engine-9");
        let door = hold("front-door-9");
        assert!(!orphan(&folder), "its front door runs");
        let looker = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            drop(door);
        });
        assert!(orphan(&folder));
        looker.join().expect("it let go");
        drop(engine);
        std::fs::remove_dir_all(&folder).expect("it is ours");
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
        switch.settle(&mut None).await.expect("free");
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
        switch.settle(&mut None).await.expect("nothing to lock");
        switch.worked();
        assert!(!folder.join("locks").exists(), "nothing is locked");
        assert!(free(&folder, "a"), "it owns nothing");

        want.send_replace(table.with_owners(r#"{ "a": "rust" }"#).expect("owners"));
        assert_eq!(owner("/a"), Owner::Typescript, "not before it is settled");
        switch.settle(&mut None).await.expect("free");
        assert!(!free(&folder, "a"), "locked");
        assert_eq!(owner("/a"), Owner::Rust);

        // Somebody else holds b: nothing changes, a stays with this program.
        let other = group_lock(&folder, "b", Duration::ZERO)
            .expect("a lock")
            .expect("free");
        want.send_replace(table.with_owners(r#"{ "b": "rust" }"#).expect("owners"));
        let why = switch.settle(&mut None).await.expect_err("held");
        assert!(why.contains("still holds the group b"), "{why}");
        assert!(!free(&folder, "a"), "kept");
        assert_eq!((owner("/a"), owner("/b")), (Owner::Rust, Owner::Typescript));

        drop(other);
        // The engine of another LUCID runs: the same.
        let other = group_lock(&folder, "engine-5320", Duration::ZERO)
            .expect("a lock")
            .expect("free");
        let why = switch
            .settle(&mut None)
            .await
            .expect_err("somebody else is there");
        assert!(why.contains("another LUCID on port 5320"), "{why}");
        assert!(free(&folder, "b") && !free(&folder, "a"), "as before");

        drop(other);
        switch.settle(&mut None).await.expect("free now");
        assert!(!free(&folder, "a"), "not before its files are let go of");
        switch.left();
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
        switch.settle(&mut None).await.expect("nothing to lock");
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
        switch.settle(&mut None).await.expect("nothing to lock");
        switch.worked();
        let wish = r#"{ "a": "rust", "usage": "rust" }"#;
        want.send_replace(table.with_owners(wish).expect("owners"));
        // What `noGroupHeld` in desktop/engine_owners.ts holds for the whole run of such an engine.
        let other = group_lock(&folder, "alone-1", Duration::ZERO)
            .expect("a lock")
            .expect("free");
        let why = switch
            .settle(&mut None)
            .await
            .expect_err("somebody else is there");
        assert!(why.contains("another LUCID without a start line"), "{why}");
        assert!(free(&folder, "a") && free(&folder, "usage"), "not taken");
        assert_eq!(served.borrow().owner_of("GET", "/a"), Owner::Typescript);
        drop(other);
        switch.settle(&mut None).await.expect("free now");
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
        let started = switch.settle(&mut None).await.expect("the program starts");
        assert_eq!(owners(&started), without_files);
        assert_eq!(owners(&served.borrow()), without_files);
        assert!(free(&folder, "a") && free(&folder, "usage"), "not taken");

        // Once it has worked, the engine that starts again gets the same, also when the other one has gone.
        switch.worked();
        drop(other);
        assert_eq!(
            owners(&switch.settle(&mut None).await.expect("as before")),
            without_files
        );
        // Until there is a new wish.
        want.send_replace(wish);
        let settled = switch.settle(&mut None).await.expect("free now");
        assert_eq!(owners(&settled), [Owner::Rust; 3]);
        assert!(!free(&folder, "a") && !free(&folder, "usage"), "taken");
        drop(switch);
        std::fs::remove_dir_all(&folder).expect("it is ours");
    }

    /// `usage` is this program's by the table it was built with, and a TypeScript engine is beside it. The start is
    /// settled anew once, as another front door can have taken a shared group meanwhile. Then an engine that does not
    /// start is not started again and again with other owners, which would be the same.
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
        for (start, next) in [NextStart::Again, NextStart::Same, NextStart::Same]
            .into_iter()
            .enumerate()
        {
            let settled = switch.settle(&mut None).await.expect("the program starts");
            assert_eq!(settled.owner_of("GET", "/u"), Owner::Typescript);
            assert_eq!(
                switch.fall_back("it ended with exit status: 1"),
                next,
                "{start}"
            );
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
        let why = switch
            .settle(&mut None)
            .await
            .expect_err("a folder is no lock");
        let todo = format!("delete the folder {}", folder.join("locks").display());
        assert!(
            why.contains("quit every LUCID") && why.contains(&todo),
            "{why}"
        );
        std::fs::remove_dir_all(&folder).expect("it is ours");
    }

    /// The engine ended by itself while a change waited: it starts with the owners it had, and the change is made once
    /// it is up and nothing is at work.
    #[tokio::test(start_paused = true)]
    async fn a_change_is_put_off_for_an_engine_that_has_to_start() {
        let folder = std::env::temp_dir().join(format!("lpo-{}", std::process::id()));
        let table = OwnerTable::from_json(TABLE).expect("a table");
        let a = table.with_owners(r#"{ "a": "rust" }"#).expect("owners");
        let (want, wanted) = watch::channel(a);
        let (mut switch, served) = OwnerSwitch::new(&folder, wanted);
        switch.settle(&mut None).await.expect("free");
        switch.worked();
        let guards = switch.guards();
        let at_work = guards.take(&served, "a", Duration::ZERO).await;
        assert!(at_work.is_some(), "ours");
        want.send_replace(table.clone());
        let mut hold = None;
        for _start in 0..3 {
            let settled = switch.settle(&mut hold).await.expect("as before");
            assert_eq!(settled.owner_of("GET", "/a"), Owner::Rust);
            switch.left();
        }
        assert!(!free(&folder, "a"), "kept");
        // While it starts the wish does not count, which would end it.
        let idle = || std::future::ready(EndNow::Free);
        let early = tokio::time::timeout(LONG_WAIT, switch.due(idle, |_| {})).await;
        assert!(early.is_err());
        switch.worked();
        let due = switch.due(idle, |_| {});
        tokio::pin!(due);
        let early = tokio::time::timeout(LONG_WAIT, &mut due).await;
        assert!(early.is_err(), "it waits for the request");
        drop(at_work);
        hold = due.await;
        switch.settle(&mut hold).await.expect("nobody is at work");
        switch.left();
        assert!(free(&folder, "a"), "given back");
        std::fs::remove_dir_all(&folder).expect("it is ours");
    }

    /// The way back from a change takes the group it brought: not while a request is at work on it.
    #[tokio::test(start_paused = true)]
    async fn a_group_does_not_go_back_while_a_request_is_at_work() {
        let folder = std::env::temp_dir().join(format!("lgk-{}", std::process::id()));
        let table = OwnerTable::from_json(TABLE).expect("a table");
        let (want, wanted) = watch::channel(table.clone());
        let (mut switch, served) = OwnerSwitch::new(&folder, wanted);
        switch.settle(&mut None).await.expect("nothing to lock");
        switch.worked();
        want.send_replace(table.with_owners(r#"{ "a": "rust" }"#).expect("owners"));
        switch.settle(&mut None).await.expect("free");
        let guards = switch.guards();
        let at_work = guards.take(&served, "a", Duration::ZERO).await;
        assert!(at_work.is_some(), "ours");
        // Two starts that fail bring the last owners.
        assert_eq!(switch.fall_back("it ended"), NextStart::Again);
        assert_eq!(switch.fall_back("it ended"), NextStart::Others);
        for start in 0..3 {
            let why = switch.settle(&mut None).await.expect_err("at work");
            assert!(
                why.contains("still at work on a group that is to go"),
                "{why}"
            );
            // It says nothing about the owners, however often.
            assert_eq!(switch.fall_back(&why), NextStart::Again, "{start}");
        }
        assert!(!free(&folder, "a"), "kept");
        drop(at_work);
        let mut hold = None;
        switch.settle(&mut hold).await.expect("nobody is at work");
        assert!(hold.is_some(), "until the engine is up");
        switch.left();
        assert!(free(&folder, "a"), "given back");
        std::fs::remove_dir_all(&folder).expect("it is ours");
    }

    /// A request at work is one more reason to be busy: everything goes on meanwhile, and the user hears of it.
    #[tokio::test(start_paused = true)]
    async fn a_change_waits_for_a_request_as_for_a_busy_engine() {
        let folder = std::env::temp_dir().join(format!("lwr-{}", std::process::id()));
        let table = OwnerTable::from_json(TABLE).expect("a table");
        let both = table.with_owners(r#"{ "a": "rust", "b": "rust" }"#);
        let (want, wanted) = watch::channel(both.expect("owners"));
        let (mut switch, served) = OwnerSwitch::new(&folder, wanted);
        switch.settle(&mut None).await.expect("free");
        switch.worked();
        let guards = switch.guards();
        // On a group that stays.
        let at_work = guards.take(&served, "b", Duration::ZERO).await;
        let heard = std::cell::RefCell::new(Vec::new());
        let due = switch.due(
            || std::future::ready(EndNow::Free),
            |text| heard.borrow_mut().push(text),
        );
        tokio::pin!(due);
        want.send_replace(table.with_owners(r#"{ "b": "rust" }"#).expect("owners"));
        let early = tokio::time::timeout(LONG_WAIT * 2, &mut due).await;
        assert!(early.is_err(), "it waits for the request");
        // One that comes meanwhile waits for a moment at most.
        tokio::select! {
            _ = &mut due => panic!("it waits for the request"),
            () = async {
                for group in ["a", "b"] {
                    let next = guards.take(&served, group, HOLD_WAIT * 2).await;
                    assert!(next.is_some(), "{group}");
                }
            } => {}
        }
        assert_eq!(heard.borrow().len(), 1, "{heard:?}");
        assert!(
            heard.borrow()[0].contains("a request to LUCID is still at work"),
            "{heard:?}"
        );
        // After the first try, one that comes is held back for less.
        tokio::select! {
            _ = &mut due => panic!("it waits for the request"),
            () = async {
                for _ in 0..20 {
                    tokio::time::sleep(Duration::from_millis(130)).await;
                    let began = Instant::now();
                    assert!(guards.take(&served, "b", HOLD_WAIT * 2).await.is_some());
                    assert!(began.elapsed() <= HOLD_WAIT / 10, "{:?}", began.elapsed());
                }
            } => {}
        }
        drop(at_work);
        let hold = due.await;
        assert!(hold.is_some());
        let next = guards.take(&served, "b", HOLD_WAIT * 2).await;
        assert!(next.is_none(), "nothing begins while the change is made");
        drop(hold);
        assert!(guards.take(&served, "b", Duration::ZERO).await.is_some());
        std::fs::remove_dir_all(&folder).expect("it is ours");
    }

    /// One that does not answer is ended as it is, with what waits for it.
    #[tokio::test(start_paused = true)]
    async fn an_engine_that_does_not_answer_is_not_waited_for() {
        let folder = std::env::temp_dir().join(format!("lna-{}", std::process::id()));
        let table = OwnerTable::from_json(TABLE).expect("a table");
        let a = table.with_owners(r#"{ "a": "rust" }"#).expect("owners");
        let (want, wanted) = watch::channel(a);
        let (mut switch, served) = OwnerSwitch::new(&folder, wanted);
        switch.settle(&mut None).await.expect("free");
        let _at_work = switch.guards().take(&served, "a", Duration::ZERO).await;
        let due = switch.due(|| std::future::ready(EndNow::NoAnswer), |_| {});
        want.send_replace(table.clone());
        let began = Instant::now();
        assert!(due.await.is_none());
        assert_eq!(began.elapsed(), Duration::ZERO);
        std::fs::remove_dir_all(&folder).expect("it is ours");
    }

    /// Changes, take-backs, engines that end or do not start and ways back, in an order made from a fixed seed: a
    /// request is only ever at work on a group whose lock this program holds.
    #[tokio::test(start_paused = true)]
    async fn in_no_order_of_changes_does_a_request_work_without_its_lock() {
        let folder = std::env::temp_dir().join(format!("lro-{}", std::process::id()));
        let table = OwnerTable::from_json(TABLE).expect("a table");
        let (want, wanted) = watch::channel(table.clone());
        let (mut switch, served) = OwnerSwitch::new(&folder, wanted);
        let guards = switch.guards();
        let mut seed = 0x1383_u64;
        let mut pick = move |n: u64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (seed >> 33) % n
        };
        let (mut hold, mut up, mut requests) = (None, false, Vec::new());
        let (mut changes, mut taken) = (0, 0);
        for step in 0..600 {
            match pick(6) {
                0 => {
                    let owner = |rust| if rust == 0 { "typescript" } else { "rust" };
                    let (a, b) = (owner(pick(2)), owner(pick(2)));
                    let owners = format!(r#"{{ "a": "{a}", "b": "{b}" }}"#);
                    want.send_replace(table.with_owners(&owners).expect("owners"));
                }
                1 => {
                    let group = ["a", "b"][usize::from(pick(2) == 1)];
                    if let Some(guard) = guards.take(&served, group, Duration::ZERO).await {
                        requests.push((group, guard));
                        taken += 1;
                    }
                }
                2 if !requests.is_empty() => {
                    requests.remove(usize::try_from(pick(8)).expect("small") % requests.len());
                }
                3 if up => {
                    let due = switch.due(|| std::future::ready(EndNow::Free), |_| {});
                    if let Ok(held) = tokio::time::timeout(Duration::from_secs(3), due).await {
                        hold = hold.take().or(held);
                        up = false;
                        changes += 1;
                    }
                }
                4 if !up => match switch.settle(&mut hold).await {
                    Ok(_) if pick(3) > 0 => {
                        switch.left();
                        switch.worked();
                        (hold, up) = (None, true);
                    }
                    settled => {
                        switch.left();
                        let why = settled.err().unwrap_or_default();
                        if switch.fall_back(&why) == NextStart::Same {
                            hold = None;
                        }
                    }
                },
                // The engine ends by itself.
                5 if up && pick(4) == 0 => up = false,
                _ => {}
            }
            for (group, _) in &requests {
                assert!(!free(&folder, group), "{step}: {group}");
                let path = format!("/{group}");
                assert_eq!(
                    served.borrow().owner_of("GET", &path),
                    Owner::Rust,
                    "{step}"
                );
            }
        }
        assert!(changes > 5 && taken > 20, "{changes} {taken}");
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
        let why = switch.settle(&mut None).await.expect_err("held");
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
        let lock = |group| {
            group_lock(&folder, group, Duration::ZERO)
                .expect("a lock")
                .expect("free")
        };
        let (first, second) = (lock("incidents"), lock("usage"));
        let began = Instant::now();
        let mut held = None;
        let (settled, ()) = tokio::join!(switch.settle(&mut held), async {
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
        let started = switch.settle(&mut None).await.expect("the program starts");
        assert_eq!(started.owner_of("GET", "/a"), Owner::Typescript);
        switch.worked();
        want.send_replace(rust);
        let why = switch.settle(&mut None).await.expect_err("it may be held");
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
        let why = switch
            .settle(&mut None)
            .await
            .expect_err("somebody else switches");
        assert!(why.contains("the lock owner-switch"), "{why}");
        assert!(began.elapsed() >= SWITCH_WAIT, "{:?}", began.elapsed());
        assert!(free(&folder, "a"), "not taken");
        std::fs::remove_dir_all(&folder).expect("it is ours");
    }
}
