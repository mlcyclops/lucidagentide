// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Moving a group from one engine to the other while the app runs.
//!
//! The TypeScript engine learns its part at its start and keeps it to its end. So a group moves between two runs of that
//! engine: the old one has ended before this program takes or gives a lock, and the new one starts after that. At no
//! moment do two programs own a group. What a client asks for in between is refused, and it is told so.
//!
//! The whole engine ends, whichever group moves, and its other work with it. So a wish waits until the engine is not busy.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use lucid_base::common_lock::{FileLock, group_lock};
use tokio::sync::watch;

use crate::internal::InternalCalls;
use crate::log::log;
use crate::owners::{Owner, OwnerTable};

/// Between two questions to an engine that is busy.
const BUSY_AGAIN: Duration = Duration::from_millis(500);

/// Starts with new owners before the last ones count again.
const TRIES: u8 = 2;

/// Which groups this program owns, and their locks.
#[derive(Debug)]
pub struct OwnerSwitch {
    wanted: watch::Receiver<OwnerTable>,
    serving: watch::Sender<OwnerTable>,
    /// What [`Self::settle`] makes real: the last wish, or `worked` when the engine did not start with that.
    goal: OwnerTable,
    /// The last owners the engine came up with.
    worked: Option<OwnerTable>,
    /// Starts that failed with `goal`.
    failed: u8,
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
            wanted,
            serving,
            folder: folder.to_owned(),
            held: BTreeMap::new(),
        };
        (switch, served)
    }

    /// Where the locks are.
    pub(crate) fn folder(&self) -> &Path {
        &self.folder
    }

    /// Resolves when a new wish names other owners than the real ones and the engine is not busy. Without `calls`
    /// nobody can ask it that.
    pub(crate) fn due(&self, calls: Option<InternalCalls>) -> impl Future<Output = ()> + use<> {
        let (mut wanted, serving) = (self.wanted.clone(), self.serving.subscribe());
        async move {
            while wanted.changed().await.is_ok() {
                let mut told = false;
                loop {
                    let same = wanted.borrow_and_update().same_owners(&serving.borrow());
                    if same {
                        break;
                    }
                    let why = match &calls {
                        Some(calls) => calls.why_not_end().await,
                        None => None,
                    };
                    let Some(why) = why else { return };
                    if !told {
                        told = true;
                        log(format_args!("a group waits for its new owner: {why}"));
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
    }

    /// After a start that failed. The second one in a row makes the last owners that worked the ones to settle next,
    /// until there is a new wish: the first can have another reason, such as a program that ended the engine. True when
    /// they have changed.
    pub(crate) fn fall_back(&mut self) -> bool {
        match &self.worked {
            Some(worked) if !worked.same_owners(&self.goal) => {
                self.failed += 1;
                let refused = self.failed >= TRIES;
                if refused {
                    self.goal = worked.clone();
                }
                refused
            }
            _ => false,
        }
    }

    /// Makes the wanted owners the real ones. Only while no TypeScript engine runs. When it fails, nothing has changed.
    pub(crate) fn settle(&mut self) -> Result<OwnerTable, String> {
        let wish = self.wanted.borrow_and_update();
        if wish.has_changed() {
            self.goal = wish.clone();
            self.failed = 0;
        }
        drop(wish);
        let table = self.goal.clone();
        let mut taken = BTreeMap::new();
        let mine = |name: &str| {
            let mut groups = table.groups();
            groups.any(|g| g.name() == name && g.owner() == Owner::Rust)
        };
        for group in table.groups().filter(|g| mine(g.name())) {
            if self.held.contains_key(group.name()) {
                continue;
            }
            let place = self.folder.display();
            let lock = group_lock(&self.folder, group.name(), Duration::ZERO)
                .map_err(|e| {
                    let name = group.name();
                    format!("the lock of the group {name} in {place} cannot be used: {e}")
                })?
                .ok_or_else(|| {
                    let name = group.name();
                    format!("another engine still holds the group {name} in {place}")
                })?;
            taken.insert(group.name().to_owned(), lock);
        }
        self.serving.send_replace(table.clone());
        self.held.retain(|name, _| mine(name));
        self.held.append(&mut taken);
        Ok(table)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABLE: &str = r#"{ "version": 1, "groups": [
        { "name": "a", "step": 1, "owner": "typescript", "routes": ["GET /a"], "files": [] },
        { "name": "b", "step": 1, "owner": "typescript", "routes": ["GET /b"], "files": [] }] }"#;

    fn free(folder: &Path, group: &str) -> bool {
        group_lock(folder, group, Duration::ZERO)
            .expect("a lock")
            .is_some()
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
        switch.settle().expect("free now");
        assert!(free(&folder, "a"), "given back");
        assert!(!free(&folder, "b"), "taken");
        drop(switch);
        assert!(free(&folder, "b"), "it goes with the program");
        std::fs::remove_dir_all(&folder).expect("it is ours");
    }
}
