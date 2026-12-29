// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The collector behind the Reports panel's multi-repo option (port of `desktop/repo_collect.ts`,
//! P-REPORT.9).
//!
//! It lists the candidate repos, adds new ones and, for the ones picked, asks each remote what is new,
//! reads recent commits across branches and, on GitHub with a signed-in `gh`, the pull requests. Every
//! network reach-out leaves a security event. The output goes to [`crate::repo_activity`].
//!
//! Nothing is fetched into the user's repository, and nothing in it is
//! written. The remote's URL is read from it once; LUCID fetches that URL into a bare repository of
//! its own (`OwnRepo`), with its own settings and no hooks, and reads the remote's branches there. It
//! lives in a private folder under `ReportHost::fetch_dir` for as long as one repo of one report is
//! read, and is then removed; one that a killed engine left is removed by a later report. A fetch takes
//! commits only where the server can leave out the files, at most as many per branch as a report reads,
//! and is bounded in time and size.
//!
//! A listed repo's own files and settings are not trusted: git runs with hooks, the file-system
//! monitor and signature display off, and reading history opens no transport.
//!
//! Calls block; git and gh runs are bounded in time and output.

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::hash::{BuildHasher, Hasher, RandomState};
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use lucid_base::child::run_bounded;
use lucid_base::exe_path::{is_executable, program_path};
use serde::Serialize;
use serde_json::Value;

use crate::agent_folder::is_id;
use crate::git_broker::w;
use crate::js::{js_number, js_number_to_string, js_trim, parse_json_lenient};
use crate::repo_activity::{
    BranchLog, GapKind, PrStatus, RemoteRef, RepoActivity, RepoGap, RepoRaw, build_repo_activity,
    parse_remote_url, without_user_info,
};

/// The report periods the panel offers, in days.
pub const REPORT_PERIODS: [u32; 3] = [7, 14, 30];

const MAX_COMMITS_PER_BRANCH: &str = "500";
const MAX_BRANCHES: usize = 8;
const MAX_TRACKED: usize = 20;
const FETCH_TIMEOUT: Duration = Duration::from_secs(25);
const GIT_TIMEOUT: Duration = Duration::from_secs(8);
const GH_AUTH_TIMEOUT: Duration = Duration::from_secs(6);
const GH_AUTH_TTL: Duration = Duration::from_secs(60);
const MAX_OUTPUT: u64 = 16 * 1024 * 1024;
/// The most a fetch may bring.
const MAX_FETCH: u64 = 256 * 1024 * 1024;
/// When a fetch folder is surely left over: a report reads for minutes at most.
const FETCH_LEFTOVER: Duration = Duration::from_hours(1);
const FETCH_PREFIX: &str = "fetch-";
const PR_FIELDS: &str = "number,title,author,state,url,updatedAt,mergedAt";

/// `raw` when it is an offered period, else 7.
pub fn report_period(raw: f64) -> u32 {
    REPORT_PERIODS
        .into_iter()
        .find(|&days| f64::from(days).total_cmp(&raw).is_eq())
        .unwrap_or(7)
}

/// Year, month and day of a day counted from 1970-01-01 (Howard Hinnant's `civil_from_days`).
fn civil_date(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(month <= 2), month, day)
}

/// `YYYY-MM-DD` (UTC) of the day `days` before `now`: the start of the period.
pub fn period_start(days: u32, now: SystemTime) -> String {
    let seconds = now.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let day = i64::try_from(seconds / 86_400).unwrap_or(0) - i64::from(days);
    let (year, month, day) = civil_date(day);
    format!("{year:04}-{month:02}-{day:02}")
}

/// A repo the user can put in a report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct ReportRepo {
    /// Folder.
    pub path: String,
    /// Folder name.
    pub name: String,
    /// Holds a `.git`.
    pub is_git: bool,
    /// The `origin` URL, without user info.
    pub remote_url: String,
    /// Its host.
    pub host: String,
    /// GitHub.
    #[serde(rename = "isGitHub")]
    pub is_git_hub: bool,
    /// Unix seconds of the newest commit on any branch; 0 if unknown.
    pub last_active: u64,
}

/// What a report collects.
#[derive(Debug, Clone, Copy, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct CollectOptions {
    /// Sync remotes, unless a selection says otherwise.
    pub fetch: bool,
    /// List pull requests, unless a selection says otherwise.
    pub prs: bool,
    /// The period in days (see [`report_period`]).
    pub since_days: f64,
}

/// One picked repo.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct RepoSelection {
    /// Folder.
    pub path: String,
    /// Overrides [`CollectOptions::fetch`].
    pub fetch: Option<bool>,
    /// Overrides [`CollectOptions::prs`].
    pub prs: Option<bool>,
}

/// One security event: metadata only, never a raw URL.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct SecurityEvent {
    /// `egress`.
    pub category: &'static str,
    /// `report_fetch` or `report_pr_list`.
    #[serde(rename = "type")]
    pub kind: &'static str,
    /// `allow`.
    pub decision: &'static str,
    /// `info`.
    pub severity: &'static str,
    /// `git` or `gh`.
    pub tool: &'static str,
    /// Host and outcome.
    pub reason: String,
}

/// What the collector did for a repo after a reach-out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct ReachoutOutcome {
    /// A fetch was run.
    pub fetched: bool,
    /// It worked.
    pub fetch_ok: bool,
    /// The PR list.
    pub pr_status: PrStatus,
}

/// The 0 to 2 events of one repo's reach-outs. A skipped PR list reached nothing.
pub fn reachout_audit_events(remote: &RemoteRef, outcome: ReachoutOutcome) -> Vec<SecurityEvent> {
    let event = |kind, tool, reason| SecurityEvent {
        category: "egress",
        kind,
        decision: "allow",
        severity: "info",
        tool,
        reason,
    };
    let result = |ok: bool| if ok { "ok" } else { "failed" };
    let mut events = Vec::new();
    if outcome.fetched {
        let target = if remote.host.is_empty() {
            "(local/unparsed remote)"
        } else {
            &remote.host
        };
        let reason = format!("report: git fetch {target} ({})", result(outcome.fetch_ok));
        events.push(event("report_fetch", "git", reason));
    }
    if matches!(outcome.pr_status, PrStatus::Ok | PrStatus::Error) {
        let host = if remote.host.is_empty() {
            "github.com"
        } else {
            &remote.host
        };
        let reason = format!(
            "report: gh pr list {host} ({})",
            result(outcome.pr_status == PrStatus::Ok)
        );
        events.push(event("report_pr_list", "gh", reason));
    }
    events
}

fn find_program(name: &str) -> Option<PathBuf> {
    let env: HashMap<String, String> = std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .collect();
    let platform = if cfg!(windows) {
        "win32"
    } else if cfg!(target_os = "macos") {
        "darwin"
    } else {
        "linux"
    };
    program_path(name, &env, platform, is_executable).map(PathBuf::from)
}

/// What the collector needs from the engine: the settings, `cloneRepo` (`desktop/workspace.ts`) and
/// the audit sink.
pub trait ReportHost {
    /// The git executable, as a full path.
    fn git(&self) -> Option<PathBuf> {
        find_program("git")
    }
    /// The GitHub CLI, as a full path.
    fn gh(&self) -> Option<PathBuf> {
        find_program("gh")
    }
    /// The folder Main works in.
    fn current_workspace(&self) -> String;
    /// Recent folders.
    fn recent_workspaces(&self) -> Vec<String>;
    /// Repos tracked for reports only.
    fn report_repos(&self) -> Vec<String>;
    /// Changes [`ReportHost::report_repos`] in one step: `change` gets the list as it is now, no other
    /// writer of the settings gets in between, and the result is stored. `change` may run again on a
    /// newer list; it calls nothing of the host.
    ///
    /// # Errors
    /// The settings cannot be read or written; they are as they were.
    fn update_report_repos(&self, change: &mut dyn FnMut(&mut Vec<String>)) -> io::Result<()>;
    /// The folder LUCID keeps its own repositories in while a report is made ([`report_fetch_dir`]).
    /// Nothing else goes there. `None`: no home folder, so nothing is fetched.
    fn fetch_dir(&self) -> Option<PathBuf>;
    /// The most bytes one fetch may bring.
    fn fetch_limit(&self) -> u64 {
        MAX_FETCH
    }
    /// Clones `url` (an `https://`, `git@` or `ssh://` URL) and returns the folder.
    ///
    /// # Errors
    /// The sentence for the user.
    fn clone_repo(&self, url: &str) -> Result<String, String>;
    /// Records one security event.
    fn emit(&self, event: &SecurityEvent);
}

/// Where the engine lets reports fetch ([`ReportHost::fetch_dir`]).
pub fn report_fetch_dir(home: &Path) -> PathBuf {
    home.join(".omp").join("lucid-report-fetch")
}

// ── git ─────────────────────────────────────────────────────────────────────────────────────────────

/// The repository a git run is for.
#[derive(Clone, Copy)]
enum Place<'a> {
    /// A listed repo: its files and settings are not trusted.
    Listed(&'a str),
    /// LUCID's own.
    Own(&'a OwnRepo),
}

/// Inherited `GIT_*` variables that say how the user reaches a remote or where the user's own settings
/// are. Every other one could point git at another repository or setting.
const KEPT_GIT_VARS: [&str; 12] = [
    "GIT_ASKPASS",
    "GIT_CONFIG_GLOBAL",
    "GIT_CONFIG_NOSYSTEM",
    "GIT_CONFIG_SYSTEM",
    "GIT_PROXY_SSL_CAINFO",
    "GIT_SSH",
    "GIT_SSH_COMMAND",
    "GIT_SSH_VARIANT",
    "GIT_SSL_CAINFO",
    "GIT_SSL_CAPATH",
    "GIT_SSL_CERT",
    "GIT_SSL_KEY",
];

fn is_dropped_var(name: &OsStr) -> bool {
    let name = name.to_string_lossy().to_ascii_uppercase();
    name.starts_with("GIT_") && !KEPT_GIT_VARS.contains(&name.as_str())
}

/// Takes out of `command`'s environment what would point its git elsewhere.
pub fn drop_git_vars(command: &mut Command) {
    for (name, _) in std::env::vars_os().filter(|(name, _)| is_dropped_var(name)) {
        command.env_remove(name);
    }
}

/// gh, which runs git itself.
fn gh_command(gh: &Path) -> Command {
    let mut command = Command::new(gh);
    drop_git_vars(&mut command);
    command
}

/// git for `place` with everything a repo's settings could start on their own turned off. It answers
/// for that repository only, never for one a parent folder holds.
fn git_command(git: &Path, place: Place<'_>) -> Command {
    let no_hooks = if cfg!(windows) {
        "core.hooksPath=NUL"
    } else {
        "core.hooksPath=/dev/null"
    };
    let mut command = Command::new(git);
    for setting in [
        no_hooks,
        "core.fsmonitor=false",
        "log.showSignature=false",
        "maintenance.auto=false",
        "gc.auto=0",
    ] {
        command.args(["-c", setting]);
    }
    command.arg("--no-pager");
    drop_git_vars(&mut command);
    command
        // No helper program a URL names. Git reads no `protocol.*` setting, the user's included, once
        // this is set.
        .env("GIT_ALLOW_PROTOCOL", "https:http:ssh:git:file")
        // A partial clone fetches nothing on its own. A local remote's git inherits both.
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_TERMINAL_PROMPT", "0");
    match place {
        Place::Listed(repo) => {
            command.current_dir(repo);
            let real = fs::canonicalize(repo);
            let real = real.as_deref().unwrap_or(Path::new(repo));
            if let Some(parent) = real.parent() {
                command.env("GIT_CEILING_DIRECTORIES", parent);
            }
        }
        Place::Own(own) => {
            command.current_dir(&own.0).env("GIT_DIR", &own.0);
        }
    }
    command
}

fn text_of(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

/// The output of a run that exited 0.
fn output_of(command: Command, timeout: Duration) -> io::Result<Option<String>> {
    let done = run_bounded(command, timeout, MAX_OUTPUT)?;
    Ok((done.code == Some(0)).then(|| text_of(done.stdout)))
}

/// Git could not answer: not the same as "nothing there".
struct Unread;

/// Reading what is already there: no transport may be opened, so a partial clone fetches nothing.
/// `None` is git's "no" (exit 1).
fn read(git: &Path, place: Place<'_>, args: &[&str]) -> Result<Option<String>, Unread> {
    let mut command = git_command(git, place);
    command.args(args).env("GIT_ALLOW_PROTOCOL", "none");
    let done = run_bounded(command, GIT_TIMEOUT, MAX_OUTPUT).map_err(|_| Unread)?;
    match done.code {
        Some(0) => Ok(Some(text_of(done.stdout))),
        Some(1) => Ok(None),
        _ => Err(Unread),
    }
}

/// A bare repository of LUCID's own, in a private folder that is removed when this is dropped.
struct OwnRepo(PathBuf);

impl Drop for OwnRepo {
    fn drop(&mut self) {
        // One that stays is removed by a later report.
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl OwnRepo {
    /// `like`: the listed repo, whose object format it must share to fetch the same history.
    fn make(git: &Path, within: &Path, like: Place<'_>) -> Option<OwnRepo> {
        fs::create_dir_all(within).ok()?;
        remove_leftovers(within);
        let id = RandomState::new().build_hasher().finish();
        let folder = within.join(format!("{FETCH_PREFIX}{id:016x}"));
        let mut options = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut options, 0o700);
        #[cfg(not(unix))]
        let _ = &mut options;
        options.create(&folder).ok()?;
        let own = OwnRepo(folder);
        let format = read(git, like, &["rev-parse", "--show-object-format"]);
        let mut command = git_command(git, Place::Own(&own));
        // An empty template: no hooks and no settings but git's own.
        command.args(["init", "--quiet", "--bare", "--template="]);
        if matches!(format, Ok(Some(format)) if js_trim(&format) == "sha256") {
            command.arg("--object-format=sha256");
        }
        output_of(command, GIT_TIMEOUT).ok()??;
        Some(own)
    }
}

/// Removes the repositories a killed engine left, by their name and age.
fn remove_leftovers(within: &Path) {
    for entry in fs::read_dir(within).into_iter().flatten().flatten() {
        let old = entry.metadata().is_ok_and(|m| {
            m.is_dir()
                && m.modified()
                    .is_ok_and(|at| at.elapsed().is_ok_and(|age| age > FETCH_LEFTOVER))
        });
        let ours = |name: &str| name.strip_prefix(FETCH_PREFIX).is_some_and(is_id);
        if old && entry.file_name().to_str().is_some_and(ours) {
            // The next report tries again.
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

/// The bytes under `folder`. Links are not followed.
fn size_of(folder: &Path) -> u64 {
    fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| match entry.metadata() {
            Ok(m) if m.is_dir() => size_of(&entry.path()),
            Ok(m) => m.len(),
            Err(_) => 0,
        })
        .fold(0, u64::saturating_add)
}

/// No file `command` writes may pass `max` bytes: a fetch writes one pack.
#[cfg(unix)]
fn limit_files(command: &mut Command, max: u64) {
    use std::os::unix::process::CommandExt;
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `limit` is a valid, writable rlimit for the length of the call.
    if unsafe { libc::getrlimit(libc::RLIMIT_FSIZE, &raw mut limit) } != 0 {
        return;
    }
    limit.rlim_cur = max.min(limit.rlim_max);
    let set = move || {
        // SAFETY: setrlimit is async-signal-safe and only reads `limit`, which the closure owns.
        if unsafe { libc::setrlimit(libc::RLIMIT_FSIZE, &raw const limit) } == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    };
    // SAFETY: between fork and exec the closure makes one async-signal-safe call, allocates nothing
    // and takes no lock.
    unsafe { command.pre_exec(set) };
}

/// `url` as git reads it in `repo`, for a git that runs elsewhere: a relative folder is made absolute.
fn from_anywhere(url: &str, repo: &str) -> OsString {
    let head = url.split('/').next().unwrap_or_default();
    let drive =
        cfg!(windows) && matches!(head.as_bytes(), [d, b':', ..] if d.is_ascii_alphabetic());
    if head.contains(':') && !drive {
        return url.into();
    }
    Path::new(repo).join(url).into_os_string()
}

/// Fetches the branches at `url`, `origin` of `repo`, into a repository of LUCID's own. `Err`: why not,
/// and whether a fetch was run.
fn fetch<H: ReportHost>(
    host: &H,
    git: &Path,
    repo: &str,
    url: &str,
) -> Result<OwnRepo, (bool, String)> {
    let own = host
        .fetch_dir()
        .filter(|dir| dir.is_absolute())
        .and_then(|dir| OwnRepo::make(git, &dir, Place::Listed(repo)))
        .ok_or_else(|| {
            let why = "not fetched: LUCID could not make its own repository for it";
            (false, why.to_owned())
        })?;
    let max = host.fetch_limit();
    let mut command = git_command(git, Place::Own(&own));
    command
        // One pack, so the bound on a file bounds the fetch.
        .args(["-c", "fetch.unpackLimit=1"])
        .args(["fetch", "--quiet", "--no-tags", "--no-write-fetch-head"])
        .args(["--no-recurse-submodules", "--no-auto-gc", "--refmap="])
        // As deep as a branch's log is read, and without files where the server can do that.
        .arg(format!("--depth={MAX_COMMITS_PER_BRANCH}"))
        .args(["--filter=tree:0", "lucid"])
        .arg("+refs/heads/*:refs/remotes/origin/*")
        // Not an argument: every program on the machine can read those, and a URL may hold a token.
        .env("GIT_CONFIG_COUNT", "1")
        .env("GIT_CONFIG_KEY_0", "remote.lucid.url")
        .env("GIT_CONFIG_VALUE_0", from_anywhere(url, repo));
    #[cfg(unix)]
    limit_files(&mut command, max);
    let done = output_of(command, FETCH_TIMEOUT);
    if size_of(&own.0) >= max {
        let why = "the remote is larger than LUCID fetches for a report";
        return Err((true, why.to_owned()));
    }
    match done {
        Ok(Some(_)) => Ok(own),
        Err(e) if e.kind() == io::ErrorKind::TimedOut => {
            Err((true, "git fetch timed out".to_owned()))
        }
        _ => Err((true, "git fetch failed".to_owned())),
    }
}

/// The URL of `origin`; `None` when there is no such remote.
fn remote_url(git: &Path, repo: &str) -> Result<Option<String>, Unread> {
    let place = Place::Listed(repo);
    // Git's exit code for "no such remote" is not the same in every version; the setting's is.
    let set = read(git, place, &["config", "--get-all", "remote.origin.url"])?;
    if set.is_none() {
        return Ok(None);
    }
    let url = read(git, place, &["remote", "get-url", "origin"])?.ok_or(Unread)?;
    Ok(Some(js_trim(&url).to_owned()).filter(|url| !url.is_empty()))
}

fn last_commit_epoch(git: &Path, repo: &str) -> u64 {
    let out = read(
        git,
        Place::Listed(repo),
        &[
            "for-each-ref",
            "--sort=-committerdate",
            "--count=1",
            "--format=%(committerdate:unix)",
            "refs/heads",
            "refs/remotes",
        ],
    );
    let seconds = js_number(&out.ok().flatten().unwrap_or_default());
    js_number_to_string(seconds).parse().unwrap_or(0)
}

/// A branch and the repository its history is read from.
struct Branch<'a> {
    /// Unix seconds of its last commit.
    at: i64,
    /// The full ref name.
    full: String,
    place: Place<'a>,
}

impl Branch<'_> {
    /// `main`, or `origin/main` and `true`.
    fn name(&self) -> (&str, bool) {
        match self.full.strip_prefix("refs/heads/") {
            Some(name) => (name, false),
            None => (
                self.full
                    .strip_prefix("refs/remotes/")
                    .unwrap_or(&self.full),
                true,
            ),
        }
    }
}

fn branches<'a>(git: &Path, place: Place<'a>, under: &[&str]) -> Result<Vec<Branch<'a>>, Unread> {
    let mut args = vec!["for-each-ref", "--format=%(committerdate:unix) %(refname)"];
    args.extend(under);
    let refs = read(git, place, &args)?.ok_or(Unread)?;
    Ok(refs
        .lines()
        .filter_map(|line| line.split_once(' '))
        // The remote's HEAD is no branch of its own.
        .filter(|(_, full)| !full.ends_with("/HEAD"))
        .map(|(at, full)| Branch {
            at: at.parse().unwrap_or(0),
            full: full.to_owned(),
            place,
        })
        .collect())
}

fn gap(what: GapKind, text: impl Into<String>) -> RepoGap {
    RepoGap {
        what,
        text: text.into(),
    }
}

/// The most recently committed branches (local heads and `origin`), a head hiding its remote twin.
/// `origin`'s are read from `own` when it was fetched. What cannot be read is named in `gaps`.
fn branch_commits(
    git: &Path,
    repo: &str,
    own: Option<&OwnRepo>,
    since: &str,
    gaps: &mut Vec<RepoGap>,
) -> Vec<BranchLog> {
    const HEADS: &str = "refs/heads";
    const ORIGIN: &str = "refs/remotes/origin";
    let here = Place::Listed(repo);
    let sources: &[(Place<'_>, &[&str])] = match own {
        Some(own) => &[(here, &[HEADS]), (Place::Own(own), &[ORIGIN])],
        None => &[(here, &[HEADS, ORIGIN])],
    };
    let mut all = Vec::new();
    for (place, under) in sources {
        match branches(git, *place, under) {
            Ok(some) => all.extend(some),
            Err(Unread) => gaps.push(gap(GapKind::Branches, "its branches")),
        }
    }
    all.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| a.full.cmp(&b.full)));
    let mut local = HashSet::new();
    let picked: Vec<&Branch<'_>> = all
        .iter()
        .filter(|branch| match branch.name() {
            (name, true) => !name
                .strip_prefix("origin/")
                .is_some_and(|twin| local.contains(twin)),
            (name, false) => local.insert(name),
        })
        .take(MAX_BRANCHES)
        .collect();
    let since = format!("--since={since}");
    // One commit has one short id in both repositories, so it is counted once.
    let head = read(git, here, &["rev-parse", "--short", "HEAD"]);
    let length = match &head {
        Ok(Some(id)) => js_trim(id).len(),
        _ => 7,
    };
    let abbrev = format!("--abbrev={length}");
    let read_log = |branch: &Branch<'_>| {
        read(
            git,
            branch.place,
            &[
                "log",
                &since,
                "-n",
                MAX_COMMITS_PER_BRANCH,
                &abbrev,
                "--pretty=format:%h%x1f%an%x1f%ad%x1f%s",
                "--date=short",
                &branch.full,
                "--",
            ],
        )
        .and_then(|log| log.ok_or(Unread))
    };
    let logs: Vec<_> = std::thread::scope(|scope| {
        let logs: Vec<_> = picked
            .iter()
            .map(|branch| scope.spawn(|| read_log(branch)))
            .collect();
        logs.into_iter()
            .map(|log| log.join().expect("git log thread panicked"))
            .collect()
    });
    picked
        .into_iter()
        .zip(logs)
        .filter_map(|(branch, log)| {
            let (name, remote) = branch.name();
            let Ok(log) = log else {
                gaps.push(gap(GapKind::Log, format!("the log of {name}")));
                return None;
            };
            (!js_trim(&log).is_empty()).then(|| BranchLog {
                branch: name.to_owned(),
                remote,
                log,
            })
        })
        .collect()
}

/// The diff of the period on the checked-out branch: from its last commit before `since` (or, when
/// the whole history is newer, the empty tree) to `HEAD`. Numstat and name-status.
fn window_diff(git: &Path, repo: &str, since: &str) -> Result<(String, String), Unread> {
    let read = |args: &[&str]| read(git, Place::Listed(repo), args);
    if read(&["rev-parse", "--verify", "-q", "HEAD"])?.is_none() {
        return Ok((String::new(), String::new()));
    }
    let before = format!("--before={since}");
    let mut base = read(&["rev-list", "-1", &before, "HEAD"])?.ok_or(Unread)?;
    if js_trim(&base).is_empty() {
        // The empty tree's id in this repo's object format: git's stdin is empty.
        base = read(&["hash-object", "-t", "tree", "--stdin"])?.ok_or(Unread)?;
    }
    let base = js_trim(&base);
    let diff = |what| {
        let args = ["diff", "--no-ext-diff", "--no-textconv", what, base, "HEAD"];
        read(&args)?.ok_or(Unread)
    };
    Ok((diff("--numstat")?, diff("--name-status")?))
}

// ── repos ───────────────────────────────────────────────────────────────────────────────────────────

fn without_trailing_separators(p: &str) -> &str {
    p.trim_end_matches(['/', '\\'])
}

fn is_git_repo(p: &str) -> bool {
    Path::new(p).join(".git").exists()
}

fn ws_name(p: &str) -> String {
    let stripped = without_trailing_separators(p);
    let name = if cfg!(windows) {
        w::basename(stripped)
    } else {
        stripped.rsplit('/').next().unwrap_or_default().to_owned()
    };
    if name.is_empty() { p.to_owned() } else { name }
}

/// The candidate repos, deduplicated and still there: the current folder, the recent ones and the
/// report-only list.
pub fn report_repo_paths<H: ReportHost>(host: &H) -> Vec<String> {
    let mut seen = HashSet::new();
    std::iter::once(host.current_workspace())
        .chain(host.recent_workspaces())
        .chain(host.report_repos())
        .filter(|p| {
            let key = without_trailing_separators(p);
            !key.is_empty() && Path::new(p).exists() && seen.insert(key.to_owned())
        })
        .collect()
}

fn describe(git: Option<&Path>, path: String) -> ReportRepo {
    let is_git = is_git_repo(&path);
    let (url, last_active) = match git {
        Some(git) if is_git => (
            remote_url(git, &path).ok().flatten().unwrap_or_default(),
            last_commit_epoch(git, &path),
        ),
        _ => (String::new(), 0),
    };
    let remote = parse_remote_url(&url);
    ReportRepo {
        name: ws_name(&path),
        path,
        is_git,
        remote_url: without_user_info(&url),
        host: remote.host,
        is_git_hub: remote.is_git_hub,
        last_active,
    }
}

/// The repos of the picker, read concurrently.
///
/// # Panics
///
/// A reader thread panicked.
pub fn list_report_repos<H: ReportHost>(host: &H) -> Vec<ReportRepo> {
    let git = host.git().filter(|g| g.is_absolute());
    let git = git.as_deref();
    let paths = report_repo_paths(host);
    std::thread::scope(|scope| {
        let repos: Vec<_> = paths
            .into_iter()
            .map(|path| scope.spawn(move || describe(git, path)))
            .collect();
        repos
            .into_iter()
            .map(|repo| repo.join().expect("repo thread panicked"))
            .collect()
    })
}

/// Tracks a repo for reports (a local path, or a URL to clone). The workspace does not change.
///
/// # Errors
///
/// The sentence for the user.
pub fn add_report_repo<H: ReportHost>(host: &H, path: &str, url: &str) -> Result<(), String> {
    let (path, url) = (js_trim(path), js_trim(url));
    let target = if !url.is_empty() {
        if !["https://", "http://", "git@", "ssh://"]
            .iter()
            .any(|scheme| url.starts_with(scheme))
        {
            return Err("Enter an https:// or git@ repo URL.".to_owned());
        }
        match host.clone_repo(url) {
            Ok(folder) if !folder.is_empty() => folder,
            Ok(_) => return Err("clone failed".to_owned()),
            Err(why) if why.is_empty() => return Err("clone failed".to_owned()),
            Err(why) => return Err(why),
        }
    } else if path.is_empty() {
        return Err("Enter a local repo path or a clone URL.".to_owned());
    } else if !Path::new(path).exists() {
        return Err("That path does not exist.".to_owned());
    } else if !is_git_repo(path) {
        return Err("That folder is not a git repository.".to_owned());
    } else {
        path.to_owned()
    };
    let key = without_trailing_separators(&target).to_owned();
    host.update_report_repos(&mut |repos| {
        repos.retain(|p| without_trailing_separators(p) != key);
        repos.insert(0, target.clone());
        repos.truncate(MAX_TRACKED);
    })
    .map_err(|e| e.to_string())
}

// ── the collection ──────────────────────────────────────────────────────────────────────────────────

/// The engine's collector: remembers for a minute whether `gh` is signed in.
#[derive(Debug, Default)]
pub struct ReportCollector {
    gh_signed_in: Mutex<Option<(Instant, bool)>>,
}

/// What one collection shares.
struct Run<'a, H> {
    host: &'a H,
    git: Option<PathBuf>,
    options: CollectOptions,
    since: String,
}

impl ReportCollector {
    /// Whether `gh` is there and signed in; asked at most once a minute.
    ///
    /// # Panics
    ///
    /// The cache lock is poisoned.
    pub fn gh_available<H: ReportHost>(&self, host: &H) -> bool {
        let cache = || self.gh_signed_in.lock().expect("gh cache lock poisoned");
        if let Some((at, ok)) = *cache()
            && at.elapsed() < GH_AUTH_TTL
        {
            return ok;
        }
        let asked = Instant::now();
        let ok = host.gh().filter(|gh| gh.is_absolute()).is_some_and(|gh| {
            let mut command = gh_command(&gh);
            command.args(["auth", "status"]);
            run_bounded(command, GH_AUTH_TIMEOUT, MAX_OUTPUT).is_ok_and(|done| done.code == Some(0))
        });
        *cache() = Some((asked, ok));
        ok
    }

    /// Open PRs and every PR merged in the period. A merged list that cannot be read is named in
    /// `gaps`.
    fn prs<H: ReportHost>(
        &self,
        run: &Run<'_, H>,
        selection: &RepoSelection,
        remote: &RemoteRef,
        gaps: &mut Vec<RepoGap>,
    ) -> (Option<String>, PrStatus) {
        let repo = selection.path.as_str();
        if !selection.prs.unwrap_or(run.options.prs) {
            return (None, PrStatus::SkippedOff);
        }
        if !remote.is_git_hub {
            return (None, PrStatus::SkippedNonhub);
        }
        let gh = run.host.gh().filter(|_| self.gh_available(run.host));
        let Some(gh) = gh else {
            return (None, PrStatus::SkippedUnauthed);
        };
        let list = |args: &[&str]| {
            let mut command = gh_command(&gh);
            command
                .current_dir(repo)
                .args(["pr", "list"])
                .args(args)
                .args(["--json", PR_FIELDS]);
            // Anything but a list is no answer.
            output_of(command, FETCH_TIMEOUT).ok().flatten().and_then(
                |out| match parse_json_lenient(&out) {
                    Some(Value::Array(all)) => Some(all),
                    _ => None,
                },
            )
        };
        let merged_since = format!("merged:>={}", run.since);
        let (open, merged) = std::thread::scope(|scope| {
            let merged = scope.spawn(|| {
                list(&[
                    "--state",
                    "merged",
                    "--search",
                    &merged_since,
                    "--limit",
                    "100",
                ])
            });
            let open = list(&["--state", "open", "--limit", "30"]);
            (open, merged.join().expect("gh thread panicked"))
        });
        let Some(mut all) = open else {
            return (None, PrStatus::Error);
        };
        match merged {
            Some(merged) => all.extend(merged),
            None => gaps.push(gap(GapKind::Log, "the merged pull requests")),
        }
        (Some(Value::Array(all).to_string()), PrStatus::Ok)
    }

    fn one<H: ReportHost>(&self, run: &Run<'_, H>, selection: &RepoSelection) -> RepoActivity {
        let repo = selection.path.as_str();
        let mut raw = RepoRaw {
            label: ws_name(repo),
            path: repo.to_owned(),
            remote_url: String::new(),
            fetch_ok: false,
            fetch_reason: None,
            branch_logs: Vec::new(),
            numstat: String::new(),
            name_status: String::new(),
            pr_json: None,
            pr_status: PrStatus::SkippedOff,
            not_read: None,
            gaps: Vec::new(),
        };
        if !Path::new(repo).exists() || !is_git_repo(repo) {
            raw.fetch_reason = Some("not a git repository".to_owned());
            return build_repo_activity(&raw);
        }
        let Some(git) = run.git.as_deref() else {
            raw.fetch_reason = Some("git is not installed".to_owned());
            return build_repo_activity(&raw);
        };
        let Ok(url) = remote_url(git, repo) else {
            raw.not_read = Some("its git settings could not be read".to_owned());
            return build_repo_activity(&raw);
        };
        raw.remote_url = url.unwrap_or_default();
        let mut gaps = Vec::new();
        let remote = parse_remote_url(&raw.remote_url);
        let has_remote = !raw.remote_url.is_empty();
        let mut fetched = false;
        let mut own = None;
        if has_remote && selection.fetch.unwrap_or(run.options.fetch) {
            match fetch(run.host, git, repo, &raw.remote_url) {
                Ok(repo) => (fetched, raw.fetch_ok, own) = (true, true, Some(repo)),
                Err((ran, why)) => (fetched, raw.fetch_reason) = (ran, Some(why)),
            }
        } else if has_remote {
            raw.fetch_ok = true;
        } else {
            raw.fetch_reason = Some("no remote configured".to_owned());
        }
        raw.branch_logs = branch_commits(git, repo, own.as_ref(), &run.since, &mut gaps);
        drop(own);
        match window_diff(git, repo, &run.since) {
            Ok(diff) => (raw.numstat, raw.name_status) = diff,
            Err(Unread) => gaps.push(gap(GapKind::Diff, "the changed files")),
        }
        (raw.pr_json, raw.pr_status) = self.prs(run, selection, &remote, &mut gaps);
        raw.gaps = gaps;
        let outcome = ReachoutOutcome {
            fetched,
            fetch_ok: raw.fetch_ok,
            pr_status: raw.pr_status,
        };
        for event in reachout_audit_events(&remote, outcome) {
            run.host.emit(&event);
        }
        build_repo_activity(&raw)
    }

    /// Collects, read-only, the activity of each picked repo. Fail-soft per repo: a failed fetch
    /// still gives local history, and a bad folder a labeled empty entry.
    ///
    /// # Panics
    ///
    /// A reader thread panicked.
    pub fn collect_repo_activity<H: ReportHost>(
        &self,
        host: &H,
        selection: &[RepoSelection],
        options: CollectOptions,
    ) -> Vec<RepoActivity> {
        let run = Run {
            host,
            git: host.git().filter(|g| g.is_absolute()),
            options,
            since: period_start(report_period(options.since_days), SystemTime::now()),
        };
        selection.iter().map(|s| self.one(&run, s)).collect()
    }
}
