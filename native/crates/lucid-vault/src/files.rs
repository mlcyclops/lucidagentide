// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Opening and reading small files other programs write too: bounded, not through links, never waiting.

use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Read as _};
use std::path::Path;

pub use crate::secret_fallback::create_new_private;
use crate::secret_fallback::{Access, open_existing, zero_fill};

/// Opens a regular file. The metadata is of the opened file, never of the name.
pub(crate) fn open_regular(path: &Path) -> io::Result<(File, Metadata)> {
    let file = open_existing(path, Access::Read)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    Ok((file, meta))
}

/// Opens `path` as `options` say, but not through a link, and without waiting for the other end of a pipe.
/// On Windows a link or a folder is opened itself: the caller looks at the kind of what it got.
///
/// # Errors
/// What the system answered; on unix also for a link.
pub fn open_no_follow(path: &Path, options: &mut OpenOptions) -> io::Result<File> {
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(options, libc::O_NOFOLLOW | libc::O_NONBLOCK);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::custom_flags(
        options,
        windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT
            | windows_sys::Win32::Storage::FileSystem::FILE_FLAG_BACKUP_SEMANTICS,
    );
    options.open(path)
}

/// Which file this is on its machine: volume and number. `None` where that cannot be told.
pub fn file_id(file: &File, meta: &Metadata) -> Option<(u64, u64)> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        let _ = file;
        Some((meta.dev(), meta.ino()))
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle as _;
        use windows_sys::Win32::Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
        };
        let _ = meta;
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: the handle is open as long as `file` is borrowed and `info` is a live out-parameter.
        let told = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &raw mut info) };
        let number = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
        (told != 0).then_some((u64::from(info.dwVolumeSerialNumber), number))
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (file, meta);
        None
    }
}

/// Removes the regular file at `path`, not through a link, and overwrites what it held. The name goes first:
/// a program that is about to rename the file then finds none, and never gives out an overwritten one. One
/// that has another name too keeps its bytes there.
///
/// # Errors
/// It is no regular file, or cannot be opened, removed or overwritten.
pub fn remove_and_overwrite(path: &Path) -> io::Result<()> {
    let mut file = open_no_follow(path, OpenOptions::new().read(true).write(true))?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    fs::remove_file(path)?;
    #[cfg(unix)]
    if std::os::unix::fs::MetadataExt::nlink(&file.metadata()?) > 0 {
        return Ok(());
    }
    zero_fill(&mut file)
}

/// Reads an open file of at most `max` bytes.
///
/// # Errors
/// It cannot be read, or holds more (`FileTooLarge`).
pub fn read_open(file: File, max: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file.take(max + 1).read_to_end(&mut bytes)?;
    if u64::try_from(bytes.len()).map_or(true, |n| n > max) {
        return Err(io::Error::new(
            io::ErrorKind::FileTooLarge,
            "the file is too large",
        ));
    }
    Ok(bytes)
}

/// Reads a regular file of at most `max` bytes.
pub(crate) fn read_bounded(path: &Path, max: u64) -> io::Result<(Vec<u8>, Metadata)> {
    let (file, meta) = open_regular(path)?;
    Ok((read_open(file, max)?, meta))
}
