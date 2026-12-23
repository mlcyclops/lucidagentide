// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Bounded file reads and replace-by-rename writes. A handle is opened first and judged by its own
//! metadata, never by an earlier check of the path.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// `O_NONBLOCK`, so opening a planted FIFO returns at once instead of waiting for a writer. It has
/// no effect on a regular file. std does not export the constant.
#[cfg(any(target_os = "linux", target_os = "android"))]
pub(crate) const NONBLOCK: i32 = 0o4000;
#[cfg(all(unix, not(any(target_os = "linux", target_os = "android"))))]
pub(crate) const NONBLOCK: i32 = 0x4;

/// Open `path` for reading, refusing anything that is not a regular file. The metadata is the
/// handle's own, for an ownership check by the caller.
pub(crate) fn open_regular(path: &Path) -> io::Result<(File, fs::Metadata)> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, NONBLOCK);
    let file = options.open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "not a regular file",
        ));
    }
    Ok((file, meta))
}

/// The whole of an open file. A file longer than `cap` bytes is an error, never a truncated read.
pub(crate) fn read_bytes(file: File, cap: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file.take(cap.saturating_add(1)).read_to_end(&mut bytes)?;
    if u64::try_from(bytes.len()).map_or(true, |n| n > cap) {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "file too large"));
    }
    Ok(bytes)
}

/// [`read_bytes`] as text, invalid UTF-8 replaced as Node's `utf8` read does.
pub(crate) fn read_capped(file: File, cap: u64) -> io::Result<String> {
    let bytes = read_bytes(file, cap)?;
    Ok(String::from_utf8(bytes)
        .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()))
}

/// [`open_regular`] then [`read_capped`].
pub(crate) fn read_text(path: &Path, cap: u64) -> io::Result<String> {
    read_capped(open_regular(path)?.0, cap)
}

/// Replace `path` with `data` through a fresh temp file and a rename, so a reader sees the old file
/// or the new one. The temp file is created exclusively (a planted link is never followed) with mode
/// 0600. `share` runs on the open handle before the rename. A failure leaves no temp file. Two
/// threads may replace one file at once: the last rename wins.
pub(crate) fn replace_file(
    path: &Path,
    data: &[u8],
    share: impl FnOnce(&File) -> io::Result<()>,
) -> io::Result<()> {
    let (tmp, mut file) = create_beside(path)?;
    let result = file
        .write_all(data)
        .and_then(|()| share(&file))
        .and_then(|()| file.sync_all())
        .and_then(|()| {
            drop(file);
            lucid_base::atomic_file::with_retry(|| fs::rename(&tmp, path))
        });
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// A new file next to `path`, under a name no other write uses.
fn create_beside(path: &Path) -> io::Result<(PathBuf, File)> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    loop {
        let mut name = path.as_os_str().to_owned();
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        name.push(format!(".tmp-{}-{n}", std::process::id()));
        let tmp = PathBuf::from(name);
        match options.open(&tmp) {
            // Left by a crashed process that had this pid.
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            opened => return Ok((tmp, opened?)),
        }
    }
}
