// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Small shared helpers: base64, hex, SHA-256, UTC timestamps and the atomic file write.

use std::fs::{self, File, OpenOptions};
use std::io::Write as _;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use sha2::{Digest as _, Sha256};

use crate::error::{Error, Result};

/// Standard base64 with padding, as Node's `Buffer.toString("base64")`.
pub(crate) fn b64(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}

/// Decodes standard base64; `what` names the field in the error.
pub(crate) fn unb64(text: &str, what: &str) -> Result<Vec<u8>> {
    STANDARD
        .decode(text.trim())
        .map_err(|_| Error::msg(format!("{what} is not valid base64")))
}

/// Decodes base64 that must hold exactly `N` bytes.
pub(crate) fn unb64_array<const N: usize>(text: &str, what: &str) -> Result<[u8; N]> {
    let bytes = unb64(text, what)?;
    <[u8; N]>::try_from(bytes.as_slice())
        .map_err(|_| Error::msg(format!("{what} is {} bytes, want {N}", bytes.len())))
}

/// Lowercase hex.
pub(crate) fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut text = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        text.push(char::from(DIGITS[usize::from(b >> 4)]));
        text.push(char::from(DIGITS[usize::from(b & 0x0f)]));
    }
    text
}

/// SHA-256.
pub(crate) fn sha256(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}

/// SHA-256 as lowercase hex (64 characters).
pub(crate) fn sha256_hex(data: &[u8]) -> String {
    hex(&sha256(data))
}

/// Constant-time equality of two byte strings of public length.
pub(crate) fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

// ---- time ----

const DAY_MS: i64 = 86_400_000;

/// Milliseconds since the Unix epoch.
pub(crate) fn now_ms() -> i64 {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
}

/// `2026-12-23T10:15:00.123Z`, the shape of JavaScript's `Date.toISOString()`.
pub(crate) fn iso(ms: i64) -> String {
    let (year, month, day) = civil_from_days(ms.div_euclid(DAY_MS));
    let rem = ms.rem_euclid(DAY_MS);
    let (hour, minute, second, milli) = (
        rem / 3_600_000,
        rem / 60_000 % 60,
        rem / 1000 % 60,
        rem % 1000,
    );
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{milli:03}Z")
}

/// The current time as [`iso`].
pub(crate) fn now_iso() -> String {
    iso(now_ms())
}

/// A file-name-safe UTC stamp: `20261223T101500123Z`.
pub(crate) fn file_stamp(ms: i64) -> String {
    iso(ms).replace(['-', ':', '.'], "")
}

/// Parses `YYYY-MM-DDTHH:MM:SS[.fff]Z` into epoch milliseconds.
pub(crate) fn parse_iso_ms(text: &str) -> Option<i64> {
    let b = text.as_bytes();
    if b.len() < 20 || b.last() != Some(&b'Z') {
        return None;
    }
    let num = |from: usize, to: usize| -> Option<i64> {
        let part = text.get(from..to)?;
        if !part.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        part.parse().ok()
    };
    let seps = [(4, b'-'), (7, b'-'), (10, b'T'), (13, b':'), (16, b':')];
    if seps.iter().any(|&(i, c)| b.get(i) != Some(&c)) {
        return None;
    }
    let (year, month, day) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    let (hour, minute, second) = (num(11, 13)?, num(14, 16)?, num(17, 19)?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let tail = text.get(19..text.len() - 1)?;
    let milli = if tail.is_empty() {
        0
    } else {
        let digits = tail.strip_prefix('.')?;
        if digits.is_empty() || !digits.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        let first3: String = digits.chars().chain("000".chars()).take(3).collect();
        first3.parse::<i64>().ok()?
    };
    let epoch_day = days_from_civil(year, month, day);
    Some(epoch_day * DAY_MS + hour * 3_600_000 + minute * 60_000 + second * 1000 + milli)
}

/// Days since 1970-01-01 to a civil date (Howard Hinnant's algorithm).
fn civil_from_days(epoch_day: i64) -> (i64, i64, i64) {
    let shifted = epoch_day + 719_468; // days since 0000-03-01
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let march_month = (5 * day_of_year + 2) / 153; // 0 = March
    let day = day_of_year - (153 * march_month + 2) / 5 + 1;
    let month = if march_month < 10 { march_month + 3 } else { march_month - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// A civil date to days since 1970-01-01.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let march_month = if month > 2 { month - 3 } else { month + 9 };
    let day_of_year = (153 * march_month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

// ---- files ----

/// Who may read a file this crate writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Access {
    /// Owner only (mode 0600 on Unix): the store, its backups, the device and state files, the recovery code.
    Private,
    /// The process default: files in the shared folder.
    Shared,
}

/// Creates `path` and every missing parent.
pub(crate) fn ensure_dir(path: &Path) -> Result<()> {
    fs::create_dir_all(path).map_err(Error::io(path))
}

/// What opening for writing does to a file that is already there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Existing {
    Replace,
    Refuse,
}

fn open_new(path: &Path, access: Access, existing: Existing) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true);
    match existing {
        Existing::Refuse => options.create_new(true),
        Existing::Replace => options.create(true).truncate(true),
    };
    #[cfg(unix)]
    if access == Access::Private {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    #[cfg(not(unix))]
    let _ = access;
    options.open(path)
}

/// Writes `bytes` to `path` atomically: a temporary file `.<name>.tmp` in the same folder, flushed to disk, then
/// renamed over `path`. A crash leaves the old file or the new one, never a torn one.
pub(crate) fn atomic_write(path: &Path, bytes: &[u8], access: Access) -> Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| Error::msg(format!("{} has no parent folder", path.display())))?;
    let name = path
        .file_name()
        .ok_or_else(|| Error::msg(format!("{} has no file name", path.display())))?;
    let tmp = dir.join(format!(".{}.tmp", name.to_string_lossy()));
    {
        let mut file = open_new(&tmp, access, Existing::Replace).map_err(Error::io(&tmp))?;
        file.write_all(bytes).map_err(Error::io(&tmp))?;
        file.sync_all().map_err(Error::io(&tmp))?;
    }
    restrict(&tmp, access)?;
    fs::rename(tmp, path).map_err(Error::io(path))?;
    sync_dir(dir);
    Ok(())
}

/// Creates `path` with `bytes`, refusing to replace an existing file.
pub(crate) fn write_new(path: &Path, bytes: &[u8], access: Access) -> Result<()> {
    let mut file = open_new(path, access, Existing::Refuse).map_err(Error::io(path))?;
    file.write_all(bytes).map_err(Error::io(path))?;
    file.sync_all().map_err(Error::io(path))
}

/// Tightens an existing file to owner-only on Unix (a file created earlier keeps its old mode otherwise).
pub(crate) fn restrict(path: &Path, access: Access) -> Result<()> {
    #[cfg(unix)]
    if access == Access::Private {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).map_err(Error::io(path))?;
    }
    #[cfg(not(unix))]
    let _ = (path, access);
    Ok(())
}

/// Flushes a folder's entries after a rename (Unix); best effort, as a folder cannot be opened on Windows.
fn sync_dir(dir: &Path) {
    #[cfg(unix)]
    if let Ok(handle) = File::open(dir) {
        let _ = handle.sync_all();
    }
    #[cfg(not(unix))]
    let _ = dir;
}

/// Reads a file, or `None` when it does not exist.
pub(crate) fn read_optional(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(Error::Io(path.display().to_string(), e)),
    }
}

/// The names of the plain files in `dir`, sorted; empty when `dir` does not exist.
pub(crate) fn file_names(dir: &Path) -> Result<Vec<String>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(Error::Io(dir.display().to_string(), e)),
    };
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry.map_err(Error::io(dir))?;
        if !entry.file_type().is_ok_and(|t| t.is_file()) {
            continue;
        }
        if let Ok(name) = entry.file_name().into_string() {
            names.push(name);
        }
    }
    names.sort();
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_round_trips_and_matches_javascript() {
        // new Date(0).toISOString() and new Date(1766484900123).toISOString()
        assert_eq!(iso(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso(1_766_484_900_123), "2025-12-23T10:15:00.123Z");
        assert_eq!(parse_iso_ms("2025-12-23T10:15:00.123Z"), Some(1_766_484_900_123));
        assert_eq!(parse_iso_ms("2025-12-23T10:15:00Z"), Some(1_766_484_900_000));
        assert_eq!(parse_iso_ms("2024-02-29T00:00:00.5Z"), Some(1_709_164_800_500));
        assert_eq!(parse_iso_ms("not a time"), None);
        for ms in [0, 951_782_400_000, 1_709_164_800_000, 4_102_444_800_999] {
            assert_eq!(parse_iso_ms(&iso(ms)), Some(ms));
        }
        assert_eq!(file_stamp(1_766_484_900_123), "20251223T101500123Z");
    }

    #[test]
    fn hex_and_base64_match_node() {
        assert_eq!(hex(&[0x00, 0xab, 0xff]), "00abff");
        assert_eq!(b64(b"hi"), "aGk=");
        assert_eq!(unb64("aGk=", "x").unwrap(), b"hi");
        assert!(unb64("***", "x").is_err());
        assert!(unb64_array::<4>("aGk=", "x").is_err());
    }
}
