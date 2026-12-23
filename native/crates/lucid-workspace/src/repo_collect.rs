// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The collector behind the Reports panel's multi-repo option (port of `desktop/repo_collect.ts`,
//! P-REPORT.9).
//!
//! It lists the candidate repos, adds new ones and, for the ones picked, syncs each remote read-only
//! (`git fetch`: no working-tree change), reads recent commits across branches and, on GitHub with a
//! signed-in `gh`, the pull requests. Every network reach-out leaves a security event. The output
//! goes to [`crate::repo_activity`].
//!
//! A listed repo's own files and settings are not trusted: git runs with hooks, the file-system
//! monitor and signature display off, reading history opens no transport, and a repo whose settings
//! hold anything but plain ones is not fetched.
//!
//! Calls block; git and gh runs are bounded in time and output.

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use lucid_base::child::run_bounded;
use lucid_base::exe_path::{is_executable, program_path};
use regex::Regex;
use serde::Serialize;
use serde_json::Value;

use crate::git_broker::{refused_config_key, w};
use crate::js::{js_number, js_number_to_string, js_trim, parse_json_lenient};
use crate::repo_activity::{
    BranchLog, PrStatus, RemoteRef, RepoActivity, RepoRaw, build_repo_activity, parse_remote_url,
    without_user_info,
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
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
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
    /// Saves [`ReportHost::report_repos`].
    ///
    /// # Errors
    /// The settings cannot be written.
    fn save_report_repos(&self, repos: &[String]) -> io::Result<()>;
    /// Clones `url` (an `https://`, `git@` or `ssh://` URL) and returns the folder.
    ///
    /// # Errors
    /// The sentence for the user.
    fn clone_repo(&self, url: &str) -> Result<String, String>;
    /// Records one security event.
    fn emit(&self, event: &SecurityEvent);
}

// ── git ─────────────────────────────────────────────────────────────────────────────────────────────

/// git in `repo` with everything a repo's settings could start on their own turned off.
fn git_command(git: &Path, repo: &str) -> Command {
    let no_hooks = if cfg!(windows) {
        "core.hooksPath=NUL"
    } else {
        "core.hooksPath=/dev/null"
    };
    let mut command = Command::new(git);
    command.current_dir(repo).args([
        "-c",
        no_hooks,
        "-c",
        "core.fsmonitor=false",
        "-c",
        "log.showSignature=false",
        "-c",
        "protocol.ext.allow=never",
        "-c",
        "maintenance.auto=false",
        "-c",
        "gc.auto=0",
        "--no-pager",
    ]);
    command
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_COMMON_DIR")
        .env("GIT_TERMINAL_PROMPT", "0");
    command
}

/// The output of a run that exited 0.
fn output_of(command: Command, timeout: Duration) -> io::Result<Option<String>> {
    let done = run_bounded(command, timeout, MAX_OUTPUT)?;
    Ok((done.code == Some(0)).then(|| {
        String::from_utf8(done.stdout)
            .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
    }))
}

/// Reading what is already there: no transport may be opened, so a partial clone fetches nothing.
fn read(git: &Path, repo: &str, args: &[&str]) -> Option<String> {
    let mut command = git_command(git, repo);
    command
        .args(args)
        .env("GIT_ALLOW_PROTOCOL", "none")
        .env("GIT_NO_LAZY_FETCH", "1");
    output_of(command, GIT_TIMEOUT).ok().flatten()
}

/// The first setting of the repo itself that a fetch is not run with.
fn refused_setting(listing: &str) -> Option<String> {
    static ALSO: LazyLock<Regex> = LazyLock::new(|| {
        // Turned off by `git_command`, or written by common tools and never run by a fetch.
        Regex::new(
            r"^(core\.(hookspath|fsmonitor)|log\.showsignature|remote\..+\.gh-resolved|branch\..+\.(gh-merge-base|vscode-merge-base|github-pr-owner-number)|submodule\..+\.(url|active|branch))$",
        )
        .expect("static pattern compiles")
    });
    let key = listing
        .split('\0')
        .filter(|k| !k.is_empty())
        .find(|k| refused_config_key(&[k]).is_some() && !ALSO.is_match(&k.to_ascii_lowercase()))?;
    // The middle of a key can be a URL: only the section and the name are told.
    let section = key.split('.').next().unwrap_or_default();
    let name = key.rsplit('.').next().unwrap_or_default();
    Some(format!("{section}.{name}"))
}

/// Syncs `origin`. `Err`: why not, and whether a fetch was run.
fn fetch(git: &Path, repo: &str) -> Result<(), (bool, String)> {
    let listing = read(
        git,
        repo,
        &["config", "--local", "--list", "--name-only", "-z"],
    )
    .ok_or_else(|| {
        let why = "not fetched: the repository's settings could not be read";
        (false, why.to_owned())
    })?;
    if let Some(setting) = refused_setting(&listing) {
        return Err((
            false,
            format!("not fetched: the repository sets {setting}, which LUCID will not fetch with"),
        ));
    }
    let mut command = git_command(git, repo);
    command.args([
        "fetch",
        "--prune",
        "--no-tags",
        "--no-recurse-submodules",
        "origin",
    ]);
    match output_of(command, FETCH_TIMEOUT) {
        Ok(Some(_)) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::TimedOut => {
            Err((true, "git fetch timed out".to_owned()))
        }
        _ => Err((true, "git fetch failed".to_owned())),
    }
}

fn remote_url(git: &Path, repo: &str) -> String {
    read(git, repo, &["remote", "get-url", "origin"])
        .map(|out| js_trim(&out).to_owned())
        .unwrap_or_default()
}

fn last_commit_epoch(git: &Path, repo: &str) -> u64 {
    let out = read(
        git,
        repo,
        &[
            "for-each-ref",
            "--sort=-committerdate",
            "--count=1",
            "--format=%(committerdate:unix)",
            "refs/heads",
            "refs/remotes",
        ],
    );
    let seconds = js_number(&out.unwrap_or_default());
    js_number_to_string(seconds).parse().unwrap_or(0)
}

/// The most recently committed branches (local heads and `origin`), a head hiding its remote twin.
fn branch_commits(git: &Path, repo: &str, since: &str) -> Vec<BranchLog> {
    let refs = read(
        git,
        repo,
        &[
            "for-each-ref",
            "--sort=-committerdate",
            "--format=%(refname:short)",
            "refs/heads",
            "refs/remotes/origin",
        ],
    )
    .unwrap_or_default();
    let mut local = HashSet::new();
    let picked: Vec<(&str, bool)> = refs
        .split('\n')
        .map(js_trim)
        // The remote's HEAD symref is a bare `origin` or `…/HEAD`, not a branch of its own.
        .filter(|n| !n.is_empty() && *n != "origin" && !n.ends_with("/HEAD"))
        .filter_map(|name| {
            let short = name.strip_prefix("origin/");
            match short {
                Some(short) if local.contains(short) => None,
                Some(_) => Some((name, true)),
                None => {
                    local.insert(name);
                    Some((name, false))
                }
            }
        })
        .take(MAX_BRANCHES)
        .collect();
    let since = format!("--since={since}");
    std::thread::scope(|scope| {
        let logs: Vec<_> = picked
            .iter()
            .map(|&(name, remote)| {
                let since = &since;
                scope.spawn(move || {
                    let log = read(
                        git,
                        repo,
                        &[
                            "log",
                            since,
                            "-n",
                            MAX_COMMITS_PER_BRANCH,
                            "--pretty=format:%h%x1f%an%x1f%ad%x1f%s",
                            "--date=short",
                            // A branch named like an option is still only a branch.
                            "--end-of-options",
                            name,
                            "--",
                        ],
                    )?;
                    (!js_trim(&log).is_empty()).then(|| BranchLog {
                        branch: name.to_owned(),
                        remote,
                        log,
                    })
                })
            })
            .collect();
        logs.into_iter()
            .filter_map(|log| log.join().expect("git log thread panicked"))
            .collect()
    })
}

/// The diff of the period on the checked-out branch: from its last commit before `since` (or, when
/// the whole history is newer, the empty tree) to `HEAD`. Numstat and name-status.
fn window_diff(git: &Path, repo: &str, since: &str) -> (String, String) {
    if read(git, repo, &["rev-parse", "--verify", "-q", "HEAD"]).is_none() {
        return (String::new(), String::new());
    }
    let before = format!("--before={since}");
    let before = read(git, repo, &["rev-list", "-1", &before, "HEAD"]).unwrap_or_default();
    let base = match js_trim(&before) {
        "" => EMPTY_TREE,
        sha => sha,
    };
    let diff = |what| {
        read(
            git,
            repo,
            &["diff", "--no-ext-diff", "--no-textconv", what, base, "HEAD"],
        )
        .unwrap_or_default()
    };
    (diff("--numstat"), diff("--name-status"))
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
        Some(git) if is_git => (remote_url(git, &path), last_commit_epoch(git, &path)),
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
    let others = host
        .report_repos()
        .into_iter()
        .filter(|p| without_trailing_separators(p) != key);
    let tracked: Vec<String> = std::iter::once(target)
        .chain(others)
        .take(MAX_TRACKED)
        .collect();
    host.save_report_repos(&tracked).map_err(|e| e.to_string())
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
            let mut command = Command::new(gh);
            command.args(["auth", "status"]);
            run_bounded(command, GH_AUTH_TIMEOUT, MAX_OUTPUT).is_ok_and(|done| done.code == Some(0))
        });
        *cache() = Some((asked, ok));
        ok
    }

    /// Open PRs and every PR merged in the period.
    fn prs<H: ReportHost>(
        &self,
        run: &Run<'_, H>,
        selection: &RepoSelection,
        remote: &RemoteRef,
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
            let mut command = Command::new(&gh);
            command
                .current_dir(repo)
                .args(["pr", "list"])
                .args(args)
                .args(["--json", PR_FIELDS]);
            output_of(command, FETCH_TIMEOUT).ok().flatten()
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
        let Some(open) = open else {
            return (None, PrStatus::Error);
        };
        let mut all = parse_json_lenient(&open).unwrap_or_else(|| Value::Array(Vec::new()));
        if let (Value::Array(all), Some(merged)) =
            (&mut all, merged.and_then(|m| parse_json_lenient(&m)))
        {
            match merged {
                Value::Array(merged) => all.extend(merged),
                other => all.push(other),
            }
        }
        (Some(all.to_string()), PrStatus::Ok)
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
        };
        if !Path::new(repo).exists() || !is_git_repo(repo) {
            raw.fetch_reason = Some("not a git repository".to_owned());
            return build_repo_activity(&raw);
        }
        let Some(git) = run.git.as_deref() else {
            raw.fetch_reason = Some("git is not installed".to_owned());
            return build_repo_activity(&raw);
        };
        raw.remote_url = remote_url(git, repo);
        let remote = parse_remote_url(&raw.remote_url);
        let has_remote = !raw.remote_url.is_empty();
        let wants_fetch = selection.fetch.unwrap_or(run.options.fetch) && has_remote;
        let mut fetched = false;
        if wants_fetch {
            match fetch(git, repo) {
                Ok(()) => (fetched, raw.fetch_ok) = (true, true),
                Err((ran, why)) => (fetched, raw.fetch_reason) = (ran, Some(why)),
            }
        } else if has_remote {
            raw.fetch_ok = true;
        } else {
            raw.fetch_reason = Some("no remote configured".to_owned());
        }
        raw.branch_logs = branch_commits(git, repo, &run.since);
        (raw.numstat, raw.name_status) = window_diff(git, repo, &run.since);
        (raw.pr_json, raw.pr_status) = self.prs(run, selection, &remote);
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
