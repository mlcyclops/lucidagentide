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
//! Nothing is fetched into the user's repository, and nothing in it is written. LUCID fetches the
//! origin into a bare repository of its own (`OwnRepo`) under `ReportHost::fetch_dir`, with the
//! user's own login, http and ssh settings passed in git's environment, and reads the origin's
//! branches there. The repository lives for as long as one repo of one report is read, and is then
//! removed; one that a killed engine left is removed by a later report. A fetch takes commits only
//! where the server can leave out the files, at most as many per branch as a report reads, and is
//! bounded in time and size.
//!
//! Calls block; git and gh runs are bounded in time and output.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::hash::{BuildHasher, Hasher, RandomState};
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use lucid_base::atomic_file::write_atomic;
use lucid_base::child::run_bounded;
use lucid_base::exe_path::{is_executable, program_path};
use serde::Serialize;
use serde_json::Value;

use crate::agent_folder::is_id;
use crate::git_broker::w;
use crate::host_git::{GitRun, HostGit, HostOptions, OwnOptions, empty_hooks_dir};
use crate::js::{js_trim, parse_json_lenient};
use crate::repo_activity::{
    BranchLog, GapKind, PrStatus, RemoteRef, RepoActivity, RepoGap, RepoRaw, build_repo_activity,
    parse_remote_url, plain_reason, remote_address, without_user_info,
};
use crate::repo_fs::{
    GitConfigEntry, RepoOrigin, alias_rule, branch_tips, global_config_paths, read_repo_origin,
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
/// The repository of LUCID's own that stays empty.
const EMPTY_NAME: &str = "empty.git";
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
    /// Nothing else goes there. It lies under the engine's data root, never under `~/.omp`. `None`:
    /// no data folder, so nothing is fetched and the picker shows no date.
    fn fetch_dir(&self) -> Option<PathBuf>;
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
pub fn report_fetch_dir(data_root: &Path) -> PathBuf {
    data_root.join("report-fetch")
}

/// What the host git calls of one listing or report share; `None` without git.
fn host_git<H: ReportHost>(host: &H) -> Option<HostGit> {
    let git = host.git().filter(|g| g.is_absolute())?;
    let within = host.fetch_dir();
    let hooks_dir = empty_hooks_dir(within.as_deref()).ok()?;
    Some(HostGit {
        git,
        env: host.env(),
        provider_names: host.provider_names(),
        hooks_dir,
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
    let done = run_bounded(command, timeout, MAX_OUTPUT)?;
    Ok((done.code == Some(0)).then(|| text_of(done.stdout)))
}

// ── git ─────────────────────────────────────────────────────────────────────────────────────────────

/// Gives `use_it` `pairs` as the borrowed list the host git options take.
fn borrowed(pairs: &[(String, String)]) -> Vec<(&str, &str)> {
    pairs
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect()
}

/// The report's git on the user's repository: host git, only for the repository whose top folder is
/// `repo`, with no transport and no lazy download.
fn user_git(git: &HostGit, repo: &str, args: &[&str], stdin: Option<&str>) -> GitRun {
    let options = HostOptions {
        timeout: Some(GIT_TIMEOUT),
        top: true,
        stdin,
        env: &[("GIT_OPTIONAL_LOCKS", "0"), ("GIT_ALLOW_PROTOCOL", "none")],
        ..HostOptions::default()
    };
    git.run(repo, args, &options)
}

/// Why git gave no usable answer, in one line. An address in it is `shown`, the origin's.
fn why_not(run: &GitRun, shown: &str) -> Option<String> {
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

/// LUCID's own settings keys a fetch and its address need: logins, http, ssh and address settings,
/// and the user's object checks with the exceptions they made.
fn wanted(entry: &GitConfigEntry) -> bool {
    match entry.section.as_str() {
        "credential" | "http" | "ssh" | "url" => entry.name != "followredirects",
        "core" => entry.sub.is_none() && entry.name == "sshcommand",
        "transfer" => entry.sub.is_none() && entry.name == "fsckobjects",
        "fetch" => match entry.sub.as_deref() {
            None => entry.name == "fsckobjects",
            Some(sub) => sub == "fsck" || sub.starts_with("fsck."),
        },
        _ => false,
    }
}

/// The user's own (global and system) settings a fetch needs, as git finds them for the folder
/// `repo`: an included file, also one for this folder or this origin only, counts. `None` when git
/// gave no answer or not all of it: the caller does not fetch then.
fn user_settings(git: &HostGit, repo: &str) -> Option<Vec<GitConfigEntry>> {
    let run = user_git(
        git,
        repo,
        &["config", "--show-scope", "--includes", "--list", "-z"],
        None,
    );
    if !run.ok || run.capped {
        return None;
    }
    let mut fields = run.out.split('\0');
    let mut out = Vec::new();
    while let (Some(scope), Some(text)) = (fields.next(), fields.next()) {
        if scope != "global" && scope != "system" {
            continue;
        }
        let (key, value) = match text.split_once('\n') {
            Some((key, value)) => (key, Some(value.to_owned())),
            None => (text, None),
        };
        let Some((section, rest)) = key.split_once('.') else {
            continue;
        };
        let (sub, name) = match rest.rsplit_once('.') {
            Some((sub, name)) => (Some(sub.to_owned()), name),
            None => (None, rest),
        };
        let entry = GitConfigEntry {
            section: section.to_owned(),
            sub,
            name: name.to_owned(),
            value,
        };
        if wanted(&entry) {
            out.push(entry);
        }
    }
    Some(out)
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
    let rule = alias_rule(raw_url, user, "insteadof");
    let rewritten = rule.and_then(|(base, len)| Some(format!("{base}{}", raw_url.get(len..)?)));
    let (shown, address) = remote_address(rewritten.as_deref().unwrap_or(raw_url));
    let address = match (address, rule) {
        (Some(address), Some((base, _))) if login_for_other_host(base, address) => {
            Err("the login your insteadOf setting adds is not for this host")
        }
        (Some(address), _) => Ok(address.to_owned()),
        (None, _) => {
            Err("only https and ssh addresses are fetched, without % in the login or host")
        }
    };
    (shown, address)
}

/// `folder` as a real folder of LUCID's own, private to the user; never one a link leads to.
fn private_folder(folder: &Path) -> io::Result<()> {
    let mut options = fs::DirBuilder::new();
    options.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut options, 0o700);
    options.create(folder)?;
    if !fs::symlink_metadata(folder)?.is_dir() {
        let name = folder.file_name().unwrap_or_default().to_string_lossy();
        return Err(io::Error::other(format!("{name} is a link, not a folder")));
    }
    #[cfg(unix)]
    fs::set_permissions(folder, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    Ok(())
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
    fn path(&self) -> Result<&str, String> {
        self.0
            .to_str()
            .ok_or_else(|| "its folder's path is not text".to_owned())
    }

    /// `sha256`: the object format of the listed repo, which it must share to fetch its history.
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "a flag of the source function"
    )]
    fn make(git: &HostGit, within: &Path, sha256: bool) -> Result<OwnRepo, String> {
        private_folder(within).map_err(|e| e.to_string())?;
        remove_leftovers(within);
        let id = RandomState::new().build_hasher().finish();
        let folder = within.join(format!("{FETCH_PREFIX}{id:016x}"));
        let mut options = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut options, 0o700);
        #[cfg(not(unix))]
        let _ = &mut options;
        options.create(&folder).map_err(|e| e.to_string())?;
        let own = OwnRepo(folder);
        let folder = own.path()?;
        // An empty template: no hooks and no settings but git's own.
        let mut args = vec!["init", "--quiet", "--bare", "--template="];
        if sha256 {
            args.push("--object-format=sha256");
        }
        let run = git.own(folder, &args, &OwnOptions::default());
        if run.ok {
            Ok(own)
        } else {
            Err(plain_reason(&run.err, ""))
        }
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

/// Fetches every branch of `address` into a repository of LUCID's own, with the user's settings.
/// Nothing of them, the address included, is written to disk or stands in git's arguments. `Err`:
/// why not, and whether a fetch was run.
fn fetch<H: ReportHost>(
    host: &H,
    git: &HostGit,
    origin: &RepoOrigin,
    address: &str,
    user: &[GitConfigEntry],
    shown: &str,
) -> Result<OwnRepo, (bool, String)> {
    let keep = |why: String| (false, format!("LUCID could not keep its copy: {why}"));
    let within = host
        .fetch_dir()
        .filter(|dir| dir.is_absolute())
        .ok_or_else(|| keep("it has no folder for it".to_owned()))?;
    let own = OwnRepo::make(git, &within, origin.sha256).map_err(keep)?;

    // The address has the user's insteadOf applied already, and git applies it once.
    let mut settings: Vec<(String, String)> = user
        .iter()
        .filter(|e| e.section != "url" && e.section != "core")
        .map(|e| {
            let key = e.sub.as_ref().map_or_else(
                || format!("{}.{}", e.section, e.name),
                |sub| format!("{}.{sub}.{}", e.section, e.name),
            );
            (key, e.value.clone().unwrap_or_else(|| "true".to_owned()))
        })
        .collect();
    settings.push(("remote.origin.url".to_owned(), address.to_owned()));
    settings.push((
        "remote.origin.followRemoteHEAD".to_owned(),
        "never".to_owned(),
    ));
    let mut env = vec![("GIT_CONFIG_COUNT".to_owned(), settings.len().to_string())];
    for (at, (key, value)) in settings.into_iter().enumerate() {
        env.push((format!("GIT_CONFIG_KEY_{at}"), key));
        env.push((format!("GIT_CONFIG_VALUE_{at}"), value));
    }
    let ssh = user
        .iter()
        .rfind(|e| e.section == "core")
        .and_then(|e| e.value.clone())
        .unwrap_or_default();

    let max = host.fetch_limit();
    // git does not apply the user's object check exceptions to a fetch that leaves files out.
    let exceptions = user.iter().any(|e| e.section == "fetch" && e.sub.is_some());
    // As deep as a branch's log is read, and without files where the server can do that.
    let filter = if exceptions {
        "--no-filter"
    } else {
        "--filter=tree:0"
    };
    let depth = format!("--depth={MAX_COMMITS_PER_BRANCH}");
    let args = [
        "-c",
        "fetch.unpackLimit=1",
        "-c",
        "transfer.unpackLimit=1",
        "-c",
        "fetch.writeCommitGraph=false",
        "fetch",
        "--quiet",
        "--prune",
        "--no-tags",
        "--no-write-fetch-head",
        "--no-auto-maintenance",
        "--no-recurse-submodules",
        &depth,
        filter,
        "--end-of-options",
        "origin",
        "+refs/heads/*:refs/remotes/origin/*",
    ];
    let env = borrowed(&env);
    let options = OwnOptions {
        timeout: Some(FETCH_TIMEOUT),
        network: Some(&ssh),
        env: &env,
        // One pack, so the bound on a file bounds the fetch.
        max_file: Some(max),
        ..OwnOptions::default()
    };
    let run = git.own(own.path().map_err(keep)?, &args, &options);
    if size_of(&own.0) >= max {
        let why = "the remote is larger than LUCID fetches for a report";
        return Err((true, why.to_owned()));
    }
    match why_not(&run, shown) {
        None => Ok(own),
        Some(why) => Err((true, why)),
    }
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
    refs: Vec<Branch>,
    /// The branches whose newest commit git does not have.
    lost: Vec<Branch>,
    /// What could not be read, and why.
    why: Option<(&'static str, String)>,
}

/// The branches under `under`. Names first and dates second, so a branch whose commit is missing
/// costs only itself.
fn read_branches(git: &dyn Fn(&[&str], Option<&str>) -> GitRun, under: &[&str]) -> Branches {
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
    let dated = git(
        &[
            "rev-list",
            "--no-walk=unsorted",
            "--ignore-missing",
            "--timestamp",
            "--stdin",
        ],
        Some(&ids),
    );
    let undated = why_not(&dated, "");
    let when: HashMap<&str, i64> = dated
        .out
        .split('\n')
        .filter(|_| undated.is_none())
        .filter_map(|line| {
            let (at, id) = line.split_once(' ')?;
            Some((js_trim(id), at.parse().ok()?))
        })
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
            date: when.get(id).copied().unwrap_or(0),
            id: id.to_owned(),
        })
        .partition(|b| undated.is_some() || when.contains_key(b.id.as_str()));
    Branches {
        refs,
        lost,
        why: undated.map(|why| ("the when of the branches", why)),
    }
}

/// What the report says about branches it could not read.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "a flag of the source function"
)]
fn branch_gaps(branches: &Branches, of: &str, local: bool, gaps: &mut Vec<RepoGap>) {
    let mut gap = |text: String| {
        gaps.push(RepoGap {
            what: GapKind::Branches,
            text,
        });
    };
    if let Some((what, why)) = &branches.why {
        gap(format!("{what}{of}: {why}"));
    }
    let lost: Vec<&Branch> = branches
        .lost
        .iter()
        .filter(|b| !local || !b.remote)
        .collect();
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
/// option).
fn branch_logs(
    git: &(dyn Fn(&[&str], Option<&str>) -> GitRun + Sync),
    branches: &[&Branch],
    since: &str,
    abbrev: &str,
    gaps: &mut Vec<RepoGap>,
) -> Vec<BranchLog> {
    let since = format!("--since={since}");
    let since = since.as_str();
    let runs: Vec<GitRun> = std::thread::scope(|scope| {
        let runs: Vec<_> = branches
            .iter()
            .map(|branch| {
                scope.spawn(move || {
                    git(
                        &[
                            "log",
                            since,
                            "-n",
                            MAX_COMMITS_PER_BRANCH,
                            "--no-show-signature",
                            abbrev,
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

/// A bare repository with nothing in it: git reads another repository's commits through it (as an
/// alternate) without reading that repository's config.
fn empty_repo(within: &Path) -> io::Result<PathBuf> {
    let repo = within.join(EMPTY_NAME);
    for folder in [within, &repo] {
        private_folder(folder)?;
    }
    for folder in ["objects", "refs"] {
        fs::create_dir_all(repo.join(folder))?;
    }
    write_atomic(&repo.join("HEAD"), b"ref: refs/heads/none\n")?;
    write_atomic(
        &repo.join("config"),
        b"[core]\n\trepositoryformatversion = 0\n\tbare = true\n\tlogallrefupdates = false\n",
    )?;
    Ok(repo)
}

/// Unix seconds of the newest commit on any branch; 0 if unknown. The branch tips come from the ref
/// files and one git call dates them through an empty repository of LUCID's, so the repository's own
/// config is never read. The two storage formats that cannot be read that way go through host git.
fn last_commit_epoch(git: &HostGit, empty: Option<&str>, repo: &str, origin: &RepoOrigin) -> u64 {
    if origin.reftable || origin.sha256 {
        let read = |args: &[&str], stdin: Option<&str>| user_git(git, repo, args, stdin);
        let branches = read_branches(&read, &["refs/heads", "refs/remotes"]);
        let newest = branches.refs.iter().map(|b| b.date).max().unwrap_or(0);
        return u64::try_from(newest).unwrap_or(0);
    }
    let tips = branch_tips(&origin.common);
    let objects = origin.common.join("objects");
    let (false, Some(empty), Some(objects)) = (tips.is_empty(), empty, objects.to_str()) else {
        return 0;
    };
    let mut stdin = tips.join("\n");
    stdin.push('\n');
    let options = OwnOptions {
        timeout: Some(GIT_TIMEOUT),
        objects: Some(objects),
        stdin: Some(&stdin),
        ..OwnOptions::default()
    };
    let newest = git.own(
        empty,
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

fn describe(git: Option<&HostGit>, empty: Option<&str>, path: String) -> ReportRepo {
    let is_git = is_git_repo(&path);
    let origin = git.filter(|_| is_git).and_then(|git| {
        let env = |name: &str| git.env.get(name).map(OsString::from);
        let origin = read_repo_origin(Path::new(&path), &global_config_paths(env))?;
        Some((git, origin))
    });
    let (url, last_active) = origin.map_or_else(
        || (String::new(), 0),
        |(git, origin)| {
            (
                remote_address(&origin.url).0,
                last_commit_epoch(git, empty, &path, &origin),
            )
        },
    );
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
    let git = host_git(host);
    let git = git.as_ref();
    let empty = host
        .fetch_dir()
        .filter(|dir| dir.is_absolute())
        .and_then(|dir| empty_repo(&dir).ok());
    let empty = empty.as_deref().and_then(Path::to_str);
    let paths = report_repo_paths(host);
    std::thread::scope(|scope| {
        let repos: Vec<_> = paths
            .into_iter()
            .map(|path| scope.spawn(move || describe(git, empty, path)))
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
    git: Option<HostGit>,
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
        let own_branches = read_branches(&mine, &["refs/heads", "refs/remotes"]);
        if let Some((_, why)) = &own_branches.why
            && own_branches.refs.is_empty()
        {
            return not_read(raw, why.clone());
        }
        let env = |name: &str| git.env.get(name).map(OsString::from);
        let Some(origin) = read_repo_origin(Path::new(repo), &global_config_paths(env)) else {
            return not_read(raw, "its git settings could not be read".to_owned());
        };
        let settings = user_settings(git, repo);
        let user = settings.as_deref().unwrap_or_default();
        let (shown, address) = origin_address(&origin.raw_url, user);
        let remote = parse_remote_url(&shown);
        raw.remote_url = shown;
        // One commit has one short id in both repositories, so it is counted once.
        let head = mine(&["rev-parse", "--short", "HEAD"], None);
        let length = if head.ok { js_trim(&head.out).len() } else { 7 };
        let abbrev = format!("--abbrev={length}");

        // The origin's branches: fetched into LUCID's own repository (opt-in), else as the user
        // last fetched them.
        let wanted = selection.fetch.unwrap_or(run.options.fetch);
        let mut fetched = false;
        let mut copy = None;
        raw.fetch_ok = true;
        // The fetch runs with the user's own proxy, address and transfer settings, or not at all.
        match &address {
            Ok(address) if wanted && settings.is_some() => {
                match fetch(run.host, git, &origin, address, user, &raw.remote_url) {
                    Ok(own) => (fetched, copy) = (true, Some(own)),
                    Err((ran, why)) => {
                        (fetched, raw.fetch_ok, raw.fetch_reason) = (ran, false, Some(why));
                    }
                }
            }
            _ if origin.raw_url.is_empty() => {
                (raw.fetch_ok, raw.fetch_reason) = (false, Some("no remote configured".to_owned()));
            }
            _ if wanted && settings.is_none() => {
                let why = "not fetched: git gave no answer about your own git settings";
                (raw.fetch_ok, raw.fetch_reason) = (false, Some(why.to_owned()));
            }
            Err(why) if wanted => {
                (raw.fetch_ok, raw.fetch_reason) = (false, Some((*why).to_owned()));
            }
            _ => {}
        }
        if let Some(own) = &copy
            && let Ok(folder) = own.path()
        {
            let theirs = |args: &[&str], stdin: Option<&str>| {
                let options = OwnOptions {
                    timeout: Some(GIT_TIMEOUT),
                    stdin,
                    env: &[("GIT_ALLOW_PROTOCOL", "none")],
                    ..OwnOptions::default()
                };
                git.own(folder, args, &options)
            };
            let fetched_branches = read_branches(&theirs, &["refs/remotes/origin"]);
            branch_gaps(&own_branches, "", true, &mut raw.gaps);
            branch_gaps(&fetched_branches, " of origin", false, &mut raw.gaps);
            let picked = pick_branches(
                own_branches
                    .refs
                    .iter()
                    .filter(|b| !b.remote)
                    .chain(&fetched_branches.refs),
            );
            let (here, there): (Vec<&Branch>, Vec<&Branch>) =
                picked.iter().partition(|b| !b.remote);
            let mut logs = branch_logs(&mine, &here, &run.since, &abbrev, &mut raw.gaps);
            logs.extend(branch_logs(
                &theirs,
                &there,
                &run.since,
                &abbrev,
                &mut raw.gaps,
            ));
            raw.branch_logs = picked
                .iter()
                .filter_map(|b| {
                    let at = logs
                        .iter()
                        .position(|l| l.branch == b.name && l.remote == b.remote)?;
                    Some(logs.swap_remove(at))
                })
                .collect();
        } else {
            branch_gaps(&own_branches, "", false, &mut raw.gaps);
            let picked = pick_branches(own_branches.refs.iter());
            raw.branch_logs = branch_logs(&mine, &picked, &run.since, &abbrev, &mut raw.gaps);
        }
        drop(copy);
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
    /// still gives local history; a repo git does not read gives an entry that says why.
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
            git: host_git(host),
            options,
            since: period_start(report_period(options.since_days), SystemTime::now()),
        };
        selection.iter().map(|s| self.one(&run, s)).collect()
    }
}
