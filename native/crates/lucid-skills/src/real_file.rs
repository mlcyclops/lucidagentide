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

/// The regular file at `path` itself. While a rename puts another file at `path`, Windows can say for a moment that
/// there is no such file, or that it is in use; those answers are asked for again for 150 ms, so a rename over `path`
/// gives the old file or the new one. A file that is not there costs that wait. Where a virus scanner looks at every
/// file the moment was up to 440 ms in 20 measurements, longer than the wait: there the answer can still be "no such
/// file". Nothing tells the two apart, and a longer wait would be paid for every file that is not there.
#[cfg(not(unix))]
pub(crate) fn open(path: &Path) -> io::Result<File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::custom_flags(&mut options, 0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
    let mut tries = 0;
    loop {
        match options.open(path) {
            // ERROR_FILE_NOT_FOUND, ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION
            Err(e) if tries < 15 && matches!(e.raw_os_error(), Some(2 | 5 | 32)) => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            opened => return regular(opened?),
        }
    }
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
        let mut refused = Vec::new();
        std::thread::scope(|s| {
            s.spawn(|| {
                while !done.load(Ordering::Relaxed) {
                    std::fs::write(&next, "same").expect("next");
                    // Windows may refuse a rename over an open file; the next round does it.
                    let _ = std::fs::rename(&next, &path);
                }
            });
            refused = (0..50_000)
                .filter_map(|_| super::open(&path).err())
                .collect();
            done.store(true, Ordering::Relaxed);
        });
        let _ = std::fs::remove_dir_all(&dir);
        let first = refused.first();
        assert!(first.is_none(), "{} of 50000: {first:?}", refused.len());
    }
}
