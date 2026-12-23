// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The folder omp starts in: LUCID's own, with nothing of the user's in it. Only the session gets the workspace.

use std::collections::BTreeSet;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use super::{LaunchError, locked};
use crate::engine_discovery::pid_alive;

/// `omp-start-<pid>-<n>`.
const PREFIX: &str = "omp-start-";

/// The `<n>` of the folders this process made. One of its own number that is not in here was left
/// by an engine that had the number before, as in a container.
static MADE: Mutex<BTreeSet<u64>> = Mutex::new(BTreeSet::new());

/// What is in it: name and content.
#[cfg(not(windows))]
const FILES: [(&str, &str); 1] = [("tsconfig.json", "{}\n")];
/// What is in it: name and content. Bun on Windows opens neither `/dev/null` nor `NUL` as its
/// settings, so there they are an empty file.
#[cfg(windows)]
const FILES: [(&str, &str); 2] = [("tsconfig.json", "{}\n"), (BUNFIG, "")];
#[cfg(windows)]
const BUNFIG: &str = "bunfig.toml";

/// A folder made for one start. Removed when dropped, with the files made here and no others.
#[derive(Debug)]
pub(super) struct StartFolder {
    path: PathBuf,
    /// The folder itself, wherever `path` leads by now. On Windows nobody can rename or remove it
    /// while this is open. None only while it is dropped.
    open: Option<File>,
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
            locked(&MADE).insert(n);
            match builder.create(&path) {
                Ok(()) => break path,
                // Left by a process that had this pid.
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    locked(&MADE).remove(&n);
                }
                Err(e) => return Err(e),
            }
        };
        let folder = Self {
            open: Some(open(&path)?),
            path,
        };
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt as _;
            // The new folder is this user's.
            let made = folder.open.as_ref().map(File::metadata).transpose()?;
            same_owner(made.map(|made| made.uid()), fs::metadata(&parent)?.uid())?;
        }
        for (name, content) in FILES {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(folder.path.join(name))?;
            file.write_all(content.as_bytes())?;
        }
        Ok((folder, parent))
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    /// Empty settings for Bun, by an absolute path.
    #[cfg_attr(
        not(windows),
        expect(clippy::unused_self, reason = "a file in it on Windows")
    )]
    pub(super) fn bun_settings(&self) -> PathBuf {
        #[cfg(windows)]
        return self.path.join(BUNFIG);
        #[cfg(not(windows))]
        PathBuf::from("/dev/null")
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
        if self.in_place() {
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
    for (name, _) in FILES {
        let _ = fs::remove_file(folder.join(name));
    }
    let _ = fs::remove_dir(folder);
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
            let made = locked(&MADE);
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
        inside.all(|entry| {
            entry.is_ok_and(|entry| FILES.iter().any(|(name, _)| entry.file_name() == *name))
        })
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

/// On every system; what only unix has is in `tests/short_answers.rs`.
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
        for (name, content) in FILES {
            let there = fs::read_to_string(path.join(name)).expect("file");
            assert_eq!(there, content);
        }
        let settings = folder.bun_settings();
        assert!(settings.is_absolute(), "{settings:?}");
        assert_eq!(fs::read(&settings).expect("Bun can read it"), b"");
        drop(folder);
        assert!(!path.exists(), "{path:?}");
        assert!(parent.is_dir());
        fs::remove_dir_all(&base).expect("clean up");
    }
}
