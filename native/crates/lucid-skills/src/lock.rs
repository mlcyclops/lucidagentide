// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The common lock (`lucid_base::common_lock`) as the stores here take it.
//!
//! The lock of a write of the skill stores never lies beside what is written: a workspace is the user's own folder,
//! often a git repository, where a lock file without access rights stops `git add`, and an agent writes there; the
//! folder above a registry of the organization's policy may not be writable. It lies in `~/.omp/locks`, which every
//! LUCID of a user shares whatever its data folder is, under the name `skills-write-<16 hex>`: one lock per place
//! written to, from the SHA-256 of the place's real path (`docs/parity/common-lock.md`).

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use lucid_base::common_lock::{FileLock, group_lock};

use crate::real_file;
use crate::skill_publish::sha256_hex;

/// Where the write locks of the skill stores lie.
#[derive(Debug, Clone)]
pub struct Locks(PathBuf);

impl Locks {
    /// Those of the user whose home folder is `home`.
    #[must_use]
    pub fn of_home(home: &Path) -> Self {
        Self(home.join(".omp"))
    }

    /// The lock of one write to the folder `place`. Its name is not the group's: an engine that owns `skills` holds
    /// `locks/skills.lock` in its data folder for its whole run.
    ///
    /// # Errors
    /// `locks` or the lock file is a link or cannot be opened, or another engine still holds it after `wait`.
    pub fn writer(&self, place: &Path, wait: Duration) -> io::Result<FileLock> {
        let real = real_place(place);
        let hash = sha256_hex(real.to_string_lossy().as_bytes());
        let name = format!("skills-write-{}", &hash[..16]);
        writer(&self.0, &name, wait)
    }
}

/// The real path of `place`, whether or not it is there yet: that of the nearest folder above that is, with the rest
/// as given.
fn real_place(place: &Path) -> PathBuf {
    let place = std::path::absolute(place).unwrap_or_else(|_| place.to_path_buf());
    let mut there = place.as_path();
    loop {
        if let Ok(real) = real_file::real_path(there) {
            // `there` is a prefix of `place`.
            let rest = place.strip_prefix(there).unwrap_or(Path::new(""));
            return if rest.as_os_str().is_empty() {
                real
            } else {
                real.join(rest)
            };
        }
        let Some(above) = there.parent() else {
            return place;
        };
        there = above;
    }
}

/// The writer lock `group` in `folder/locks`.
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skill_publish::tag;

    #[test]
    fn a_place_has_one_name_however_it_is_written() {
        let base = std::env::temp_dir().join(format!("lucid-place-{}", tag().unwrap()));
        std::fs::create_dir_all(base.join("real")).unwrap();
        let real = real_file::real_path(&base).unwrap().join("real");
        assert_eq!(real_place(&base.join("real")), real);
        assert_eq!(real_place(&base.join("real/not/yet")), real.join("not/yet"));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(base.join("real"), base.join("link")).unwrap();
            assert_eq!(real_place(&base.join("link")), real);
            assert_eq!(real_place(&base.join("link/not/yet")), real.join("not/yet"));
            // The name the docs give: `skills-write-` and the first 16 hex of the SHA-256 of that path.
            let locks = Locks::of_home(&base);
            let _held = locks.writer(&base.join("link"), Duration::ZERO).unwrap();
            let hash = sha256_hex(real.to_str().unwrap().as_bytes());
            let file = format!(".omp/locks/skills-write-{}.lock", &hash[..16]);
            assert!(base.join(file).exists());
        }
        let _ = std::fs::remove_dir_all(&base);
    }
}
