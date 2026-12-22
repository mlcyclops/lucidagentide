// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Local crash dumps (P-CRASHDUMP.1, ADR-0748; `desktop/crash_dumps.ts`): where they live and the startup prune that
//! caps them, because a dump can hold secrets. Nothing uploads. The WER `LocalDumps` registry values are written by
//! the per-machine installer, not here.

use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// Dump folder name.
pub const CRASH_DUMP_DIR_NAME: &str = "crash-dumps";
/// Dumps kept after a startup prune.
pub const CRASH_DUMP_KEEP: usize = 5;
/// A dump older than this goes at the next startup prune, in ms (14 days).
pub const CRASH_DUMP_MAX_AGE_MS: f64 = 14.0 * 24.0 * 60.0 * 60.0 * 1000.0;
/// File in the dump folder where main records its pid each launch.
pub const MAIN_PIDS_FILE: &str = "main-pids";
const MAIN_PIDS_KEEP: usize = 50;
const SCAN_BYTES: u64 = 4 * 1024 * 1024;
const SCAN_FILES: usize = 20;

/// The crash reporter's folder. Non-Windows: `<userData>/crash-dumps` for an absolute userData. Windows
/// (`platform == "win32"`): `%LOCALAPPDATA%\<userData folder name>\crash-dumps`, never the roaming profile. `None` when
/// an input is missing or relative. `platform` is Node's `process.platform` name so any host computes any platform.
pub fn crash_dump_dir_for(
    user_data: Option<&str>,
    platform: &str,
    local_app_data: Option<&str>,
) -> Option<String> {
    if platform != "win32" {
        let u = user_data.filter(|u| u.starts_with('/'))?;
        let mut parts: Vec<&str> = Vec::new();
        for seg in u.split('/') {
            match seg {
                "" | "." => {}
                ".." => {
                    parts.pop();
                }
                s => parts.push(s),
            }
        }
        parts.push(CRASH_DUMP_DIR_NAME);
        return Some(format!("/{}", parts.join("/")));
    }
    let (u, l) = (
        user_data.filter(|u| win_absolute(u))?,
        local_app_data.filter(|l| win_absolute(l))?,
    );
    let base = u
        .trim_end_matches(['\\', '/'])
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or("");
    Some(win_join(&[l, base, CRASH_DUMP_DIR_NAME]))
}

fn win_absolute(p: &str) -> bool {
    let b = p.as_bytes();
    matches!(b.first(), Some(b'\\' | b'/'))
        || (b.len() >= 3
            && b[0].is_ascii_alphabetic()
            && b[1] == b':'
            && matches!(b[2], b'\\' | b'/'))
}

/// `path.win32.join` for plain segments: `\` separators, repeated ones collapsed (a leading UNC `\\` kept).
fn win_join(parts: &[&str]) -> String {
    let joined = parts
        .iter()
        .filter(|p| !p.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join("\\")
        .replace('/', "\\");
    let unc = joined.starts_with("\\\\");
    let mut out = String::with_capacity(joined.len());
    for c in joined.chars() {
        if !(c == '\\' && out.ends_with('\\')) {
            out.push(c);
        }
    }
    if unc { format!("\\{out}") } else { out }
}

fn is_dump(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("dmp"))
}

/// One file the prune considers.
#[derive(Debug, Clone, PartialEq)]
pub struct DumpFile {
    /// Its path.
    pub path: PathBuf,
    /// Modified time, epoch ms.
    pub mtime_ms: f64,
    /// A main-process dump.
    pub main: bool,
}

/// Prune limits.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PruneOptions {
    /// Dumps kept for the count.
    pub keep: usize,
    /// Older dumps go whatever the count, in ms.
    pub max_age_ms: f64,
    /// Now, epoch ms.
    pub now: f64,
}

impl PruneOptions {
    /// The defaults at `now`.
    pub fn at(now: f64) -> Self {
        Self {
            keep: CRASH_DUMP_KEEP,
            max_age_ms: CRASH_DUMP_MAX_AGE_MS,
            now,
        }
    }
}

/// Paths to delete: every dump older than `max_age_ms`, then the oldest beyond `keep`. The newest fresh main-process
/// dump is never deleted for the count. Non-dump files are never listed.
pub fn plan_dump_prune(files: &[DumpFile], opts: PruneOptions) -> Vec<PathBuf> {
    let mut dumps: Vec<&DumpFile> = files.iter().filter(|f| is_dump(&f.path)).collect();
    dumps.sort_by(|a, b| b.mtime_ms.total_cmp(&a.mtime_ms));
    let fresh: Vec<usize> = (0..dumps.len())
        .filter(|&i| opts.now - dumps[i].mtime_ms <= opts.max_age_ms)
        .collect();
    let mut keep: Vec<usize> = fresh.iter().copied().take(opts.keep).collect();
    keep.extend(fresh.iter().copied().find(|&i| dumps[i].main));
    dumps
        .iter()
        .enumerate()
        .filter(|(i, _)| !keep.contains(i))
        .map(|(_, f)| f.path.clone())
        .collect()
}

/// `crashpad` annotations as length-prefixed `MINIDUMP_UTF8_STRING`s.
fn md_string(t: &str) -> Vec<u8> {
    let len = u32::try_from(t.len()).unwrap_or(u32::MAX);
    [len.to_le_bytes().as_slice(), t.as_bytes()].concat()
}

/// A main-process dump: a WER `<exe>.<pid>.dmp` whose pid main recorded, or a crashpad dump carrying `ptype` and
/// `browser` within its first 4 MiB. Unreadable means not main.
pub fn is_main_process_dump<S: std::hash::BuildHasher>(
    path: &Path,
    main_pids: &HashSet<String, S>,
) -> bool {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if name.len() > 4
        && name.is_char_boundary(name.len() - 4)
        && name[name.len() - 4..].eq_ignore_ascii_case(".dmp")
    {
        let stem = &name[..name.len() - 4];
        let pid = stem
            .rsplit_once('.')
            .map(|(_, d)| d)
            .filter(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()));
        if pid.is_some_and(|p| main_pids.contains(p)) {
            return true;
        }
    }
    let mut head = Vec::new();
    if fs::File::open(path)
        .and_then(|f| f.take(SCAN_BYTES).read_to_end(&mut head))
        .is_err()
    {
        return false;
    }
    let has = |needle: &[u8]| head.windows(needle.len()).any(|w| w == needle);
    has(&md_string("ptype")) && has(&md_string("browser"))
}

/// Main's recorded pids, newest last, trimmed to the last 50, with `pid` appended; newline-terminated.
pub fn next_main_pids(previous: &str, pid: u32) -> String {
    let mut pids: Vec<String> = previous
        .split_whitespace()
        .filter(|p| p.bytes().all(|b| b.is_ascii_digit()))
        .map(str::to_owned)
        .collect();
    pids.push(pid.to_string());
    let start = pids.len().saturating_sub(MAIN_PIDS_KEEP);
    let mut out = pids[start..].join("\n");
    out.push('\n');
    out
}

fn walk(dir: &Path, out: &mut Vec<DumpFile>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let path = e.path();
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        if meta.is_dir() {
            walk(&path, out);
        } else if meta.is_file() && is_dump(&path) {
            let mtime_ms = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(0.0, |d| d.as_secs_f64() * 1000.0);
            out.push(DumpFile {
                path,
                mtime_ms,
                main: false,
            });
        }
    }
}

/// Startup prune of `dir` (recursive: crashpad nests reports under `completed/`, `pending/`, `new/`). Returns what it
/// deleted; a missing folder is a no-op, a file that refuses deletion is skipped.
pub fn prune_crash_dumps(dir: &Path, opts: PruneOptions) -> Vec<PathBuf> {
    let mut files = Vec::new();
    walk(dir, &mut files);
    let main_pids: HashSet<String> = fs::read_to_string(dir.join(MAIN_PIDS_FILE))
        .unwrap_or_default()
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    files.sort_by(|a, b| b.mtime_ms.total_cmp(&a.mtime_ms));
    for f in files.iter_mut().take(SCAN_FILES) {
        if opts.now - f.mtime_ms > opts.max_age_ms {
            break;
        }
        if is_main_process_dump(&f.path, &main_pids) {
            f.main = true;
            break;
        }
    }
    plan_dump_prune(&files, opts)
        .into_iter()
        .filter(|p| fs::remove_file(p).is_ok())
        .collect()
}

/// The startup step before a crash reporter starts (`desktop/main.ts`): create the folder owner-only (0700, also
/// tightening an existing one on Unix), prune it, and record `pid` in `main-pids` (0600, best effort). Returns what the
/// prune deleted.
///
/// # Errors
/// The folder cannot be created or its mode set; the caller then runs without a dump folder.
pub fn prepare_crash_dump_dir(dir: &Path, pid: u32, now_ms: f64) -> std::io::Result<Vec<PathBuf>> {
    let mut b = fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        b.mode(0o700).create(dir)?;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    #[cfg(not(unix))]
    b.create(dir)?;
    let deleted = prune_crash_dumps(dir, PruneOptions::at(now_ms));
    let pids_path = dir.join(MAIN_PIDS_FILE);
    let next = next_main_pids(&fs::read_to_string(&pids_path).unwrap_or_default(), pid);
    let mut o = fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let _ = o
        .open(&pids_path)
        .and_then(|mut f| std::io::Write::write_all(&mut f, next.as_bytes()));
    Ok(deleted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn golden_crash() {
        let f: Value = serde_json::from_str(include_str!(
            "../../../../fixtures/lucid-shell/os/crash.json"
        ))
        .expect("fixture");
        for c in f["dirs"].as_array().expect("dirs") {
            let got = crash_dump_dir_for(
                c["user_data"].as_str(),
                c["platform"].as_str().expect("p"),
                c["local_app_data"].as_str(),
            );
            assert_eq!(got.as_deref(), c["dir"].as_str(), "{c}");
        }
        let now = f["now"].as_f64().expect("now");
        for c in f["prune"].as_array().expect("prune") {
            let files: Vec<DumpFile> = c["files"]
                .as_array()
                .expect("files")
                .iter()
                .map(|d| DumpFile {
                    path: PathBuf::from(d["path"].as_str().expect("path")),
                    mtime_ms: d["mtimeMs"].as_f64().expect("mtime"),
                    main: d["main"].as_bool().unwrap_or(false),
                })
                .collect();
            let mut opts = PruneOptions::at(now);
            if let Some(k) = c["opts"]["keep"].as_i64() {
                opts.keep = usize::try_from(k.max(0)).expect("usize");
            }
            if let Some(m) = c["opts"]["maxAgeMs"].as_f64() {
                opts.max_age_ms = m;
            }
            let got: Vec<Value> = plan_dump_prune(&files, opts)
                .iter()
                .map(|p| p.to_string_lossy().into_owned().into())
                .collect();
            assert_eq!(Value::from(got), c["deleted"], "{c}");
        }
        for c in f["main_pids"].as_array().expect("pids") {
            let pid = u32::try_from(c["pid"].as_u64().expect("pid")).expect("u32");
            assert_eq!(
                next_main_pids(c["prev"].as_str().expect("prev"), pid),
                c["next"],
                "{c}"
            );
        }
    }

    fn touch(p: &Path, bytes: &[u8], age_s: u64) {
        fs::create_dir_all(p.parent().expect("parent")).expect("mkdir");
        fs::write(p, bytes).expect("write");
        let t = std::time::SystemTime::now() - std::time::Duration::from_secs(age_s);
        fs::File::options()
            .write(true)
            .open(p)
            .expect("open")
            .set_modified(t)
            .expect("mtime");
    }

    fn now_ms() -> f64 {
        std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_secs_f64()
            * 1000.0
    }

    // crash_dumps.test.ts "deletes the oldest dumps beyond the cap, including crashpad's nested report folders"
    #[test]
    fn prunes_nested_oldest() {
        let dir = crate::os::test_dir::TempDir::new();
        for i in 0..7u64 {
            touch(
                &dir.0
                    .join(if i % 2 == 0 { "completed" } else { "pending" })
                    .join(format!("{i}.dmp")),
                b"x",
                100 + i * 10,
            );
        }
        touch(&dir.0.join("notes.txt"), b"x", 1000);
        let mut deleted = prune_crash_dumps(&dir.0, PruneOptions::at(now_ms()));
        deleted.sort();
        assert_eq!(
            deleted,
            vec![dir.0.join("completed/6.dmp"), dir.0.join("pending/5.dmp")]
        );
        assert!(dir.0.join("notes.txt").exists());
    }

    // "keeps the newest main-process dump: crashpad ptype=browser and WER dumps of a recorded main pid"
    #[test]
    fn keeps_main_dump() {
        let dir = crate::os::test_dir::TempDir::new();
        let browser = [md_string("ptype"), md_string("browser")].concat();
        touch(&dir.0.join("old-main.dmp"), &browser, 500);
        for i in 0..6u64 {
            touch(
                &dir.0.join(format!("r{i}.dmp")),
                &[md_string("ptype"), md_string("renderer")].concat(),
                10 + i,
            );
        }
        let deleted = prune_crash_dumps(&dir.0, PruneOptions::at(now_ms()));
        assert_eq!(deleted, vec![dir.0.join("r5.dmp")]);
        fs::write(dir.0.join(MAIN_PIDS_FILE), "77\n").expect("pids");
        let pids: HashSet<String> = ["77".to_owned()].into();
        touch(&dir.0.join("lucid.exe.77.dmp"), b"", 1);
        assert!(is_main_process_dump(&dir.0.join("lucid.exe.77.dmp"), &pids));
        assert!(!is_main_process_dump(&dir.0.join("r0.dmp"), &pids));
    }

    #[test]
    fn prepare_records_pid_owner_only() {
        let dir = crate::os::test_dir::TempDir::new();
        let dumps = dir.0.join(CRASH_DUMP_DIR_NAME);
        prepare_crash_dump_dir(&dumps, 11, now_ms()).expect("prepare");
        prepare_crash_dump_dir(&dumps, 12, now_ms()).expect("prepare again");
        assert_eq!(
            fs::read_to_string(dumps.join(MAIN_PIDS_FILE)).expect("pids"),
            "11\n12\n"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&dumps).expect("meta").permissions().mode() & 0o777,
                0o700
            );
        }
    }

    // "a missing folder prunes nothing and does not throw"
    #[test]
    fn missing_folder() {
        assert_eq!(
            prune_crash_dumps(Path::new("/nonexistent-lucid-dumps"), PruneOptions::at(0.0)),
            Vec::<PathBuf>::new()
        );
    }
}
