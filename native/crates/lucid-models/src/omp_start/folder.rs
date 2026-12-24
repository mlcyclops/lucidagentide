// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The folder omp starts in: LUCID's own, with nothing of the user's in it. omp goes to the workspace itself.

use std::collections::BTreeSet;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use super::LaunchError;
use crate::engine_discovery::pid_alive;

/// `omp-start-<pid>-<n>`.
const PREFIX: &str = "omp-start-";

/// The `<n>` of the folders this process made. One of its own number that is not in here was left
/// by an engine that had the number before, as in a container.
static MADE: Mutex<BTreeSet<u64>> = Mutex::new(BTreeSet::new());

/// What Bun reads there: two settings files that set nothing.
const EMPTY: [(&str, &str); 2] = [(BUNFIG, ""), (TSCONFIG, "{}\n")];
const BUNFIG: &str = "bunfig.toml";
const TSCONFIG: &str = "tsconfig.json";
/// The session's rules for shell commands, for a session that has a shell. No name Bun looks for.
const RULES: &str = "bash-rules.json";
/// The model of each of omp's roles, for a session whose models are managed.
const ROLES: &str = "model-roles.json";
/// Marks a folder whose omp a holder keeps running after this process. No sweep removes it.
const HELD: &str = "held";
const FILES: [&str; 4] = [BUNFIG, TSCONFIG, RULES, ROLES];

fn made() -> MutexGuard<'static, BTreeSet<u64>> {
    // Whole between two statements, so a panic elsewhere does not matter.
    MADE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A folder made for one start. Removed when dropped, with the files made here and no others.
#[derive(Debug)]
pub(super) struct StartFolder {
    path: PathBuf,
    /// The folder itself, wherever `path` leads by now. On Windows nobody can rename or remove it
    /// while this is open. None only while it is dropped.
    open: Option<File>,
    /// Left to an agent that outlives this process; [`remove_held`] removes it.
    held: bool,
}

impl StartFolder {
    /// Make one in `parent`, a folder of LUCID's own, which is made when it is not there. Making it
    /// fails on anything that is there already, so it is new and no link, and only the user may
    /// write to it and to `parent`. Folders left by processes that are gone are removed.
    pub(super) fn new(parent: &Path) -> Result<Self, LaunchError> {
        let failed = |error: io::Error| {
            LaunchError::StartFolder(format!("no folder in {}: {error}", parent.display()))
        };
        if !parent.is_absolute() {
            return Err(failed(io::Error::other("not an absolute path")));
        }
        let (folder, parent) = Self::make(parent).map_err(failed)?;
        remove_left(&parent);
        Ok(folder)
    }

    fn make(parent: &Path) -> io::Result<(Self, PathBuf)> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        #[cfg_attr(not(unix), expect(unused_mut, reason = "the mode is set on unix"))]
        let mut builder = DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        match builder.create(parent) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
            _ => {}
        }
        let parent = real(parent)?;
        #[cfg(unix)]
        if std::os::unix::fs::PermissionsExt::mode(&fs::metadata(&parent)?.permissions()) & 0o022
            != 0
        {
            return Err(io::Error::other("others may write to it"));
        }
        let path = loop {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = parent.join(format!("{PREFIX}{}-{n}", std::process::id()));
            // Before it is there, so no sweep ever takes it for one that was left.
            made().insert(n);
            match builder.create(&path) {
                Ok(()) => break path,
                // Left by a process that had this pid.
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    made().remove(&n);
                }
                Err(e) => return Err(e),
            }
        };
        let folder = Self {
            open: Some(open(&path)?),
            path,
            held: false,
        };
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt as _;
            // The new folder is this user's.
            let made = folder.open.as_ref().map(File::metadata).transpose()?;
            same_owner(made.map(|made| made.uid()), fs::metadata(&parent)?.uid())?;
        }
        for (name, content) in EMPTY {
            folder.write(name, content)?;
        }
        Ok((folder, parent))
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    /// Empty settings for Bun, by an absolute path.
    pub(super) fn bunfig(&self) -> PathBuf {
        self.path.join(BUNFIG)
    }

    /// The same for its TypeScript settings.
    pub(super) fn tsconfig(&self) -> PathBuf {
        self.path.join(TSCONFIG)
    }

    /// Put the session's rules for shell commands there.
    pub(super) fn write_rules(&self, rules: &str) -> Result<PathBuf, LaunchError> {
        self.settings(RULES, rules)
    }

    /// Put the models of omp's roles there.
    pub(super) fn write_roles(&self, roles: &str) -> Result<PathBuf, LaunchError> {
        self.settings(ROLES, roles)
    }

    fn settings(&self, name: &str, content: &str) -> Result<PathBuf, LaunchError> {
        self.write(name, content)
            .map_err(|e| LaunchError::StartFolder(format!("no {name}: {e}")))?;
        Ok(self.path.join(name))
    }

    /// Leave the folder to an omp that a holder keeps running after this process: dropping it
    /// removes nothing, and no later start sweeps it.
    pub(super) fn hold(&mut self) -> Result<(), LaunchError> {
        self.write(HELD, "")
            .map_err(|e| LaunchError::StartFolder(format!("no {HELD} mark: {e}")))?;
        self.held = true;
        Ok(())
    }

    fn write(&self, name: &str, content: &str) -> io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(self.path.join(name))?;
        file.write_all(content.as_bytes())
    }

    /// Whether `path` still leads to the folder that was made.
    #[cfg(unix)]
    fn in_place(&self) -> bool {
        use std::os::unix::fs::MetadataExt as _;
        // While it is open no other folder gets its inode.
        let made = self.open.as_ref().and_then(|open| open.metadata().ok());
        let made = made.map(|made| (made.dev(), made.ino()));
        let there = fs::symlink_metadata(&self.path).map(|m| (m.dev(), m.ino()));
        made.is_some() && made == there.ok()
    }

    #[cfg(not(unix))]
    fn in_place(&self) -> bool {
        fs::symlink_metadata(&self.path).is_ok_and(|m| m.is_dir())
    }
}

impl Drop for StartFolder {
    fn drop(&mut self) {
        // What cannot be removed now, a later start does.
        if !self.held && self.in_place() {
            // Windows does not remove a folder that is open like this.
            self.open = None;
            remove(&self.path);
        }
    }
}

/// The parent has to belong to the user the new folder belongs to.
#[cfg(unix)]
fn same_owner(made: Option<u32>, parent: u32) -> io::Result<()> {
    if made == Some(parent) {
        Ok(())
    } else {
        Err(io::Error::other("it belongs to somebody else"))
    }
}

/// The folder at `path`, kept open.
fn open(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        options.share_mode(0x1 | 0x2); // read and write, not delete
        options.custom_flags(0x0200_0000); // FILE_FLAG_BACKUP_SEMANTICS: open a folder
    }
    options.open(path)
}

/// The files made here, then the folder, which stays when anything else is in it.
fn remove(folder: &Path) {
    for name in FILES {
        let _ = fs::remove_file(folder.join(name));
    }
    let _ = fs::remove_dir(folder);
}

/// Remove a folder that was left to a held omp ([`StartFolder::hold`]), once that omp has ended.
/// Anything that is no such folder, or holds more than the files made here, stays.
pub(super) fn remove_held(folder: &Path) {
    let named = folder
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with(PREFIX));
    let marked = fs::symlink_metadata(folder.join(HELD)).is_ok_and(|mark| mark.is_file());
    if named && marked && fs::symlink_metadata(folder).is_ok_and(|f| f.is_dir()) {
        let _ = fs::remove_file(folder.join(HELD));
        if only_ours(folder) {
            remove(folder);
        }
    }
}

/// Remove what engines that are gone left in `parent`: only folders of this name that hold
/// nothing but the files made here.
fn remove_left(parent: &Path) {
    let Ok(entries) = fs::read_dir(parent) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let numbers = name
            .to_str()
            .and_then(|name| name.strip_prefix(PREFIX)?.split_once('-'))
            .and_then(|(pid, n)| Some((pid.parse::<u32>().ok()?, n.parse::<u64>().ok()?)));
        let Some((pid, n)) = numbers else { continue };
        // Of the entry itself, so a link is none.
        if !entry.file_type().is_ok_and(|kind| kind.is_dir()) || !only_ours(&entry.path()) {
            continue;
        }
        if pid == std::process::id() {
            // Held across the removal: another sweep could free the name and a start take it.
            let made = made();
            if !made.contains(&n) {
                remove(&entry.path());
            }
        } else if !pid_alive(pid) {
            remove(&entry.path());
        }
    }
}

fn only_ours(folder: &Path) -> bool {
    fs::read_dir(folder).is_ok_and(|mut inside| {
        inside.all(|entry| entry.is_ok_and(|e| FILES.iter().any(|name| e.file_name() == *name)))
    })
}

/// An absolute path to what is there, as other programs take it: on Windows not the `\\?\` form
/// that [`fs::canonicalize`] gives.
pub(super) fn real(path: &Path) -> io::Result<PathBuf> {
    if cfg!(windows) {
        let path = std::path::absolute(path)?;
        fs::metadata(&path)?;
        Ok(path)
    } else {
        fs::canonicalize(path)
    }
}

/// On every system; what only unix has is in `tests/omp_start.rs` and `tests/short_answers.rs`.
#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_parent_of_another_user_is_refused() {
        same_owner(Some(1000), 1000).expect("this user's");
        for (made, parent) in [(Some(1000), 0), (Some(0), 1000), (None, 1000)] {
            let error = same_owner(made, parent).expect_err("somebody else's");
            assert_eq!(error.to_string(), "it belongs to somebody else");
        }
    }

    #[test]
    fn it_is_made_with_its_files_and_removed_with_its_parent_kept() {
        let base = std::env::temp_dir().join(format!("lucid-start-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir(&base).expect("base");
        let parent = base.join("own");
        let folder = StartFolder::new(&parent).expect("made");
        let path = folder.path().to_owned();
        assert!(!path.to_string_lossy().starts_with(r"\\?\"), "{path:?}");
        assert_eq!(path.parent(), Some(&*real(&parent).expect("parent")));
        for (name, content) in EMPTY {
            let there = fs::read_to_string(path.join(name)).expect("file");
            assert_eq!(there, content);
        }
        for settings in [folder.bunfig(), folder.tsconfig()] {
            assert!(settings.is_absolute() && settings.is_file(), "{settings:?}");
        }
        folder.write_rules("{}").expect("rules");
        folder.write_rules("{}").expect_err("written once");
        folder.write_roles("{}").expect("roles");
        drop(folder);
        assert!(!path.exists(), "{path:?}");
        assert!(parent.is_dir());
        fs::remove_dir_all(&base).expect("clean up");
    }

    #[test]
    fn a_held_folder_outlives_its_start_and_every_sweep_until_it_is_removed_by_name() {
        let base = std::env::temp_dir().join(format!("lucid-held-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir(&base).expect("base");
        let parent = base.join("own");
        let mut folder = StartFolder::new(&parent).expect("made");
        folder.hold().expect("held");
        let path = folder.path().to_owned();
        drop(folder);
        assert!(path.join(BUNFIG).is_file(), "dropping it removes nothing");
        // As a later engine sees it: not one of its own, and not empty of other files.
        let name = path.to_string_lossy();
        let number = name.rsplit('-').next().and_then(|n| n.parse().ok());
        assert!(made().remove(&number.expect("a number")), "{path:?}");
        drop(StartFolder::new(&parent).expect("a later start sweeps"));
        assert!(path.join(BUNFIG).is_file(), "no sweep takes it");
        let other = parent.join("not-a-start");
        fs::create_dir(&other).expect("other");
        fs::write(other.join(HELD), "").expect("mark");
        remove_held(&other);
        assert!(other.is_dir(), "only a start folder is removed");
        remove_held(&path);
        assert!(!path.exists(), "{path:?}");
        fs::remove_dir_all(&base).expect("clean up");
    }
}
