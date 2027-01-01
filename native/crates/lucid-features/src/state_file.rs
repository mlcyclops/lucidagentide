// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Reading a small state file the engine wrote: bounded, and never blocking on something that is not a
//! file. Writing is `lucid_base::atomic_file::write_atomic`, in a folder of the user's own.

use std::fs::{DirBuilder, OpenOptions};
use std::io::{self, Read as _};
use std::path::Path;

/// The text of the regular file at `path`, decoded lossily like Node's `readFileSync(.., "utf8")`.
///
/// # Errors
/// It cannot be opened or read, is not a regular file, or holds more than `max` bytes.
pub(crate) fn read_capped(path: &Path, max: usize) -> io::Result<String> {
    let mut options = OpenOptions::new();
    options.read(true);
    // Opening a FIFO nobody writes to would block before there is anything to stat.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, 0o4000); // O_NONBLOCK
    #[cfg(all(unix, not(any(target_os = "linux", target_os = "android"))))]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, 0x0004); // O_NONBLOCK
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("not a regular file"));
    }
    let limit = u64::try_from(max).unwrap_or(u64::MAX).saturating_add(1);
    let mut bytes = Vec::new();
    file.take(limit).read_to_end(&mut bytes)?;
    if bytes.len() > max {
        return Err(io::Error::other("file too large"));
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Makes the folder `dir` and those above it that are missing, each for the user alone.
pub(crate) fn make_private_dir(dir: &Path) -> io::Result<()> {
    let mut builder = DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.recursive(true).create(dir)
}
