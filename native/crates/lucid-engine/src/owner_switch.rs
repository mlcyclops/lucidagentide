// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Moving a group from one engine to the other while the app runs.
//!
//! The TypeScript engine learns its part at its start and keeps it to its end. So a group moves between two runs of that
//! engine: the old one has ended before this program takes or gives a lock, and the new one starts after that. At no
//! moment do two programs own a group. What a client asks for in between is refused, and it is told so.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use lucid_base::common_lock::{FileLock, group_lock};
use tokio::sync::watch;

use crate::owners::{Owner, OwnerTable};

/// Which groups this program owns, and their locks.
#[derive(Debug)]
pub struct OwnerSwitch {
    wanted: watch::Receiver<OwnerTable>,
    serving: watch::Sender<OwnerTable>,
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
        let switch = Self {
            wanted,
            serving,
            folder: folder.to_owned(),
            held: BTreeMap::new(),
        };
        (switch, served)
    }

    /// Resolves when other owners are wanted than [`Self::settle`] has settled last.
    pub(crate) async fn changed(&mut self) {
        if self.wanted.changed().await.is_err() {
            // Nobody can want anything else any more.
            std::future::pending::<()>().await;
        }
    }

    /// Makes the wanted owners the real ones. Only while no TypeScript engine runs. When it fails, nothing has changed.
    pub(crate) fn settle(&mut self) -> Result<OwnerTable, String> {
        let table = self.wanted.borrow_and_update().clone();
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
