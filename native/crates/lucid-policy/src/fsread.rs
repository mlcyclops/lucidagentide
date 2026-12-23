// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Bounded reads of policy and state files (not a TS module): one open, then the checks on that handle, so a file
//! cannot be swapped between the check and the read. A FIFO or device never blocks the open, and nothing past
//! [`MAX_FILE_BYTES`] is read.

use std::io::Read;
use std::path::Path;

/// The largest policy or state file that is read; a bigger one is unusable.
pub(crate) const MAX_FILE_BYTES: u64 = 1 << 20;

/// `O_NONBLOCK`, spelled out to avoid a libc dependency for one constant.
#[cfg(any(target_os = "linux", target_os = "android"))]
const O_NONBLOCK: i32 = 0o4000;
#[cfg(any(target_os = "macos", target_os = "ios", target_os = "freebsd"))]
const O_NONBLOCK: i32 = 0x4;

/// What a path holds.
pub(crate) enum FileRead {
    /// Nothing there (what `existsSync` calls absent).
    Absent,
    /// Something is there that cannot be used: unreadable, not a regular file, or too big.
    Unusable,
    /// The file's text (invalid UTF-8 replaced, as node's `utf8` decoding does).
    Text {
        /// Contents.
        text: String,
        /// Group or world may write it (always false off unix).
        writable_by_others: bool,
    },
}

/// Reads `path` as described in the module docs.
pub(crate) fn read_bounded(path: &Path) -> FileRead {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd"
    ))]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(O_NONBLOCK);
    }
    let Ok(file) = options.open(path) else {
        return if std::fs::metadata(path).is_ok() {
            FileRead::Unusable
        } else {
            FileRead::Absent
        };
    };
    let Ok(meta) = file.metadata() else {
        return FileRead::Unusable;
    };
    if !meta.is_file() {
        return FileRead::Unusable;
    }
    #[cfg(unix)]
    let writable_by_others = {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o022 != 0
    };
    #[cfg(not(unix))]
    let writable_by_others = false;
    let mut bytes = Vec::new();
    if file
        .take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .is_err()
        || u64::try_from(bytes.len()).map_or(true, |n| n > MAX_FILE_BYTES)
    {
        return FileRead::Unusable;
    }
    FileRead::Text {
        text: String::from_utf8_lossy(&bytes).into_owned(),
        writable_by_others,
    }
}
