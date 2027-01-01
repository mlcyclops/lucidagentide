// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The collector behind the Reports panel's multi-repo option (port of `desktop/repo_collect.ts`,
//! P-REPORT.9).
//!
//! It lists the candidate repos, adds new ones and, for the ones picked, asks each remote what is new,
//! reads recent commits across branches and, on GitHub with a signed-in `gh`, the pull requests. Every
//! network reach-out leaves a security event. The output goes to [`crate::repo_activity`].
//!
//! Git on the user's repository goes through [`crate::host_git`] (ADR-0851): a repository whose
//! settings it does not read is named in the report, and so is every part git gave no answer for.
//! Nothing is written into the user's repository: its origin is fetched into the copy LUCID keeps of
//! it ([`crate::report_copy`]) and the origin's branches are read there.
//!
//! Calls block; git and gh runs are bounded in time and output.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use lucid_base::child::run_bounded;
use lucid_base::exe_path::{is_executable, program_path};
use serde::Serialize;
use serde_json::Value;

use crate::git_broker::w;
use crate::host_git::{HostGit, HostGitOptions, HostGitResult, OwnGitOptions};
use crate::js::{js_trim, parse_json_lenient};
use crate::repo_activity::{
    BranchLog, GapKind, PrStatus, RemoteRef, RepoActivity, RepoGap, RepoRaw, build_repo_activity,
    first_units, parse_remote_url, plain_reason, remote_address,
};
use crate::repo_fs::{
    Alias, GitConfigEntry, RepoOrigin, UnreadRefs, alias_rule, branch_tips, global_config_paths,
    read_repo_origin,
};
use crate::report_copy::{COPY_WAIT, Fetch, ObjectFormat, ReportCopies, copy_name, user_settings};

/// The report periods the panel offers, in days.
pub const REPORT_PERIODS: [u32; 3] = [7, 14, 30];

const MAX_COMMITS_PER_BRANCH: &str = "500";
const MAX_BRANCHES: usize = 8;
const MAX_TRACKED: usize = 20;
const FETCH_TIMEOUT: Duration = Duration::from_secs(25);
const GIT_TIMEOUT: Duration = Duration::from_secs(8);
const GH_AUTH_TIMEOUT: Duration = Duration::from_secs(6);
const GH_AUTH_TTL: Duration = Duration::from_secs(60);
const MAX_GH_OUTPUT: u64 = 16 * 1024 * 1024;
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

/// What the collector needs from the engine: the settings, `cloneRepo` (`desktop/workspace.ts`), its
/// report copies and the audit sink.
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
    /// The copies LUCID keeps of report repositories: one [`ReportCopies`] per engine.
    fn copies(&self) -> &ReportCopies;
    /// The engine's data folder ([`HostGit::data_root`]).
    fn data_root(&self) -> Option<PathBuf>;
    /// The engine's environment, from which git's is made.
    fn env(&self) -> BTreeMap<String, String> {
        std::env::vars_os()
            .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
            .collect()
    }
    /// The env names Settings > Providers configures and the keys the user saved, which git never
    /// sees.
    ///
    /// # Errors
    /// The names cannot be read; then no git runs.
    fn provider_names(&self) -> Result<Vec<String>, String>;
    /// Clones `url` (an `https://`, `git@` or `ssh://` URL) and returns the folder.
    ///
    /// # Errors
    /// The sentence for the user.
    fn clone_repo(&self, url: &str) -> Result<String, String>;
    /// Records one security event.
    fn emit(&self, event: &SecurityEvent);
}

/// What the host git calls of one listing or report share; `None` without git.
fn host_git<H: ReportHost>(host: &H, env: BTreeMap<String, String>) -> Option<HostGit> {
    Some(HostGit {
        git: host.git()?,
        env,
        provider_names: host.provider_names(),
        data_root: host.data_root(),
    })
}

/// Inherited `GIT_*` variables that say how the user reaches a remote or where the user's own
/// settings are: gh, which runs git itself, keeps these and loses every other one.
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

/// gh in a folder that is no repository.
fn gh_command(gh: &Path) -> Command {
    let mut command = Command::new(gh);
    drop_git_vars(&mut command);
    command.current_dir(std::env::temp_dir());
    command
}

fn text_of(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

/// The output of a run that exited 0.
fn output_of(command: Command, timeout: Duration) -> io::Result<Option<String>> {
    let done = run_bounded(command, timeout, MAX_GH_OUTPUT)?;
    Ok((done.code == Some(0)).then(|| text_of(done.stdout)))
}

/// Whether `command` exits 0 within `timeout`. Its output goes nowhere, so a program it leaves
/// behind does not count against it.
fn succeeds(mut command: Command, timeout: Duration) -> bool {
    #[cfg(windows)]
    // CREATE_NO_WINDOW.
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let Ok(mut child) = lucid_base::open_files::give_back(&mut command).spawn() else {
        return false;
    };
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            _ => {
                // Already gone is fine: the wait reaps it either way.
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

// ── git ─────────────────────────────────────────────────────────────────────────────────────────────

/// Git on one repository: arguments and stdin.
type GitRead<'a> = dyn Fn(&[&str], Option<&str>) -> HostGitResult + Sync + 'a;

/// The report's git on the user's repository: host git, only for the repository whose top folder is
/// `repo`, with no transport and no lazy download.
fn user_git(git: &HostGit, repo: &str, args: &[&str], stdin: Option<&str>) -> HostGitResult {
    let options = HostGitOptions {
        timeout: GIT_TIMEOUT,
        top: true,
        stdin,
        env: &[("GIT_OPTIONAL_LOCKS", "0"), ("GIT_ALLOW_PROTOCOL", "none")],
        ..HostGitOptions::default()
    };
    git.run(Path::new(repo), args, &options)
}

/// Why git gave no usable answer, in one line. An address in it is `shown`, the origin's.
fn why_not(run: &HostGitResult, shown: &str) -> Option<String> {
    if run.ok && !run.capped {
        None
    } else if let Some(key) = &run.refused_key {
        Some(format!("its git settings name {key}"))
    } else if run.capped {
        Some("the answer was too long".to_owned())
    } else {
        Some(plain_reason(&run.err, shown))
    }
}

/// Is the login that the `insteadOf` text `base` adds to `address` for a host `base` does not name
/// in full? Also when `base` ends inside the login, before any host.
pub fn login_for_other_host(base: &str, address: &str) -> bool {
    fn authority(url: &str) -> &str {
        let url = js_trim(url);
        url.split_at_checked(8)
            .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("https://"))
            .map_or("", |(_, rest)| {
                rest.split(['/', '?', '#', '\\']).next().unwrap_or_default()
            })
    }
    fn host(authority: &str) -> String {
        let host = authority
            .rsplit('@')
            .next()
            .unwrap_or_default()
            .to_lowercase();
        let port = host.strip_suffix(":443").or_else(|| host.strip_suffix(':'));
        port.map_or_else(|| host.clone(), str::to_owned)
    }
    let (named, whole) = (authority(base), authority(address));
    !named.is_empty()
        && whole
            .rfind('@')
            .is_some_and(|at| at >= named.len() || host(whole) != host(named))
}

/// The origin with the user's `insteadOf` applied: what may be shown, and what may be fetched or why
/// not.
fn origin_address(
    raw_url: &str,
    user: &[GitConfigEntry],
) -> (String, Result<String, &'static str>) {
    let rule = alias_rule(raw_url, user, Alias::InsteadOf);
    let rewritten = rule.and_then(|r| Some(format!("{}{}", r.base, raw_url.get(r.len..)?)));
    let at = remote_address(rewritten.as_deref().unwrap_or(raw_url));
    let address = match (at.address, rule) {
        (Some(address), Some(r)) if login_for_other_host(r.base, address) => {
            Err("the login your insteadOf setting adds is not for this host")
        }
        (Some(address), _) => Ok(address.to_owned()),
        (None, _) => {
            Err("only https and ssh addresses are fetched, without % in the login or host")
        }
    };
    (at.shown, address)
}

/// A branch of a repository.
struct Branch {
    /// `main`, or `origin/main` for one of the origin's.
    name: String,
    remote: bool,
    /// Unix seconds of its newest commit.
    date: i64,
    id: String,
}

/// The branches of one repository.
#[derive(Default)]
struct Branches {
    /// Local branches by their name, the origin's as `origin/<name>`.
    refs: Vec<Branch>,
    /// The newest commit of every branch, other remotes' too, that git has.
    tips: Vec<String>,
    /// The branches whose newest commit git does not have.
    lost: Vec<Branch>,
    /// What could not be read, and why.
    why: Option<(&'static str, String)>,
}

/// The branches under `under`. Names first and dates second, so a branch whose commit is missing
/// costs only itself.
fn read_branches(git: &GitRead<'_>, under: &[&str]) -> Branches {
    let mut args = vec!["for-each-ref", "--format=%(objectname) %(refname)"];
    args.extend(under);
    let listed = git(&args, None);
    if let Some(why) = why_not(&listed, "") {
        return Branches {
            why: Some(("the branches", why)),
            ..Branches::default()
        };
    }
    let rows: Vec<(&str, &str, &str)> = listed
        .out
        .split('\n')
        .filter_map(|line| {
            let (id, name) = line.split_once(' ')?;
            let (kind, name) = name.strip_prefix("refs/")?.split_once('/')?;
            let hex = |c: u8| matches!(c, b'0'..=b'9' | b'a'..=b'f');
            ((40..=64).contains(&id.len())
                && id.bytes().all(hex)
                && matches!(kind, "heads" | "remotes"))
            .then_some((id, kind, name))
        })
        .collect();
    if rows.is_empty() {
        return Branches::default();
    }
    let mut ids = String::new();
    for (id, ..) in &rows {
        ids.push_str(id);
        ids.push('\n');
    }
    let answer = git(
        &[
            "rev-list",
            "--no-walk=unsorted",
            "--ignore-missing",
            "--timestamp",
            "--stdin",
        ],
        Some(&ids),
    );
    let undated = why_not(&answer, "");
    let dates: HashMap<&str, i64> = answer
        .out
        .split('\n')
        .filter(|_| undated.is_none())
        .filter_map(|line| {
            let (at, id) = line.split_once(' ')?;
            Some((js_trim(id), at.parse().ok()?))
        })
        .collect();
    let tips = rows
        .iter()
        .filter(|(id, ..)| dates.contains_key(id))
        .map(|&(id, ..)| id.to_owned())
        .collect();
    // The origin's HEAD is a second name of its default branch, not a branch.
    let (refs, lost): (Vec<Branch>, Vec<Branch>) = rows
        .into_iter()
        .filter(|&(_, kind, name)| {
            kind == "heads" || (name.starts_with("origin/") && name != "origin/HEAD")
        })
        .map(|(id, kind, name)| Branch {
            name: name.to_owned(),
            remote: kind == "remotes",
            date: dates.get(id).copied().unwrap_or(0),
            id: id.to_owned(),
        })
        .partition(|b| undated.is_some() || dates.contains_key(b.id.as_str()));
    Branches {
        refs,
        tips,
        lost,
        why: undated.map(|why| ("the dates of the branches", why)),
    }
}

/// What the report says about branches it could not read; of the lost ones, those `listed` takes.
fn branch_gaps(
    branches: &Branches,
    of: &str,
    listed: fn(&Branch) -> bool,
    gaps: &mut Vec<RepoGap>,
) {
    let mut gap = |text: String| {
        gaps.push(RepoGap {
            what: GapKind::Branches,
            text,
        });
    };
    if let Some((what, why)) = &branches.why {
        gap(format!("{what}{of}: {why}"));
    }
    let lost: Vec<&Branch> = branches.lost.iter().filter(|b| listed(b)).collect();
    for b in lost.iter().take(MAX_BRANCHES) {
        gap(format!(
            "the branch {}: its newest commit is missing",
            b.name
        ));
    }
    if lost.len() > MAX_BRANCHES {
        gap(format!(
            "{} more branches: their newest commits are missing",
            lost.len() - MAX_BRANCHES
        ));
    }
}

/// The branches the report lists: newest first, at most `MAX_BRANCHES`, an origin branch left out
/// when the local branch of that name is the same commit or newer.
fn pick_branches<'a>(refs: impl Iterator<Item = &'a Branch> + Clone) -> Vec<&'a Branch> {
    let local: HashMap<&str, &Branch> = refs
        .clone()
        .filter(|b| !b.remote)
        .map(|b| (b.name.as_str(), b))
        .collect();
    let mut picked: Vec<&Branch> = refs
        .filter(|b| {
            let twin = b
                .remote
                .then(|| b.name.strip_prefix("origin/"))
                .flatten()
                .and_then(|name| local.get(name));
            twin.is_none_or(|l| l.id != b.id && l.date <= b.date)
        })
        .collect();
    picked.sort_by_key(|b| std::cmp::Reverse(b.date));
    picked.truncate(MAX_BRANCHES);
    picked
}

/// The period's log of each branch, by its commit id (a branch name never stands where git reads an
/// option): a local branch read with `mine`, one of the origin's with `theirs`.
fn branch_logs(
    mine: &GitRead<'_>,
    theirs: &GitRead<'_>,
    branches: &[&Branch],
    since: &str,
    gaps: &mut Vec<RepoGap>,
) -> Vec<BranchLog> {
    let since = format!("--since={since}");
    let since = since.as_str();
    let runs: Vec<HostGitResult> = std::thread::scope(|scope| {
        let runs: Vec<_> = branches
            .iter()
            .map(|branch| {
                let git = if branch.remote { theirs } else { mine };
                scope.spawn(move || {
                    git(
                        &[
                            "log",
                            since,
                            "-n",
                            MAX_COMMITS_PER_BRANCH,
                            "--no-show-signature",
                            "--pretty=format:%h%x1f%an%x1f%ad%x1f%s",
                            "--date=short",
                            &branch.id,
                            "--",
                        ],
                        None,
                    )
                })
            })
            .collect();
        runs.into_iter()
            .map(|run| run.join().expect("git log thread panicked"))
            .collect()
    });
    branches
        .iter()
        .zip(runs)
        .filter_map(|(branch, run)| {
            if let Some(why) = why_not(&run, "") {
                gaps.push(RepoGap {
                    what: GapKind::Log,
                    text: format!("the log of {}: {why}", branch.name),
                });
                return None;
            }
            (!js_trim(&run.out).is_empty()).then(|| BranchLog {
                branch: branch.name.clone(),
                remote: branch.remote,
                log: run.out,
            })
        })
        .collect()
}

/// Why the origin was not read from LUCID's copy of it.
fn not_kept(e: &io::Error) -> String {
    format!(
        "LUCID could not keep its copy: {}",
        first_units(&e.to_string(), 120)
    )
}

/// The period's logs with the origin's branches read from LUCID's copy at `dir`, which borrows the
/// user's `objects`.
fn copy_logs(
    git: &HostGit,
    dir: &Path,
    objects: Option<&Path>,
    mine: &GitRead<'_>,
    own: &Branches,
    since: &str,
    gaps: &mut Vec<RepoGap>,
) -> Vec<BranchLog> {
    let theirs = |args: &[&str], stdin: Option<&str>| {
        let options = OwnGitOptions {
            timeout: GIT_TIMEOUT,
            stdin,
            objects,
            ..OwnGitOptions::default()
        };
        git.own_git(dir, args, &options)
    };
    let remote = read_branches(&theirs, &["refs/remotes/origin"]);
    branch_gaps(own, "", |b| !b.remote, gaps);
    branch_gaps(&remote, " of origin", |_| true, gaps);
    let picked = pick_branches(own.refs.iter().filter(|b| !b.remote).chain(&remote.refs));
    branch_logs(mine, &theirs, &picked, since, gaps)
}

/// The diff of the period on the checked-out branch: from its last commit before `since` (or, when
/// the whole history is newer, the empty tree) to `HEAD`. Numstat and name-status. `Err`: why git
/// gave no answer, so the totals are unknown.
///
/// # Errors
///
/// Why git gave no answer.
pub fn window_diff(git: &HostGit, repo: &str, since: &str) -> Result<(String, String), String> {
    let run = |args: &[&str]| user_git(git, repo, args, None);
    let head = run(&["rev-parse", "--verify", "-q", "HEAD"]);
    if head.code == 1 && head.err.is_empty() {
        return Ok((String::new(), String::new())); // no commit yet
    }
    let before = format!("--before={since}");
    let before = if head.ok {
        run(&["rev-list", "-1", &before, "HEAD", "--"])
    } else {
        head.clone()
    };
    if let Some(why) = why_not(&before, "") {
        return Err(why);
    }
    let empty_tree = if js_trim(&head.out).len() == 64 {
        "6ef19b41225c5369f1c104d45d8d85efa9b057b53b14b4b9b939dd74decc5321"
    } else {
        "4b825dc642cb6eb9a060e54bf8d69288fbee4904"
    };
    let base = Some(js_trim(&before.out))
        .filter(|base| !base.is_empty())
        .unwrap_or(empty_tree);
    let diff = |how| {
        let run = run(&[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            how,
            base,
            "HEAD",
            "--",
        ]);
        why_not(&run, "").map_or(Ok(run.out), Err)
    };
    Ok((diff("--numstat")?, diff("--name-status")?))
}

/// [`branch_tips`], asked again when it fails: a ref git is writing can be unreadable for a moment.
fn tips_of(common: &Path) -> Result<Vec<String>, UnreadRefs> {
    branch_tips(common).or_else(|UnreadRefs| branch_tips(common))
}

/// Unix seconds of the newest commit on any branch; 0 if unknown, as when the ref files cannot be
/// read. The branch tips come from the ref files and one git call dates them through an empty
/// repository of LUCID's, so the repository's own config is never read. The two storage formats that
/// cannot be read that way go through host git.
fn last_commit_epoch(git: &HostGit, copies: &ReportCopies, repo: &str, origin: &RepoOrigin) -> u64 {
    if origin.reftable || origin.sha256 {
        let read = |args: &[&str], stdin: Option<&str>| user_git(git, repo, args, stdin);
        let branches = read_branches(&read, &["refs/heads", "refs/remotes"]);
        let newest = branches.refs.iter().map(|b| b.date).max().unwrap_or(0);
        return u64::try_from(newest).unwrap_or(0);
    }
    let Ok(tips) = tips_of(&origin.common) else {
        return 0;
    };
    if tips.is_empty() {
        return 0;
    }
    // No folder to make the empty repository in: no date.
    let Ok(empty) = copies.empty_repo() else {
        return 0;
    };
    let mut stdin = tips.join("\n");
    stdin.push('\n');
    let objects = origin.common.join("objects");
    let options = OwnGitOptions {
        timeout: GIT_TIMEOUT,
        stdin: Some(&stdin),
        objects: Some(&objects),
        ..OwnGitOptions::default()
    };
    let newest = git.own_git(
        &empty,
        &[
            "rev-list",
            "--no-walk=sorted",
            "--ignore-missing",
            "--timestamp",
            "--max-count=1",
            "--stdin",
        ],
        &options,
    );
    newest
        .out
        .split_whitespace()
        .next()
        .and_then(|at| at.parse().ok())
        .unwrap_or(0)
}

// ── repos ───────────────────────────────────────────────────────────────────────────────────────────

fn without_trailing_separators(p: &str) -> &str {
    p.trim_end_matches(['/', '\\'])
}

fn is_git_repo(p: &str) -> bool {
    Path::new(p).join(".git").exists()
}

/// `wsName()`: the last part of a path, or all of one that has none.
pub fn ws_name(p: &str) -> String {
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

/// One entry of the picker. Without git there is no date.
fn describe(
    git: Option<&HostGit>,
    copies: &ReportCopies,
    globals: &[PathBuf],
    path: String,
) -> ReportRepo {
    let is_git = is_git_repo(&path);
    let origin = is_git
        .then(|| read_repo_origin(Path::new(&path), globals))
        .flatten();
    let url = origin
        .as_ref()
        .map_or_else(String::new, |origin| remote_address(&origin.url).shown);
    let last_active = match (git, &origin) {
        (Some(git), Some(origin)) => last_commit_epoch(git, copies, &path, origin),
        _ => 0,
    };
    let remote = parse_remote_url(&url);
    ReportRepo {
        name: ws_name(&path),
        path,
        is_git,
        remote_url: url,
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
    let env = host.env();
    let globals = global_config_paths(|name| env.get(name).map(OsString::from));
    let git = host_git(host, env);
    let (git, copies, globals) = (git.as_ref(), host.copies(), &globals);
    let paths = report_repo_paths(host);
    std::thread::scope(|scope| {
        let repos: Vec<_> = paths
            .into_iter()
            .map(|path| scope.spawn(move || describe(git, copies, globals, path)))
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
        // The first check of `cloneRepo`: nothing else reaches the clone.
        if !["https://", "http://", "git@", "ssh://"]
            .iter()
            .any(|scheme| url.starts_with(scheme))
        {
            let why = if url.starts_with('-') {
                "A repository address or host cannot start with \"-\"."
            } else {
                "Enter an https:// or git@ repo URL."
            };
            return Err(why.to_owned());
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
    /// How long a copy in use elsewhere is waited for; `None`: [`COPY_WAIT`].
    copy_wait: Option<Duration>,
}

/// What one collection shares.
struct Run<'a, H> {
    host: &'a H,
    git: Option<HostGit>,
    globals: [PathBuf; 2],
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
            succeeds(command, GH_AUTH_TIMEOUT)
        });
        *cache() = Some((asked, ok));
        ok
    }

    /// Open PRs and every PR merged in the period, asked for by the parsed origin. Anything but two
    /// lists is an error, never an empty list.
    fn prs<H: ReportHost>(
        &self,
        run: &Run<'_, H>,
        selection: &RepoSelection,
        remote: &RemoteRef,
    ) -> (Option<String>, PrStatus) {
        if !selection.prs.unwrap_or(run.options.prs) {
            return (None, PrStatus::SkippedOff);
        }
        let plain = |s: &str| {
            !s.is_empty()
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'-'))
        };
        if !remote.is_git_hub || !plain(&remote.owner) || !plain(&remote.repo) {
            return (None, PrStatus::SkippedNonhub);
        }
        let gh = run.host.gh().filter(|_| self.gh_available(run.host));
        let Some(gh) = gh else {
            return (None, PrStatus::SkippedUnauthed);
        };
        // ssh over port 443 has its own name.
        let host = match remote.host.as_str() {
            "ssh.github.com" | "www.github.com" => "github.com",
            host => host,
        };
        let repo = format!("{host}/{}/{}", remote.owner, remote.repo);
        let list = |args: &[&str]| {
            let mut command = gh_command(&gh);
            command
                .args(["pr", "list", "-R", &repo, "--json", PR_FIELDS])
                .args(args);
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
        match (open, merged) {
            (Some(mut all), Some(merged)) => {
                all.extend(merged);
                (Some(Value::Array(all).to_string()), PrStatus::Ok)
            }
            _ => (None, PrStatus::Error),
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "the steps of one operation, in order"
    )]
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
        let not_read = |mut raw: RepoRaw, why: String| {
            raw.not_read = Some(why);
            build_repo_activity(&raw)
        };
        if !Path::new(repo).exists() || !is_git_repo(repo) {
            return not_read(raw, "not a git repository".to_owned());
        }
        let Some(git) = run.git.as_ref() else {
            return not_read(raw, "git is not installed".to_owned());
        };
        // The user's own branches. The first call also decides whether host git reads this
        // repository at all.
        let mine = |args: &[&str], stdin: Option<&str>| user_git(git, repo, args, stdin);
        let own = read_branches(&mine, &["refs/heads", "refs/remotes"]);
        if let Some((_, why)) = &own.why
            && own.refs.is_empty()
        {
            return not_read(raw, why.clone());
        }
        let Some(origin) = read_repo_origin(Path::new(repo), &run.globals) else {
            return not_read(raw, "its git settings could not be read".to_owned());
        };
        let settings = user_settings(git, Path::new(repo), GIT_TIMEOUT);
        let user = settings.as_deref().unwrap_or_default();
        let (shown, address) = origin_address(&origin.raw_url, user);
        let remote = parse_remote_url(&shown);
        raw.remote_url = shown;
        // git passes over refs it cannot read without a word, so an empty list would say "none".
        if !origin.reftable && tips_of(&origin.common).is_err() {
            raw.gaps.push(RepoGap {
                what: GapKind::Branches,
                text: "its branches".to_owned(),
            });
        }

        // The origin's branches: fetched into LUCID's copy (opt-in), else as the user last fetched
        // them.
        let wanted = selection.fetch.unwrap_or(run.options.fetch);
        let mut fetched = false;
        let mut synced = None;
        raw.fetch_ok = true;
        let why_not_fetched = match &address {
            // The fetch runs with the user's own proxy, address and transfer settings, or not at all.
            Ok(address) if wanted && settings.is_some() => {
                fetched = true;
                let copies = run.host.copies();
                let name = copy_name(repo, ObjectFormat::of(&origin));
                // The fetch and every read of the copy, while no other report has it.
                let wait = self.copy_wait.unwrap_or(COPY_WAIT);
                let read = copies.with_copy(&name, wait, |dir| {
                    let fetch = Fetch {
                        dir,
                        origin: &origin,
                        address,
                        user,
                        tips: &own.tips,
                        timeout: FETCH_TIMEOUT,
                    };
                    match copies.fetch_copy(git, &fetch) {
                        Ok(ran) if ran.ok => {
                            let objects = origin.common.join("objects");
                            let objects = (!origin.partial).then_some(objects.as_path());
                            let gaps = &mut raw.gaps;
                            Ok(copy_logs(git, dir, objects, &mine, &own, &run.since, gaps))
                        }
                        Ok(ran) => Err(why_not(&ran, &raw.remote_url)
                            .unwrap_or_else(|| "git fetch failed".to_owned())),
                        Err(e) => Err(not_kept(&e)),
                    }
                });
                read.unwrap_or_else(|e| Err(not_kept(&e)))
                    .map(|logs| synced = Some(logs))
                    .err()
            }
            _ if origin.raw_url.is_empty() => Some("no remote configured".to_owned()),
            _ if wanted && settings.is_none() => {
                Some("not fetched: git gave no answer about your own git settings".to_owned())
            }
            Err(why) if wanted => Some((*why).to_owned()),
            _ => None,
        };
        if let Some(why) = why_not_fetched {
            (raw.fetch_ok, raw.fetch_reason) = (false, Some(why));
        }
        raw.branch_logs = synced.unwrap_or_else(|| {
            branch_gaps(&own, "", |_| true, &mut raw.gaps);
            let picked = pick_branches(own.refs.iter());
            branch_logs(&mine, &mine, &picked, &run.since, &mut raw.gaps)
        });
        match window_diff(git, repo, &run.since) {
            Ok(diff) => (raw.numstat, raw.name_status) = diff,
            Err(why) => raw.gaps.push(RepoGap {
                what: GapKind::Diff,
                text: format!("the line totals: {why}"),
            }),
        }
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
    /// still gives local history; a repo git does not read gives an entry that says why. The copies of
    /// repositories that are neither listed nor picked are removed first.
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
        let listed = report_repo_paths(host);
        let keep: HashSet<String> = listed
            .iter()
            .chain(selection.iter().map(|s| &s.path))
            .flat_map(|path| {
                [ObjectFormat::Sha1, ObjectFormat::Sha256].map(|format| copy_name(path, format))
            })
            .collect();
        host.copies().prune_copies(&keep, SystemTime::now());
        let env = host.env();
        let run = Run {
            host,
            globals: global_config_paths(|name| env.get(name).map(OsString::from)),
            git: host_git(host, env),
            options,
            since: period_start(report_period(options.since_days), SystemTime::now()),
        };
        selection.iter().map(|s| self.one(&run, s)).collect()
    }
}

// Here and not under `tests/`: the wait for a copy is the collector's own.
#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use lucid_base::common_lock::group_lock;

    struct Host {
        copies: ReportCopies,
        events: Mutex<Vec<SecurityEvent>>,
    }

    impl ReportHost for Host {
        fn current_workspace(&self) -> String {
            String::new()
        }
        fn recent_workspaces(&self) -> Vec<String> {
            Vec::new()
        }
        fn report_repos(&self) -> Vec<String> {
            Vec::new()
        }
        fn update_report_repos(&self, _: &mut dyn FnMut(&mut Vec<String>)) -> io::Result<()> {
            Ok(())
        }
        fn copies(&self) -> &ReportCopies {
            &self.copies
        }
        fn data_root(&self) -> Option<PathBuf> {
            None
        }
        fn provider_names(&self) -> Result<Vec<String>, String> {
            Ok(Vec::new())
        }
        fn clone_repo(&self, _: &str) -> Result<String, String> {
            Err(String::new())
        }
        fn emit(&self, event: &SecurityEvent) {
            self.events
                .lock()
                .expect("events lock poisoned")
                .push(event.clone());
        }
    }

    #[test]
    fn char_repo_collect_a_copy_another_process_holds_is_a_fetch_reason() {
        let root = std::env::temp_dir().join(format!("lw-held-{}", std::process::id()));
        let work = root.join("work");
        std::fs::create_dir_all(&work).expect("the folder is made");
        let git = |args: &[&str]| {
            let done = Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(args)
                .current_dir(&work)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .status()
                .expect("git runs");
            assert!(done.success(), "git {args:?}");
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["commit", "-q", "--allow-empty", "-m", "init"]);
        git(&["remote", "add", "origin", "git@example.invalid:a/b.git"]);
        let repo = work.to_str().expect("a temp path is text").to_owned();
        let host = Host {
            copies: ReportCopies::new(Some(&root), &root),
            events: Mutex::default(),
        };
        let name = copy_name(&repo, ObjectFormat::Sha1);
        let group = name.strip_suffix(".git").expect("a copy name");
        // A lock of the file's own, as another process takes it.
        let held = group_lock(host.copies.dir(), group, Duration::ZERO).expect("the lock file");
        assert!(held.is_some(), "nobody else has it");

        let collector = ReportCollector {
            copy_wait: Some(Duration::from_millis(300)),
            ..ReportCollector::default()
        };
        let selection = RepoSelection {
            path: repo,
            fetch: None,
            prs: None,
        };
        let options = CollectOptions {
            fetch: true,
            prs: false,
            since_days: 7.0,
        };
        let asked = Instant::now();
        let activity = collector
            .collect_repo_activity(&host, &[selection], options)
            .remove(0);
        assert!(asked.elapsed() >= Duration::from_millis(300), "it waited");
        assert_eq!(
            activity.fetch.reason.as_deref(),
            Some("LUCID could not keep its copy: another LUCID is using it")
        );
        assert_eq!(activity.totals.commits, 1, "local history is still read");
        let events = host.events.lock().expect("events lock poisoned");
        assert_eq!(events.len(), 1);
        assert!(
            events[0].reason.ends_with("(failed)"),
            "{}",
            events[0].reason
        );
        drop(events);
        drop(held);
        std::fs::remove_dir_all(&root).expect("the folder is removed");
    }
}
