// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The folders of the skill registry, walked one level at a time: below the root no level is a link. On
//! Unix every step is taken from the open folder above it.

use std::ffi::OsStr;
use std::fs::File;
use std::io;
use std::path::Path;

use crate::real_file;

/// What [`Folder::walk`] does about a level that is not there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Missing {
    Create,
    Refuse,
}

/// A name for a file being written, short whatever the name it will take.
fn temp_name() -> io::Result<String> {
    let mut random = [0; 4];
    getrandom::fill(&mut random).map_err(io::Error::other)?;
    let (pid, random) = (std::process::id(), u32::from_le_bytes(random));
    Ok(format!(".{pid}.{random:08x}.tmp"))
}

#[cfg(unix)]
pub(crate) use unix::Folder;

#[cfg(unix)]
mod unix {
    use std::io::Write as _;
    use std::os::fd::OwnedFd;

    use rustix::fs::{AtFlags, CWD, FileType, Mode, OFlags, fchmod, mkdirat, openat};
    use rustix::fs::{renameat, statat, unlinkat};
    use rustix::io::Errno;

    use super::{File, Missing, OsStr, Path, io, real_file, temp_name};

    const FOLDER: OFlags = OFlags::RDONLY
        .union(OFlags::DIRECTORY)
        .union(OFlags::CLOEXEC);

    /// An open folder.
    pub(crate) struct Folder(OwnedFd);

    impl Folder {
        /// The root, which the user may have linked elsewhere.
        pub(crate) fn root(path: &Path) -> io::Result<Self> {
            Ok(Self(openat(CWD, path, FOLDER, Mode::empty())?))
        }

        /// The folder `rel` below this one.
        pub(crate) fn walk(&self, rel: &Path, missing: Missing) -> io::Result<Self> {
            let mut at = self.0.try_clone()?;
            for level in rel {
                if missing == Missing::Create {
                    match mkdirat(&at, level, Mode::RWXU | Mode::RWXG | Mode::RWXO) {
                        Ok(()) | Err(Errno::EXIST) => {}
                        Err(e) => return Err(e.into()),
                    }
                }
                at = openat(&at, level, FOLDER | OFlags::NOFOLLOW, Mode::empty())?;
            }
            Ok(Self(at))
        }

        /// The regular file `name`, as [`real_file::open`].
        pub(crate) fn open(&self, name: &OsStr) -> io::Result<File> {
            real_file::open_at(&self.0, Path::new(name))
        }

        /// Writes `name` through a temp file and a rename. A replaced file keeps its permissions.
        pub(crate) fn replace(&self, name: &OsStr, data: &[u8]) -> io::Result<()> {
            let all = Mode::RWXU | Mode::RWXG | Mode::RWXO;
            let kept = statat(&self.0, name, AtFlags::SYMLINK_NOFOLLOW)
                .ok()
                .filter(|s| FileType::from_raw_mode(s.st_mode) == FileType::RegularFile)
                .map(|s| Mode::from_raw_mode(s.st_mode) & all);
            let tmp = temp_name()?;
            // A new file gets what a plain write gives it: 0666 less the umask.
            let plain = Mode::RUSR | Mode::WUSR | Mode::RGRP | Mode::WGRP | Mode::ROTH | Mode::WOTH;
            let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC;
            let file = openat(&self.0, &tmp, flags, kept.unwrap_or(plain))?;
            let written = kept
                .map_or(Ok(()), |mode| fchmod(&file, mode))
                .map_err(io::Error::from)
                .and_then(|()| File::from(file).write_all(data))
                .and_then(|()| Ok(renameat(&self.0, &tmp, &self.0, name)?));
            if written.is_err() {
                let _ = unlinkat(&self.0, &tmp, AtFlags::empty()); // already renamed or gone
            }
            written
        }
    }
}

/// An existing folder.
#[cfg(not(unix))]
pub(crate) struct Folder(std::path::PathBuf);

#[cfg(not(unix))]
impl Folder {
    /// The root, which the user may have linked elsewhere.
    pub(crate) fn root(path: &Path) -> io::Result<Self> {
        if path.is_dir() {
            Ok(Self(path.to_path_buf()))
        } else {
            Err(io::Error::from(io::ErrorKind::NotADirectory))
        }
    }

    /// The folder `rel` below this one.
    pub(crate) fn walk(&self, rel: &Path, missing: Missing) -> io::Result<Self> {
        let mut at = self.0.clone();
        for level in rel {
            at.push(level);
            if missing == Missing::Create {
                match std::fs::create_dir(&at) {
                    Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
                    _ => {}
                }
            }
            // A junction is a link here too.
            if !at.symlink_metadata()?.is_dir() {
                return Err(io::Error::from(io::ErrorKind::NotADirectory));
            }
        }
        Ok(Self(at))
    }

    /// The regular file `name`, as [`real_file::open`].
    pub(crate) fn open(&self, name: &OsStr) -> io::Result<File> {
        real_file::open(&self.0.join(name))
    }

    /// Writes `name` through a temp file and a rename.
    pub(crate) fn replace(&self, name: &OsStr, data: &[u8]) -> io::Result<()> {
        use std::io::Write as _;

        let tmp = self.0.join(temp_name()?);
        let written = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .and_then(|mut f| f.write_all(data))
            .and_then(|()| {
                lucid_base::atomic_file::with_retry(|| std::fs::rename(&tmp, self.0.join(name)))
            });
        if written.is_err() {
            let _ = std::fs::remove_file(&tmp); // never created or already renamed
        }
        written
    }
}
