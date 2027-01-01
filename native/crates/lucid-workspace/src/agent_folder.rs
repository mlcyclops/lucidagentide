// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Changing the folder a right-rail Agent lives in (P-AGENT.FOLDER1, ADR-0806).
//!
//! Three ways: point (use another folder, nothing moves), copy (the old folder stays) and move (one
//! rename on one volume, else a copy checked entry by entry before the old folder is deleted). The
//! paths the Agent's own instruction files name are then repointed, and LUCID's state follows.
//!
//! Every walk, copy, check and delete blocks the calling thread; `FolderChanges` is shared so another
//! thread can read the progress and ask for a stop. One change at a time for one data root: a lock the
//! operating system holds covers the whole change and the whole recovery, in every engine that uses it
//! (`lock_folder_changes`).
//!
//! # Steps
//!
//! The journal names the step under way; `recover_folder_change` reads it at the next start. It also
//! names the process that makes the change: recovery leaves the change of one that still runs alone,
//! and so it does when it cannot tell. LUCID's state is one update of the host, all or nothing. `stage`
//! is `<new>.lucid-copying`: a private folder with LUCID's marker (the change's id, also in the
//! journal) and the copy in it.
//!
//! A move on one volume:
//!
//! | Journal | Step | On disk after it | Recovery |
//! | --- | --- | --- | --- |
//! | `renaming` | rename old to new | new only | old is there: nothing had started, or both are named when new has files too. Else: finish |
//! | `commit` | write the state | new only | finish |
//! | `committed` | tie git's worktrees to the new folder, repoint files | new only | finish |
//! | none | | new only | |
//!
//! A copy, and a move to another volume:
//!
//! | Journal | Step | On disk after it | Recovery |
//! | --- | --- | --- | --- |
//! | `copying` | make the stage and its marker, copy into it, check it, take git's worktree records out of a copy | old, stage | remove the stage |
//! | `copying` | rename the copy out of the stage to new | old, new, a stage with only the marker | as `commit` |
//! | `commit` | write the state | old, new | new still matches old: finish. Else: the state stays as it is, both folders stay |
//! | `committed` | remove the stage, tie git's worktrees to the new folder of a move, repoint files | old, new | finish; name the old folder |
//! | `committed` (move) | put new on disk, rename old to `<old>.lucid-moved-<id>`, check it and new, delete each entry whose copy is there | new | finish; name what is left of the old folder |
//! | none | | new, and old after a copy | |
//!
//! After recovery the journal stays until the host says that the user has seen the answer
//! (`recovery_shown`): a stop before that brings the answer again. While a journal is there, only a
//! Point at on the Agent it is about runs, unless its change still runs; once it has succeeded the
//! journal is cleared, and one this version cannot read is moved beside itself instead.
//!
//! The copy, move and state update use the real paths of both folders, checked again right before
//! the change. LUCID's state and files that name a folder by the spelling the user used follow too.
//!
//! "Finish" writes the state, notes `committed`, ties git's worktrees of a move and repoints the files;
//! each can run twice. A failed state write takes the disk change back: the rename is reversed, or the
//! copy goes back into the stage and is removed there. Whatever fails, LUCID points at the user's
//! original; only a one-volume move whose rename cannot be reversed has its original at the new folder,
//! and its journal then stays so the next start writes the state.
//!
//! Only what this change made is deleted: a stage with its marker, and of the copy in it only what still
//! is a copy; temp files whose name holds the change's id; and the old folder of a move, by the name it
//! was given, entry by entry while its copy is in the new one. Recovery never deletes an old folder, and
//! nothing in a new folder once it has landed.
//!
//! What recovery cannot see may be on a drive that is not connected: when a folder it needs is not
//! there, it changes nothing and keeps the journal for the next start. The folder a copy is built
//! beside is made before the journal says `copying`, so a missing one means the same.
//!
//! Fail-closed: a folder LUCID must not write or delete is refused, and so is any question about a
//! folder, a lane or Main that cannot be answered. Folders are judged by their path as written and again with
//! links resolved.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fmt;
use std::fs::{self, File, FileTimes, OpenOptions, TryLockError};
use std::hash::{BuildHasher, Hasher, RandomState};
use std::io::{self, Read, Write};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use lucid_base::atomic_file::{err_code, with_retry};
use lucid_base::leftover_reaper::{ProcRow, ProcessOps, SystemProcesses};
use regex::{Regex, RegexBuilder};
use serde::Serialize;
use serde_json::{Map, Value};

use crate::fsread::{open_itself, read_open};
use crate::git_broker::w;
use crate::js::{js_cmp, js_trim, parse_json_lenient, posix_join};
use crate::path_rules::{PathRules, is_absolute, resolve};
use crate::worktree_links;

/// The folder LUCID clones projects into, under the home folder (`CLONE_ROOT` of
/// `desktop/workspace.ts`).
pub const CLONE_ROOT: &str = ".omp/lucid-workspaces";
/// Why a linked worktree is never copied.
pub const LINKED_WORKTREE_COPY: &str = "This folder is a git worktree of another repository, so a copy would share that repository's branch and staging area. Choose Move or Point at, or make a new worktree with git.";
const SUBMODULE_MOVE: &str = "This folder is a git submodule: the repository around it knows it by its place, so git would not work in it after a move. Choose Point at, or move the whole repository.";
/// A change stopped while its copy was being made.
pub const STOPPED_MSG: &str =
    "Stopped. Nothing changed: the partial copy was removed and the old folder is as it was.";
/// A change stopped before anything was made.
pub const STOPPED_EARLY_MSG: &str = "Stopped. Nothing changed.";
/// The largest instruction file that is repointed.
pub const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;

const MAX_FILES: usize = 20_000;
const MAX_DEPTH: usize = 12;
const MAX_JOURNAL_BYTES: u64 = 64 * 1024;
const LOCKED_MSG: &str = "Windows would not move the folder: a program has it open (an editor, a terminal or File Explorer inside it). Close it and try again, or choose Copy.";
const BUSY_MSG: &str = "Another folder change is running. Wait for it to finish.";
const BUSY_ELSEWHERE_MSG: &str =
    "Another LUCID is changing a folder. Wait for it to finish, or close it.";
/// How long asking the system for one process may take.
const PROCESS_QUERY: Duration = Duration::from_secs(10);
/// How far apart two readings of one process's start may be.
const SAME_START_MS: u64 = 2000;
const UNKNOWN_PLACES_MSG: &str = "LUCID could not tell which folders it must not touch (your home folder or the system's folders are unknown). Nothing changed.";
const MODE_MSG: &str = "Choose point, copy or move.";
const MOVED_MSG: &str =
    "A folder of this change moved while it was being checked. Nothing changed. Try again.";

// ── errors ──────────────────────────────────────────────────────────────────────────────────────────

/// A message the user reads as it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderError(String);

impl fmt::Display for FolderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for FolderError {}

/// Why a step did not happen: a sentence for the user, or a system error still to be worded.
enum Fail {
    Said(String),
    Io(io::Error),
}

impl From<io::Error> for Fail {
    fn from(e: io::Error) -> Self {
        Fail::Io(e)
    }
}

fn code_of(e: &io::Error) -> String {
    err_code(e).map_or_else(|| e.to_string(), str::to_owned)
}

fn unknown(e: &io::Error) -> String {
    format!(
        "LUCID could not check that folder ({}). Nothing changed.",
        code_of(e)
    )
}

fn has_files() -> String {
    "That folder already has files in it. Choose a new or empty folder, or choose Point at to use it as it is.".to_owned()
}

// ── comparing paths ─────────────────────────────────────────────────────────────────────────────────

fn is_sep(c: char) -> bool {
    c == '/' || c == '\\'
}

/// Separators folded to `/`, a UNC path's leading `//` kept, the trailing separator dropped (a drive
/// root keeps its).
fn fold(p: &str) -> String {
    let t = js_trim(p);
    let mut start = t.chars();
    let unc = start.next().is_some_and(is_sep)
        && start.next().is_some_and(is_sep)
        && start.next().is_some_and(|c| !is_sep(c));
    let mut s = String::with_capacity(t.len() + 1);
    if unc {
        s.push('/');
    }
    let mut after_sep = false;
    for c in t.chars() {
        let sep = is_sep(c);
        if !(sep && after_sep) {
            s.push(if sep { '/' } else { c });
        }
        after_sep = sep;
    }
    let drive_root = matches!(s.as_bytes(), [d, b':', b'/'] if d.is_ascii_alphabetic());
    if s.len() > 1 && !drive_root && s.ends_with('/') {
        s.pop();
    }
    s
}

/// One comparison everywhere: separators folded, trailing separator dropped, case folded on Windows.
pub fn same_path_key(p: &str, rules: PathRules) -> String {
    let s = fold(p);
    match rules {
        PathRules::Windows => s.to_lowercase(),
        PathRules::Posix => s,
    }
}

/// `child` is `parent` or inside it.
pub fn within(child: &str, parent: &str, rules: PathRules) -> bool {
    let c = same_path_key(child, rules);
    let p = same_path_key(parent, rules);
    c.strip_prefix(&p)
        .is_some_and(|rest| rest.is_empty() || p.ends_with('/') || rest.starts_with('/'))
}

/// `s.slice(units)` where `units` counts UTF-16 code units.
fn slice_utf16_from(s: &str, units: usize) -> &str {
    let mut seen = 0;
    for (i, c) in s.char_indices() {
        if seen >= units {
            return s.split_at(i).1;
        }
        seen += c.len_utf16();
    }
    ""
}

/// `p` with its `from` prefix replaced by `to` (`p` must be within `from`), in `to`'s own separator.
pub fn rebase(p: &str, from: &str, to: &str, rules: PathRules) -> String {
    let folded = fold(p);
    let rest = slice_utf16_from(&folded, fold(from).encode_utf16().count());
    let rest = rest.strip_prefix('/').unwrap_or(rest);
    if rest.is_empty() {
        return to.to_owned();
    }
    let sep = if to.contains('\\') {
        "\\"
    } else if to.contains('/') || rules == PathRules::Posix {
        "/"
    } else {
        "\\"
    };
    format!(
        "{}{sep}{}",
        to.trim_end_matches(is_sep),
        rest.replace('/', sep)
    )
}

/// `p` with links resolved as far as it exists, the rest appended. An error is "cannot tell": a
/// link to nothing included.
///
/// # Errors
/// It cannot be told, or the path is not Unicode text.
pub fn real_path(p: &str) -> io::Result<String> {
    let path = Path::new(p);
    for known in path.ancestors() {
        match fs::canonicalize(known) {
            Ok(mut real) => {
                if let Ok(rest) = path.strip_prefix(known) {
                    real.extend(rest);
                }
                let real = real
                    .into_os_string()
                    .into_string()
                    .map_err(|_| io::Error::from(io::ErrorKind::InvalidData))?;
                return Ok(plain(real));
            }
            // Not there at all: ask about the folder above. Anything that is there and cannot be
            // resolved is an error.
            Err(e)
                if e.kind() == io::ErrorKind::NotFound && fs::symlink_metadata(known).is_err() => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::ErrorKind::NotFound.into())
}

/// Windows' `canonicalize` answers in the `\\?\` form; comparisons want the usual one.
#[must_use]
pub fn plain(p: String) -> String {
    if !cfg!(windows) {
        return p;
    }
    match p.strip_prefix(r"\\?\") {
        Some(rest) => rest
            .strip_prefix(r"UNC\")
            .map_or_else(|| rest.to_owned(), |share| format!(r"\\{share}")),
        None => p,
    }
}

/// [`real_path`] as it is compared: macOS volumes usually ignore case.
pub(crate) fn resolved_key(p: &str) -> io::Result<String> {
    real_path(p).map(|p| {
        if cfg!(target_os = "macos") {
            p.to_lowercase()
        } else {
            p
        }
    })
}

/// Whether `child` is `parent` or inside it, as written or with links resolved. What cannot be told
/// counts as inside.
fn may_be_within(child: &str, parent: &str) -> bool {
    let host = PathRules::HOST;
    !is_absolute(child, host)
        || within(child, parent, host)
        || match (resolved_key(child), resolved_key(parent)) {
            (Ok(c), Ok(p)) => within(&c, &p, host),
            _ => true,
        }
}

// ── folders LUCID never touches ─────────────────────────────────────────────────────────────────────

/// Where this machine keeps what LUCID must not write into or delete, and the two exceptions.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct Places {
    /// The path rules the folders below are written in.
    pub rules: PathRules,
    /// The home folder.
    pub home: String,
    /// The system's temp folder: what is inside it is the user's to use.
    pub temp: String,
    /// Where LUCID clones projects: what is inside it is the user's to use.
    pub clones: String,
    /// The folders LUCID or the system owns.
    pub protect: Vec<String>,
}

fn join(rules: PathRules, a: &str, b: &str) -> String {
    match rules {
        PathRules::Posix => posix_join(&[a, b]),
        PathRules::Windows => w::join(&[a, b]),
    }
}

impl Places {
    /// The places of a machine with these variables, home and temp folder. `None` when what must be
    /// protected cannot be told: no full path for the home folder, a protected folder's variable that
    /// is not Unicode, or (Windows) no `SystemRoot`.
    pub fn new(
        rules: PathRules,
        var: impl Fn(&str) -> Option<OsString>,
        home: Option<PathBuf>,
        temp: PathBuf,
    ) -> Option<Places> {
        let home = home?.into_os_string().into_string().ok()?;
        if !is_absolute(&home, rules) {
            return None;
        }
        let mut protect = vec![home.clone()];
        protect
            .extend([".omp", ".lucid", "AppData", "Library"].map(|name| join(rules, &home, name)));
        match rules {
            PathRules::Windows => {
                let mut system_root = false;
                for name in [
                    "SystemRoot",
                    "windir",
                    "ProgramFiles",
                    "ProgramFiles(x86)",
                    "ProgramW6432",
                    "ProgramData",
                    "APPDATA",
                    "LOCALAPPDATA",
                ] {
                    let Some(value) = var(name).filter(|v| !v.is_empty()) else {
                        continue;
                    };
                    system_root |= matches!(name, "SystemRoot" | "windir");
                    protect.push(value.into_string().ok()?);
                }
                if !system_root {
                    return None;
                }
            }
            PathRules::Posix => protect.extend(
                [
                    "/bin",
                    "/boot",
                    "/dev",
                    "/etc",
                    "/lib",
                    "/lib64",
                    "/opt",
                    "/proc",
                    "/root",
                    "/sbin",
                    "/sys",
                    "/usr",
                    "/var",
                    "/System",
                    "/Library",
                    "/Applications",
                    "/private",
                ]
                .map(str::to_owned),
            ),
        }
        Some(Places {
            rules,
            clones: join(rules, &home, CLONE_ROOT),
            temp: temp.into_os_string().into_string().unwrap_or_default(),
            home,
            protect,
        })
    }

    /// This host's places. The home folder is `USERPROFILE` on Windows, as for node's `homedir`.
    pub fn host() -> Option<Places> {
        let home = if cfg!(windows) {
            std::env::var_os("USERPROFILE").map(PathBuf::from)
        } else {
            std::env::home_dir()
        };
        Places::new(
            PathRules::HOST,
            |name| std::env::var_os(name),
            home,
            std::env::temp_dir(),
        )
    }
}

/// A drive or disk root (a UNC share's root included).
fn is_root(p: &str, rules: PathRules) -> bool {
    match rules {
        PathRules::Posix => p.trim_end_matches('/').is_empty(),
        PathRules::Windows => {
            let t = p.trim_end_matches(is_sep);
            let rest = t.trim_start_matches(is_sep);
            t.is_empty()
                || matches!(t.as_bytes(), [d, b':'] if d.is_ascii_alphabetic())
                || (t.len() - rest.len() == 2 && rest.split(is_sep).count() == 2)
        }
    }
}

/// Why writing or deleting at `p` is refused: a drive root, a folder that holds the home folder, the
/// home folder itself, or a protected folder or one inside it (the home folder's own children are
/// fine: `~/projects/app` is, `~/.omp/x` is not). A folder inside the temp folder is the user's (the
/// temp folder itself is not), and so is a project LUCID cloned under `clones` (that folder itself is
/// not). A temp or clone folder that is not a full path, is a root or holds the home folder exempts
/// nothing. On this host's own paths the same is asked again with links
/// resolved, and a path that cannot be resolved is refused.
pub fn unsafe_folder(p: &str, places: &Places) -> Option<String> {
    let written = refusal(p, places, Pass::Written);
    if written.is_some() || places.rules != PathRules::HOST {
        return written;
    }
    match resolved_key(p) {
        Ok(real) => refusal(&real, &places.resolved(), Pass::Resolved),
        Err(e) => Some(format!("a folder LUCID cannot check ({})", code_of(&e))),
    }
}

impl Places {
    /// The same folders with links resolved; one that cannot be resolved stays as written.
    fn resolved(&self) -> Places {
        let real = |p: &str| resolved_key(p).unwrap_or_else(|_| p.to_owned());
        Places {
            rules: self.rules,
            home: real(&self.home),
            temp: real(&self.temp),
            clones: real(&self.clones),
            protect: self.protect.iter().map(|p| real(p)).collect(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pass {
    Written,
    /// The path as written was already allowed.
    Resolved,
}

fn refusal(p: &str, places: &Places, pass: Pass) -> Option<String> {
    let Places {
        rules,
        home,
        temp,
        clones,
        protect,
    } = places;
    let rules = *rules;
    if !is_absolute(home, rules) || !is_absolute(p, rules) {
        return Some("a folder LUCID cannot check".to_owned());
    }
    let p = resolve("", p, rules);
    if is_root(&p, rules) {
        return Some("a drive or disk root".to_owned());
    }
    let key = |x: &str| same_path_key(x, rules);
    let exempts = |x: &str| is_absolute(x, rules) && !is_root(x, rules) && !within(home, x, rules);
    if key(&p) == key(temp) {
        return Some("the system's temp folder itself".to_owned());
    }
    // The home folder's own protected folders stay protected when the temp folder is inside one,
    // except Windows' standard temp folder under AppData\Local\Temp. A temp folder that is the top
    // of a protected folder opens nothing.
    let home_own = |x: &str| within(x, home, rules) && key(x) != key(home);
    let standard_temp = join(
        rules,
        &join(rules, &join(rules, home, "AppData"), "Local"),
        "Temp",
    );
    let in_home_protected = protect.iter().any(|x| {
        home_own(x)
            && within(&p, x, rules)
            && !(within(temp, &standard_temp, rules) && within(&standard_temp, x, rules))
    });
    let temp_is_protected = protect.iter().any(|x| key(x) == key(temp));
    if exempts(temp) && !in_home_protected && !temp_is_protected && within(&p, temp, rules) {
        return None;
    }
    if within(home, &p, rules) && key(home) != key(&p) {
        return Some("a folder that holds your home folder".to_owned());
    }
    if exempts(clones) && within(&p, clones, rules) && key(&p) != key(clones) {
        return None;
    }
    for x in protect {
        if key(x) == key(home) {
            if key(&p) == key(home) {
                return Some("your home folder itself".to_owned());
            }
        } else if within(&p, x, rules) {
            // On macOS /tmp is /private/tmp: a folder written under /tmp that leads there is the
            // user's. Written as /private/tmp it is protected.
            if pass == Pass::Resolved
                && rules == PathRules::Posix
                && key(x) == key("/private")
                && within(&p, "/private/tmp", rules)
                && key(&p) != key("/private/tmp")
            {
                continue;
            }
            // A home folder that resolves into a system folder (/home to /var/home) keeps its own
            // children usable.
            let home_child =
                pass == Pass::Resolved && within(home, x, rules) && within(&p, home, rules);
            if !home_child {
                return Some(format!("a folder LUCID or the system owns ({x})"));
            }
        }
    }
    None
}

// ── looking at the disk ─────────────────────────────────────────────────────────────────────────────

/// What is at a path, links followed. A link to nothing is `Other`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum There {
    Nothing,
    Folder,
    Other,
}

/// An error is "cannot tell", never "nothing there".
fn look(p: impl AsRef<Path>) -> io::Result<There> {
    let p = p.as_ref();
    let folder_or_other = |dir: bool| if dir { There::Folder } else { There::Other };
    match fs::symlink_metadata(p) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(There::Nothing),
        Err(e) => Err(e),
        Ok(m) if m.is_symlink() => match fs::metadata(p) {
            Ok(m) => Ok(folder_or_other(m.is_dir())),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(There::Other),
            Err(e) => Err(e),
        },
        Ok(m) => Ok(folder_or_other(m.is_dir())),
    }
}

fn is_empty_dir(p: impl AsRef<Path>) -> io::Result<bool> {
    match fs::read_dir(p)?.next() {
        None => Ok(true),
        Some(entry) => entry.map(|_| false),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum GitKind {
    /// `.git` is a folder.
    Repo,
    /// `.git` is a file: a linked worktree of another repository.
    Worktree,
    /// `.git` is a link or something else: what it shares cannot be told.
    Other,
}

fn git_kind(root: &str) -> io::Result<Option<GitKind>> {
    match fs::symlink_metadata(Path::new(root).join(".git")) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
        Ok(m) if m.is_dir() => Ok(Some(GitKind::Repo)),
        Ok(m) if m.is_file() => Ok(Some(GitKind::Worktree)),
        Ok(_) => Ok(Some(GitKind::Other)),
    }
}

// ── the request and its checks ──────────────────────────────────────────────────────────────────────

/// How a folder change treats the files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[expect(clippy::exhaustive_enums, reason = "the three TS modes")]
pub enum FolderMode {
    /// Use the other folder; nothing on disk moves.
    Point,
    /// Copy everything; the old folder stays.
    Copy,
    /// Move everything.
    Move,
}

impl FolderMode {
    /// The wire name.
    pub fn as_str(self) -> &'static str {
        match self {
            FolderMode::Point => "point",
            FolderMode::Copy => "copy",
            FolderMode::Move => "move",
        }
    }
}

impl FromStr for FolderMode {
    type Err = FolderError;

    fn from_str(s: &str) -> Result<Self, FolderError> {
        match s {
            "point" => Ok(FolderMode::Point),
            "copy" => Ok(FolderMode::Copy),
            "move" => Ok(FolderMode::Move),
            _ => Err(FolderError(MODE_MSG.to_owned())),
        }
    }
}

/// What the user asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct FolderChangeRequest {
    /// The folder the Agent uses now.
    pub from: String,
    /// The folder it should use.
    pub to: String,
    /// What happens to the files.
    pub mode: FolderMode,
    /// Whether the paths in the Agent's instruction files are repointed.
    pub rewrite: bool,
}

/// Why this change cannot run, or `None`. Reads the disk, changes nothing. `places` `None` (the
/// machine's own folders are unknown) refuses every change.
pub fn check_folder_change(req: &FolderChangeRequest, places: Option<&Places>) -> Option<String> {
    let (from, to) = (js_trim(&req.from), js_trim(&req.to));
    if from.is_empty() || to.is_empty() {
        return Some("Choose the new folder first.".to_owned());
    }
    let host = PathRules::HOST;
    if !is_absolute(from, host) || !is_absolute(to, host) {
        return Some(r"Use a full folder path (for example C:\Users\you\projects\app).".to_owned());
    }
    let (f, t) = (resolve("", from, host), resolve("", to, host));
    if same_path_key(&f, host) == same_path_key(&t, host) {
        return Some("That is already this Agent's folder.".to_owned());
    }
    let Some(places) = places else {
        return Some(UNKNOWN_PLACES_MSG.to_owned());
    };
    check_folders(req, &f, &t, places).unwrap_or_else(|e| Some(unknown(&e)))
}

/// The checks that read the disk. An error is a question that could not be answered.
fn check_folders(
    req: &FolderChangeRequest,
    f: &str,
    t: &str,
    places: &Places,
) -> io::Result<Option<String>> {
    let (host, mode) = (PathRules::HOST, req.mode);
    let real_t = resolved_key(t)?;
    let to_bad = unsafe_folder(t, places);
    let refuse = |why: &str| Ok(Some(why.to_owned()));
    if mode == FolderMode::Point {
        if look(t)? != There::Folder {
            return refuse(
                "That folder does not exist. Point at a folder that is there, or choose Copy or Move to make it.",
            );
        }
        return Ok(to_bad.filter(|_| req.rewrite).map(|bad| {
            format!("LUCID will not edit files in {bad}. Turn off updating the paths, or choose a folder of your own.")
        }));
    }
    if look(f)? != There::Folder {
        return refuse(
            "The Agent's current folder is not there any more, so there is nothing to copy. Choose Point at to use the new folder.",
        );
    }
    if let Some(bad) = to_bad {
        return Ok(Some(format!(
            "LUCID will not write into {bad}. Choose a folder of your own."
        )));
    }
    if mode == FolderMode::Move
        && let Some(bad) = unsafe_folder(f, places)
    {
        return Ok(Some(format!(
            "LUCID will not remove {bad}. Choose Copy instead."
        )));
    }
    if mode == FolderMode::Move && fs::symlink_metadata(f)?.is_symlink() {
        return Ok(Some(format!(
            "This folder is a link to another folder, so a move would move only the link. Choose Copy or Point at, or move the folder it leads to ({}).",
            real_path(f)?
        )));
    }
    let real_f = resolved_key(f)?;
    if same_path_key(&real_f, host) == same_path_key(&real_t, host) {
        return refuse("That is already this Agent's folder.");
    }
    if within(t, f, host) || within(&real_t, &real_f, host) {
        return refuse("The new folder cannot be inside the folder it is copied from.");
    }
    if within(f, t, host) || within(&real_f, &real_t, host) {
        return refuse("The new folder cannot contain the folder it is copied from.");
    }
    match look(t)? {
        There::Nothing => {}
        There::Folder if is_link(t) => return Ok(Some(link_in_the_way(t))),
        There::Folder if is_empty_dir(t)? => {}
        There::Folder | There::Other => return Ok(Some(has_files())),
    }
    if mode == FolderMode::Copy && matches!(git_kind(f)?, Some(GitKind::Worktree | GitKind::Other))
    {
        return refuse(LINKED_WORKTREE_COPY);
    }
    if mode == FolderMode::Move
        && git_kind(f)? == Some(GitKind::Worktree)
        && worktree_links::is_submodule(f)?
    {
        return refuse(SUBMODULE_MOVE);
    }
    Ok(None)
}

// ── repointing the Agent's own files ────────────────────────────────────────────────────────────────

/// Instruction files, wherever they sit in the folder.
fn is_context_file(name: &str) -> bool {
    matches!(
        name,
        "agents.md"
            | "claude.md"
            | "gemini.md"
            | "skill.md"
            | "skills.md"
            | "handoff.md"
            | ".cursorrules"
            | "copilot-instructions.md"
            | ".mcp.json"
    )
}

/// Agent settings folders at the top of the folder: their text files are the Agent's to repoint.
fn is_agent_dir(name: &str) -> bool {
    matches!(
        name,
        ".agents" | ".claude" | ".omp" | ".lucid" | ".codex" | ".gemini" | ".cursor" | "skills"
    )
}

fn is_text_extension(ext: &str) -> bool {
    matches!(
        ext,
        "" | ".md"
            | ".markdown"
            | ".txt"
            | ".json"
            | ".jsonc"
            | ".yaml"
            | ".yml"
            | ".toml"
            | ".ini"
            | ".sh"
            | ".ps1"
            | ".cmd"
            | ".bat"
            | ".py"
            | ".js"
            | ".mjs"
            | ".cjs"
            | ".ts"
    )
}

/// Where the walk is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Area {
    Project,
    /// Inside an agent settings folder.
    AgentSettings,
}

/// Never walked: dependencies, build output, git internals, LUCID's worktree folders. Build-output
/// names are skipped only outside the agent settings folders: a skill may well be called "build".
fn is_skipped_dir(name: &str, area: Area) -> bool {
    matches!(name, "node_modules" | ".git")
        || name.ends_with(".lucid-worktrees")
        || (area == Area::Project
            && matches!(
                name,
                "dist"
                    | "build"
                    | "out"
                    | "target"
                    | "vendor"
                    | ".venv"
                    | "venv"
                    | "__pycache__"
                    | ".next"
                    | ".turbo"
                    | ".cache"
            ))
}

/// Is `rel` (forward slashes, relative to the Agent's folder) one of its own instruction files?
pub fn is_agent_file(rel: &str) -> bool {
    let (top, name) = match rel.rsplit_once('/') {
        Some((dirs, name)) => (dirs.split('/').next(), name),
        None => (None, rel),
    };
    let name = name.to_lowercase();
    if is_context_file(&name) {
        return true;
    }
    if !top.is_some_and(|d| is_agent_dir(&d.to_lowercase())) {
        return false;
    }
    let ext = name
        .rfind('.')
        .filter(|&dot| dot > 0)
        .map_or("", |dot| name.split_at(dot).1);
    is_text_extension(ext)
}

/// One way an instruction file may write the old folder, and the new folder written the same way.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct Spelling {
    /// The text to find.
    pub find: String,
    /// What replaces it.
    pub put: String,
}

/// Every spelling of `from` an instruction file may hold, longest first. A UNC folder keeps its
/// leading double separator in every spelling.
pub fn path_spellings(from: &str, to: &str, home: &str, rules: PathRules) -> Vec<Spelling> {
    let mut pairs: Vec<Spelling> = Vec::new();
    let mut add = |find: String, put: String| {
        if !find.is_empty() && !pairs.iter().any(|x| x.find == find) {
            pairs.push(Spelling { find, put });
        }
    };
    let (f, t) = (fold(from), fold(to));
    if rules == PathRules::Windows || from.contains('\\') {
        let (bf, bt) = (f.replace('/', "\\"), t.replace('/', "\\"));
        add(bf.replace('\\', "\\\\"), bt.replace('\\', "\\\\"));
        add(bf, bt);
    }
    add(f.clone(), t.clone());
    if f.contains(' ') {
        add(f.replace(' ', "%20"), t.replace(' ', "%20"));
    }
    // The home folder as named and as its real path: a folder under a linked home keeps its `~`
    // spelling.
    let real_home = real_path(home).unwrap_or_else(|_| home.to_owned());
    for h in [fold(home), fold(&real_home)] {
        if !h.is_empty()
            && within(&f, &h, rules)
            && same_path_key(&f, rules) != same_path_key(&h, rules)
            && within(&t, &h, rules)
        {
            let skip = h.encode_utf16().count() + 1;
            add(
                format!("~/{}", slice_utf16_from(&f, skip)),
                format!("~/{}", slice_utf16_from(&t, skip)),
            );
        }
    }
    pairs.sort_by_key(|x| std::cmp::Reverse(x.find.encode_utf16().count()));
    pairs
}

/// A letter or digit in any script, or `_`: what continues a path segment.
fn is_word(c: char) -> bool {
    static WORD: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[\p{L}\p{N}_]$").expect("static pattern compiles"));
    WORD.is_match(c.encode_utf8(&mut [0; 4]))
}

/// Compiled spellings.
struct Repointer<'a> {
    patterns: Vec<(Regex, &'a Spelling)>,
    rules: PathRules,
}

impl<'a> Repointer<'a> {
    fn new(spellings: &'a [Spelling], rules: PathRules) -> Self {
        let patterns = spellings
            .iter()
            .map(|s| {
                let re = RegexBuilder::new(&regex::escape(&s.find))
                    .case_insensitive(rules == PathRules::Windows)
                    .build()
                    .expect("an escaped path compiles");
                (re, s)
            })
            .collect();
        Repointer { patterns, rules }
    }

    /// Whether a match at `start..end` is a whole path: it ends the segment, and one that starts with
    /// a separator also starts the path.
    fn fits(&self, text: &str, start: usize, end: usize) -> bool {
        let (before, rest) = (text.split_at(start).0, text.split_at(end).1);
        let prev = before.chars().next_back();
        if text.split_at(start).1.starts_with(is_sep) {
            if prev.is_some_and(|c| is_word(c) || ".~}$%\\".contains(c)) {
                return false;
            }
            // The third slash of `file:///` is the one `/` that may come before.
            if let Some(head) = before.strip_suffix('/') {
                let file = head
                    .len()
                    .checked_sub(6)
                    .and_then(|at| head.get(at..))
                    .is_some_and(|tail| match self.rules {
                        PathRules::Windows => tail.eq_ignore_ascii_case("file:/"),
                        PathRules::Posix => tail == "file:/",
                    });
                if !file {
                    return false;
                }
            }
        } else if prev.is_some_and(is_word) {
            return false;
        }
        let mut after = rest.chars();
        match after.next() {
            Some('.') => !after.next().is_some_and(is_word),
            Some(c) => c != '-' && !is_word(c),
            None => true,
        }
    }

    fn apply(&self, text: &str) -> String {
        let mut out = text.to_owned();
        for (re, spelling) in &self.patterns {
            let mut next = String::new();
            let (mut copied, mut at) = (0, 0);
            while let Some(m) = re.find_at(&out, at) {
                if self.fits(&out, m.start(), m.end()) {
                    next.push_str(&out[copied..m.start()]);
                    next.push_str(&spelling.put);
                    (copied, at) = (m.end(), m.end());
                } else {
                    let first = out[m.start()..].chars().next();
                    at = m.start() + first.map_or(1, char::len_utf8);
                }
            }
            if copied > 0 {
                next.push_str(&out[copied..]);
                out = next;
            }
        }
        out
    }
}

/// Replaces every spelling of the old folder in `text`. A match must end the path segment: `C:/a/app`
/// is not rewritten inside `C:/a/app2` or `C:/a/app.old`, but is inside `C:/a/app/skills` and before a
/// sentence's period. A spelling that starts with a separator must also start the path (`./app`,
/// `~/app` and `${HOME}/app` stay), except after `file://`.
pub fn repoint_text(text: &str, spellings: &[Spelling], rules: PathRules) -> String {
    Repointer::new(spellings, rules).apply(text)
}

/// The names of `dir`'s entries with their kinds, in byte order, as node's `readdir` gives them.
fn entries(dir: &Path) -> io::Result<Vec<fs::DirEntry>> {
    let mut all = fs::read_dir(dir)?.collect::<io::Result<Vec<_>>>()?;
    all.sort_by_key(fs::DirEntry::file_name);
    Ok(all)
}

fn walk_agent(dir: &Path, rel: &str, depth: usize, area: Area, out: &mut Vec<String>) {
    if depth > MAX_DEPTH || out.len() >= MAX_FILES {
        return;
    }
    let Ok(all) = entries(dir) else { return };
    for entry in all {
        let (Ok(kind), Ok(name)) = (entry.file_type(), entry.file_name().into_string()) else {
            continue;
        };
        let r = if rel.is_empty() {
            name.clone()
        } else {
            format!("{rel}/{name}")
        };
        let low = name.to_lowercase();
        if kind.is_dir() {
            let inner = if depth == 0 && is_agent_dir(&low) {
                Area::AgentSettings
            } else {
                area
            };
            if !is_skipped_dir(&low, inner) {
                walk_agent(&entry.path(), &r, depth + 1, inner, out);
            }
        } else if kind.is_file()
            && is_agent_file(&r)
            && entry.metadata().is_ok_and(|m| m.len() <= MAX_FILE_BYTES)
        {
            out.push(r);
        }
    }
}

/// The Agent's instruction files under `root` (relative, forward slashes). Links are not followed.
pub fn agent_files(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    walk_agent(root, "", 0, Area::Project, &mut out);
    out.sort_by(|a, b| js_cmp(a, b));
    out
}

/// What [`rewrite_agent_files`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct Rewritten {
    /// Files repointed.
    pub changed: Vec<String>,
    /// Files that name the old folder but could not be written.
    pub failed: Vec<String>,
}

fn at(root: &Path, rel: &str) -> PathBuf {
    let mut p = root.to_path_buf();
    p.extend(rel.split('/'));
    p
}

fn create_private(p: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(p)
}

/// Replaces the file at `path` with `bytes` (temp file and rename), on disk before it lands. The mode
/// is `permissions` (unix). The temp file's name holds `mark`, the change's id: one that a stop left is
/// replaced when recovery writes the same file.
pub(crate) fn replace_file(
    path: &Path,
    permissions: fs::Permissions,
    bytes: &[u8],
    mark: &str,
) -> io::Result<()> {
    let mut name = path.as_os_str().to_owned();
    name.push(format!(".lucid-repoint-{mark}"));
    let tmp = PathBuf::from(name);
    // Not there, or `create_private` says so.
    let _ = fs::remove_file(&tmp);
    let mut out = create_private(&tmp)?;
    let filled = out
        .write_all(bytes)
        .and_then(|()| {
            if cfg!(windows) {
                Ok(())
            } else {
                out.set_permissions(permissions)
            }
        })
        .and_then(|()| out.sync_all())
        .and_then(|()| fs::rename(&tmp, path));
    if filled.is_err() {
        // Only the file made here: a failed removal leaves a temp file behind.
        let _ = fs::remove_file(&tmp);
    }
    filled
}

/// Repoints the old folder's paths in the Agent's files under `root`. Best effort per file. A file
/// that is not UTF-8 text is left alone; a BOM, the line endings and the file's mode are kept. `mark` is
/// the change's id.
pub fn rewrite_agent_files(
    root: &Path,
    from: &str,
    to: &str,
    home: &str,
    rules: PathRules,
    mark: &str,
) -> Rewritten {
    let spellings = path_spellings(from, to, home, rules);
    let repointer = Repointer::new(&spellings, rules);
    let mut done = Rewritten::default();
    for rel in agent_files(root) {
        let abs = at(root, &rel);
        // One handle for the mode and the bytes, so both describe the same file.
        let Ok(file) = open_itself(&abs) else {
            continue;
        };
        let Ok(permissions) = file.metadata().map(|m| m.permissions()) else {
            continue;
        };
        let Ok(bytes) = read_open(file, MAX_FILE_BYTES) else {
            continue;
        };
        if bytes.iter().take(8192).any(|&b| b == 0) {
            continue;
        }
        let Ok(text) = String::from_utf8(bytes) else {
            continue;
        };
        let next = repointer.apply(&text);
        if next == text {
            continue;
        }
        match replace_file(&abs, permissions, next.as_bytes(), mark) {
            Ok(()) => done.changed.push(rel),
            Err(_) => done.failed.push(rel),
        }
    }
    done
}

// ── copy and move ───────────────────────────────────────────────────────────────────────────────────

/// What a tree entry is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the three TS kinds")]
pub enum EntryKind {
    /// A folder.
    Dir,
    /// A regular file.
    File,
    /// A symbolic link, listed and never followed.
    Link,
}

impl fmt::Display for EntryKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            EntryKind::Dir => "dir",
            EntryKind::File => "file",
            EntryKind::Link => "link",
        })
    }
}

/// One entry under a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct TreeEntry {
    /// Relative path, forward slashes.
    pub rel: String,
    /// Its kind.
    pub kind: EntryKind,
    /// Size of a file; 0 otherwise.
    pub size: u64,
    /// Last access.
    pub accessed: SystemTime,
    /// Last change.
    pub modified: SystemTime,
    /// Which file it is (unix; zeros elsewhere).
    pub node: Node,
}

/// Which file an entry is, and when its metadata last changed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct Node {
    /// The volume.
    pub dev: u64,
    /// The file on it.
    pub ino: u64,
    /// Seconds and nanoseconds of the last change.
    pub changed: (i64, i64),
}

impl Node {
    fn of(meta: &fs::Metadata) -> Node {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            Node {
                dev: meta.dev(),
                ino: meta.ino(),
                changed: (meta.ctime(), meta.ctime_nsec()),
            }
        }
        #[cfg(not(unix))]
        {
            let _ = meta;
            Node::default()
        }
    }
}

/// The first mount point strictly below `dir` in the text of `/proc/self/mountinfo` (a bind mount
/// of the same file system has no other device number).
pub fn mount_below(dir: &str, table: &str) -> Option<String> {
    let rules = PathRules::HOST;
    table.lines().find_map(|line| {
        let raw = line.split(' ').nth(4)?;
        let mut parts = raw.split('\\');
        let mut point = parts.next().unwrap_or_default().as_bytes().to_vec();
        for part in parts {
            let code = part.get(..3).and_then(|o| u8::from_str_radix(o, 8).ok());
            if let Some(byte) = code {
                point.push(byte);
                point.extend_from_slice(part.get(3..).unwrap_or_default().as_bytes());
            } else {
                point.push(b'\\');
                point.extend_from_slice(part.as_bytes());
            }
        }
        let point = String::from_utf8(point).ok()?;
        (within(&point, dir, rules) && same_path_key(&point, rules) != same_path_key(dir, rules))
            .then_some(point)
    })
}

fn walk_into(
    dir: &Path,
    rel: &str,
    stopped: &dyn Fn() -> bool,
    out: &mut Vec<TreeEntry>,
) -> Result<(), Fail> {
    for entry in entries(dir)? {
        if stopped() {
            return Err(Fail::Said(STOPPED_MSG.to_owned()));
        }
        let name = entry.file_name().into_string().map_err(|name| {
            Fail::Said(format!(
                "LUCID cannot copy {}: its name is not text it can read. Nothing changed.",
                name.display()
            ))
        })?;
        let r = if rel.is_empty() {
            name
        } else {
            format!("{rel}/{name}")
        };
        // Does not follow a link.
        let meta = entry.metadata()?;
        let kind = if meta.is_symlink() {
            EntryKind::Link
        } else if meta.is_dir() {
            EntryKind::Dir
        } else if meta.is_file() {
            EntryKind::File
        } else {
            return Err(Fail::Said(format!(
                "LUCID cannot copy {r}: it is a device, socket or pipe, not a file or folder. Nothing changed."
            )));
        };
        out.push(TreeEntry {
            rel: r.clone(),
            kind,
            size: if kind == EntryKind::File {
                meta.len()
            } else {
                0
            },
            accessed: meta.accessed().unwrap_or(UNIX_EPOCH),
            modified: meta.modified().unwrap_or(UNIX_EPOCH),
            node: Node::of(&meta),
        });
        if kind == EntryKind::Dir {
            walk_into(&entry.path(), &r, stopped, out)?;
        }
    }
    Ok(())
}

/// Every entry under `root`, each folder before what it holds.
fn walk_tree(root: impl AsRef<Path>, stopped: &dyn Fn() -> bool) -> Result<Vec<TreeEntry>, Fail> {
    let mut out = Vec::new();
    walk_into(root.as_ref(), "", stopped, &mut out)?;
    Ok(out)
}

/// Why the copy `b` does not match the original `a` (a missing entry, another kind, another size, an
/// extra entry), or `None` when every path matches.
pub fn tree_diff(a: &[TreeEntry], b: &[TreeEntry]) -> Option<String> {
    let got: HashMap<&str, &TreeEntry> = b.iter().map(|e| (e.rel.as_str(), e)).collect();
    for e in a {
        let Some(g) = got.get(e.rel.as_str()) else {
            return Some(format!("{} is missing", e.rel));
        };
        if g.kind != e.kind {
            return Some(format!("{} is a {}, not a {}", e.rel, g.kind, e.kind));
        }
        if g.size != e.size {
            return Some(format!("{} has {} of {} bytes", e.rel, g.size, e.size));
        }
    }
    (b.len() != a.len()).then(|| {
        format!(
            "the copy has {} entries the original does not",
            b.len().saturating_sub(a.len())
        )
    })
}

/// How far apart the times of a file and its copy may be when only the two can be compared: a drive
/// may store them in steps of two seconds.
const COARSE_TIME: Duration = Duration::from_secs(2);

/// Whether `now`, the entries at `folder`, are `expected`: the same entries, no file changed by more
/// than `slack`, every link still leading where the one in `links` does.
fn is_same_tree(
    expected: &[TreeEntry],
    now: &[TreeEntry],
    folder: &Path,
    links: &Path,
    slack: Duration,
) -> bool {
    let times: HashMap<&str, SystemTime> =
        now.iter().map(|e| (e.rel.as_str(), e.modified)).collect();
    let near = |a: SystemTime, b: SystemTime| {
        a.duration_since(b).unwrap_or_else(|e| e.duration()) <= slack
    };
    tree_diff(expected, now).is_none()
        && expected.iter().all(|e| match e.kind {
            EntryKind::Dir => true,
            EntryKind::File => times
                .get(e.rel.as_str())
                .is_some_and(|&at| near(at, e.modified)),
            EntryKind::Link => matches!(
                (fs::read_link(at(folder, &e.rel)), fs::read_link(at(links, &e.rel))),
                (Ok(a), Ok(b)) if a == b
            ),
        })
}

/// Whether `folder` still holds exactly what was listed there, with the links of `links`. A file is
/// the same file, not changed since (its size and time can be put back; when its metadata last changed
/// cannot).
fn unchanged_since(listed: &[TreeEntry], folder: &Path, links: &Path) -> bool {
    walk_tree(folder, &|| false).is_ok_and(|now| {
        let files: HashMap<&str, Node> = now.iter().map(|e| (e.rel.as_str(), e.node)).collect();
        is_same_tree(listed, &now, folder, links, Duration::ZERO)
            && listed
                .iter()
                .filter(|e| e.kind == EntryKind::File)
                .all(|e| files.get(e.rel.as_str()) == Some(&e.node))
    })
}

/// Whether every entry of `copy` is still what was copied from `from`, where `listed` was: a file is as
/// it was copied, or the first part of the original when the copy stopped in it. An entry that cannot be
/// read is not.
fn holds_only_copies(copy: &Path, from: &Path, listed: &[TreeEntry]) -> bool {
    let originals: HashMap<&str, &TreeEntry> = listed.iter().map(|e| (e.rel.as_str(), e)).collect();
    let near = |a: SystemTime, b: SystemTime| {
        a.duration_since(b).unwrap_or_else(|e| e.duration()) <= COARSE_TIME
    };
    let is_copy = |e: &TreeEntry, o: &TreeEntry| {
        let (here, there) = (at(copy, &e.rel), at(from, &e.rel));
        match e.kind {
            _ if o.kind != e.kind => false,
            EntryKind::Dir => true,
            EntryKind::File => {
                (o.size == e.size && near(o.modified, e.modified))
                    || is_start_of(&here, &there).unwrap_or(false)
            }
            EntryKind::Link => matches!(
                (fs::read_link(here), fs::read_link(there)),
                (Ok(a), Ok(b)) if a == b
            ),
        }
    };
    walk_tree(copy, &|| false).is_ok_and(|now| {
        now.iter()
            .all(|e| originals.get(e.rel.as_str()).is_some_and(|o| is_copy(e, o)))
    })
}

/// Whether the file at `whole` begins with everything in the file at `part`.
fn is_start_of(part: &Path, whole: &Path) -> io::Result<bool> {
    let (mut part, mut whole) = (open_itself(part)?, open_itself(whole)?);
    let (mut a, mut b) = (vec![0; 64 * 1024], vec![0; 64 * 1024]);
    loop {
        let n = part.read(&mut a)?;
        if n == 0 {
            return Ok(true);
        }
        let (a, b) = (a.split_at(n).0, b.split_at_mut(n).0);
        whole.read_exact(b)?;
        if a != b {
            return Ok(false);
        }
    }
}

/// What the new folder lacks of the entries copied into it, or `None` when all are there: the same
/// kinds, and the same sizes but for the files LUCID has `rewritten` since. What was added is fine.
fn damage(to: &Path, copied: &[TreeEntry], rewritten: &dyn Fn(&str) -> bool) -> Option<String> {
    let Ok(mut now) = walk_tree(to, &|| false) else {
        return Some("it cannot be read".to_owned());
    };
    let sizes: HashMap<&str, u64> = copied.iter().map(|e| (e.rel.as_str(), e.size)).collect();
    now.retain_mut(|e| {
        let size = sizes.get(e.rel.as_str());
        if let Some(&size) = size
            && e.kind == EntryKind::File
            && rewritten(&e.rel)
        {
            e.size = size;
        }
        size.is_some()
    });
    tree_diff(copied, &now)
}

/// Whether `rel` is a repository's folder of worktree records, or in one.
fn in_worktree_records(rel: &str) -> bool {
    format!("/{rel}/").contains("/.git/worktrees/")
}

/// Whether the copy that landed at `to` is still what `from` holds. Worktree records do not count for a
/// copy: it leaves the original's out, and the new folder may have its own by now.
fn still_matches(from: &str, to: &str, mode: FolderMode) -> bool {
    let list = |folder: &str| {
        let mut all = walk_tree(folder, &|| false).ok()?;
        if mode == FolderMode::Copy {
            all.retain(|e| !in_worktree_records(&e.rel));
        }
        Some(all)
    };
    let (Some(old), Some(new)) = (list(from), list(to)) else {
        return false;
    };
    is_same_tree(&new, &old, Path::new(from), Path::new(to), COARSE_TIME)
}

/// The folders in `from` whose `.git` a copy would share with the original.
fn shared_git(from: &str, all: &[TreeEntry]) -> io::Result<Vec<String>> {
    let mut shared = Vec::new();
    for e in all.iter().filter(|e| e.kind != EntryKind::Dir) {
        if let Some(folder) = e.rel.strip_suffix("/.git")
            && worktree_links::is_shared_by_a_copy(from, &e.rel)?
        {
            shared.push(folder.to_owned());
        }
    }
    Ok(shared)
}

/// The settings files of repositories in `from` that would send git in a copy to a folder outside the
/// copy.
fn work_folders_elsewhere(from: &str, all: &[TreeEntry]) -> io::Result<Vec<String>> {
    let names: HashSet<&str> = all.iter().map(|e| e.rel.as_str()).collect();
    let mut elsewhere = Vec::new();
    for e in all.iter().filter(|e| e.kind != EntryKind::Dir) {
        // With its slash; empty at the top.
        let (dir, name) = e
            .rel
            .split_at(e.rel.rfind('/').map_or(0, |slash| slash + 1));
        if matches!(name, "config" | "config.worktree")
            && ["HEAD", "objects"]
                .iter()
                .all(|part| names.contains(format!("{dir}{part}").as_str()))
            && worktree_links::works_elsewhere(from, &e.rel)?
        {
            elsewhere.push(e.rel.clone());
        }
    }
    Ok(elsewhere)
}

/// Takes the original's worktree records out of the copy at `copy`: they name the original's
/// worktrees. Whether there were any.
fn drop_worktree_records(copy: &Path, all: &[TreeEntry]) -> io::Result<bool> {
    let is_records = |rel: &str| format!("/{rel}").ends_with("/.git/worktrees");
    for e in all.iter().filter(|e| e.kind != EntryKind::File) {
        if is_records(&e.rel) {
            remove_tree(at(copy, &e.rel))?;
        }
    }
    Ok(all.iter().any(|e| {
        e.kind == EntryKind::Dir
            && e.rel
                .rsplit_once('/')
                .is_some_and(|(folder, _)| is_records(folder))
    }))
}

/// The file in the stage folder that says which change made it.
const STAGE_MARKER: &str = ".lucid-folder-change";
/// The copy in the stage folder.
const STAGE_COPY: &str = "folder";

/// The folder a copy is built in, beside the new folder (same volume, so it lands with one rename). It
/// holds LUCID's marker and the copy.
pub fn stage_for(to: &str) -> String {
    format!("{to}.lucid-copying")
}

fn staged(stage: &str) -> PathBuf {
    Path::new(stage).join(STAGE_COPY)
}

/// What the old folder of a move by copy is called while it is checked again and deleted.
fn aside_for(from: &str, id: &str) -> String {
    format!("{from}.lucid-moved-{id}")
}

/// A change's id: 16 random hex digits.
fn new_id() -> String {
    format!("{:016x}", RandomState::new().build_hasher().finish())
}

pub(crate) fn is_id(id: &str) -> bool {
    id.len() == 16 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Makes the stage folder, for its owner only until the copy has landed, and marks it. `made` is set
/// once the folder is there. Not `create_dir_all`: a folder that appeared meanwhile is not ours to
/// fill or remove.
fn make_stage(stage: &str, id: &str, made: &mut bool) -> Result<(), Fail> {
    private_dir(Path::new(stage)).map_err(|e| match e.kind() {
        io::ErrorKind::AlreadyExists => in_the_way(stage),
        _ => Fail::Io(e),
    })?;
    *made = true;
    let mut marker = create_private(&Path::new(stage).join(STAGE_MARKER))?;
    marker.write_all(id.as_bytes())?;
    marker.sync_all()?;
    private_dir(&staged(stage))?;
    Ok(())
}

fn private_dir(p: &Path) -> io::Result<()> {
    let mut options = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut options, 0o700);
    #[cfg(not(unix))]
    let _ = &mut options;
    options.create(p)
}

/// Whether the folder at `stage` carries the marker of change `id`. An error is "cannot tell".
fn is_ours(stage: &str, id: Option<&str>) -> io::Result<bool> {
    let Some(id) = id else { return Ok(false) };
    let marker = Path::new(stage).join(STAGE_MARKER);
    let is = |p: &Path, kind: fn(&fs::Metadata) -> bool| match fs::symlink_metadata(p) {
        Ok(m) => Ok(kind(&m)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    };
    if !is(Path::new(stage), fs::Metadata::is_dir)? || !is(&marker, fs::Metadata::is_file)? {
        return Ok(false);
    }
    match open_itself(&marker).and_then(|file| read_open(file, 64)) {
        Ok(bytes) => Ok(bytes == id.as_bytes()),
        Err(e) if e.kind() == io::ErrorKind::FileTooLarge => Ok(false),
        Err(e) => Err(e),
    }
}

/// Gives the owner back the right to list and empty every folder under `dir`. Links are not followed.
#[cfg(unix)]
fn unlock(dir: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let Ok(meta) = fs::symlink_metadata(dir) else {
        return;
    };
    if !meta.is_dir() {
        return;
    }
    let mode = meta.permissions().mode();
    if mode & 0o700 != 0o700 {
        // Best effort: the removal says what is left.
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(mode | 0o700));
    }
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            unlock(&entry.path());
        }
    }
}

/// Deletes a folder this change made or renamed, read-only folders in it included. A link is removed,
/// never what it points at.
fn remove_tree(p: impl AsRef<Path>) -> io::Result<()> {
    let p = p.as_ref();
    let removed = fs::remove_dir_all(p);
    #[cfg(unix)]
    if matches!(&removed, Err(e) if e.kind() == io::ErrorKind::PermissionDenied) {
        unlock(p);
        return fs::remove_dir_all(p);
    }
    removed
}

/// Deletes `old`, a folder this change has renamed: each entry only while its copy is in `to`, and
/// nothing that was not `copied`. Stops at the first that has no copy or cannot be deleted.
fn remove_originals(
    old: &Path,
    to: &Path,
    copied: &[TreeEntry],
    rewritten: &dyn Fn(&str) -> bool,
) -> Result<(), Fail> {
    // What a folder holds is listed after it.
    for e in copied.iter().rev() {
        let has_copy = fs::symlink_metadata(at(to, &e.rel)).is_ok_and(|m| match e.kind {
            EntryKind::Dir => m.is_dir(),
            EntryKind::Link => m.is_symlink(),
            EntryKind::File => m.is_file() && (m.len() == e.size || rewritten(&e.rel)),
        });
        if !has_copy {
            return Err(Fail::Said(format!("{} is missing", e.rel)));
        }
        let original = at(old, &e.rel);
        patiently(|| remove_entry(old, &original, e.kind))?;
    }
    patiently(|| remove_entry(old, old, EntryKind::Dir))?;
    Ok(())
}

/// Deletes one entry of the tree at `root`, out of a read-only folder too. A folder must be empty.
fn remove_entry(root: &Path, p: &Path, kind: EntryKind) -> io::Result<()> {
    let remove = || match kind {
        EntryKind::Dir => fs::remove_dir(p),
        // What it points at stays. Windows deletes a link to a folder as a folder.
        EntryKind::Link if cfg!(windows) => fs::remove_file(p).or_else(|_| fs::remove_dir(p)),
        EntryKind::File | EntryKind::Link => fs::remove_file(p),
    };
    let removed = remove();
    #[cfg(unix)]
    if matches!(&removed, Err(e) if e.kind() == io::ErrorKind::PermissionDenied) {
        unlock(root);
        return remove();
    }
    #[cfg(not(unix))]
    let _ = root;
    removed
}

/// Removes the copy in the stage folder of this change and the stage folder: only what still is a copy
/// of what was `listed` in `from`. Anything else keeps the copy and is an error.
fn remove_stage(stage: &str, from: &str, listed: &[TreeEntry]) -> io::Result<()> {
    let copy = staged(stage);
    if look(&copy)? != There::Nothing {
        if !holds_only_copies(&copy, Path::new(from), listed) {
            return Err(io::Error::other(
                "it holds something that is not a copy of what is in the old folder",
            ));
        }
        remove_tree(copy)?;
    }
    remove_empty_stage(stage)
}

/// Removes the stage folder of this change once there is no copy in it, the marker last: what a stop
/// leaves still says whose it is. One that holds anything else stays.
fn remove_empty_stage(stage: &str) -> io::Result<()> {
    let all = match fs::read_dir(stage) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        all => all?,
    };
    for entry in all {
        if entry?.file_name() != STAGE_MARKER {
            return Err(io::Error::other(
                "it holds something LUCID did not put there",
            ));
        }
    }
    match fs::remove_file(Path::new(stage).join(STAGE_MARKER)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => fs::remove_dir(stage),
    }
}

/// Puts the names in the new folder on disk (its files are already), and those of the folders on the
/// way up to `up_to`, the first that already existed: only then may the old folder go. Windows has no
/// such call for a folder.
fn sync_folders(to: &Path, copied: &[TreeEntry], up_to: &Path) -> io::Result<()> {
    if !cfg!(unix) {
        return Ok(());
    }
    let dirs = copied.iter().filter(|e| e.kind == EntryKind::Dir);
    let above = to.ancestors().skip(1);
    let made = above.clone().take_while(|d| *d != up_to).count();
    dirs.map(|e| at(to, &e.rel))
        .chain([to.to_path_buf()])
        .chain(above.take(made + 1).map(Path::to_path_buf))
        .try_for_each(|dir| match File::open(dir)?.sync_all() {
            // A file system that cannot do this for a folder has nothing more to offer.
            Err(e) if folder_sync_unsupported(&e) => Ok(()),
            done => done,
        })
}

fn folder_sync_unsupported(e: &io::Error) -> bool {
    #[cfg(unix)]
    if e.raw_os_error() == Some(libc::EBADF) {
        return true;
    }
    matches!(
        e.kind(),
        io::ErrorKind::InvalidInput | io::ErrorKind::Unsupported
    )
}

/// The highest folder on the way to `p` that does not exist yet. Removed again after a failure.
fn first_missing(p: &Path) -> Option<PathBuf> {
    p.ancestors()
        .take_while(|d| matches!(look(d), Ok(There::Nothing)))
        .last()
        .map(Path::to_path_buf)
}

/// Removes the now-empty folders this change made on the way to the new folder, up to `top`.
fn prune_empty(start: Option<&Path>, top: Option<&Path>) {
    let (Some(start), Some(top)) = (start, top) else {
        return;
    };
    for d in start.ancestors().take_while(|d| d.starts_with(top)) {
        if fs::remove_dir(d).is_err() {
            return;
        }
    }
}

fn set_folder_times(p: &Path, times: FileTimes) {
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_WRITE_ATTRIBUTES, FILE_FLAG_BACKUP_SEMANTICS (what opens a folder).
        options.access_mode(0x100).custom_flags(0x0200_0000);
    }
    if let Ok(folder) = options.open(p) {
        // Times are a nicety; the copy is checked by path, kind and size.
        let _ = folder.set_times(times);
    }
}

fn times_of(e: &TreeEntry) -> FileTimes {
    FileTimes::new()
        .set_accessed(e.accessed)
        .set_modified(e.modified)
}

/// One byte past the listed size is read at most, so a file that grew fails the check. For a move the
/// file is on disk when this returns: the old one will be deleted.
fn copy_file(src: &Path, dst: &Path, entry: &TreeEntry, mode: FolderMode) -> Result<(), Fail> {
    let input = open_itself(src)?;
    // The same regular file the listing saw, right before and right after.
    let listed = || -> io::Result<fs::Permissions> {
        let meta = input.metadata()?;
        if meta.len() == entry.size
            && meta.modified().unwrap_or(UNIX_EPOCH) == entry.modified
            && Node::of(&meta) == entry.node
        {
            Ok(meta.permissions())
        } else {
            Err(io::ErrorKind::InvalidData.into())
        }
    };
    let changed = |_| {
        Fail::Said(format!(
            "{} changed while it was being copied. Nothing changed: the copy was removed.",
            entry.rel
        ))
    };
    let permissions = listed().map_err(changed)?;
    let mut output = create_private(dst)?;
    io::copy(
        &mut (&input).take(entry.size.saturating_add(1)),
        &mut output,
    )?;
    listed().map_err(changed)?;
    output.set_permissions(permissions)?;
    let _ = output.set_times(times_of(entry));
    if mode == FolderMode::Move {
        output.sync_all()?;
    }
    Ok(())
}

fn copy_link(src: &Path, dst: &Path) -> io::Result<()> {
    let target = fs::read_link(src)?;
    #[cfg(unix)]
    return std::os::unix::fs::symlink(target, dst);
    #[cfg(windows)]
    return if fs::metadata(src).is_ok_and(|m| m.is_dir()) {
        std::os::windows::fs::symlink_dir(target, dst)
    } else {
        std::os::windows::fs::symlink_file(target, dst)
    };
}

/// A private folder stays private (unix; Windows folders inherit their
/// parent's access list).
fn keep_folder_mode(src: &Path, dst: &Path) -> io::Result<()> {
    if cfg!(unix) {
        fs::set_permissions(dst, fs::metadata(src)?.permissions())?;
    }
    Ok(())
}

/// Copies `all` of `from` into the existing folder `to`: folders first, then files and links, then
/// the times and modes of the folders in it (writing into a folder changes its own).
fn copy_entries(
    from: &Path,
    to: &Path,
    all: &[TreeEntry],
    mode: FolderMode,
    live: &Live,
) -> Result<(), Fail> {
    let dirs = || all.iter().filter(|e| e.kind == EntryKind::Dir);
    for e in dirs() {
        live.go_on(STOPPED_MSG)?;
        private_dir(&at(to, &e.rel))?;
    }
    for e in all.iter().filter(|e| e.kind != EntryKind::Dir) {
        live.go_on(STOPPED_MSG)?;
        let (src, dst) = (at(from, &e.rel), at(to, &e.rel));
        if e.kind == EntryKind::Link {
            copy_link(&src, &dst)?;
        } else {
            copy_file(&src, &dst, e, mode)?;
        }
        live.update(|p| {
            p.files += 1;
            p.bytes += e.size;
        });
    }
    let dirs: Vec<&TreeEntry> = dirs().collect();
    for e in dirs.into_iter().rev() {
        let dst = at(to, &e.rel);
        set_folder_times(&dst, times_of(e));
        keep_folder_mode(&at(from, &e.rel), &dst)?;
    }
    Ok(())
}

fn in_the_way(stage: &str) -> Fail {
    Fail::Said(format!(
        "A folder named {stage} is in the way. Remove it and try again. Nothing changed."
    ))
}

/// What the new folder was before the change.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    Absent,
    /// An empty folder the user made; a failed change gives it back.
    EmptyFolder,
}

/// What happened to the disk.
enum DiskChange {
    Renamed(Target),
    Copied(Landed),
}

impl DiskChange {
    fn how(&self) -> How {
        match self {
            DiskChange::Renamed(_) => How::Rename,
            DiskChange::Copied(_) => How::Copy,
        }
    }
}

/// A copy that is in place.
struct Landed {
    target: Target,
    /// What the original held when it was copied.
    original: Vec<TreeEntry>,
    /// What the copy held when it was checked, with the times its drive stored.
    copy: Vec<TreeEntry>,
    /// The copy left worktree records of the original behind.
    dropped: bool,
}

/// Makes way for a rename to `to`. Elsewhere than on Windows a rename replaces an empty folder itself.
fn clear_target(to: &str, target: Target) -> io::Result<()> {
    if cfg!(windows) && target == Target::EmptyFolder {
        fs::remove_dir(to)?; // an empty folder and no link: `may_land`
    }
    Ok(())
}

fn is_link(p: &str) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| m.is_symlink())
}

fn link_in_the_way(to: &str) -> String {
    let leads_to = real_path(to).unwrap_or_else(|_| "nowhere LUCID can find".to_owned());
    format!(
        "The new folder is a link to another folder ({leads_to}). Choose the folder it leads to, or a new one."
    )
}

/// Gives back the empty folder the user chose, if it is gone.
fn give_back(to: &str, target: Target) {
    if target == Target::EmptyFolder {
        // Fails when it is still there.
        let _ = fs::create_dir(to);
    }
}

/// Only an empty folder or nothing may be replaced, and no link.
fn may_land(to: &str) -> Result<Target, Fail> {
    match look(to).map_err(|e| Fail::Said(unknown(&e)))? {
        There::Folder if is_link(to) => Err(Fail::Said(link_in_the_way(to))),
        There::Nothing => Ok(Target::Absent),
        There::Folder => Ok(Target::EmptyFolder),
        There::Other => Err(Fail::Said(has_files())),
    }
}

/// The one-volume move. `false`: another volume, so the caller copies.
fn rename_into<H: FolderHost>(host: &H, from: &str, to: &str) -> Result<Option<Target>, Fail> {
    make_parent(to)?;
    let target = may_land(to)?;
    clear_target(to, target)?;
    let Err(e) = host.rename(Path::new(from), Path::new(to)) else {
        return Ok(Some(target));
    };
    give_back(to, target);
    if e.kind() == io::ErrorKind::CrossesDevices || err_code(&e) == Some("EXDEV") {
        return Ok(None);
    }
    let code = code_of(&e);
    Err(Fail::Said(match err_code(&e) {
        Some("EPERM" | "EBUSY" | "EACCES") if cfg!(windows) => LOCKED_MSG.to_owned(),
        Some("EPERM" | "EACCES") => format!(
            "LUCID may not move the folder ({code}): it needs the right to write in the folder, in the one around it and in the one it goes into. Nothing changed. Change the rights, or choose Copy."
        ),
        _ => format!("The folder could not be moved ({code}). Nothing changed."),
    }))
}

/// Makes the folder the new one goes into.
fn make_parent(to: &str) -> io::Result<()> {
    Path::new(to).parent().map_or(Ok(()), fs::create_dir_all)
}

/// Runs `op` again while something briefly has the folder open.
fn patiently(op: impl Fn() -> io::Result<()>) -> io::Result<()> {
    for retry in 1..=3 {
        match op() {
            Err(e)
                if matches!(err_code(&e), Some("EPERM" | "EBUSY"))
                    || e.kind() == io::ErrorKind::DirectoryNotEmpty =>
            {
                std::thread::sleep(Duration::from_millis(200) * retry);
            }
            done => return done,
        }
    }
    op()
}

/// Ties git's worktrees to the new folder of a move. With the folders of those that were left as they
/// are.
fn settle_worktrees(from: &str, to: &str, mark: &str) -> (Option<Worktrees>, Vec<String>) {
    let done = worktree_links::repair(from, to, mark);
    (
        (done.repaired > 0).then_some(Worktrees::Repaired),
        done.left,
    )
}

// ── LUCID's own state ───────────────────────────────────────────────────────────────────────────────

/// The settings a folder change moves. The host merges them into the rest.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct FolderState {
    /// Main's folder.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    /// Recent folders.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recent_workspaces: Option<Vec<String>>,
    /// Repos tracked for reports.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub report_repos: Option<Vec<String>>,
    /// Folders the setup offer was made for, with when.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace_setup_asked: Option<Map<String, Value>>,
}

/// A scheduled job, as far as a folder change is concerned.
pub trait FolderJob: Clone {
    /// The folder the job targets.
    fn cwd(&self) -> &str;
    /// Targets `cwd` and forgets the lane it named: that lane worked in the old folder, so the
    /// scheduler finds the lane by its name and new folder instead.
    fn move_to(&mut self, cwd: String);
}

/// Whether the old folder is still there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "there or not")]
pub enum Origin {
    /// Still on disk.
    Here,
    /// Gone (moved, or deleted by hand).
    Gone,
}

/// Settings and jobs after the change.
#[derive(Debug, Clone, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct Repointed<J> {
    /// The settings.
    pub settings: FolderState,
    /// The jobs.
    pub jobs: Vec<J>,
    /// Main's folder followed.
    pub main_moved: bool,
    /// How many jobs followed.
    pub jobs_moved: usize,
}

/// Settings and jobs after the Agent's folder changed. Main's folder and the folder lists follow a
/// move, or a point away from a folder that is gone (deduplicated, order kept). Jobs that target the
/// folder follow a point or a move. A copy changes nothing.
#[expect(clippy::too_many_arguments, reason = "the source function's arguments")]
pub fn repoint_state<J: FolderJob>(
    state: &FolderState,
    jobs: &[J],
    from: &str,
    to: &str,
    mode: FolderMode,
    origin: Origin,
    rules: PathRules,
    real: &dyn Fn(&str) -> Option<String>,
) -> Repointed<J> {
    repoint_names(state, jobs, &[(from, to)], mode, origin, rules, real)
}

/// Where `p` lies after the folder changed, or `None` when it was not in it. `names` are the old folder
/// and the new one in every spelling, the real paths last. A record is followed once: under the first
/// spelling that holds it as written, else by where it leads.
fn followed(
    p: &str,
    names: &[(&str, &str)],
    rules: PathRules,
    real: &dyn Fn(&str) -> Option<String>,
) -> Option<String> {
    if let Some((from, to)) = names.iter().find(|(from, _)| within(p, from, rules)) {
        return Some(rebase(p, from, to, rules));
    }
    let (from, to) = names.last()?;
    real(p)
        .filter(|r| within(r, from, rules))
        .map(|r| rebase(&r, from, to, rules))
}

/// [`repoint_state`] for a folder named by several spellings.
fn repoint_names<J: FolderJob>(
    state: &FolderState,
    jobs: &[J],
    names: &[(&str, &str)],
    mode: FolderMode,
    origin: Origin,
    rules: PathRules,
    real: &dyn Fn(&str) -> Option<String>,
) -> Repointed<J> {
    let mut out = Repointed {
        settings: state.clone(),
        jobs: jobs.to_vec(),
        main_moved: false,
        jobs_moved: 0,
    };
    if mode == FolderMode::Copy {
        return out;
    }
    let hit = |p: &str| followed(p, names, rules, real);
    let map = |p: &str| hit(p).unwrap_or_else(|| p.to_owned());
    let follow_all = |list: &mut Option<Vec<String>>| {
        if let Some(list) = list {
            let mut seen = std::collections::HashSet::new();
            *list = list
                .iter()
                .map(|p| map(p))
                .filter(|p| seen.insert(same_path_key(p, rules)))
                .collect();
        }
    };
    if mode == FolderMode::Move || origin == Origin::Gone {
        let s = &mut out.settings;
        if let Some(workspace) = s.workspace.as_mut()
            && !workspace.is_empty()
            && let Some(moved) = hit(workspace)
        {
            *workspace = moved;
            out.main_moved = true;
        }
        follow_all(&mut s.recent_workspaces);
        follow_all(&mut s.report_repos);
        if let Some(asked) = s.workspace_setup_asked.as_mut() {
            *asked = std::mem::take(asked)
                .into_iter()
                .map(|(k, v)| (map(&k), v))
                .collect();
        }
    }
    for job in &mut out.jobs {
        if let Some(cwd) = hit(job.cwd()) {
            out.jobs_moved += 1;
            job.move_to(cwd);
        }
    }
    out
}

// ── the journal ─────────────────────────────────────────────────────────────────────────────────────

/// The step a journaled change was in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[expect(clippy::exhaustive_enums, reason = "the TS phases")]
pub enum JournalPhase {
    /// A one-volume move is under way.
    Renaming,
    /// A copy is being built in the stage folder, then renamed into place.
    Copying,
    /// The disk has changed and LUCID's state is being written.
    Commit,
    /// The state is written; only the files' paths and a move's old folder are left.
    Committed,
}

impl JournalPhase {
    /// The wire name.
    pub fn as_str(self) -> &'static str {
        match self {
            JournalPhase::Renaming => "renaming",
            JournalPhase::Copying => "copying",
            JournalPhase::Commit => "commit",
            JournalPhase::Committed => "committed",
        }
    }
}

/// How the disk was changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[expect(clippy::exhaustive_enums, reason = "rename or copy")]
pub enum How {
    /// One rename.
    Rename,
    /// A checked copy.
    Copy,
}

/// The change in progress, on disk. Another engine with the same data root may read the file, so its
/// fields are fixed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct FolderJournal {
    /// The old folder, with links resolved.
    pub from: String,
    /// The new folder, with links resolved.
    pub to: String,
    /// The mode.
    pub mode: FolderMode,
    /// Whether instruction files are repointed.
    pub rewrite: bool,
    /// The step.
    pub phase: JournalPhase,
    /// How the disk was changed, once it was.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub how: Option<How>,
    /// The stage folder of a copy in progress.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
    /// The change's id: what the stage folder's marker holds. 16 lowercase hex digits.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// The process that makes the change.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    /// When that process started, epoch ms: another one may have its number later. Without it the number
    /// alone counts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pid_started_at: Option<u64>,
    /// The old folder as the user named it, when either folder has another spelling: state under it
    /// follows too.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub typed: Option<String>,
    /// The new folder as the user named it: where state under `typed` goes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub typed_to: Option<String>,
    /// When, epoch ms.
    pub at: u64,
}

/// Where the engine keeps the journal, in its data root.
pub fn folder_journal_path(data_root: &Path) -> PathBuf {
    data_root.join("folder-change.json")
}

/// What the user is told about a record an earlier version left under the home folder, or `None`. LUCID
/// never acts on it.
pub fn old_journal_notice(home: &Path) -> Option<String> {
    let file = home.join(".omp").join("lucid-folder-change.json");
    fs::symlink_metadata(&file).ok()?;
    Some(format!(
        "An older folder change record is at {}. LUCID did not act on it: check the folders it names, then delete it.",
        file.display()
    ))
}

/// The file an engine locks for a folder change ([`lock_folder_changes`]), beside the journal.
pub fn folder_lock_path(data_root: &Path) -> PathBuf {
    data_root.join("folder-change.lock")
}

/// A lock held until this is dropped.
#[derive(Debug)]
pub struct FolderLock(File);

impl From<File> for FolderLock {
    fn from(locked: File) -> Self {
        Self(locked)
    }
}

impl Drop for FolderLock {
    /// The lock is free at once, also while other threads start programs.
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// Takes the lock on `file` for as long as the answer lives; the operating system frees it when the
/// process ends. `None`: another change or recovery has it. The file stays: a lock on a file that was
/// deleted and made again would be two locks.
///
/// # Errors
///
/// The file cannot be made, or its drive knows no locks.
pub fn lock_folder_changes(file: &Path) -> io::Result<Option<FolderLock>> {
    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let lock = options.open(file)?;
    match lock.try_lock() {
        Ok(()) => Ok(Some(FolderLock(lock))),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(e),
    }
}

/// A JS time or a listing's, as whole ms.
fn whole_ms(ms: f64) -> Option<u64> {
    let time = Duration::try_from_secs_f64(ms / 1000.0).ok()?;
    u64::try_from(time.as_millis()).ok()
}

fn parse_journal(text: &str) -> Option<FolderJournal> {
    let v = parse_json_lenient(text)?;
    let text = |k: &str| v.get(k).and_then(Value::as_str);
    let from = text("from")?;
    let to = text("to")?;
    let host = PathRules::HOST;
    if v.get("v").and_then(Value::as_f64) != Some(1.0)
        || !is_absolute(from, host)
        || !is_absolute(to, host)
    {
        return None;
    }
    let folder = |k: &str| text(k).filter(|p| is_absolute(p, host)).map(str::to_owned);
    let ms = |k: &str| {
        v.get(k)
            .and_then(|at| at.as_u64().or_else(|| at.as_f64().and_then(whole_ms)))
    };
    Some(FolderJournal {
        from: from.to_owned(),
        to: to.to_owned(),
        mode: text("mode")?.parse().ok()?,
        rewrite: v.get("rewrite") == Some(&Value::Bool(true)),
        phase: match text("phase")? {
            "renaming" => JournalPhase::Renaming,
            "copying" => JournalPhase::Copying,
            "commit" => JournalPhase::Commit,
            "committed" => JournalPhase::Committed,
            _ => return None,
        },
        how: match text("how") {
            Some("rename") => Some(How::Rename),
            Some("copy") => Some(How::Copy),
            _ => None,
        },
        stage: text("stage").map(str::to_owned),
        id: text("id").filter(|id| is_id(id)).map(str::to_owned),
        // One that is there and names no process is not a journal this version knows.
        pid: match v.get("pid") {
            None | Some(Value::Null) => None,
            Some(pid) => Some(u32::try_from(pid.as_u64()?).ok()?),
        },
        pid_started_at: ms("pidStartedAt"),
        typed: folder("typed"),
        typed_to: folder("typedTo"),
        at: ms("at").unwrap_or(0),
    })
}

/// The journal in `file`; `None` when there is none.
///
/// # Errors
///
/// The file is there and cannot be read, or holds no journal this version
/// knows: an interrupted change must not be forgotten.
pub fn read_folder_journal(file: &Path) -> io::Result<Option<FolderJournal>> {
    let bytes = match open_itself(file).and_then(|open| read_open(open, MAX_JOURNAL_BYTES)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        bytes => bytes?,
    };
    let journal = std::str::from_utf8(&bytes).ok().and_then(parse_journal);
    journal.map(Some).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{} is not a record this version of LUCID knows; if no folder change was interrupted, delete that file", file.display()),
        )
    })
}

/// Writes the journal (temp file and rename, owner only), or removes it (`None`). Only the holder of the
/// lock writes, so the temp file has one name, and one that a stop left goes with the next write.
///
/// # Errors
///
/// It cannot be written or removed.
pub fn write_folder_journal(journal: Option<&FolderJournal>, file: &Path) -> io::Result<()> {
    #[derive(Serialize)]
    struct Stored<'a> {
        v: u8,
        #[serde(flatten)]
        journal: &'a FolderJournal,
    }
    let mut tmp = file.as_os_str().to_owned();
    tmp.push(".lucid-tmp");
    let tmp = PathBuf::from(tmp);
    let remove = |p: &Path| match fs::remove_file(p) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    };
    let Some(journal) = journal else {
        return remove(file).and(remove(&tmp));
    };
    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent)?;
    }
    let bytes = serde_json::to_vec(&Stored { v: 1, journal })?;
    remove(&tmp)?;
    let mut out = create_private(&tmp)?;
    let written = out
        .write_all(&bytes)
        .and_then(|()| out.sync_all())
        .and_then(|()| {
            drop(out);
            with_retry(|| fs::rename(&tmp, file))
        });
    if written.is_err() {
        // The next write removes it otherwise.
        let _ = remove(&tmp);
    }
    written
}

/// Moves the record at `file` beside itself, kept, and returns where it went.
///
/// # Errors
///
/// It cannot be moved.
pub fn set_folder_journal_aside(file: &Path) -> io::Result<PathBuf> {
    let mut aside = file.as_os_str().to_owned();
    aside.push(format!(".unread-{}", now_ms()));
    let aside = PathBuf::from(aside);
    fs::rename(file, &aside)?;
    Ok(aside)
}

/// When this machine started, epoch ms; `None` when that cannot be told.
fn boot_ms() -> Option<u64> {
    if cfg!(target_os = "linux") {
        let stat = fs::read_to_string("/proc/stat").ok()?;
        let seconds: u64 = stat
            .lines()
            .find_map(|line| line.strip_prefix("btime "))?
            .trim()
            .parse()
            .ok()?;
        seconds.checked_mul(1000)
    } else if cfg!(unix) {
        process(1).ok().flatten().as_ref().and_then(start_of)
    } else {
        None
    }
}

/// The process `pid`, if there is one now.
fn process(pid: u32) -> io::Result<Option<ProcRow>> {
    let pid = NonZeroU32::new(pid).ok_or(io::ErrorKind::InvalidInput)?;
    let rows = SystemProcesses::new().list(Some(pid), PROCESS_QUERY)?;
    Ok(rows.into_iter().find(|row| row.pid == pid.get()))
}

/// When it started, epoch ms.
fn start_of(row: &ProcRow) -> Option<u64> {
    row.started_at.and_then(whole_ms)
}

/// When this process started; asked once.
static OWN_START: LazyLock<Option<u64>> = LazyLock::new(|| {
    process(std::process::id())
        .ok()
        .flatten()
        .as_ref()
        .and_then(start_of)
});

/// Whether the engine that made a change still runs.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Maker {
    Gone,
    Runs,
    Unknown,
}

/// Asked with the lock held, so this process makes no change now.
fn maker_of(j: &FolderJournal) -> Maker {
    let Some(pid) = j.pid.filter(|&pid| pid != std::process::id()) else {
        return Maker::Gone;
    };
    // Written before this machine started: nothing that runs now wrote it.
    if j.pid_started_at.is_none()
        && j.at > 0
        && boot_ms().is_some_and(|boot| j.at.saturating_add(SAME_START_MS) < boot)
    {
        return Maker::Gone;
    }
    let row = match process(pid) {
        Ok(Some(row)) => row,
        Ok(None) => return Maker::Gone,
        Err(_) => return Maker::Unknown,
    };
    match (j.pid_started_at, start_of(&row)) {
        (None, _) => Maker::Runs,
        (Some(then), Some(now)) if now.abs_diff(then) <= SAME_START_MS => Maker::Runs,
        (Some(_), Some(_)) => Maker::Gone,
        (Some(_), None) => Maker::Unknown,
    }
}

// ── the host ────────────────────────────────────────────────────────────────────────────────────────

/// Why [`FolderHost::update_state`] did not confirm a change.
#[derive(Debug)]
#[expect(clippy::exhaustive_enums, reason = "stored or not known")]
pub enum SaveError {
    /// Nothing was stored: the settings and the jobs are as they were.
    NotStored(io::Error),
    /// The change may be stored and is not known to be taken back.
    Unconfirmed(io::Error),
}

/// A Fleet lane's status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "every TS status, and the rest")]
pub enum LaneStatus {
    /// Starting.
    Starting,
    /// Mid turn.
    Working,
    /// Waiting for an approval.
    NeedsApproval,
    /// Waiting for input.
    AwaitingInput,
    /// Done.
    Done,
    /// Failed.
    Error,
    /// Stopped.
    Stopped,
    /// A status this engine does not know: treated as working.
    Unknown,
}

impl From<&str> for LaneStatus {
    fn from(s: &str) -> Self {
        match s {
            "starting" => LaneStatus::Starting,
            "working" => LaneStatus::Working,
            "needs-approval" => LaneStatus::NeedsApproval,
            "awaiting-input" => LaneStatus::AwaitingInput,
            "done" => LaneStatus::Done,
            "error" => LaneStatus::Error,
            "stopped" => LaneStatus::Stopped,
            _ => LaneStatus::Unknown,
        }
    }
}

/// A live Fleet lane.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct FolderLane {
    /// Its name.
    pub name: String,
    /// The folder it works in.
    pub cwd: String,
    /// Its status.
    pub status: LaneStatus,
}

/// One security event, metadata only.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct FolderAudit {
    /// The mode of the change.
    pub mode: FolderMode,
    /// Whether it ran.
    pub ok: bool,
    /// What happened.
    pub reason: String,
}

/// Everything outside the folder a change touches. An `Err` from a question refuses the change.
pub trait FolderHost {
    /// A scheduled job.
    type Job: FolderJob;

    /// The folders that must not be touched.
    fn places(&self) -> Option<Places> {
        Places::host()
    }
    /// The live Fleet lanes.
    ///
    /// # Errors
    /// They cannot be listed.
    fn lanes(&self) -> io::Result<Vec<FolderLane>>;
    /// The folder Main works in now.
    ///
    /// # Errors
    /// It cannot be told.
    fn main_folder(&self) -> io::Result<String>;
    /// Why Main must not be disturbed now (a turn, a goal loop, an automation), or `None`.
    ///
    /// # Errors
    /// It cannot be told.
    fn main_busy(&self) -> io::Result<Option<String>>;
    /// Takes the one lock of this data root's folder changes ([`lock_folder_changes`] on
    /// [`folder_lock_path`]); it is held until the answer is dropped. `None`: it is taken.
    ///
    /// # Errors
    /// It cannot be told whether it is taken. Nothing is changed then.
    fn lock(&self) -> io::Result<Option<FolderLock>>;
    /// Stops Main's agents, confirms their exit, runs `work`, and lets Main start again only after.
    ///
    /// # Errors
    /// The exit cannot be confirmed; `work` was not run.
    fn hold_main(&self, work: &mut dyn FnMut()) -> io::Result<()>;
    /// Restarts Main in the folder the settings name now.
    fn restart_main(&self);
    /// Reads the settings.
    ///
    /// # Errors
    /// They cannot be read.
    fn load_settings(&self) -> io::Result<FolderState>;
    /// Changes the settings and the scheduled jobs in one step: `change` gets both as they are now, no
    /// other writer of either gets in between, and both are stored or neither is. `change` may run
    /// again on newer values; it calls nothing of the host.
    ///
    /// # Errors
    /// [`SaveError::NotStored`] when they cannot be read or written and both are as they were;
    /// [`SaveError::Unconfirmed`] when the host cannot say that.
    fn update_state(
        &self,
        change: &mut dyn FnMut(&mut FolderState, &mut Vec<Self::Job>),
    ) -> Result<(), SaveError>;
    /// Re-keys the chat sessions whose recorded folder `map` moves; how many moved.
    ///
    /// # Errors
    /// None moved. The change goes on.
    fn rekey_sessions(&self, map: &dyn Fn(&str) -> Option<String>) -> io::Result<usize>;
    /// Carries the lane ledger's lanes to the new folder.
    ///
    /// # Errors
    /// Nothing was appended. The change goes on.
    fn relocate_ledger(&self, map: &dyn Fn(&str) -> Option<String>) -> io::Result<()>;
    /// Reads the journal ([`read_folder_journal`]).
    ///
    /// # Errors
    /// It cannot be read.
    fn read_journal(&self) -> io::Result<Option<FolderJournal>>;
    /// Writes or removes the journal ([`write_folder_journal`]).
    ///
    /// # Errors
    /// It cannot be written.
    fn write_journal(&self, journal: Option<&FolderJournal>) -> io::Result<()>;
    /// Records one security event.
    fn audit(&self, event: &FolderAudit);
    /// The folders the scheduled jobs target, read before the disk changes.
    ///
    /// # Errors
    /// The jobs cannot be read.
    fn job_folders(&self) -> io::Result<Vec<String>>;
    /// Moves a record this version cannot read beside the journal, kept
    /// ([`set_folder_journal_aside`]).
    ///
    /// # Errors
    /// It cannot be moved.
    fn set_journal_aside(&self) -> io::Result<()>;
    /// Every rename of a change; a test makes a move cross volumes.
    ///
    /// # Errors
    /// As `rename(2)`.
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        fs::rename(from, to)
    }
}

// ── running a change ────────────────────────────────────────────────────────────────────────────────

/// What a moved repository or a copy did with git's worktree records.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[expect(clippy::exhaustive_enums, reason = "the two TS values")]
pub enum Worktrees {
    /// A moved repository's linked worktrees now find it.
    Repaired,
    /// A copy left the original's worktree records behind.
    Dropped,
}

/// What a folder change did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct FolderChangeView {
    /// The folder the Agent uses now.
    pub path: String,
    /// The mode.
    pub mode: FolderMode,
    /// Agent files whose paths were repointed, relative to `path`.
    pub files: Vec<String>,
    /// Agent files that still name the old folder because they could not be rewritten.
    pub unchanged: Vec<String>,
    /// Git's worktree records.
    pub worktrees: Option<Worktrees>,
    /// Move only: the folders of git worktrees and submodules that may not work any more, because the
    /// two files that tie one to its repository do not name each other, or one of them is not there now
    /// (a drive that is not connected). Show them: `git worktree repair <folder>` mends one that is
    /// back.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub worktrees_left: Vec<String>,
    /// The folder the copy was built in, when it could not be removed. Show it: it is in the way of the
    /// next copy to this name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stage_left: Option<String>,
    /// Move only: the old folder is gone.
    pub removed_old: bool,
    /// Move only: why the old folder, or part of it, is still there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub leftover: Option<String>,
    /// Main's folder followed.
    pub main_moved: bool,
    /// Scheduled jobs that followed.
    pub jobs_moved: usize,
    /// Chat sessions that followed.
    pub sessions_moved: usize,
}

/// Where a running change is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[expect(clippy::exhaustive_enums, reason = "the TS phases")]
pub enum FolderPhase {
    /// Asking whether an agent works in the folder.
    Waiting,
    /// One rename.
    Moving,
    /// Listing what to copy.
    Counting,
    /// Copying.
    Copying,
    /// Checking the copy.
    Verifying,
    /// Writing LUCID's state.
    Saving,
    /// Repointing the instruction files.
    Repointing,
    /// Removing the old folder.
    Removing,
}

/// The progress of one running change. A change is `cancellable` until its copy has been checked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct FolderProgress {
    /// The old folder, by its real path.
    pub from: String,
    /// The new folder, by its real path.
    pub to: String,
    /// The old folder as the user named it.
    pub typed: String,
    /// The mode.
    pub mode: FolderMode,
    /// The step.
    pub phase: FolderPhase,
    /// Files and links copied.
    pub files: u64,
    /// Bytes copied.
    pub bytes: u64,
    /// Files and links to copy.
    pub total_files: u64,
    /// Bytes to copy.
    pub total_bytes: u64,
    /// Whether a stop is still taken.
    pub cancellable: bool,
}

struct LiveState {
    progress: FolderProgress,
    stop: bool,
}

struct Live {
    from: String,
    state: Mutex<LiveState>,
}

impl Live {
    fn lock(&self) -> MutexGuard<'_, LiveState> {
        self.state.lock().expect("folder change lock poisoned")
    }
    fn update(&self, change: impl FnOnce(&mut FolderProgress)) {
        change(&mut self.lock().progress);
    }
    fn stopped(&self) -> bool {
        self.lock().stop
    }
    fn go_on(&self, stopped: &str) -> Result<(), Fail> {
        if self.stopped() {
            Err(Fail::Said(stopped.to_owned()))
        } else {
            Ok(())
        }
    }
    /// No stop is taken from here on. Under one lock with `cancel`, so a stop that was answered
    /// "yes" always stops.
    fn seal(&self, stopped: &str) -> Result<(), Fail> {
        let mut state = self.lock();
        if state.stop {
            return Err(Fail::Said(stopped.to_owned()));
        }
        state.progress.cancellable = false;
        Ok(())
    }
}

/// What followed the folder.
struct Moved {
    main: bool,
    jobs: usize,
    sessions: usize,
}

/// Writes LUCID's state for a change whose disk part has happened: `names` are the old folder and the new
/// one, in every spelling to follow. When it fails nothing is written, or ([`SaveError::Unconfirmed`])
/// what was written is not known. Sessions and the ledger are best
/// effort. A copy leaves the state alone.
/// `names`: the folders under each spelling they were named by, the real paths last. `before`: the
/// real path of each stored folder before the disk changed.
fn commit_state<H: FolderHost>(
    names: &[(&str, &str)],
    mode: FolderMode,
    host: &H,
    before: &HashMap<String, Option<String>>,
) -> Result<Moved, SaveError> {
    let mut moved = Moved {
        main: false,
        jobs: 0,
        sessions: 0,
    };
    let Some(&(from, _)) = names.last().filter(|_| mode != FolderMode::Copy) else {
        return Ok(moved);
    };
    let rules = PathRules::HOST;
    // Like `existsSync`: a link whose target is gone counts as gone.
    let origin = match fs::metadata(from) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Origin::Gone,
        Err(e) => return Err(SaveError::NotStored(e)),
        Ok(_) => Origin::Here,
    };
    let real = |p: &str| match before.get(p) {
        Some(real) => real.clone(),
        None => real_path(p).ok(),
    };
    host.update_state(&mut |settings, jobs| {
        let next = repoint_names(settings, jobs, names, mode, origin, rules, &real);
        (moved.main, moved.jobs) = (next.main_moved, next.jobs_moved);
        (*settings, *jobs) = (next.settings, next.jobs);
    })?;
    if mode == FolderMode::Move || origin == Origin::Gone {
        let map = |p: &str| followed(p, names, rules, &real);
        // A session left behind is still on disk, under the old folder.
        moved.sessions = host.rekey_sessions(&map).unwrap_or(0);
        // Fail-quiet, like every ledger write.
        let _ = host.relocate_ledger(&map);
    }
    Ok(moved)
}

/// Why a copy or a move must wait for a Fleet lane, or `None`. A move needs every lane in the folder
/// (or its `.lucid-worktrees`) stopped; a copy needs none mid turn there.
fn lanes_busy<H: FolderHost>(mode: FolderMode, from: &str, host: &H) -> io::Result<Option<String>> {
    let worktrees = format!("{from}.lucid-worktrees");
    let lanes = host.lanes()?;
    let live: Vec<&FolderLane> = lanes
        .iter()
        .filter(|l| {
            l.status != LaneStatus::Stopped
                && (may_be_within(&l.cwd, from) || may_be_within(&l.cwd, &worktrees))
        })
        .collect();
    let names = |all: &[&FolderLane]| {
        all.iter()
            .map(|l| l.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    if mode == FolderMode::Move && !live.is_empty() {
        let s = if live.len() > 1 { "s" } else { "" };
        return Ok(Some(format!(
            "Stop the Fleet lane{s} in this folder first ({}), then move it.",
            names(&live)
        )));
    }
    let busy: Vec<&FolderLane> = live
        .into_iter()
        .filter(|l| {
            matches!(
                l.status,
                LaneStatus::Working | LaneStatus::NeedsApproval | LaneStatus::Unknown
            )
        })
        .collect();
    Ok((!busy.is_empty()).then(|| {
        format!(
            "An agent is working in this folder ({}). Copy it when its turn ends.",
            names(&busy)
        )
    }))
}

/// Why the change must wait for an agent, or `None`: a lane ([`lanes_busy`]), or Main, which any
/// change needs idle when it works in the folder or its saved folder is in it. A folder that reaches this one
/// through a link counts, and so does one that is not a full
/// path or cannot be resolved.
fn why_busy<H: FolderHost>(mode: FolderMode, from: &str, host: &H) -> io::Result<Option<String>> {
    let here = |cwd: &str| may_be_within(cwd, from);
    if mode != FolderMode::Point
        && let Some(why) = lanes_busy(mode, from, host)?
    {
        return Ok(Some(why));
    }
    let saved = host.load_settings()?.workspace;
    if here(&host.main_folder()?) || saved.is_some_and(|s| !s.is_empty() && here(&s)) {
        return Ok(host.main_busy()?.map(|why| {
            format!("Main is working in this folder ({why}). Try again when it is done.")
        }));
    }
    Ok(None)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| u64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

/// One change in progress.
struct Change<'a, H> {
    id: String,
    mode: FolderMode,
    rewrite: bool,
    from: &'a str,
    to: &'a str,
    /// `from` and `to` with links resolved.
    typed: [&'a str; 2],
    /// The highest folder this change makes on the way to `to`.
    top: Option<PathBuf>,
    host: &'a H,
    live: &'a Live,
}

impl<H: FolderHost> Change<'_, H> {
    fn journal(&self, phase: JournalPhase, how: Option<How>) -> FolderJournal {
        let named = self.named();
        FolderJournal {
            from: self.from.to_owned(),
            to: self.to.to_owned(),
            mode: self.mode,
            rewrite: self.rewrite,
            phase,
            how,
            stage: (phase == JournalPhase::Copying).then(|| stage_for(self.to)),
            id: Some(self.id.clone()),
            pid: Some(std::process::id()),
            pid_started_at: *OWN_START,
            typed: named.then(|| self.typed[0].to_owned()),
            typed_to: named.then(|| self.typed[1].to_owned()),
            at: now_ms(),
        }
    }

    /// Whether the user named a folder by another spelling than its real path.
    fn named(&self) -> bool {
        let key = |p: &str| same_path_key(p, PathRules::HOST);
        key(self.typed[0]) != key(self.from) || key(self.typed[1]) != key(self.to)
    }

    /// The real path of each folder LUCID stores, while the disk is as it was: one saved as a link
    /// to the folder itself leads nowhere after.
    fn stored_folders(&self) -> io::Result<HashMap<String, Option<String>>> {
        let settings = self.host.load_settings()?;
        let asked = settings.workspace_setup_asked.iter().flatten();
        let all = settings
            .workspace
            .iter()
            .chain(settings.recent_workspaces.iter().flatten())
            .chain(settings.report_repos.iter().flatten())
            .cloned()
            .chain(asked.map(|(folder, _)| folder.clone()))
            .chain(self.host.job_folders()?);
        Ok(all
            .filter(|p| is_absolute(p, PathRules::HOST))
            .map(|p| {
                let real = real_path(&p).ok();
                (p, real)
            })
            .collect())
    }

    /// A journal write after the disk has changed (or after a failure) is best effort: failing it
    /// must not leave the state behind. A journal of another change is not touched.
    fn note(&self, journal: Option<&FolderJournal>) {
        let theirs =
            matches!(self.host.read_journal(), Ok(Some(j)) if j.id.as_ref() != Some(&self.id));
        if !theirs {
            let _ = self.host.write_journal(journal);
        }
    }

    /// The move or the copy. `None`: a point changes nothing on disk.
    fn disk(&self) -> Result<Option<DiskChange>, Fail> {
        let (from, to) = (self.from, self.to);
        if self.mode == FolderMode::Point {
            return Ok(None);
        }
        if self.mode == FolderMode::Move {
            self.live.seal(STOPPED_EARLY_MSG)?; // one rename: nothing to stop part way
            self.live.update(|p| p.phase = FolderPhase::Moving);
            // A journal that cannot be written runs nothing.
            self.host
                .write_journal(Some(&self.journal(JournalPhase::Renaming, None)))?;
            if let Some(target) =
                rename_into(self.host, from, to).inspect_err(|_| self.nothing_left())?
            {
                return Ok(Some(DiskChange::Renamed(target)));
            }
        }
        // Another volume, or a copy: it can be stopped until it is checked.
        self.live.update(|p| p.cancellable = true);
        let copy = || {
            make_parent(to)?;
            self.host
                .write_journal(Some(&self.journal(JournalPhase::Copying, None)))?;
            self.copy_staged()
        };
        let landed = copy().inspect_err(|_| self.nothing_left())?;
        Ok(Some(DiskChange::Copied(landed)))
    }

    /// Clears the journal, then removes the folders made on the way to the new one: while there is a
    /// journal, a missing one means a drive that is not connected.
    fn nothing_left(&self) {
        self.note(None);
        prune_empty(Path::new(self.to).parent(), self.top.as_deref());
    }

    /// `listed`: what the original holds, once `made_stage` is set.
    fn stage_and_land(
        &self,
        stage: &str,
        target: Target,
        made_stage: &mut bool,
        listed: &mut Vec<TreeEntry>,
    ) -> Result<Landed, Fail> {
        let (from, to, live) = (Path::new(self.from), Path::new(self.to), self.live);
        let stopped = || live.stopped();
        live.update(|p| p.phase = FolderPhase::Counting);
        *listed = walk_tree(from, &stopped)?;
        let all = &*listed;
        if self.mode == FolderMode::Copy {
            let shared = shared_git(self.from, all)?;
            if !shared.is_empty() {
                return Err(Fail::Said(format!(
                    "This folder holds git worktrees or submodules that a copy would share with the original ({}), branch and staging area included. Choose Move or Point at, or remove them first. Nothing changed.",
                    shared.join(", ")
                )));
            }
            let elsewhere = work_folders_elsewhere(self.from, all)?;
            if !elsewhere.is_empty() {
                return Err(Fail::Said(format!(
                    "The git repository in this folder is set to work in a folder with a fixed place, so git in a copy would work there and not in the copy. Choose Point at, or take core.worktree out of its settings first ({}). Nothing changed.",
                    elsewhere.join(", ")
                )));
            }
        }
        // A move that copies deletes the old folder after: one that holds another volume is not
        // deleted through it.
        if self.mode == FolderMode::Move {
            let root = Node::of(&fs::symlink_metadata(from)?);
            let other = all
                .iter()
                .find(|e| e.node.dev != root.dev)
                .map(|e| at(from, &e.rel).display().to_string())
                .or_else(|| {
                    let table = fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
                    mount_below(self.from, &table)
                });
            if let Some(other) = other {
                return Err(Fail::Said(format!(
                    "LUCID will not move this folder by copying it: it holds another volume ({other}). Choose Copy instead, or move that volume out of the folder first. Nothing changed."
                )));
            }
        }
        live.update(|p| {
            for e in all.iter().filter(|e| e.kind != EntryKind::Dir) {
                p.total_files += 1;
                p.total_bytes += e.size;
            }
        });
        make_stage(stage, &self.id, made_stage)?;
        let copy = staged(stage);
        live.update(|p| p.phase = FolderPhase::Copying);
        copy_entries(from, &copy, all, self.mode, live)?;
        live.update(|p| p.phase = FolderPhase::Verifying);
        let copied = walk_tree(&copy, &stopped)?;
        if let Some(diff) = tree_diff(all, &copied) {
            return Err(Fail::Said(format!(
                "The copy does not match the original ({diff}). Nothing changed: the copy was removed."
            )));
        }
        live.seal(STOPPED_MSG)?;
        // Here, where all of it is still LUCID's: in the new folder they could be the user's own.
        let dropped = self.mode == FolderMode::Copy && drop_worktree_records(&copy, all)?;
        clear_target(self.to, target)?;
        self.host
            .rename(&copy, to)
            .inspect_err(|_| give_back(self.to, target))?;
        // Last, because a folder one may not write into cannot be renamed into another. Left private if
        // it fails.
        let _ = keep_folder_mode(from, to);
        Ok(Landed {
            target,
            original: std::mem::take(listed),
            copy: copied,
            dropped,
        })
    }

    /// Copies `from` to `to` through the stage folder: count, copy, check every entry, then one rename
    /// into place. A failure or a stop removes the stage.
    fn copy_staged(&self) -> Result<Landed, Fail> {
        let to = self.to;
        let stage = stage_for(to);
        if look(&stage).map_err(|e| Fail::Said(unknown(&e)))? != There::Nothing {
            return Err(in_the_way(&stage));
        }
        let target = may_land(to)?;
        let mut made_stage = false;
        let mut listed = Vec::new();
        self.stage_and_land(&stage, target, &mut made_stage, &mut listed)
            .map_err(|e| {
                let kept = made_stage && remove_stage(&stage, self.from, &listed).is_err();
                Fail::Said(if kept {
                    format!(
                        "The copy was not finished. The old folder is as it was, but the partial copy could not be removed: look at {stage} and delete it yourself."
                    )
                } else if self.live.stopped() {
                    STOPPED_MSG.to_owned()
                } else {
                    match e {
                        Fail::Said(said) => said,
                        Fail::Io(e) => format!(
                            "The copy failed ({}). Nothing changed: the partial copy was removed.",
                            code_of(&e)
                        ),
                    }
                })
            })
    }

    /// Puts a landed copy back into the stage and removes it there. `Err`: what is left, by path.
    fn take_copy_back(&self, landed: &Landed) -> Result<(), String> {
        let (from, to) = (Path::new(self.from), Path::new(self.to));
        let stage = stage_for(self.to);
        let copy = staged(&stage);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // Its own mode may forbid the rename, which then says so.
            let _ = fs::set_permissions(to, fs::Permissions::from_mode(0o700));
        }
        if self.host.rename(to, &copy).is_err() {
            let _ = keep_folder_mode(from, to);
            return Err(match remove_empty_stage(&stage) {
                Ok(()) => self.to.to_owned(),
                Err(_) => format!("{} and {stage}", self.to),
            });
        }
        give_back(self.to, landed.target);
        // What somebody else put into the new folder meanwhile is not ours to delete.
        if !unchanged_since(&landed.copy, &copy, from)
            || remove_tree(&copy).is_err()
            || remove_empty_stage(&stage).is_err()
        {
            return Err(stage);
        }
        Ok(())
    }

    /// Takes the disk change back after `e`, and words what happened.
    fn undo(&self, change: Option<&DiskChange>, e: &io::Error) -> Fail {
        let (from, to) = (self.from, self.to);
        let why = code_of(e);
        let undone = match change {
            None => Ok(()),
            Some(&DiskChange::Renamed(target)) => {
                if self.host.rename(Path::new(to), Path::new(from)).is_err() {
                    // The journal stays: the next start writes the state for where the folder is.
                    // Named as the user named it, as below in `apply`.
                    return Fail::Said(format!(
                        "LUCID could not save the Agent's new folder ({why}) and could not put the folder back. It is at {}: choose Point at to use it there.",
                        self.typed[1]
                    ));
                }
                give_back(to, target);
                Ok(())
            }
            Some(DiskChange::Copied(landed)) => self.take_copy_back(landed),
        };
        // The original is where it was and LUCID uses it, whatever became of the copy. A point wrote
        // no journal and made no folder: it leaves the journal an earlier change left.
        if change.is_some() {
            self.nothing_left();
        }
        Fail::Said(match undone {
            Ok(()) => format!(
                "LUCID could not save the Agent's new folder ({why}), so the change was undone. Nothing changed."
            ),
            Err(copy) => format!(
                "LUCID could not save the Agent's new folder ({why}). The old folder is as it was and LUCID still uses it. The copy could not be removed: look at {copy} and delete it yourself."
            ),
        })
    }

    /// Deletes the old folder of a move by copy; why it is still there otherwise. It is first given a
    /// name of ours, so nothing that knows its old one changes it between the check and the delete. The
    /// new folder is checked last, right before the delete: once the old one goes it holds the only
    /// copy. Nobody is asked to delete the old folder while the new one is not whole.
    fn remove_copied(
        &self,
        copied: &[TreeEntry],
        rewritten: &dyn Fn(&str) -> bool,
    ) -> Option<String> {
        let (from, to) = (self.from, Path::new(self.to));
        let aside = aside_for(from, &self.id);
        self.live.update(|p| p.phase = FolderPhase::Removing);
        let broken = |what: &str, place: &str| {
            Some(format!(
                "The Agent uses the new folder, but {} is not whole any more ({what}). The old files are at {place}: do not delete them. To use them again, choose Point at.",
                self.to
            ))
        };
        let damage = || damage(to, copied, rewritten);
        let kept = |why: &str, place: &str| match damage() {
            Some(what) => broken(&what, place),
            None => Some(format!(
                "The Agent uses the new folder. {why}, so the old one was kept: look at {place} and delete it yourself."
            )),
        };
        let lanes = || match lanes_busy(FolderMode::Move, from, self.host) {
            Ok(None) => None,
            Ok(Some(_)) => Some("A Fleet lane works in the old one"),
            Err(_) => Some("LUCID could not tell whether a Fleet lane works in the old one"),
        };
        // The folders made on the way to the new one are new names too.
        let up_to = self
            .top
            .as_deref()
            .and_then(Path::parent)
            .or_else(|| to.parent())
            .unwrap_or(to);
        if let Err(e) = sync_folders(to, copied, up_to) {
            let what = format!("it could not be confirmed on disk: {}", code_of(&e));
            return broken(&what, from);
        }
        if let Some(why) = lanes() {
            return kept(why, from);
        }
        let old = Path::new(&aside);
        if let Err(e) = patiently(|| self.host.rename(Path::new(from), old)) {
            let why = format!(
                "The old one could not be deleted ({}), perhaps because a program has it open",
                code_of(&e)
            );
            return kept(&why, from);
        }
        let put_back = || {
            let back = self.host.rename(old, Path::new(from)).is_ok();
            if back { from } else { aside.as_str() }
        };
        if !unchanged_since(copied, old, to) {
            let place = put_back();
            return match damage() {
                Some(what) => broken(&what, place),
                None => Some(format!(
                    "The Agent uses the new folder. The old one changed while it was copied, so what changed is only in {place}. The old one was kept: copy what you need from it, then delete it yourself."
                )),
            };
        }
        if let Some(why) = lanes() {
            return kept(why, put_back());
        }
        if let Some(what) = damage() {
            return broken(&what, put_back());
        }
        match remove_originals(old, to, copied, rewritten) {
            Ok(()) => None,
            Err(Fail::Said(what)) => broken(&what, &aside),
            Err(Fail::Io(e)) => Some(format!(
                "The Agent uses the new folder; part of the old one could not be deleted ({}). Look at {aside} and delete it yourself when nothing has it open.",
                code_of(&e)
            )),
        }
    }

    /// The disk change, then the state, then the files.
    fn apply(&self, places: &Places) -> Result<FolderChangeView, Fail> {
        let (mode, from, to) = (self.mode, self.from, self.to);
        self.live.go_on(STOPPED_EARLY_MSG)?;
        let before = self.stored_folders()?;
        let mut names = vec![(from, to)];
        if self.named() {
            names.insert(0, (self.typed[0], self.typed[1]));
        }
        let change = self.disk()?;
        // The disk has changed (or a point needs none): from here LUCID's state follows, or the disk
        // goes back.
        self.live.seal(STOPPED_EARLY_MSG)?;
        self.live.update(|p| p.phase = FolderPhase::Saving);
        let how = change.as_ref().map(DiskChange::how);
        if how.is_some() {
            self.note(Some(&self.journal(JournalPhase::Commit, how)));
        }
        let moved = match commit_state(&names, mode, self.host, &before) {
            Ok(moved) => moved,
            Err(SaveError::NotStored(e)) => return Err(self.undo(change.as_ref(), &e)),
            // The settings may name the new folder: it stays there, and so does the journal.
            Err(SaveError::Unconfirmed(e)) => {
                // Named as the user named it: the real path may be refused as written
                // (`/private/...` on macOS).
                return Err(Fail::Said(format!(
                    "LUCID could not save the Agent's new folder ({}) and could not set its settings back. The folder is at {}: choose Point at to use it there.",
                    code_of(&e),
                    self.typed[1]
                )));
            }
        };
        if how.is_some() {
            self.note(Some(&self.journal(JournalPhase::Committed, how)));
        }
        // Holds only the marker.
        let stage_left = Some(stage_for(to))
            .filter(|stage| how == Some(How::Copy) && remove_empty_stage(stage).is_err());
        // Nothing below fails: the change has happened and LUCID knows it.
        self.live.update(|p| p.phase = FolderPhase::Repointing);
        let (worktrees, worktrees_left) = match &change {
            Some(DiskChange::Copied(landed)) if mode == FolderMode::Copy => {
                (landed.dropped.then_some(Worktrees::Dropped), Vec::new())
            }
            Some(_) => settle_worktrees(from, to, &self.id),
            None => (None, Vec::new()),
        };
        let files = if self.rewrite {
            repoint_files(to, &names, &places.home, &self.id)
        } else {
            Rewritten::default()
        };
        let leftover = match &change {
            Some(DiskChange::Copied(landed)) if mode == FolderMode::Move => {
                let changed: HashSet<&str> = files.changed.iter().map(String::as_str).collect();
                self.remove_copied(&landed.original, &|rel| {
                    changed.contains(rel)
                        // What ties a worktree to its repository: `.git` and the record's `gitdir`.
                        || (worktrees.is_some()
                            && matches!(rel.rsplit('/').next(), Some(".git" | "gitdir")))
                })
            }
            _ => None,
        };
        if how.is_some() {
            self.note(None);
        }
        Ok(FolderChangeView {
            path: to.to_owned(),
            mode,
            files: files.changed,
            unchanged: files.failed,
            worktrees,
            worktrees_left,
            stage_left,
            removed_old: mode == FolderMode::Move
                && leftover.is_none()
                && matches!(look(from), Ok(There::Nothing)),
            leftover,
            main_moved: moved.main,
            jobs_moved: moved.jobs,
            sessions_moved: moved.sessions,
        })
    }
}

/// The engine's folder changes: one at a time, with its progress and its stop. The engine keeps one.
#[derive(Default)]
pub struct FolderChanges {
    live: Mutex<Option<Arc<Live>>>,
}

impl fmt::Debug for FolderChanges {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FolderChanges").finish_non_exhaustive()
    }
}

/// Lets the next change start, on every way out.
struct Running<'a>(&'a FolderChanges, Arc<Live>);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        *self.0.live() = None;
    }
}

impl FolderChanges {
    fn live(&self) -> MutexGuard<'_, Option<Arc<Live>>> {
        self.live.lock().expect("folder changes lock poisoned")
    }

    /// The running change, if any.
    pub fn progress(&self) -> Vec<FolderProgress> {
        self.live()
            .iter()
            .map(|l| l.lock().progress.clone())
            .collect()
    }

    /// Stops the change of `from` while its copy is still being made or checked. `false`: none is
    /// running, or it is past that.
    pub fn cancel(&self, from: &str) -> bool {
        let rules = PathRules::HOST;
        let from = js_trim(from);
        if !is_absolute(from, rules) {
            return false;
        }
        let typed = resolve("", from, rules);
        let key = same_path_key(&real_path(&typed).unwrap_or(typed), rules);
        self.live()
            .as_ref()
            .filter(|l| same_path_key(&l.from, rules) == key)
            .is_some_and(|l| {
                let mut state = l.lock();
                state.stop |= state.progress.cancellable;
                state.progress.cancellable
            })
    }

    /// Makes this the running change unless one is.
    fn claim(&self, from: &str, to: &str, typed: &str, mode: FolderMode) -> Option<Running<'_>> {
        let mut running = self.live();
        if running.is_some() {
            return None;
        }
        let progress = FolderProgress {
            from: from.to_owned(),
            to: to.to_owned(),
            typed: typed.to_owned(),
            mode,
            phase: FolderPhase::Waiting,
            files: 0,
            bytes: 0,
            total_files: 0,
            total_bytes: 0,
            cancellable: true,
        };
        let live = Arc::new(Live {
            from: from.to_owned(),
            state: Mutex::new(LiveState {
                progress,
                stop: false,
            }),
        });
        *running = Some(Arc::clone(&live));
        Some(Running(self, live))
    }

    /// Runs one change to its end. Blocks the calling thread.
    ///
    /// # Errors
    ///
    /// The sentence for the user: the change did not run, or was stopped or undone.
    #[expect(
        clippy::too_many_lines,
        reason = "the steps of one operation, in order"
    )]
    pub fn run<H: FolderHost>(
        &self,
        req: &FolderChangeRequest,
        host: &H,
    ) -> Result<FolderChangeView, FolderError> {
        let places = host.places();
        let rules = PathRules::HOST;
        let typed_from = resolve("", js_trim(&req.from), rules);
        let typed_to = resolve("", js_trim(&req.to), rules);
        if req.mode == FolderMode::Point
            && is_absolute(js_trim(&req.from), rules)
            && same_folder(&typed_from, &typed_to)
            && Path::new(&typed_from).is_dir()
            && let Some(settled) = settle_here(host, &typed_from)?
        {
            return Ok(settled);
        }
        if let Some(bad) = check_folder_change(req, places.as_ref()) {
            return Err(FolderError(bad));
        }
        let Some(places) = places else {
            return Err(FolderError(UNKNOWN_PLACES_MSG.to_owned()));
        };
        let [from, to] = real_ends(req.mode, &typed_from, &typed_to)?;
        let Some(running) = self.claim(&from, &to, &typed_from, req.mode) else {
            return Err(FolderError(BUSY_MSG.to_owned()));
        };
        let live = &running.1;
        let attempt = || -> Result<Result<FolderChangeView, String>, Fail> {
            if let Some(why) = why_busy(req.mode, &from, host)? {
                return Ok(Err(why));
            }
            // Held until this change is over.
            let Some(_lock) = host
                .lock()
                .map_err(|e| Fail::Said(format!("{} Nothing changed.", lock_unknown(&e))))?
            else {
                return Ok(Err(BUSY_ELSEWHERE_MSG.to_owned()));
            };
            // Its journal is the only record of what an earlier change left. Only a Point at on
            // that change's Agent goes on, and it settles the record once it has succeeded.
            let mut settle = None;
            match host.read_journal() {
                Ok(None) => {}
                Ok(Some(earlier)) if maker_of(&earlier) == Maker::Runs => {
                    return Ok(Err(BUSY_ELSEWHERE_MSG.to_owned()));
                }
                Ok(Some(earlier))
                    if req.mode == FolderMode::Point && concerns(&earlier, &typed_from) =>
                {
                    settle = Some(Settle::Clear);
                }
                Ok(Some(earlier)) => return Ok(Err(unfinished(&earlier))),
                Err(_) if req.mode == FolderMode::Point => settle = Some(Settle::Aside),
                Err(e) => return Err(Fail::Said(unreadable_journal(&e))),
            }
            // The folders may have changed while the lanes were asked.
            if let Some(again) = check_folder_change(req, Some(&places)) {
                return Ok(Err(again));
            }
            if live.stopped() {
                return Ok(Err(STOPPED_EARLY_MSG.to_owned()));
            }
            // The folders checked again must still lead to the real paths the change uses.
            let key = |p: &str| same_path_key(p, rules);
            match real_ends(req.mode, &typed_from, &typed_to) {
                Ok([f, t]) if key(&f) == key(&from) && key(&t) == key(&to) => {}
                _ => return Ok(Err(MOVED_MSG.to_owned())),
            }
            let work = || {
                let parent = Path::new(&to).parent();
                let change = Change {
                    id: new_id(),
                    mode: req.mode,
                    rewrite: req.rewrite,
                    from: &from,
                    to: &to,
                    typed: [&typed_from, &typed_to],
                    top: parent
                        .filter(|_| req.mode != FolderMode::Point)
                        .and_then(first_missing),
                    host,
                    live,
                };
                change.apply(&places)
            };
            let settled = |done: FolderChangeView| {
                // A Point at a folder the settings already name, after a move whose save was not
                // confirmed: Main still runs in the folder that is gone.
                if req.mode == FolderMode::Point
                    && !done.main_moved
                    && !Path::new(&from).exists()
                    && host.main_folder().is_ok_and(|m| may_be_within(&m, &to))
                {
                    host.restart_main();
                }
                // A record that stays is named again at the next start.
                match settle {
                    Some(Settle::Clear) => drop(host.write_journal(None)),
                    Some(Settle::Aside) => drop(host.set_journal_aside()),
                    None => {}
                }
                done
            };
            let main = host.main_folder()?;
            if req.mode != FolderMode::Move || !may_be_within(&main, &from) {
                return work().map(settled).map(Ok);
            }
            let mut done = None;
            let answer = host.hold_main(&mut || {
                if done.is_none() {
                    done = Some(work());
                }
            });
            // What ran is the answer, whatever letting Main start again said.
            let Some(done) = done else {
                answer?;
                return Err(Fail::Said(
                    "Main's agents were not confirmed stopped. Nothing changed.".to_owned(),
                ));
            };
            done.map(settled).map(Ok)
        };
        conclude(host, req.mode, attempt())
    }
}

/// Repoints the files under `root` for every spelling in `names`.
fn repoint_files(root: &str, names: &[(&str, &str)], home: &str, id: &str) -> Rewritten {
    let mut all = Rewritten::default();
    let mut done = Vec::new();
    for (from, to) in names {
        let files = rewrite_agent_files(Path::new(root), from, to, home, PathRules::HOST, id);
        done.extend(files.changed.iter().cloned());
        all.changed.extend(files.changed);
        all.failed.extend(files.failed);
    }
    all.changed.sort();
    all.changed.dedup();
    all.failed.sort();
    all.failed.dedup();
    // One that another spelling's pass could write names the old folder no more.
    if names.len() > 1 {
        all.failed.retain(|f| !done.contains(f));
    }
    all
}

/// The real paths of both folders. A Point at takes a link whose target was moved by hand for the
/// folder itself.
fn real_ends(mode: FolderMode, from: &str, to: &str) -> Result<[String; 2], FolderError> {
    let cannot = |p: &str| {
        FolderError(format!(
            "LUCID cannot read {p} (a folder on the way cannot be opened, or a link leads nowhere). Nothing changed."
        ))
    };
    let old = match real_path(from) {
        Ok(real) => real,
        Err(_) if mode == FolderMode::Point && is_link(from) => from.to_owned(),
        Err(_) => return Err(cannot(from)),
    };
    let new = real_path(to).map_err(|_| cannot(to))?;
    Ok([old, new])
}

/// Whether two paths name one folder, as written or with links resolved.
fn same_folder(a: &str, b: &str) -> bool {
    let key = |p: &str| same_path_key(p, PathRules::HOST);
    key(a) == key(b)
        || matches!((resolved_key(a), resolved_key(b)), (Ok(a), Ok(b)) if key(&a) == key(&b))
}

/// Whether the folder asked about is one the record names.
fn concerns(j: &FolderJournal, asked: &str) -> bool {
    [Some(&j.from), Some(&j.to), j.typed.as_ref()]
        .into_iter()
        .flatten()
        .any(|p| same_folder(p, asked))
}

/// A Point at the folder the Agent already uses settles the record of an unfinished change about it.
/// `None`: there is no such record.
fn settle_here<H: FolderHost>(
    host: &H,
    asked: &str,
) -> Result<Option<FolderChangeView>, FolderError> {
    let said = |e: &io::Error| FolderError(unreadable_journal(e));
    let Some(_lock) = host
        .lock()
        .map_err(|e| FolderError(format!("{} Nothing changed.", lock_unknown(&e))))?
    else {
        return Err(FolderError(BUSY_ELSEWHERE_MSG.to_owned()));
    };
    match host.read_journal() {
        Ok(Some(j)) if maker_of(&j) == Maker::Runs => {
            return Err(FolderError(BUSY_ELSEWHERE_MSG.to_owned()));
        }
        Ok(Some(j)) if concerns(&j, asked) => host.write_journal(None).map_err(|e| said(&e))?,
        Ok(_) => return Ok(None),
        Err(_) => host.set_journal_aside().map_err(|e| said(&e))?,
    }
    Ok(Some(FolderChangeView {
        path: real_path(asked).unwrap_or_else(|_| asked.to_owned()),
        mode: FolderMode::Point,
        files: Vec::new(),
        unchanged: Vec::new(),
        worktrees: None,
        worktrees_left: Vec::new(),
        stage_left: None,
        removed_old: false,
        leftover: None,
        main_moved: false,
        jobs_moved: 0,
        sessions_moved: 0,
    }))
}

/// Records how a claimed change ended and words the answer. A refusal (`Ok(Err)`) is not recorded.
fn conclude<H: FolderHost>(
    host: &H,
    mode: FolderMode,
    outcome: Result<Result<FolderChangeView, String>, Fail>,
) -> Result<FolderChangeView, FolderError> {
    let audit = |ok, what: String| {
        host.audit(&FolderAudit {
            mode,
            ok,
            reason: format!("{}: {what}", mode.as_str()),
        });
    };
    match outcome {
        Ok(Ok(data)) => {
            if data.main_moved {
                host.restart_main();
            }
            let unwritable = if data.unchanged.is_empty() {
                String::new()
            } else {
                format!(", {} not writable", data.unchanged.len())
            };
            let removed = if data.removed_old {
                ", old folder removed"
            } else {
                ""
            };
            audit(
                true,
                format!(
                    "{} agent files repointed{unwritable}, {} jobs and {} sessions followed{removed}",
                    data.files.len(),
                    data.jobs_moved,
                    data.sessions_moved
                ),
            );
            Ok(data)
        }
        Ok(Err(refused)) => Err(FolderError(refused)),
        Err(Fail::Said(said)) => {
            audit(false, "did not run (refused or undone)".to_owned());
            Err(FolderError(said))
        }
        Err(Fail::Io(e)) => {
            let code = err_code(&e);
            audit(false, format!("did not run ({})", code.unwrap_or("error")));
            Err(FolderError(code.map_or_else(
                || e.to_string(),
                |code| format!("The folder change did not run ({code}). Nothing changed."),
            )))
        }
    }
}

/// What a Point at does with an earlier change's record once it has succeeded.
#[derive(Clone, Copy)]
enum Settle {
    Clear,
    Aside,
}

fn unfinished(j: &FolderJournal) -> String {
    format!(
        "An earlier folder change ({} to {}) is not finished yet. Connect the drives the two are on and restart LUCID so it can finish it, or choose Point at on that Agent and pick the folder it is in now.",
        j.from, j.to
    )
}

fn unreadable_journal(e: &io::Error) -> String {
    format!(
        "LUCID could not read its record of an earlier folder change ({}), so it cannot tell whether one was interrupted. Nothing changed. Choose Point at on the Agent it was for and pick the folder it is in now.",
        code_of(e)
    )
}

fn lock_unknown(e: &io::Error) -> String {
    format!(
        "LUCID could not tell whether another LUCID is changing a folder ({}).",
        code_of(e)
    )
}

/// What [`recover_folder_change`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Recovered {
    /// What was done, and by name every folder and file that was left behind or could not be changed.
    /// It must be shown to the user, and then [`recovery_shown`] called: nothing else tells them.
    pub done: String,
    /// Main's folder followed.
    pub main_moved: bool,
    /// The change that is over, by the id and time in its journal. `None`: it is not, and its journal
    /// stays.
    over: Option<(Option<String>, u64)>,
}

impl Recovered {
    /// An answer about a change that is not over.
    fn told(done: String) -> Recovered {
        Recovered {
            done,
            main_moved: false,
            over: None,
        }
    }
}

/// The user has seen `answer`: a change that is over is forgotten, and new ones may run.
///
/// # Errors
///
/// The journal cannot be read or removed, or the lock not be asked for; the answer comes again at the
/// next start.
pub fn recovery_shown<H: FolderHost>(host: &H, answer: &Recovered) -> io::Result<()> {
    let Some((id, at)) = &answer.over else {
        return Ok(());
    };
    // Whoever has the lock now sees to the journal.
    let Some(_lock) = host.lock()? else {
        return Ok(());
    };
    match host.read_journal()? {
        Some(j) if j.id == *id && j.at == *at => host.write_journal(None),
        _ => Ok(()),
    }
}

/// Whether the folder that holds `p` is not there. An error is "cannot tell".
fn is_parent_missing(p: &str) -> io::Result<bool> {
    Path::new(p)
        .parent()
        .map_or(Ok(false), |dir| look(dir).map(|at| at == There::Nothing))
}

/// What is at the stage folder's place.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Nothing,
    /// Something without this change's mark: not LUCID's to touch.
    Foreign,
    /// This change's, with only the marker in it.
    Marker,
    /// This change's, with the copy in it.
    Copy,
}

/// A folder recovery needs and does not find.
struct Missing {
    what: String,
    /// An empty folder here lets recovery go on when it is gone for good.
    stand_in: String,
}

/// An interrupted change, as the next start finds it.
struct Interrupted<'a, H> {
    host: &'a H,
    j: &'a FolderJournal,
    by_copy: bool,
    /// The stage folder's path.
    stage: String,
    there: Stage,
    /// The copy is at the new folder, though the journal still says `copying`.
    landed: bool,
}

/// At engine start: finishes or undoes a change the last engine was killed in, as the table at the top
/// of this module says. The answer is for the user ([`Recovered::done`]) and comes again at every start
/// until [`recovery_shown`]; what recovery does can run twice. `None`: there was no journal, or something
/// could not be told and the journal stays for the next start.
pub fn recover_folder_change<H: FolderHost>(host: &H) -> Option<Recovered> {
    // Held until recovery is over.
    let lock = host.lock();
    let j = match host.read_journal() {
        Ok(Some(j)) => j,
        Ok(None) => {
            if matches!(lock, Ok(Some(_))) {
                // A stop in the first write leaves a temp file and no journal.
                let _ = host.write_journal(None);
            }
            return None;
        }
        Err(e) => return Some(Recovered::told(unreadable_journal(&e))),
    };
    let running = || Recovered::told(format!("{BUSY_ELSEWHERE_MSG} Nothing was changed."));
    match &lock {
        Ok(Some(_)) => {}
        Ok(None) => return Some(running()),
        Err(e) => {
            return Some(Recovered::told(format!(
                "{} The change from {} to {} was left as it was.",
                lock_unknown(e),
                j.from,
                j.to
            )));
        }
    }
    match maker_of(&j) {
        Maker::Gone => {}
        Maker::Runs => return Some(running()),
        Maker::Unknown => {
            return Some(Recovered::told(format!(
                "LUCID could not tell whether the program that began a folder change from {} to {} still runs. Nothing was changed. Close every LUCID and start it again.",
                j.from, j.to
            )));
        }
    }
    resume(host, &j, &host.places()?)
}

/// The new folder of `j` as the user named it, while that name still leads there; else its real
/// path. On macOS `/tmp/app` is the user's, and `/private/tmp/app` written out is not.
fn named_to(j: &FolderJournal) -> &str {
    j.typed_to
        .as_deref()
        .filter(|typed| resolved_key(typed).ok() == resolved_key(&j.to).ok())
        .unwrap_or(&j.to)
}

/// Finishes or undoes the change of `j`, whose maker is gone.
fn resume<H: FolderHost>(host: &H, j: &FolderJournal, places: &Places) -> Option<Recovered> {
    let (from, to) = (&j.from, &j.to);
    let by_copy = j.phase == JournalPhase::Copying || j.how == Some(How::Copy);
    let stage = stage_for(to);
    let there = by_copy && look(&stage).ok()? != There::Nothing;
    // A path that cannot be resolved is refused below too, but that is "cannot tell".
    resolved_key(to).ok()?;
    // The new folder is judged as it was when the change began.
    let bad = unsafe_folder(named_to(j), places);
    let there = if !there {
        Stage::Nothing
    } else if bad.is_some() || !is_ours(&stage, j.id.as_deref()).ok()? {
        Stage::Foreign
    } else if look(staged(&stage)).ok()? == There::Nothing {
        Stage::Marker
    } else {
        Stage::Copy
    };
    let landed = j.phase == JournalPhase::Copying
        && there == Stage::Marker
        && look(to).ok()? == There::Folder
        && !is_empty_dir(to).ok()?;
    let change = Interrupted {
        host,
        j,
        by_copy,
        stage,
        there,
        landed,
    };
    if let Some(bad) = bad {
        let done = format!(
            "An interrupted folder change was left as it is, because LUCID will not write into {bad}. Look at {from} and {to}.{}",
            change.foreign_stage()
        );
        return Some(change.end(
            Err("an interrupted change was left as it was at start"),
            done,
        ));
    }
    if let Some(missing) = change.missing_folder().ok()? {
        return Some(Recovered::told(change.waits_for(&missing)));
    }
    if change.is_undone() {
        let done = match (change.drop_stage(), change.there) {
            (kept, _) if !kept.is_empty() => kept,
            (_, Stage::Nothing) => format!(" No partial copy was found at {}.", change.stage),
            (_, Stage::Foreign) => change.foreign_stage(),
            (_, Stage::Marker | Stage::Copy) => " The partial copy was removed.".to_owned(),
        };
        return Some(change.end(
            Err("an interrupted copy was undone at start"),
            format!("An interrupted folder change was undone, and {from} is as it was.{done}"),
        ));
    }
    change.go_on(places)
}

impl<H: FolderHost> Interrupted<'_, H> {
    /// Finishes a change whose copy, if it made one, has landed, or says why not.
    fn go_on(&self, places: &Places) -> Option<Recovered> {
        let (j, by_copy) = (self.j, self.by_copy);
        let (from, to) = (&j.from, &j.to);
        let old_there = look(from).ok()? != There::Nothing;
        if j.phase == JournalPhase::Renaming && old_there {
            if look(to).ok()? == There::Folder && !is_empty_dir(to).ok()? {
                let to = named_to(j);
                return Some(self.end(
                Err("an interrupted move was stopped at start"),
                format!(
                    "A move from {from} to {to} was interrupted, and LUCID cannot tell whether it had happened, because both are there. Nothing was changed. Look at both: if your files are at {to}, choose Point at to use it."
                ),
            ));
            }
            return Some(self.end(
                Err("an interrupted move had not started"),
                format!("An interrupted move had not started: {from} is as it was."),
            ));
        }
        let why = if look(to).ok()? != There::Folder {
            Some(format!("there is no folder at {to}"))
        } else if by_copy
            && old_there
            && j.phase != JournalPhase::Committed
            && !still_matches(from, to, j.mode)
        {
            Some(format!(
                "LUCID cannot tell that the copy at {to} still matches {from}"
            ))
        } else {
            None
        };
        if let Some(why) = why {
            let left = [self.both_folders(), self.drop_stage(), self.foreign_stage()].concat();
            return Some(self.end(
            Err("an interrupted change was stopped at start"),
            format!(
                "An interrupted folder change was stopped: {why}, so LUCID's state was left as it is.{left}"
            ),
        ));
        }
        if by_copy && old_there {
            // Best effort, as in the change itself.
            let _ = keep_folder_mode(Path::new(from), Path::new(to));
        }
        self.finish(places)
    }

    /// Records how the change ended. Its journal stays until the user has seen `done`.
    fn end(&self, how: Result<&str, &str>, done: String) -> Recovered {
        let mode = self.j.mode;
        let (Ok(reason) | Err(reason)) = how;
        self.host.audit(&FolderAudit {
            mode,
            ok: how.is_ok(),
            reason: format!("{}: {reason}", mode.as_str()),
        });
        Recovered {
            done,
            main_moved: false,
            over: Some((self.j.id.clone(), self.j.at)),
        }
    }

    /// The copy had not landed.
    fn is_undone(&self) -> bool {
        (self.j.phase == JournalPhase::Copying && !self.landed) || self.there == Stage::Copy
    }

    /// The folder this change needs and does not find, though it may be on a drive that is not
    /// connected. `None`: recovery sees all it needs.
    fn missing_folder(&self) -> io::Result<Option<Missing>> {
        let (from, to) = (&self.j.from, &self.j.to);
        let from_missing = look(from)? == There::Nothing;
        let to_missing = look(to)? == There::Nothing;
        // Until the state is written, a copy is compared with its original.
        let compares = self.by_copy && self.j.phase != JournalPhase::Committed;
        let missing = |what: String, stand_in: &str| {
            Ok(Some(Missing {
                what,
                stand_in: stand_in.to_owned(),
            }))
        };
        // Before the rename: at the new place is the empty folder the user chose.
        let not_moved = self.j.phase == JournalPhase::Renaming
            && look(to)? == There::Folder
            && is_empty_dir(to)?;
        if from_missing
            && (self.is_undone()
                || not_moved
                || (compares && !to_missing && is_parent_missing(from)?))
        {
            return missing(from.clone(), from);
        }
        if from_missing && to_missing {
            return missing(format!("either {from} or {to}"), from);
        }
        if self.by_copy && to_missing && is_parent_missing(to)? {
            let parent = Path::new(to).parent().unwrap_or(Path::new(to));
            return missing(to.clone(), &parent.to_string_lossy());
        }
        Ok(None)
    }

    fn waits_for(&self, missing: &Missing) -> String {
        let FolderJournal { from, to, .. } = self.j;
        let Missing { what, stand_in } = missing;
        let copy = match self.there {
            Stage::Nothing => String::new(),
            Stage::Foreign | Stage::Marker | Stage::Copy => format!(
                " What had been copied is at {}: save what you need from it first.",
                self.stage
            ),
        };
        format!(
            "A folder change from {from} to {to} was interrupted, and LUCID cannot find {what}. Nothing was changed. If it is on a drive that is not connected, connect it and start LUCID again. If it is gone for good, make an empty folder at {stand_in} and start LUCID again.{copy}"
        )
    }

    /// Removes the stage folder when it is this change's. Says so when it is still there.
    fn drop_stage(&self) -> String {
        if matches!(self.there, Stage::Nothing | Stage::Foreign) {
            return String::new();
        }
        let removed = if self.there == Stage::Marker {
            remove_empty_stage(&self.stage)
        } else {
            walk_tree(&self.j.from, &|| false)
                .map_err(|_| io::Error::other("the old folder cannot be read to compare them"))
                .and_then(|listed| remove_stage(&self.stage, &self.j.from, &listed))
        };
        removed.err().map_or_else(String::new, |e| {
            format!(
                " The folder {}, in which LUCID built the copy, could not be removed ({}): look at it and delete it yourself.",
                self.stage,
                code_of(&e)
            )
        })
    }

    fn foreign_stage(&self) -> String {
        if self.there != Stage::Foreign {
            return String::new();
        }
        format!(
            " The folder {} does not carry this change's mark, so it was left alone: look at it, and delete it if it is a partial copy.",
            self.stage
        )
    }

    /// Removes the stage folder and says what is left of the change on disk, by path.
    fn left_behind(&self) -> String {
        [self.old_folder(), self.drop_stage(), self.foreign_stage()].concat()
    }

    /// The places a move by copy may have left its old folder at.
    fn old_places(&self) -> Vec<String> {
        let j = self.j;
        let aside = j.id.as_deref().map(|id| aside_for(&j.from, id));
        let mut all: Vec<String> = std::iter::once(j.from.clone()).chain(aside).collect();
        all.retain(|p| !matches!(look(p), Ok(There::Nothing)));
        all
    }

    /// Says where the files are when LUCID could not finish: any of the folders may be the whole one.
    fn both_folders(&self) -> String {
        let mut all = self.old_places();
        if !matches!(look(&self.j.to), Ok(There::Nothing)) {
            all.push(self.j.to.clone());
        }
        match all.as_slice() {
            [] => String::new(),
            [only] => format!(" What there is of the files is at {only}."),
            _ => format!(
                " Compare {} before you delete any of them.",
                all.join(" and ")
            ),
        }
    }

    /// Says where a finished move left something at its old folder.
    fn old_folder(&self) -> String {
        let FolderJournal { from, to, mode, .. } = self.j;
        if *mode != FolderMode::Move {
            return String::new();
        }
        if !self.by_copy {
            return match look(from) {
                Ok(There::Nothing) => String::new(),
                _ => format!(
                    " Something is at {from} again: look at it, it is not the folder that was moved."
                ),
            };
        }
        if !matches!(is_parent_missing(from), Ok(false)) {
            return format!(
                " LUCID cannot see where the old folder was. When its drive is connected, look for {from} and compare it with {to} before you delete it."
            );
        }
        self.old_places()
            .iter()
            .map(|old| match lacks(to, old) {
                Some(what) => format!(
                    " {to} may not be whole: {what}. The old folder is at {old}: do not delete it before you have what you need from it."
                ),
                None => format!(
                    " What is left of the old folder is at {old}: look at it and delete it yourself."
                ),
            })
            .collect()
    }

    /// The new folder is whole: LUCID's state, git's worktrees and the files follow it.
    fn finish(&self, places: &Places) -> Option<Recovered> {
        let FolderJournal { from, to, mode, .. } = self.j;
        let mut names = vec![(from.as_str(), to.as_str())];
        if let Some(typed) = &self.j.typed {
            names.insert(0, (typed, self.j.typed_to.as_ref().unwrap_or(to)));
        }
        let mut main_moved = false;
        if self.j.phase != JournalPhase::Committed {
            main_moved = commit_state(&names, *mode, self.host, &HashMap::new())
                .ok()?
                .main;
            // From here on the new folder is changed: without this note a second recovery would take
            // that for somebody else's work.
            let mut journal = self.j.clone();
            journal.phase = JournalPhase::Committed;
            journal.how = Some(if self.by_copy { How::Copy } else { How::Rename });
            journal.stage = None;
            self.host.write_journal(Some(&journal)).ok()?;
        }
        let new = new_id();
        let mark = self.j.id.as_deref().unwrap_or(&new);
        let mut done = if *mode == FolderMode::Copy {
            format!("An interrupted copy was finished: it is at {to}.")
        } else {
            format!("An interrupted folder change was finished: LUCID uses {to}.")
        };
        let mut name = |why: &str, all: &[String]| {
            if !all.is_empty() {
                done.extend([" ", why, ": ", &all.join(", "), "."]);
            }
        };
        if *mode == FolderMode::Move {
            name(
                "These git worktrees or submodules may not work any more (`git worktree repair` mends a worktree)",
                &settle_worktrees(from, to, mark).1,
            );
        }
        if self.j.rewrite {
            let failed = repoint_files(to, &names, &places.home, mark).failed;
            name(
                "These files still name the old folder, because LUCID could not write them",
                &failed,
            );
        }
        done.push_str(&self.left_behind());
        let mut recovered = self.end(Ok("an interrupted change was finished at start"), done);
        recovered.main_moved = main_moved;
        if main_moved {
            self.host.restart_main();
        }
        Some(recovered)
    }
}

/// What of `old`, an old folder or the rest of one, is not in `to`.
fn lacks(to: &str, old: &str) -> Option<String> {
    let Ok(all) = walk_tree(old, &|| false) else {
        return Some("the old folder cannot be read to compare them".to_owned());
    };
    all.iter()
        .find(|e| fs::symlink_metadata(at(Path::new(to), &e.rel)).is_err())
        .map(|e| format!("{} is missing", e.rel))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As in a program that is being started, which has a copy of every open file for a moment.
    #[test]
    fn a_dropped_lock_is_free_while_a_copy_of_its_file_is_open() {
        let root = std::env::temp_dir().join(format!("lw-lock-{}", new_id()));
        let file = folder_lock_path(&root);
        let lock = lock_folder_changes(&file).expect("lockable").expect("free");
        assert!(lock_folder_changes(&file).expect("lockable").is_none());
        let copy = lock.0.try_clone().expect("copied");
        drop(lock);
        assert!(lock_folder_changes(&file).expect("lockable").is_some());
        drop(copy);
        fs::remove_dir_all(&root).expect("removed");
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_resolved_and_one_that_leads_nowhere_has_no_real_path() {
        let root = std::env::temp_dir().join(format!("lw-real-{}", new_id()));
        fs::create_dir_all(root.join("dir")).expect("made");
        let root = fs::canonicalize(&root).expect("real");
        let link = |a: &str, b: &str| std::os::unix::fs::symlink(root.join(a), root.join(b));
        link("dir", "via").expect("linked");
        link("gone", "dead").expect("linked");
        let text = |p: PathBuf| p.display().to_string();
        assert_eq!(
            real_path(&text(root.join("via/not/yet"))).expect("real"),
            text(root.join("dir/not/yet"))
        );
        assert!(real_path(&text(root.join("dead"))).is_err());
        fs::remove_dir_all(&root).expect("removed");
    }

    #[cfg(unix)]
    #[test]
    fn a_file_swapped_after_the_listing_is_not_copied() {
        let root = std::env::temp_dir().join(format!("lw-swap-{}", new_id()));
        let (from, to) = (root.join("from"), root.join("to"));
        fs::create_dir_all(&from).expect("made");
        fs::create_dir_all(&to).expect("made");
        fs::write(from.join("a.txt"), "aaaa").expect("written");
        fs::write(root.join("other"), "ssss").expect("written");
        let listed = walk_tree(&from, &|| false).unwrap_or_default();
        let entry = listed.first().expect("listed");
        let was = fs::metadata(from.join("a.txt")).expect("there");
        // Another file under the same name, with the same size and time.
        fs::write(from.join("new"), "bbbb").expect("written");
        File::options()
            .write(true)
            .open(from.join("new"))
            .and_then(|f| f.set_modified(was.modified()?))
            .expect("timed");
        fs::rename(from.join("new"), from.join("a.txt")).expect("swapped");
        let got = copy_file(
            &from.join("a.txt"),
            &to.join("a.txt"),
            entry,
            FolderMode::Copy,
        );
        assert!(
            matches!(got, Err(Fail::Said(why)) if why.contains("changed while it was being copied"))
        );
        // A link in its place is not followed.
        fs::remove_file(from.join("a.txt")).expect("removed");
        std::os::unix::fs::symlink(root.join("other"), from.join("a.txt")).expect("linked");
        let got = copy_file(
            &from.join("a.txt"),
            &to.join("b.txt"),
            entry,
            FolderMode::Copy,
        );
        assert!(got.is_err() && !to.join("b.txt").exists());
        fs::remove_dir_all(&root).expect("removed");
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_sync_the_file_system_does_not_support_is_not_a_failure() {
        for code in [libc::EINVAL, libc::EOPNOTSUPP, libc::EBADF] {
            assert!(
                folder_sync_unsupported(&io::Error::from_raw_os_error(code)),
                "{code}"
            );
        }
        assert!(!folder_sync_unsupported(&io::Error::from_raw_os_error(
            libc::EIO
        )));
    }

    /// The new folder loses a file after it was found whole.
    #[test]
    fn an_original_goes_only_while_its_copy_is_there() {
        let root = std::env::temp_dir().join(format!("lw-originals-{}", new_id()));
        let (old, new) = (root.join("old"), root.join("new"));
        for folder in [&old, &new] {
            fs::create_dir_all(folder.join("d")).expect("made");
            for name in ["a", "d/b", "z"] {
                fs::write(at(folder, name), "text").expect("written");
            }
        }
        let listed = walk_tree(&old, &|| false).unwrap_or_default();
        assert_eq!(listed.len(), 4);
        let names = |folder: &Path| -> Vec<String> {
            let all = walk_tree(folder, &|| false).unwrap_or_default();
            all.into_iter().map(|e| e.rel).collect()
        };
        fs::remove_file(at(&new, "d/b")).expect("removed");
        let kept = remove_originals(&old, &new, &listed, &|_| false);
        assert!(matches!(kept, Err(Fail::Said(why)) if why == "d/b is missing"));
        assert_eq!(names(&old), ["a", "d", "d/b"]);
        // Another size counts only when LUCID did not write the file.
        fs::write(at(&new, "d/b"), "longer text").expect("written");
        let listed = walk_tree(&old, &|| false).unwrap_or_default();
        let kept = remove_originals(&old, &new, &listed, &|_| false);
        assert!(matches!(kept, Err(Fail::Said(why)) if why == "d/b is missing"));
        assert!(remove_originals(&old, &new, &listed, &|rel| rel == "d/b").is_ok());
        assert!(!old.exists());
        assert_eq!(names(&new), ["a", "d", "d/b", "z"]);
        fs::remove_dir_all(&root).expect("removed");
    }
}
