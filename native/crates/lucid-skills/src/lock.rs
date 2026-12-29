// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The common lock (`lucid_base::common_lock`) as the stores here take it. A store's folder may be one an
//! agent writes, so a `locks` folder or lock file that is a link is refused before it is opened.

use std::io;
use std::path::Path;
use std::time::Duration;

use lucid_base::common_lock::{FileLock, group_lock};

/// The lock of one write of the skill stores. Its name is not the group's: an engine that owns `skills` holds
/// `locks/skills.lock` for its whole run, and a folder written here may be that engine's data folder.
pub(crate) const SKILLS_WRITE: &str = "skills-write";

/// The writer lock `group` beside the files in `folder`.
///
/// # Errors
/// `locks` or the lock file is a link or cannot be opened, or another engine still holds it after `wait`.
pub(crate) fn writer(folder: &Path, group: &str, wait: Duration) -> io::Result<FileLock> {
    let locks = folder.join("locks");
    let linked = |p: &Path| p.symlink_metadata().is_ok_and(|m| m.is_symlink());
    if linked(&locks) || linked(&locks.join(format!("{group}.lock"))) {
        return Err(io::Error::other("the lock path is a link"));
    }
    group_lock(folder, group, wait)?
        .ok_or_else(|| io::Error::other("another engine is writing there; try again"))
}
