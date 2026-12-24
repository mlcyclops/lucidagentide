// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid-holder stage`: makes the copy of the runtime that held lanes run from (desktop/lane_runtime.ts decides where
//! and when; a held lane outlives the app, so an update must be able to replace the install folder under it).
//!
//! ```text
//! lucid-holder stage --from <resources> --to <dir> [--dir <rel>]... [--file <rel>]... [--python <rel>]
//! ```
//!
//! `--to` holds the planned folders and files of `--from` without the parts no lane runs (see [`skipped`]). A file is
//! cloned (reflink) where the file system can, else hard linked, else copied; Windows always copies, because an
//! installer may rewrite an installed file in place and the installed file's access list would come with a link. The
//! copy is made in `<dir>.partial-<pid>` and renamed when complete, under a lock in `<dir>`'s parent, so two callers
//! make one copy and a caller that dies releases the lock and leaves nothing that is ever used.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::{Instant, SystemTime};

/// The marker that says a copy is whole (desktop/lane_runtime.ts COMPLETE).
const COMPLETE: &str = ".complete";
/// The omp settings overlay naming the copy's Python (desktop/lane_runtime.ts PYTHON_OVERLAY).
const PYTHON_OVERLAY: &str = "lane-python.yml";
/// The lock every stage in one folder takes.
const LOCK: &str = ".stage.lock";
/// Files at least this large are handled one at a time, so an identical one already copied can be linked to.
const LARGE: u64 = 1024 * 1024;
const WORKERS: usize = 8;

const USAGE: &str = "usage: lucid-holder stage --from <dir> --to <dir> [--dir <rel>]... [--file <rel>]... [--python <rel>]";

struct Plan {
    from: PathBuf,
    to: PathBuf,
    dirs: Vec<PathBuf>,
    files: Vec<PathBuf>,
    python: Option<PathBuf>,
}

/// Which ways of not writing a file's bytes are tried. Production tries both (no hard link on Windows).
#[derive(Clone, Copy)]
struct Ways {
    clone: bool,
    link: bool,
}

const WAYS: Ways = Ways {
    clone: true,
    link: cfg!(unix),
};

#[derive(Debug, Default, PartialEq)]
struct Report {
    /// False when the copy was already there.
    made: bool,
    files: u64,
    bytes: u64,
    cloned: u64,
    linked: u64,
    copied: u64,
    /// Bytes written as copies.
    written: u64,
}

/// One file of the plan: where it is read, where it goes, and what it was when the walk saw it.
struct Entry {
    src: PathBuf,
    dst: PathBuf,
    len: u64,
    modified: Option<SystemTime>,
}

/// The parts of the install no lane runs:
/// - under `repo/bin`, everything but the holder and the AppContainer helper (the app's own programs);
/// - the engine as one file, `repo/desktop/dev.js` (a Windows package has it);
/// - the desktop UI: `repo/desktop/node_modules` (the editor) and, in `repo/desktop/renderer`, all but sources and
///   JSON (engine modules import a few of those);
/// - on a glibc Linux, the packages built for musl, which the shipped bun never loads.
fn skipped(rel: &[&str]) -> bool {
    if let ["repo", "bin", name, ..] = rel {
        let name = name.strip_suffix(".exe").unwrap_or(name);
        return name != "lucid-holder" && name != "lucid-appcontainer";
    }
    if let ["repo", "desktop", "node_modules" | "dev.js", ..] = rel {
        return true;
    }
    if cfg!(all(target_os = "linux", target_env = "gnu")) {
        if let Some(at) = rel.iter().rposition(|c| *c == "node_modules") {
            let package = match rel.get(at + 1) {
                Some(scope) if scope.starts_with('@') => rel.get(at + 2),
                other => other,
            };
            if package.is_some_and(|p| p.ends_with("-musl") || p.contains("linuxmusl")) {
                return true;
            }
        }
    }
    false
}

/// A file under `repo/desktop/renderer` the lanes can import.
fn skipped_file(rel: &[&str]) -> bool {
    let ui = matches!(rel, ["repo", "desktop", "renderer", ..]);
    let source = rel.last().is_some_and(|n| [".ts", ".tsx", ".json"].iter().any(|e| n.ends_with(e)));
    ui && !source
}

/// Every file of `rel` (a folder under `from`) the copy carries. Links are followed: a linked file is taken as the
/// file it names, so the copy never points back into the install.
fn walk(from: &Path, to: &Path, rel: &Path, out: &mut Vec<Entry>) -> io::Result<()> {
    for found in fs::read_dir(from.join(rel))? {
        let child = rel.join(found?.file_name());
        let lossy: Vec<_> = child.iter().map(|c| c.to_string_lossy()).collect();
        let parts: Vec<&str> = lossy.iter().map(|c| &**c).collect();
        if skipped(&parts) {
            continue;
        }
        let path = from.join(&child);
        // A link to nothing is no file.
        let Ok(meta) = fs::metadata(&path) else { continue };
        if meta.is_dir() {
            walk(from, to, &child, out)?;
        } else if meta.is_file() && !skipped_file(&parts) {
            out.push(entry(path, to.join(&child), &meta)?);
        }
    }
    Ok(())
}

fn entry(path: PathBuf, dst: PathBuf, meta: &fs::Metadata) -> io::Result<Entry> {
    // A hard link of a symlink would be the symlink itself, so the file is named directly.
    let src = if fs::symlink_metadata(&path)?.is_symlink() {
        fs::canonicalize(&path)?
    } else {
        path
    };
    Ok(Entry {
        src,
        dst,
        len: meta.len(),
        modified: meta.modified().ok(),
    })
}

/// A new file at `dst` sharing `src`'s blocks, or an error when the file system cannot.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn reflink(src: &Path, dst: &Path) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    let source = File::open(src)?;
    let target = File::options().write(true).create_new(true).open(dst)?;
    // SAFETY: FICLONE takes two open file descriptors and keeps neither.
    if unsafe { libc::ioctl(target.as_raw_fd(), libc::FICLONE, source.as_raw_fd()) } != 0 {
        let e = io::Error::last_os_error();
        drop(target);
        let _ = fs::remove_file(dst);
        return Err(e);
    }
    target.set_permissions(source.metadata()?.permissions())
}

#[cfg(target_os = "macos")]
fn reflink(src: &Path, dst: &Path) -> io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let c = |p: &Path| std::ffi::CString::new(p.as_os_str().as_bytes()).map_err(io::Error::other);
    let (src, dst) = (c(src)?, c(dst)?);
    // SAFETY: both are NUL terminated paths that live across the call.
    if unsafe { libc::clonefile(src.as_ptr(), dst.as_ptr(), 0) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Windows clones blocks inside `std::fs::copy` where the volume can (ReFS, Dev Drive).
#[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos")))]
fn reflink(_: &Path, _: &Path) -> io::Result<()> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}

/// Puts files into the copy and counts how.
struct Placer {
    clone: AtomicBool,
    link: AtomicBool,
    cloned: AtomicU64,
    linked: AtomicU64,
    copied: AtomicU64,
    written: AtomicU64,
}

impl Placer {
    fn new(ways: Ways) -> Self {
        let zero = AtomicU64::default;
        Self {
            clone: ways.clone.into(),
            link: ways.link.into(),
            cloned: zero(),
            linked: zero(),
            copied: zero(),
            written: zero(),
        }
    }

    /// True when `e` went in without writing its bytes. A way that has not worked once when it first fails is not
    /// tried again in this copy: the reason (another file system, one that cannot, files of another account) is the
    /// same for the whole install.
    fn shared(&self, e: &Entry) -> bool {
        if self.clone.load(Ordering::Relaxed) {
            if reflink(&e.src, &e.dst).is_ok() {
                self.cloned.fetch_add(1, Ordering::Relaxed);
                return true;
            }
            if self.cloned.load(Ordering::Relaxed) == 0 {
                self.clone.store(false, Ordering::Relaxed);
            }
        }
        if self.link.load(Ordering::Relaxed) {
            if fs::hard_link(&e.src, &e.dst).is_ok() {
                self.linked.fetch_add(1, Ordering::Relaxed);
                return true;
            }
            if self.linked.load(Ordering::Relaxed) == 0 {
                self.link.store(false, Ordering::Relaxed);
            }
        }
        false
    }

    fn copy(&self, e: &Entry) -> io::Result<()> {
        let n = fs::copy(&e.src, &e.dst).map_err(|err| io::Error::new(err.kind(), format!("{}: {err}", e.src.display())))?;
        self.copied.fetch_add(1, Ordering::Relaxed);
        self.written.fetch_add(n, Ordering::Relaxed);
        Ok(())
    }

    fn place(&self, e: &Entry) -> io::Result<()> {
        if self.shared(e) {
            Ok(())
        } else {
            self.copy(e)
        }
    }

    /// Small files on a few threads, large ones in order: the bundled Python ships its interpreter and its library
    /// under two or three names each, and a copy of them needs the bytes once.
    fn place_all(&self, entries: &[Entry]) -> io::Result<()> {
        let (large, small): (Vec<&Entry>, Vec<&Entry>) = entries.iter().partition(|e| e.len >= LARGE);
        let next = AtomicUsize::new(0);
        let failed = AtomicBool::new(false);
        std::thread::scope(|scope| {
            let workers: Vec<_> = (0..WORKERS)
                .map(|_| {
                    scope.spawn(|| -> io::Result<()> {
                        while let Some(e) = small.get(next.fetch_add(1, Ordering::Relaxed)) {
                            if failed.load(Ordering::Relaxed) {
                                break;
                            }
                            self.place(e).inspect_err(|_| failed.store(true, Ordering::Relaxed))?;
                        }
                        Ok(())
                    })
                })
                .collect();
            let mut originals: Vec<&Entry> = Vec::new();
            let mine = large.iter().try_for_each(|e| {
                if self.shared(e) {
                    return Ok(());
                }
                let twin = originals
                    .iter()
                    .find(|o| o.len == e.len && same_bytes(&o.src, &e.src).unwrap_or(false));
                if twin.is_some_and(|o| fs::hard_link(&o.dst, &e.dst).is_ok()) {
                    self.linked.fetch_add(1, Ordering::Relaxed);
                    return Ok(());
                }
                originals.push(e);
                self.copy(e)
            });
            if mine.is_err() {
                failed.store(true, Ordering::Relaxed);
            }
            workers.into_iter().try_for_each(|w| w.join().expect("a copy thread panicked"))?;
            mine
        })
    }
}

fn same_bytes(a: &Path, b: &Path) -> io::Result<bool> {
    let (mut a, mut b) = (File::open(a)?, File::open(b)?);
    let (mut x, mut y) = (vec![0u8; 1 << 16], vec![0u8; 1 << 16]);
    loop {
        let n = a.read(&mut x)?;
        if n == 0 {
            return Ok(b.read(&mut y)? == 0);
        }
        match b.read_exact(&mut y[..n]) {
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(false),
            r => r?,
        }
        if x[..n] != y[..n] {
            return Ok(false);
        }
    }
}

/// Nothing the plan named changed while it was read (an update installing), and every file is there in full (nothing
/// else removed one from the unfinished copy).
fn verify(entries: &[Entry]) -> io::Result<()> {
    for e in entries {
        let src = fs::metadata(&e.src)?;
        let dst = fs::metadata(&e.dst)?;
        if src.len() != e.len || src.modified().ok() != e.modified || dst.len() != e.len {
            return Err(io::Error::other(format!("{} changed while it was copied", e.src.display())));
        }
    }
    Ok(())
}

/// Fills `partial` and marks it complete.
fn fill(plan: &Plan, partial: &Path, ways: Ways, before_verify: &dyn Fn()) -> io::Result<Report> {
    let mut entries = Vec::new();
    for d in &plan.dirs {
        if plan.from.join(d).is_dir() {
            walk(&plan.from, partial, d, &mut entries)?;
        }
    }
    for f in &plan.files {
        let path = plan.from.join(f);
        if let Ok(meta) = fs::metadata(&path) {
            entries.push(entry(path, partial.join(f), &meta)?);
        }
    }
    let folders: std::collections::BTreeSet<&Path> = entries.iter().filter_map(|e| e.dst.parent()).collect();
    for f in folders {
        fs::create_dir_all(f)?;
    }
    let placer = Placer::new(ways);
    placer.place_all(&entries)?;
    let report = Report {
        made: true,
        files: entries.len() as u64,
        bytes: entries.iter().map(|e| e.len).sum(),
        cloned: placer.cloned.into_inner(),
        linked: placer.linked.into_inner(),
        copied: placer.copied.into_inner(),
        written: placer.written.into_inner(),
    };
    if let Some(python) = plan.python.as_ref().filter(|p| partial.join(p).exists()) {
        // Its final path: the folder is renamed below. A JSON string is a YAML double-quoted scalar.
        let at = plan.to.join(python);
        let at = at.to_str().ok_or_else(|| io::Error::other("the copy's path is not text"))?;
        let at = serde_json::to_string(at)?;
        fs::write(
            partial.join(PYTHON_OVERLAY),
            format!("# Written by LUCID with this lane runtime copy (P-HOLDER.3). Held lanes' Python kernels run on the copy.\npython:\n  interpreter: {at}\n"),
        )?;
    }
    before_verify();
    verify(&entries)?;
    let key = plan.to.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    let at = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    fs::write(
        partial.join(COMPLETE),
        serde_json::json!({ "key": key, "from": plan.from.to_string_lossy(), "files": report.files, "bytes": report.bytes, "at": at })
            .to_string(),
    )?;
    Ok(report)
}

/// Windows: a scanner or the indexer briefly holds files it just saw written, and renaming their folder then fails
/// (desktop/lane_runtime.ts RENAME_RETRIES).
fn publish(partial: &Path, to: &Path) -> io::Result<()> {
    let mut attempt = 0;
    loop {
        match fs::rename(partial, to) {
            Err(e) if attempt < 8 && cfg!(windows) && matches!(e.raw_os_error(), Some(5 | 32 | 33)) => {
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(100 * attempt));
            }
            r => return r,
        }
    }
}

fn stage_with(plan: &Plan, ways: Ways, before_verify: &dyn Fn()) -> io::Result<Report> {
    let root = plan
        .to
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| io::Error::other("--to has no parent folder"))?;
    let name = plan
        .to
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| io::Error::other("--to has no name"))?;
    fs::create_dir_all(root)?;
    let lock = File::options().write(true).create(true).truncate(false).open(root.join(LOCK))?;
    lock.lock()?; // released when this process ends, however it ends
    if plan.to.join(COMPLETE).exists() {
        return Ok(Report::default());
    }
    // Under the lock no other stage of this name runs, so an unfinished copy of it is a dead one's.
    let unfinished = format!("{name}.partial-");
    for old in fs::read_dir(root)?.flatten() {
        if old.file_name().to_string_lossy().starts_with(&unfinished) {
            fs::remove_dir_all(old.path())?;
        }
    }
    let partial = root.join(format!("{unfinished}{}", std::process::id()));
    fs::create_dir(&partial)?;
    let made = fill(plan, &partial, ways, before_verify).and_then(|report| {
        if plan.to.exists() {
            // Without the marker it is what an interrupted removal left.
            fs::remove_dir_all(&plan.to)?;
        }
        publish(&partial, &plan.to)?;
        Ok(report)
    });
    if made.is_err() {
        let _ = fs::remove_dir_all(&partial);
    }
    made
}

fn relative(value: OsString) -> Result<PathBuf, String> {
    let path = PathBuf::from(value);
    if path.as_os_str().is_empty() || !path.components().all(|c| matches!(c, Component::Normal(_))) {
        return Err(format!("{} is not a path inside --from", path.display()));
    }
    Ok(path)
}

fn parse(mut it: impl Iterator<Item = OsString>) -> Result<Plan, String> {
    let (mut from, mut to, mut dirs, mut files, mut python) = (None, None, Vec::new(), Vec::new(), None);
    while let Some(flag) = it.next() {
        let flag = flag.to_string_lossy().into_owned();
        let value = it.next().ok_or_else(|| format!("{flag} needs a value"))?;
        match flag.as_str() {
            "--from" => from = Some(PathBuf::from(value)),
            "--to" => to = Some(PathBuf::from(value)),
            "--dir" => dirs.push(relative(value)?),
            "--file" => files.push(relative(value)?),
            "--python" => python = Some(relative(value)?),
            other => return Err(format!("unknown option {other}")),
        }
    }
    let from: PathBuf = from.ok_or("--from is required")?;
    if !from.is_dir() {
        return Err(format!("--from {} is not a folder", from.display()));
    }
    Ok(Plan {
        from,
        to: to.ok_or("--to is required")?,
        dirs,
        files,
        python,
    })
}

pub fn main(args: impl Iterator<Item = OsString>) -> ExitCode {
    let plan = match parse(args) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("lucid-holder: {e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let started = Instant::now();
    match stage_with(&plan, WAYS, &|| {}) {
        Ok(r) => {
            println!(
                "{}",
                serde_json::json!({ "made": r.made, "files": r.files, "bytes": r.bytes, "cloned": r.cloned, "linked": r.linked, "copied": r.copied, "written": r.written, "ms": started.elapsed().as_millis() as u64 })
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("lucid-holder: the lane runtime copy was not made: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
#[path = "stage_tests.rs"]
mod tests;
