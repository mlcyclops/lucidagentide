// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/lane_runtime.ts` (P-HOLDER.2, ADR-0574): held lanes run from a copy of the
//! runtime, one per build, outside the install folder.
//!
//! A held lane outlives the IDE on purpose, and its processes must not pin files an update replaces.
//! The engine copies what a held lane executes into `<data root>/lane-runtime/<key>/` (the layout of
//! `resources/`) and points the lane's command, arguments and environment at that copy. The key names
//! the build. A copy is deleted only when it is not the current one and no held lane's record names
//! it. P-HOLDER.3 (ADR-0606): each copy carries an omp settings overlay naming its own Python, so a
//! lane's kernel does not fall back to a venv built on the install folder's.

use std::collections::{BTreeMap, HashSet};
use std::ffi::OsString;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use lucid_base::atomic_file::{RETRYABLE, err_code};
use regex::Regex;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::fsread::read_text;
use crate::git_broker::w;
use crate::js::{WS_CLASS, parse_json_lenient, posix_join};

/// The omp settings overlay in a copy that names the copy's Python as omp's interpreter.
pub const PYTHON_OVERLAY: &str = "lane-python.yml";
/// Marks a finished copy.
const COMPLETE: &str = ".complete";
/// How often, and how patiently, the finished copy's rename is retried while Windows holds its
/// files (3.6 s in all).
const RENAME_RETRIES: u32 = 8;
const RENAME_BACKOFF: Duration = Duration::from_millis(100);
/// How many files are copied at once.
const COPY_PARALLEL: usize = 16;
/// Largest `package.json` or `pyvenv.cfg` read.
const MAX_SMALL_FILE: u64 = 1024 * 1024;

const DELIMITER: char = if cfg!(windows) { ';' } else { ':' };

/// `path.join` of the host, normalization included.
fn join(parts: &[&str]) -> String {
    if cfg!(windows) {
        w::join(parts)
    } else {
        posix_join(parts)
    }
}

fn text(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn exists(p: &str) -> bool {
    Path::new(p).exists()
}

/// The overlay body: omp's `python.interpreter` set to `python`. The path is a JSON string, which
/// YAML reads as a double-quoted scalar with the same escapes.
pub fn python_overlay_yaml(python: &str) -> String {
    format!(
        "# Written by LUCID with this lane runtime copy (P-HOLDER.3). Held lanes' Python kernels run on the copy.\npython:\n  interpreter: {}\n",
        Value::String(python.to_owned())
    )
}

/// The install's `resources` folder when `repo` is `<resources>/repo` of a packaged install (with
/// `<resources>/runtimes`), else `None` (a source checkout: lanes run from it). The engine passes
/// `lucid_base::repo_root::resolved_repo().root`.
pub fn install_resources(repo: &Path) -> Option<PathBuf> {
    let named = |p: &Path, name: &str| {
        p.file_name()
            .is_some_and(|n| n.to_string_lossy().to_lowercase() == name)
    };
    if !named(repo, "repo") {
        return None;
    }
    let resources = repo.parent()?;
    (named(resources, "resources") && resources.join("runtimes").exists())
        .then(|| resources.to_path_buf())
}

/// Where log lines go.
pub type LogSink = Box<dyn Fn(&str) + Send + Sync>;

/// How to build a [`LaneRuntime`].
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS options record")]
pub struct LaneRuntimeOptions {
    /// The install's `resources` folder (holds `repo/` and `runtimes/`).
    pub resources: PathBuf,
    /// Where the copies live: `<data root>/lane-runtime`.
    pub root: PathBuf,
    /// `process.platform` value the copy is for.
    pub platform: String,
    /// `process.arch` value.
    pub arch: String,
    /// Log sink.
    pub log: LogSink,
}

impl fmt::Debug for LaneRuntimeOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LaneRuntimeOptions")
            .field("resources", &self.resources)
            .field("root", &self.root)
            .field("platform", &self.platform)
            .field("arch", &self.arch)
            .finish_non_exhaustive()
    }
}

/// A held lane's command pointed at a copy. `Debug` prints neither arguments nor environment: both
/// carry tokens.
#[derive(Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS record")]
pub struct LaneCommand {
    /// The program.
    pub cmd: String,
    /// Its arguments.
    pub args: Vec<String>,
    /// Its whole environment.
    pub env: BTreeMap<OsString, OsString>,
}

impl fmt::Debug for LaneCommand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LaneCommand")
            .field("cmd", &self.cmd)
            .field("args", &self.args.len())
            .field("env", &self.env.len())
            .finish()
    }
}

/// The runtime copy of one build. All calls block.
#[derive(Debug)]
pub struct LaneRuntime {
    options: LaneRuntimeOptions,
    /// `options.resources` and `options.root` as text, for JS path semantics.
    resources: String,
    root: String,
    key: String,
    /// The finished copy, once made; held across the copy so only one runs at a time.
    ready: Mutex<Option<PathBuf>>,
}

/// `process.platform` of this build.
fn host_platform() -> &'static str {
    match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "win32",
        other => other,
    }
}

/// `process.arch` of this build.
fn host_arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        "x86" => "ia32",
        other => other,
    }
}

/// `Math.round(stats.mtimeMs)`, with `mtimeMs` summed in f64 as Node and Bun do, so both engines
/// name one build alike.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    reason = "the JS Number math of mtimeMs; a saturating cast of an integral f64"
)]
fn mtime_ms(meta: &std::fs::Metadata) -> io::Result<i64> {
    let ms = |d: Duration| d.as_secs() as f64 * 1e3 + f64::from(d.subsec_nanos()) / 1e6;
    let ms = match meta.modified()?.duration_since(UNIX_EPOCH) {
        Ok(after) => ms(after),
        Err(before) => -ms(before.duration()),
    };
    Ok((ms + 0.5).floor() as i64)
}

/// The version and a digest of the install path and of the size and time of what a lane runs.
fn compute_key(resources: &str, exe: &str) -> String {
    // The app's version is the desktop package's (the repo root's package.json says 0.0.0).
    let version = [
        join(&["repo", "desktop", "package.json"]),
        join(&["repo", "package.json"]),
    ]
    .iter()
    .find_map(|rel| {
        let body = read_text(Path::new(&join(&[resources, rel])), MAX_SMALL_FILE).ok()?;
        // As `JSON.parse`: a byte order mark makes it unreadable.
        parse_json_lenient(&body)?
            .get("version")?
            .as_str()
            .map(str::to_owned)
    })
    .unwrap_or_else(|| "0".to_owned());

    // `layout:2` (P-SANDBOX.21): copies made before the container grant are made again.
    let mut hash = Sha256::new();
    hash.update(resources.to_lowercase());
    hash.update("layout:2\n");
    for rel in [
        join(&["repo", "package.json"]),
        join(&["repo", "bin", &format!("lucid-holder{exe}")]),
        join(&["repo", "node_modules", ".bin", &format!("omp{exe}")]),
        join(&["runtimes", &format!("bun{exe}")]),
        join(&["repo", "harness", "omp", "security_extension.ts"]),
    ] {
        let stat =
            std::fs::metadata(join(&[resources, &rel])).and_then(|m| Ok((m.len(), mtime_ms(&m)?)));
        match stat {
            Ok((size, mtime)) => hash.update(format!("{rel}:{size}:{mtime}\n")),
            Err(_) => hash.update(format!("{rel}:-\n")),
        }
    }
    // One `_` per UTF-16 unit, as the TS regex without the `u` flag replaces.
    let safe: String = version
        .encode_utf16()
        .map(|unit| {
            u8::try_from(unit)
                .ok()
                .map(char::from)
                .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '+' | '-'))
                .unwrap_or('_')
        })
        .collect();
    let digest = hash.finalize();
    let hex: String = digest[..5].iter().flat_map(|b| hex_byte(*b)).collect();
    format!("{safe}-{hex}")
}

fn hex_byte(b: u8) -> [char; 2] {
    let digit = |n: u8| char::from_digit(u32::from(n), 16).unwrap_or('0');
    [digit(b >> 4), digit(b & 0x0F)]
}

#[expect(
    clippy::unwrap_used,
    reason = "constant regex literal, verified by tests"
)]
static VENV_HOME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(?m)^{WS_CLASS}*home{WS_CLASS}*={WS_CLASS}*([^\n\r\u{{2028}}\u{{2029}}]+?){WS_CLASS}*$"
    ))
    .unwrap()
});

/// A directory or a file under `resources`, as `readdir` and `stat` see it.
fn walk(
    resources: &str,
    rel: &str,
    skip: &dyn Fn(&str) -> bool,
    out: &mut Vec<String>,
) -> io::Result<()> {
    for entry in std::fs::read_dir(join(&[resources, rel]))? {
        let entry = entry?;
        let child = join(&[rel, &entry.file_name().to_string_lossy()]);
        if skip(&child) {
            continue;
        }
        let mut kind = entry.file_type()?;
        if kind.is_symlink() {
            // A linked file is copied as a file.
            let Ok(target) = std::fs::metadata(join(&[resources, &child])) else {
                continue;
            };
            kind = target.file_type();
        }
        if kind.is_dir() {
            walk(resources, &child, skip, out)?;
        } else if kind.is_file() {
            out.push(child);
        }
    }
    Ok(())
}

/// Copies `files` (relative) from `from` to `to`, [`COPY_PARALLEL`] at a time; returns the bytes.
fn copy_files(from: &str, to: &str, files: &[String]) -> io::Result<u64> {
    let next = AtomicUsize::new(0);
    let bytes = AtomicU64::new(0);
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..COPY_PARALLEL.min(files.len()))
            .map(|_| {
                scope.spawn(|| -> io::Result<()> {
                    while let Some(rel) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                        let target = PathBuf::from(join(&[to, rel]));
                        if let Some(parent) = target.parent() {
                            std::fs::create_dir_all(parent)?;
                        }
                        let copied = std::fs::copy(join(&[from, rel]), &target)?;
                        bytes.fetch_add(copied, Ordering::Relaxed);
                    }
                    Ok(())
                })
            })
            .collect();
        workers
            .into_iter()
            .try_for_each(|w| w.join().expect("copy worker panicked"))
    })?;
    Ok(bytes.into_inner())
}

/// `rm -rf`: a missing path is fine, a file is removed as a file.
fn remove_any(path: &Path) -> io::Result<()> {
    let removed = std::fs::symlink_metadata(path).and_then(|m| {
        if m.is_dir() {
            std::fs::remove_dir_all(path)
        } else {
            std::fs::remove_file(path)
        }
    });
    match removed {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// `^.+\.partial-(\d+)$`, giving the pid that wrote it.
fn partial_owner(name: &str) -> Option<&str> {
    let (stem, pid) = name.rsplit_once(".partial-")?;
    (!stem.is_empty() && !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit())).then_some(pid)
}

impl LaneRuntime {
    /// The runtime of one build; reads the install to name it.
    pub fn new(options: LaneRuntimeOptions) -> Self {
        let resources = text(&options.resources);
        let exe = if options.platform == "win32" {
            ".exe"
        } else {
            ""
        };
        Self {
            key: compute_key(&resources, exe),
            root: text(&options.root),
            resources,
            options,
            ready: Mutex::new(None),
        }
    }

    /// The runtime for this engine, or `None` when it does not run from a packaged install, has no
    /// data root, or `LUCID_LANE_RUNTIME=install` keeps held lanes on the install folder. `env` is
    /// usually `|name| std::env::var_os(name)`.
    pub fn for_engine(env: impl Fn(&str) -> Option<OsString>, log: LogSink) -> Option<Self> {
        if env("LUCID_LANE_RUNTIME").is_some_and(|v| v == "install") {
            return None;
        }
        let data_root = env("LUCID_DATA_ROOT").filter(|v| !v.is_empty())?;
        let repo = &lucid_base::repo_root::resolved_repo().root;
        let resources = install_resources(Path::new(repo))?;
        Some(Self::new(LaneRuntimeOptions {
            resources,
            root: PathBuf::from(data_root).join("lane-runtime"),
            platform: host_platform().to_owned(),
            arch: host_arch().to_owned(),
            log,
        }))
    }

    /// The build's key, which held lanes' records name.
    pub fn key(&self) -> &str {
        &self.key
    }

    /// The copy's folder, made or not.
    pub fn dir(&self) -> PathBuf {
        PathBuf::from(join(&[&self.root, &self.key]))
    }

    fn windows(&self) -> bool {
        self.options.platform == "win32"
    }

    fn exe(&self) -> &'static str {
        if self.windows() { ".exe" } else { "" }
    }

    /// The bundled Python tree, relative to `resources`.
    fn python_dir(&self) -> String {
        let LaneRuntimeOptions { platform, arch, .. } = &self.options;
        join(&["runtimes", &format!("python-{platform}-{arch}")])
    }

    /// Where the bundled interpreter may sit, relative to `resources`, best first.
    fn python_rels(&self) -> Vec<String> {
        let dir = self.python_dir();
        if self.windows() {
            return vec![join(&[&dir, "python.exe"])];
        }
        ["python3", "python3.12", "python"]
            .map(|name| join(&[&dir, "bin", name]))
            .into()
    }

    /// The directory trees and single files the copy carries, relative to `resources`.
    fn plan(&self) -> ([String; 2], Vec<String>) {
        let dirs = ["repo".to_owned(), self.python_dir()];
        let mut files = vec![join(&["runtimes", &format!("bun{}", self.exe())])];
        if self.windows() {
            // A contained held lane runs under the MXC executor, so the copy carries it too.
            let LaneRuntimeOptions { platform, arch, .. } = &self.options;
            files.push(join(&[
                "mxc",
                &format!("{platform}-{arch}"),
                "wxc-exec.exe",
            ]));
        }
        (dirs, files)
    }

    /// Under `repo/bin` only the holder and the `AppContainer` helper are copied: the rest are the
    /// IDE's own binaries (hundreds of MB).
    fn skip(&self, rel: &str) -> bool {
        let bin = format!("{}{}", join(&["repo", "bin"]), std::path::MAIN_SEPARATOR);
        rel.strip_prefix(&bin).is_some_and(|name| {
            let kept = |stem: &str| name == format!("{stem}{}", self.exe());
            !kept("lucid-holder") && !kept("lucid-appcontainer")
        })
    }

    /// The copy's folder once it is complete (made now when missing; one copy at a time), or `None`
    /// when it could not be made: the lane then runs from the install folder, and the log says so.
    /// The next call tries again.
    ///
    /// # Panics
    ///
    /// When a copy thread panicked in an earlier call.
    pub fn prepare(&self) -> Option<PathBuf> {
        let mut ready = self.ready.lock().expect("lane runtime lock poisoned");
        if ready.is_none() {
            match self.make() {
                Ok(dir) => *ready = Some(dir),
                Err(e) => self.log(&format!(
                    "[fleet] lane runtime copy failed, held lanes run from the install folder: {e}"
                )),
            }
        }
        ready.clone()
    }

    fn log(&self, line: &str) {
        (self.options.log)(line);
    }

    fn make(&self) -> io::Result<PathBuf> {
        let dest = join(&[&self.root, &self.key]);
        if exists(&join(&[&dest, COMPLETE])) {
            return Ok(PathBuf::from(dest));
        }
        std::fs::create_dir_all(&self.root)?;
        let partial = format!("{dest}.partial-{}", std::process::id());
        remove_any(Path::new(&partial))?;
        std::fs::create_dir_all(&partial)?;
        self.grant_containers(&partial);
        let started = Instant::now();
        let mut files = Vec::new();
        let (dirs, single) = self.plan();
        for dir in dirs {
            if exists(&join(&[&self.resources, &dir])) {
                walk(&self.resources, &dir, &|rel| self.skip(rel), &mut files)?;
            }
        }
        files.extend(
            single
                .into_iter()
                .filter(|f| exists(&join(&[&self.resources, f]))),
        );
        let bytes = copy_files(&self.resources, &partial, &files)?;
        // The overlay names the copy's Python by its final path: the folder is renamed below.
        if let Some(python) = self
            .python_rels()
            .iter()
            .find(|rel| exists(&join(&[&partial, rel])))
        {
            std::fs::write(
                join(&[&partial, PYTHON_OVERLAY]),
                python_overlay_yaml(&join(&[&dest, python])),
            )?;
        }
        let at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        let at = u64::try_from(at).unwrap_or(u64::MAX);
        let complete = json!({"key": self.key, "from": self.resources, "files": files.len(), "bytes": bytes, "at": at});
        std::fs::write(join(&[&partial, COMPLETE]), complete.to_string())?;
        remove_any(Path::new(&dest))?;
        // Windows: a scanner or the indexer briefly holds files it just saw written, and renaming
        // their folder then fails, so the rename waits it out.
        let mut attempt = 0;
        while let Err(e) = std::fs::rename(&partial, &dest) {
            if attempt >= RENAME_RETRIES || !err_code(&e).is_some_and(|c| RETRYABLE.contains(&c)) {
                return Err(e);
            }
            attempt += 1;
            std::thread::sleep(RENAME_BACKOFF * attempt);
        }
        self.log(&format!(
            "[fleet] lane runtime {}: {} files, {} MB copied in {} s",
            self.key,
            files.len(),
            (bytes + 524_288) / 1_048_576,
            (started.elapsed().as_millis() + 500) / 1000
        ));
        Ok(PathBuf::from(dest))
    }

    /// P-SANDBOX.21 (ADR-0826): on Windows the copy's root gets the read-and-execute entry for ALL
    /// APPLICATION PACKAGES that the installer puts on the install folder, inherited by every file
    /// copied in after, so a container can list its folders. A failure is logged and the copy is
    /// still made.
    fn grant_containers(&self, dir: &str) {
        if !cfg!(windows) || !self.windows() {
            return;
        }
        let env = std::env::var_os("SystemRoot")
            .into_iter()
            .map(|root| ("SystemRoot".to_owned(), root.to_string_lossy().into_owned()))
            .collect::<std::collections::HashMap<_, _>>();
        let mut icacls =
            std::process::Command::new(lucid_base::exe_path::system32_exe("icacls.exe", &env));
        icacls.args([dir, "/grant", "*S-1-15-2-1:(OI)(CI)(RX)"]);
        let failure = match lucid_base::child::run_bounded(
            icacls,
            Duration::from_secs(300),
            MAX_SMALL_FILE,
        ) {
            Ok(out) if out.code == Some(0) => return,
            Ok(out) => {
                let said: String = String::from_utf8_lossy(&out.stdout)
                    .trim()
                    .chars()
                    .take(200)
                    .collect();
                format!("icacls exit {:?}: {said}", out.code)
            }
            Err(e) => e.to_string(),
        };
        self.log(&format!(
            "[fleet] lane runtime copy: the container read grant failed: {failure}"
        ));
    }

    /// The rest of `p` when it lies under the install's resources folder (case-insensitively on
    /// Windows).
    fn under_install<'a>(&self, p: &'a str) -> Option<&'a str> {
        let prefix = format!("{}{}", self.resources, std::path::MAIN_SEPARATOR);
        if !self.windows() {
            return p.strip_prefix(&prefix);
        }
        // Split where the TS slices: after as many UTF-16 units as the prefix has.
        let units = prefix.encode_utf16().count();
        let mut seen = 0;
        let end = p.char_indices().find_map(|(i, c)| {
            let at_prefix_end = seen == units;
            seen += c.len_utf16();
            at_prefix_end.then_some(i)
        });
        let end = end.or_else(|| (seen == units).then_some(p.len()))?;
        let (head, rest) = p.split_at(end);
        // Stricter than the original: `/` separates as `\` does, so a path written with either, or
        // with both, names the copy's file.
        let folded = |s: &str| s.to_lowercase().replace('/', "\\");
        (folded(head) == folded(&prefix)).then_some(rest)
    }

    /// `p` in the copy `dir` when it lies under the install's resources and the copy has it, else `p`
    /// unchanged.
    pub fn map_path(&self, p: &str, dir: &Path) -> String {
        self.under_install(p)
            .map(|rest| join(&[&text(dir), rest]))
            .filter(|to| exists(to))
            .unwrap_or_else(|| p.to_owned())
    }

    /// A held lane's command, arguments and environment pointed at the copy `dir`: every argument and
    /// every entry of every path-list variable that names something the copy has. Unless the lane's
    /// own venv would be picked first, the copy's overlay is appended to `PI_CONFIG_FILES`. A value
    /// that is not Unicode is left as it is.
    pub fn map(
        &self,
        dir: &Path,
        cmd: &str,
        args: &[String],
        env: &BTreeMap<OsString, OsString>,
        cwd: &Path,
    ) -> LaneCommand {
        let mut out: BTreeMap<OsString, OsString> = env
            .iter()
            .map(|(k, v)| {
                let mapped = v.to_str().map(|v| {
                    let parts: Vec<String> =
                        v.split(DELIMITER).map(|s| self.map_path(s, dir)).collect();
                    OsString::from(parts.join(DELIMITER.encode_utf8(&mut [0; 4])))
                });
                (k.clone(), mapped.unwrap_or_else(|| v.clone()))
            })
            .collect();
        let overlay = join(&[&text(dir), PYTHON_OVERLAY]);
        if exists(&overlay) && !self.own_venv(&text(cwd), &out) {
            let list = out.entry(OsString::from("PI_CONFIG_FILES")).or_default();
            if !list.is_empty() {
                list.push(DELIMITER.encode_utf8(&mut [0; 4]));
            }
            list.push(&overlay);
        }
        LaneCommand {
            cmd: self.map_path(cmd, dir),
            args: args.iter().map(|a| self.map_path(a, dir)).collect(),
            env: out,
        }
    }

    /// Whether omp would run its kernel on a venv of the lane's own that does not live on the install
    /// folder's Python. omp's order: `VIRTUAL_ENV`, `CONDA_PREFIX`, `<cwd>/.venv`, `<cwd>/venv`, used
    /// when its interpreter exists.
    fn own_venv(&self, cwd: &str, env: &BTreeMap<OsString, OsString>) -> bool {
        let named = |name: &str| {
            env.get(std::ffi::OsStr::new(name))
                .filter(|v| !v.is_empty())
                .map(|v| v.to_string_lossy().into_owned())
        };
        let Some(venv) = named("VIRTUAL_ENV")
            .or_else(|| named("CONDA_PREFIX"))
            .or_else(|| {
                [".venv", "venv"]
                    .into_iter()
                    .map(|d| join(&[cwd, d]))
                    .find(|d| exists(d))
            })
        else {
            return false;
        };
        let (bin, python) = if self.windows() {
            ("Scripts", "python.exe")
        } else {
            ("bin", "python")
        };
        if !exists(&join(&[&venv, bin, python])) {
            return false;
        }
        let cfg =
            read_text(Path::new(&join(&[&venv, "pyvenv.cfg"])), MAX_SMALL_FILE).unwrap_or_default();
        let home = VENV_HOME
            .captures(&cfg)
            .and_then(|c| c.get(1))
            .map_or("", |m| m.as_str());
        self.under_install(&venv).is_none() && self.under_install(home).is_none()
    }

    /// The holder binary in the copy `dir`, when it has one.
    pub fn holder_in(&self, dir: &Path) -> Option<PathBuf> {
        let holder = format!("lucid-holder{}", self.exe());
        let p = join(&[&text(dir), "repo", "bin", &holder]);
        exists(&p).then(|| PathBuf::from(p))
    }

    /// Deletes every copy that is not the current one and that no held lane uses (`in_use`: the keys
    /// held lanes' records name), and partial copies an earlier engine left. Returns the names
    /// removed. A copy whose files are still open fails to delete and is tried again at the next
    /// start. The caller must skip this entirely when any record cannot be read.
    pub fn cleanup(&self, in_use: &HashSet<String>) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(&self.root) else {
            return Vec::new();
        };
        let me = std::process::id().to_string();
        let mut removed = Vec::new();
        for entry in entries.filter_map(Result::ok) {
            let name = entry.file_name().to_string_lossy().into_owned();
            let keep = match partial_owner(&name) {
                Some(pid) => pid.trim_start_matches('0') == me,
                None => name == self.key || in_use.contains(&name),
            };
            if keep {
                continue;
            }
            match remove_any(&entry.path()) {
                Ok(()) => removed.push(name),
                Err(e) => self.log(&format!("[fleet] lane runtime {name} not removed yet: {e}")),
            }
        }
        removed
    }
}
