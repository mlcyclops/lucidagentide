// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Bounded reads of files this crate does not control.

use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::path::Path;

/// Opens without blocking on a FIFO, then refuses anything that is not a regular file (fstat, so
/// there is no check-then-open).
pub(crate) fn open_regular(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    if file.metadata()?.is_file() {
        Ok(file)
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        ))
    }
}

/// [`open_regular`] that does not follow a link: the file at `path` itself (unix).
pub(crate) fn open_itself(path: &Path) -> io::Result<File> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
            .open(path)?;
        if !file.metadata()?.is_file() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        Ok(file)
    }
    #[cfg(not(unix))]
    open_regular(path)
}

/// The bytes of a regular file of at most `max` bytes. It does not wait for a pipe or a device.
///
/// # Errors
/// A missing file keeps its `NotFound` kind; a larger one is `FileTooLarge`; what is no regular file is
/// `InvalidInput`.
pub fn read_bytes(path: &Path, max: u64) -> io::Result<Vec<u8>> {
    read_open(open_regular(path)?, max)
}

/// [`read_bytes`] of a file already open.
pub(crate) fn read_open(file: File, max: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file.take(max + 1).read_to_end(&mut bytes)?;
    if u64::try_from(bytes.len()).is_ok_and(|n| n <= max) {
        Ok(bytes)
    } else {
        Err(io::ErrorKind::FileTooLarge.into())
    }
}

/// [`read_bytes`] as `readFile(path, "utf8")`: invalid bytes become U+FFFD.
pub(crate) fn read_text(path: &Path, max: u64) -> io::Result<String> {
    read_bytes(path, max).map(|b| {
        String::from_utf8(b).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
    })
}
