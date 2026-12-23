// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Opening a stored file in a folder an agent may write: a regular file, never through a link, never
//! blocking, and never more than a cap.

use std::fs::File;
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};

/// `realpathSync`: links resolved, and on Windows the usual form, not the `\\?\` one, in which `/` does not
/// separate.
pub(crate) fn real_path(path: &Path) -> io::Result<PathBuf> {
    let real = std::fs::canonicalize(path)?;
    if !cfg!(windows) {
        return Ok(real);
    }
    let Some(rest) = real.to_str().and_then(|p| p.strip_prefix(r"\\?\")) else {
        return Ok(real);
    };
    Ok(rest
        .strip_prefix(r"UNC\")
        .map_or_else(|| PathBuf::from(rest), |share| format!(r"\\{share}").into()))
}

/// The regular file at `path` itself. A rename over `path` while it opens gives the old file or the new
/// one, never a refusal.
#[cfg(unix)]
pub(crate) fn open(path: &Path) -> io::Result<File> {
    open_at(rustix::fs::CWD, path)
}

/// [`open`] for `path` below the open folder `dir`.
#[cfg(unix)]
pub(crate) fn open_at(dir: impl std::os::fd::AsFd, path: &Path) -> io::Result<File> {
    use rustix::fs::{Mode, OFlags};
    // Opening a FIFO nobody writes to would block before there is anything to stat.
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    regular(File::from(rustix::fs::openat(
        dir,
        path,
        flags,
        Mode::empty(),
    )?))
}

/// The regular file at `path` itself.
#[cfg(not(unix))]
pub(crate) fn open(path: &Path) -> io::Result<File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::custom_flags(&mut options, 0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
    regular(options.open(path)?)
}

fn regular(file: File) -> io::Result<File> {
    if file.metadata()?.is_file() {
        Ok(file)
    } else {
        Err(io::Error::other("not a regular file"))
    }
}

/// The bytes of an open file, refusing more than `max`.
pub(crate) fn read_capped(file: File, max: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file.take(max.saturating_add(1)).read_to_end(&mut bytes)?;
    if u64::try_from(bytes.len()).map_or(true, |n| n > max) {
        return Err(io::Error::from(io::ErrorKind::FileTooLarge));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn a_file_replaced_by_rename_while_it_is_opened_still_opens() {
        let dir = std::env::temp_dir().join(format!("lucid-real-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a temp dir");
        let (path, next) = (dir.join("f"), dir.join("next"));
        std::fs::write(&path, "same").expect("file");
        let done = AtomicBool::new(false);
        let mut refused = 0;
        std::thread::scope(|s| {
            s.spawn(|| {
                while !done.load(Ordering::Relaxed) {
                    std::fs::write(&next, "same").expect("next");
                    // Windows may refuse a rename over an open file; the next round does it.
                    let _ = std::fs::rename(&next, &path);
                }
            });
            refused = (0..50_000).filter(|_| super::open(&path).is_err()).count();
            done.store(true, Ordering::Relaxed);
        });
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(refused, 0);
    }
}
