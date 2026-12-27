// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Where local crash dumps live, the startup cap, and the Windows Error Reporting `LocalDumps` values the
//! per-machine installer writes (port of `desktop/crash_dumps.ts`, ADR-0748). Nothing here uploads.

use std::collections::HashSet;
use std::fmt;
use std::hash::BuildHasher;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::jsnode::{is_js_space, posix, win32};

/// The dump folder's name under user data (TS `CRASH_DUMP_DIR_NAME`).
pub const CRASH_DUMP_DIR_NAME: &str = "crash-dumps";
/// Dumps kept after a startup prune. Also the WER `DumpCount`.
pub const CRASH_DUMP_KEEP: usize = 5;
/// A dump older than this goes at the next startup prune whatever the count: a dump can hold secrets.
pub const CRASH_DUMP_MAX_AGE_MS: f64 = 14.0 * 24.0 * 60.0 * 60.0 * 1000.0;
/// File in the dump folder where main records its pid each launch.
pub const MAIN_PIDS_FILE: &str = "main-pids";
const MAIN_PIDS_KEEP: usize = 50;
const SCAN_BYTES: u64 = 4 * 1024 * 1024;
/// At most this many of the newest fresh dumps are read when looking for main.
const SCAN_FILES: usize = 20;

fn now_ms() -> f64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64() * 1000.0,
        Err(e) => -e.duration().as_secs_f64() * 1000.0,
    }
}

/// The folder this instance's crash reporter writes to; None when the inputs are missing or relative.
/// `Some("")` counts as missing (JS falsy).
pub fn crash_dump_dir_for(
    user_data: Option<&str>,
    platform: &str,
    local_app_data: Option<&str>,
) -> Option<String> {
    let user_data = user_data.filter(|s| !s.is_empty());
    if platform != "win32" {
        let ud = user_data.filter(|u| posix::is_absolute(u))?;
        let n = posix::normalize(ud);
        let resolved = if n.len() > 1 {
            n.trim_end_matches('/')
        } else {
            n.as_str()
        };
        let resolved = if resolved.is_empty() { "/" } else { resolved };
        return Some(posix::join(&[resolved, CRASH_DUMP_DIR_NAME]));
    }
    let ud = user_data?;
    let local = local_app_data.filter(|s| !s.is_empty())?;
    if !win32::is_absolute(ud) || !win32::is_absolute(local) {
        return None;
    }
    Some(win32::join(&[
        local,
        &win32::basename(ud),
        CRASH_DUMP_DIR_NAME,
    ]))
}

/// What /api/build-info shows: the folder main set in `LUCID_CRASH_DUMP_DIR`, or "".
pub fn reported_crash_dump_dir(env: Option<&str>) -> String {
    match env {
        Some(s) if !s.is_empty() && (posix::is_absolute(s) || win32::is_absolute(s)) => {
            s.to_string()
        }
        _ => String::new(),
    }
}

fn is_dump(p: &str) -> bool {
    p.len() >= 4
        && p.get(p.len() - 4..)
            .is_some_and(|t| t.eq_ignore_ascii_case(".dmp"))
}

/// One file seen in the dump folder (TS `DumpFile`).
#[derive(Debug, Clone, PartialEq)]
pub struct DumpFile {
    /// The file path.
    pub path: String,
    /// Last-modified time, JS epoch milliseconds.
    pub mtime_ms: f64,
    /// True when this is a main-process dump.
    pub main: bool,
}

/// Prune knobs; None takes the TS default.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PruneOptions {
    /// Dumps to keep (default `CRASH_DUMP_KEEP`).
    pub keep: Option<usize>,
    /// Age limit in ms (default `CRASH_DUMP_MAX_AGE_MS`).
    pub max_age_ms: Option<f64>,
    /// Current time in ms (default `Date.now()`).
    pub now: Option<f64>,
}

/// Paths to delete: every dump older than `max_age_ms`, then the oldest beyond `keep`. The newest main
/// dump inside the age limit is never deleted for the count. Non-dump files are never listed.
pub fn plan_dump_prune(files: &[DumpFile], opts: &PruneOptions) -> Vec<String> {
    let keep = opts.keep.unwrap_or(CRASH_DUMP_KEEP);
    let max_age = opts.max_age_ms.unwrap_or(CRASH_DUMP_MAX_AGE_MS);
    let now = opts.now.unwrap_or_else(now_ms);
    let mut dumps: Vec<&DumpFile> = files.iter().filter(|f| is_dump(&f.path)).collect();
    dumps.sort_by(|a, b| {
        b.mtime_ms
            .partial_cmp(&a.mtime_ms)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let fresh: Vec<usize> = (0..dumps.len())
        .filter(|&i| now - dumps[i].mtime_ms <= max_age)
        .collect();
    let mut keepers: HashSet<usize> = fresh.iter().take(keep).copied().collect();
    if let Some(&m) = fresh.iter().find(|&&i| dumps[i].main) {
        keepers.insert(m);
    }
    (0..dumps.len())
        .filter(|i| !keepers.contains(i))
        .map(|i| dumps[i].path.clone())
        .collect()
}

/// Length-prefixed `MINIDUMP_UTF8_STRING`, as crashpad stores annotation keys and values.
fn md_string(t: &str) -> Vec<u8> {
    // Only ever called with short literals; a length past u32 (TS `writeUInt32LE` throws) saturates.
    let mut b = u32::try_from(t.len())
        .unwrap_or(u32::MAX)
        .to_le_bytes()
        .to_vec();
    b.extend_from_slice(t.as_bytes());
    b
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

/// `\.(\d+)\.dmp$` (case-insensitive) on a file name: the digits.
fn wer_pid(name: &str) -> Option<&str> {
    let stem = name.get(..name.len().checked_sub(4)?)?;
    if !name[stem.len()..].eq_ignore_ascii_case(".dmp") {
        return None;
    }
    let (_, pid) = stem.rsplit_once('.')?;
    (!pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit())).then_some(pid)
}

/// True for a main-process dump: a WER `<exe>.<pid>.dmp` whose pid main recorded, or a crashpad dump whose
/// `ptype` annotation is `browser`. Unreadable means not main.
pub fn is_main_process_dump<S: BuildHasher>(path: &Path, main_pids: &HashSet<String, S>) -> bool {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if wer_pid(&name).is_some_and(|pid| main_pids.contains(pid)) {
        return true;
    }
    let Ok(file) = std::fs::File::open(path) else {
        return false;
    };
    let Ok(meta) = file.metadata() else {
        return false;
    };
    let mut head = Vec::new();
    if file
        .take(meta.len().min(SCAN_BYTES))
        .read_to_end(&mut head)
        .is_err()
    {
        return false;
    }
    contains(&head, &md_string("ptype")) && contains(&head, &md_string("browser"))
}

/// Main's recorded pids (newest last), trimmed to the last 50, with `pid` appended.
pub fn next_main_pids(previous: &str, pid: u32) -> String {
    let mut all: Vec<String> = previous
        .split(is_js_space)
        .filter(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        .map(str::to_string)
        .collect();
    all.push(pid.to_string());
    let start = all.len().saturating_sub(MAIN_PIDS_KEEP);
    let mut out = all[start..].join("\n");
    out.push('\n');
    out
}

/// Every entry under `dir` (files, directories, links), recursing into real directories only.
fn walk(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)?.collect::<Result<_, _>>()?;
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for e in entries {
        let p = e.path();
        let is_dir = e.file_type().is_ok_and(|t| t.is_dir());
        out.push(p.clone());
        if is_dir {
            // A subfolder that cannot be read is skipped; the rest still prunes.
            let _ = walk(&p, out);
        }
    }
    Ok(())
}

fn mtime_ms(meta: &std::fs::Metadata) -> f64 {
    match meta.modified().map(|t| t.duration_since(UNIX_EPOCH)) {
        Ok(Ok(d)) => d.as_secs_f64() * 1000.0,
        Ok(Err(e)) => -e.duration().as_secs_f64() * 1000.0,
        Err(_) => 0.0,
    }
}

/// Startup prune of `dir` (recursive). Returns what it deleted; a missing folder is a no-op. A file that
/// vanishes or refuses deletion is skipped.
pub fn prune_crash_dumps(dir: &Path, opts: &PruneOptions) -> Vec<PathBuf> {
    let mut names = Vec::new();
    if walk(dir, &mut names).is_err() {
        return Vec::new();
    }
    let main_pids: HashSet<String> = std::fs::read(dir.join(MAIN_PIDS_FILE))
        .map(|b| {
            String::from_utf8_lossy(&b)
                .split(is_js_space)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let mut files: Vec<DumpFile> = Vec::new();
    for path in names {
        let Some(p) = path.to_str() else { continue };
        if !is_dump(p) {
            continue;
        }
        if let Ok(meta) = std::fs::metadata(&path)
            && meta.is_file()
        {
            files.push(DumpFile {
                path: p.to_string(),
                mtime_ms: mtime_ms(&meta),
                main: false,
            });
        }
    }
    // Only the newest few can be kept for being main, so scan those alone, newest first, stopping at the first hit.
    files.sort_by(|a, b| {
        b.mtime_ms
            .partial_cmp(&a.mtime_ms)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let now = opts.now.unwrap_or_else(now_ms);
    let max_age = opts.max_age_ms.unwrap_or(CRASH_DUMP_MAX_AGE_MS);
    for f in files.iter_mut().take(SCAN_FILES) {
        if now - f.mtime_ms > max_age {
            break;
        }
        if is_main_process_dump(Path::new(&f.path), &main_pids) {
            f.main = true;
            break;
        }
    }
    let mut deleted = Vec::new();
    for p in plan_dump_prune(
        &files,
        &PruneOptions {
            now: Some(now),
            ..*opts
        },
    ) {
        if std::fs::remove_file(&p).is_ok() {
            deleted.push(PathBuf::from(p));
        }
    }
    deleted
}

/// The registry value's data; the REG type rides on the variant.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirrored from the TS union"
)]
pub enum RegData {
    /// `REG_DWORD`.
    Dword(u32),
    /// `REG_EXPAND_SZ`.
    ExpandSz(String),
}

impl RegData {
    /// The REG type name (`REG_DWORD` or `REG_EXPAND_SZ`).
    pub fn type_name(&self) -> &'static str {
        match self {
            RegData::Dword(_) => "REG_DWORD",
            RegData::ExpandSz(_) => "REG_EXPAND_SZ",
        }
    }
}

/// One registry value under the `LocalDumps` key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegValue {
    /// The value name.
    pub name: &'static str,
    /// The typed data.
    pub data: RegData,
}

/// The WER `LocalDumps` key and the values to write under it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WerLocalDumps {
    /// The full HKLM key path.
    pub key: String,
    /// The values to write.
    pub values: Vec<RegValue>,
}

/// The TS error for an executable name that is not a bare `*.exe` file name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotBareExecutableName(pub String);

impl fmt::Display for NotBareExecutableName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "not a bare executable name: {}", self.0)
    }
}

impl std::error::Error for NotBareExecutableName {}

/// WER `LocalDumps` for one executable. Microsoft reads `LocalDumps` from HKLM only, so the per-machine
/// installer writes this. `data_root` may carry environment variables (`REG_EXPAND_SZ`).
///
/// # Errors
///
/// `NotBareExecutableName` when `exe_name` is not a bare `*.exe` file name or contains `..`.
pub fn wer_local_dumps(
    exe_name: &str,
    data_root: &str,
) -> Result<WerLocalDumps, NotBareExecutableName> {
    // /^[^\\/:"*?<>|]+\.exe$/i, and no ".."
    let bare = exe_name
        .len()
        .checked_sub(4)
        .filter(|&i| {
            exe_name.is_char_boundary(i) && exe_name[i..].eq_ignore_ascii_case(".exe") && i > 0
        })
        .is_some_and(|i| !exe_name[..i].contains(['\\', '/', ':', '"', '*', '?', '<', '>', '|']));
    if !bare || exe_name.contains("..") {
        return Err(NotBareExecutableName(exe_name.to_string()));
    }
    let root = data_root.trim_end_matches(['\\', '/']);
    Ok(WerLocalDumps {
        key: format!(
            "HKLM\\SOFTWARE\\Microsoft\\Windows\\Windows Error Reporting\\LocalDumps\\{exe_name}"
        ),
        values: vec![
            RegValue {
                name: "DumpFolder",
                data: RegData::ExpandSz(format!("{root}\\{CRASH_DUMP_DIR_NAME}")),
            },
            RegValue {
                name: "DumpCount",
                data: RegData::Dword(u32::try_from(CRASH_DUMP_KEEP).unwrap_or(u32::MAX)),
            },
            RegValue {
                name: "DumpType",
                data: RegData::Dword(1),
            },
        ],
    })
}
