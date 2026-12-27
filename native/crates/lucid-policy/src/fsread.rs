// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Bounded reads of policy and state files (not a TS module): one open, then the checks on that handle, so a file
//! cannot be swapped between the check and the read. A FIFO or device never blocks the open, and nothing past the
//! caller's cap is read.

use std::io::{self, Read};
use std::path::Path;

/// The largest state file that is read; a bigger one is unusable.
const MAX_STATE_BYTES: u64 = 1 << 20;

/// The largest policy that is read, from a file or from Group Policy. Far above the state cap: a long host list is
/// an ordinary policy.
pub(crate) const MAX_POLICY_BYTES: u64 = 64 << 20;

/// `O_NONBLOCK`, spelled out to avoid a libc dependency for one constant.
#[cfg(any(target_os = "linux", target_os = "android"))]
const O_NONBLOCK: i32 = 0o4000;
#[cfg(any(target_os = "macos", target_os = "ios", target_os = "freebsd"))]
const O_NONBLOCK: i32 = 0x4;

/// What a path holds.
pub(crate) enum FileRead {
    /// Nothing there (what `existsSync` calls absent).
    Absent,
    /// Something is there that cannot be used: unreadable, not a regular file, or over the cap.
    Unusable,
    /// The file's text (invalid UTF-8 replaced, as node's `utf8` decoding does).
    Text(String),
}

/// Reads a state file as described in the module docs.
pub(crate) fn read_bounded(path: &Path) -> FileRead {
    read_text(path, MAX_STATE_BYTES)
}

/// The largest network list file that is read.
const MAX_STORE_BYTES: u64 = 4 << 20;

/// Reads a network list file (`readStoreFile`), as described in the module docs.
pub(crate) fn read_store(path: &Path) -> FileRead {
    read_text(path, MAX_STORE_BYTES)
}

fn read_text(path: &Path, cap: u64) -> FileRead {
    match read_capped(path, cap, None) {
        Ok(File { bytes, .. }) => FileRead::Text(String::from_utf8_lossy(&bytes).into_owned()),
        Err(Failure::Open(_)) if std::fs::metadata(path).is_err() => FileRead::Absent,
        Err(_) => FileRead::Unusable,
    }
}

/// A policy file's text: `None` when the file system says there is no such file, or why the file cannot be used, as
/// a clause ("it is not a regular file"). A UTF-8 byte order mark is dropped; UTF-16 with a mark is decoded.
///
/// `check` judges the open file before it is read, and gives the reason not to use it. With one, a link at `path` is
/// not followed on Windows: the check gets the link itself.
pub(crate) fn read_policy_file(
    path: &Path,
    check: Option<FileCheck<'_>>,
) -> Result<Option<String>, String> {
    match read_capped(path, MAX_POLICY_BYTES, check) {
        Ok(File {
            writable_by_others: true,
            ..
        }) => Err("group or others can write to it".to_owned()),
        Ok(File { bytes, .. }) => Ok(Some(decode(&bytes))),
        Err(Failure::Open(e)) => match e.kind() {
            io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => Ok(None),
            io::ErrorKind::PermissionDenied => Err("LUCID has no permission to read it".to_owned()),
            _ => Err(format!("it cannot be opened ({e})")),
        },
        Err(Failure::Refused(reason)) => Err(reason),
        Err(Failure::NotRegular) => Err("it is not a regular file".to_owned()),
        Err(Failure::TooLarge) => Err("it is larger than 64 MiB".to_owned()),
        Err(Failure::Read(e)) => Err(format!("it cannot be read ({e})")),
    }
}

/// `TextDecoder` with the encoding the byte order mark names, else UTF-8.
fn decode(bytes: &[u8]) -> String {
    let utf16 = |rest: &[u8], unit: fn([u8; 2]) -> u16| {
        let (pairs, odd) = rest.as_chunks::<2>();
        let units = pairs.iter().map(|p| unit(*p));
        let mut text: String = char::decode_utf16(units)
            .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect();
        if !odd.is_empty() {
            text.push(char::REPLACEMENT_CHARACTER);
        }
        text
    };
    match bytes {
        [0xff, 0xfe, rest @ ..] => utf16(rest, u16::from_le_bytes),
        [0xfe, 0xff, rest @ ..] => utf16(rest, u16::from_be_bytes),
        [0xef, 0xbb, 0xbf, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

struct File {
    bytes: Vec<u8>,
    /// Group or world may write it (always false off unix).
    writable_by_others: bool,
}

enum Failure {
    Open(io::Error),
    Refused(String),
    NotRegular,
    TooLarge,
    Read(io::Error),
}

/// Says why the open file at a path cannot be used, or `None`.
pub(crate) type FileCheck<'a> = &'a dyn Fn(&Path, &std::fs::File) -> Option<String>;

fn read_capped(path: &Path, cap: u64, check: Option<FileCheck<'_>>) -> Result<File, Failure> {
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
    #[cfg(windows)]
    if check.is_some() {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    // Windows refuses the open for a moment while the file is being replaced.
    #[cfg(windows)]
    let file = lucid_base::atomic_file::with_retry(|| options.open(path));
    #[cfg(not(windows))]
    let file = options.open(path);
    let file = file.map_err(Failure::Open)?;
    if let Some(reason) = check.and_then(|check| check(path, &file)) {
        return Err(Failure::Refused(reason));
    }
    let meta = file.metadata().map_err(Failure::Read)?;
    if !meta.is_file() {
        return Err(Failure::NotRegular);
    }
    if meta.len() > cap {
        return Err(Failure::TooLarge);
    }
    #[cfg(unix)]
    let writable_by_others = {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o022 != 0
    };
    #[cfg(not(unix))]
    let writable_by_others = false;
    let mut bytes = Vec::new();
    file.take(cap + 1)
        .read_to_end(&mut bytes)
        .map_err(Failure::Read)?;
    if u64::try_from(bytes.len()).map_or(true, |n| n > cap) {
        return Err(Failure::TooLarge);
    }
    Ok(File {
        bytes,
        writable_by_others,
    })
}
