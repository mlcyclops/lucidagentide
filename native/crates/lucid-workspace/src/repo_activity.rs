// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The cross-repo activity annex of the engineering report (port of
//! `harness/brief/repo_activity.ts`, P-REPORT.9, and of `parseGitChanges` in `change_graph.ts`).
//!
//! Pure: `repo_collect` runs git and gh and passes their output in; this module parses and renders.
//! Commit subjects, PR titles, author and branch names are written by others: `clean`, or
//! `clean_code` for a code span, makes every one inert before it enters the markdown.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::LazyLock;

use regex::{Captures, Regex};
use serde::Serialize;
use serde_json::Value;

use crate::js::{WS_CLASS, is_js_ws, js_number, js_number_to_string, js_trim, parse_json_lenient};

/// JavaScript `.`: anything but a line terminator.
const ANY: &str = r"[^\n\r\x{2028}\x{2029}]";

fn pattern(p: &str) -> Regex {
    Regex::new(p).expect("static pattern compiles")
}

/// A commit of the period.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct Commit {
    /// Abbreviated hash.
    pub sha: String,
    /// Author name.
    pub author: String,
    /// `YYYY-MM-DD`.
    pub date: String,
    /// First line of the message.
    pub subject: String,
}

/// A branch and its commits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct BranchActivity {
    /// Short ref name.
    pub branch: String,
    /// An `origin/` branch with no local head.
    pub remote: bool,
    /// Newest first.
    pub commits: Vec<Commit>,
}

/// A pull request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct PrItem {
    /// Its number.
    pub number: u64,
    /// Title.
    pub title: String,
    /// Author's login.
    pub author: String,
    /// Lowercase state.
    pub state: String,
    /// Web address.
    pub url: String,
    /// The day it was merged, else last updated.
    pub updated_at: String,
}

/// Why pull requests are or are not listed for a repo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
#[expect(clippy::exhaustive_enums, reason = "the five TS statuses")]
pub enum PrStatus {
    /// Listed.
    Ok,
    /// Not asked for.
    SkippedOff,
    /// Not a GitHub remote.
    SkippedNonhub,
    /// `gh` is not signed in.
    SkippedUnauthed,
    /// `gh` failed.
    Error,
}

/// What kind of thing a [`RepoGap`] is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[expect(clippy::exhaustive_enums, reason = "the three TS kinds")]
pub enum GapKind {
    /// The list of branches, or one of them.
    Branches,
    /// The commits of a branch.
    Log,
    /// The line totals of the period.
    Diff,
}

/// One part of a repository git gave no answer for. The annex says so instead of showing nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct RepoGap {
    /// What it is.
    pub what: GapKind,
    /// What was not read, and why.
    pub text: String,
}

/// Whether the remote was synced.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct Fetch {
    /// It was, or was not asked for.
    pub ok: bool,
    /// Why not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// What the period changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct Totals {
    /// Lines added.
    pub added: u64,
    /// Lines removed.
    pub removed: u64,
    /// Files touched.
    pub files: usize,
    /// Distinct commits.
    pub commits: usize,
}

/// One repo's activity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct RepoActivity {
    /// Folder name.
    pub label: String,
    /// Folder.
    pub path: String,
    /// The `origin` URL, without user info.
    pub remote_url: String,
    /// Its host.
    pub host: String,
    /// The sync.
    pub fetch: Fetch,
    /// Branches with commits in the period.
    pub branches: Vec<BranchActivity>,
    /// Pull requests.
    pub prs: Vec<PrItem>,
    /// Why they are or are not there.
    pub pr_status: PrStatus,
    /// Totals.
    pub totals: Totals,
    /// Why nothing of this repository was read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_read: Option<String>,
    /// The parts that were not read.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub gaps: Vec<RepoGap>,
}

/// One branch's raw `git log` output.
#[derive(Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct BranchLog {
    /// Short ref name.
    pub branch: String,
    /// An `origin/` branch.
    pub remote: bool,
    /// Unit-separated lines (see [`parse_commits`]).
    pub log: String,
}

impl fmt::Debug for BranchLog {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BranchLog")
            .field("remote", &self.remote)
            .field("log_bytes", &self.log.len())
            .finish_non_exhaustive()
    }
}

/// The git and gh output collected for one repo. `Debug` prints neither the URL nor any output.
#[derive(Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct RepoRaw {
    /// Folder name.
    pub label: String,
    /// Folder.
    pub path: String,
    /// The `origin` URL.
    pub remote_url: String,
    /// The sync worked, or was not asked for.
    pub fetch_ok: bool,
    /// Why not.
    pub fetch_reason: Option<String>,
    /// Per branch.
    pub branch_logs: Vec<BranchLog>,
    /// `git diff --numstat`.
    pub numstat: String,
    /// `git diff --name-status`.
    pub name_status: String,
    /// `gh pr list --json` output (an array).
    pub pr_json: Option<String>,
    /// Why PRs are or are not there.
    pub pr_status: PrStatus,
    /// Why nothing of this repository was read.
    pub not_read: Option<String>,
    /// The parts that were not read.
    pub gaps: Vec<RepoGap>,
}

impl fmt::Debug for RepoRaw {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RepoRaw")
            .field("label", &self.label)
            .field("fetch_ok", &self.fetch_ok)
            .field("branches", &self.branch_logs.len())
            .field("pr_status", &self.pr_status)
            .finish_non_exhaustive()
    }
}

// ── remote URLs ─────────────────────────────────────────────────────────────────────────────────────

/// Host and `owner/repo` of a remote.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct RemoteRef {
    /// Lowercase host; empty when the URL is not understood.
    pub host: String,
    /// Organization or group path.
    pub owner: String,
    /// Repository name.
    pub repo: String,
    /// `github.com` or a subdomain.
    #[serde(rename = "isGitHub")]
    pub is_git_hub: bool,
}

/// Parses `https://host/o/r(.git)`, `git@host:o/r.git` and `ssh://git@host/o/r.git`. Anything else is
/// blank. User info ends at the last `@` before the path, a host never holds any, and an IPv6 host
/// keeps its brackets.
pub fn parse_remote_url(url: &str) -> RemoteRef {
    static SCHEME: LazyLock<Regex> = LazyLock::new(|| {
        pattern(&format!(
            r"^(?i-u:https?|ssh)://(?:[^/]*@)?(\[[^\]/]+\]|[^/:@]+)(?::[0-9]+)?/({ANY}+)$"
        ))
    });
    static SCP: LazyLock<Regex> =
        LazyLock::new(|| pattern(&format!(r"^[^/]+@([^/:@]+):({ANY}+)$")));
    let raw = js_trim(url);
    let found = SCHEME.captures(raw).or_else(|| SCP.captures(raw));
    let Some(found) = found else {
        return RemoteRef::default();
    };
    let path = &found[2];
    let path = path
        .len()
        .checked_sub(4)
        .and_then(|at| path.split_at_checked(at))
        .filter(|(_, tail)| tail.eq_ignore_ascii_case(".git"))
        .map_or(path, |(head, _)| head);
    let mut parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    let repo = parts.pop().unwrap_or_default().to_owned();
    let host = found[1].to_lowercase();
    let is_git_hub = host == "github.com" || host.ends_with(".github.com");
    RemoteRef {
        owner: parts.join("/"),
        host,
        repo,
        is_git_hub,
    }
}

/// An `origin` address as a report uses it. `Debug` does not print `address`, which may hold a login.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct RemoteAddress<'a> {
    /// What a page, a report, a log or an audit event may carry: no user name, password or query.
    pub shown: String,
    /// What git may fetch: an https or ssh address with no `%` before the path, else `None`.
    pub address: Option<&'a str>,
}

impl fmt::Debug for RemoteAddress<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RemoteAddress")
            .field("shown", &self.shown)
            .field("fetchable", &self.address.is_some())
            .finish()
    }
}

/// Splits `url` into what may be shown and what may be fetched. A path, another protocol and a
/// `<helper>::` form are never fetched. An address with an `@` after its host, or an ssh one with a
/// `?` or `#` there, is neither shown nor fetched: `shown` never holds any of the three.
pub fn remote_address(url: &str) -> RemoteAddress<'_> {
    const HOST: &str = r"[A-Za-z0-9][A-Za-z0-9._-]*|\[[0-9A-Fa-f:.]+\]";
    // git decodes `%` in an ssh address before it looks for the host, so none may stand before the path.
    static WEB: LazyLock<Regex> = LazyLock::new(|| {
        pattern(&format!(
            r"^((?i-u:https?))://([^{WS_CLASS}/?#\\]*@)?({HOST})(:[0-9]{{1,5}})?(/[^{WS_CLASS}@?#]*)([?#][^{WS_CLASS}@]*)?$"
        ))
    });
    static SSH: LazyLock<Regex> = LazyLock::new(|| {
        pattern(&format!(
            r"^(?i-u:ssh)://(?:[A-Za-z0-9_][A-Za-z0-9_.+-]*@)?({HOST})(:[0-9]{{1,5}})?(/[^{WS_CLASS}@?#]+)$"
        ))
    });
    // `[user@]host:path`. One letter before the colon is a Windows drive.
    static SCP: LazyLock<Regex> = LazyLock::new(|| {
        pattern(&format!(
            r"^(?:[A-Za-z0-9_][A-Za-z0-9_.+-]*@)?([A-Za-z0-9][A-Za-z0-9._-]+|\[[0-9A-Fa-f:.]+\]):([^{WS_CLASS}@?#]+)$"
        ))
    });
    let raw = js_trim(url);
    let part = |found: &Captures<'_>, at| found.get(at).map_or("", |m| m.as_str()).to_owned();
    if let Some(found) = WEB.captures(raw) {
        let scheme = found[1].to_ascii_lowercase();
        let plain_login = !found.get(2).is_some_and(|m| m.as_str().contains('%'));
        return RemoteAddress {
            address: (scheme == "https" && plain_login).then_some(raw),
            shown: format!("{scheme}://{}{}{}", &found[3], part(&found, 4), &found[5]),
        };
    }
    if let Some(found) = SSH.captures(raw) {
        return RemoteAddress {
            shown: format!("ssh://{}{}{}", &found[1], part(&found, 2), &found[3]),
            address: Some(raw),
        };
    }
    // `//` after the colon is another scheme, `::` names a helper.
    if let Some(found) = SCP
        .captures(raw)
        .filter(|found| !found[2].starts_with(':') && !found[2].starts_with("//"))
    {
        return RemoteAddress {
            shown: format!("ssh://{}/{}", &found[1], found[2].trim_start_matches('/')),
            address: Some(raw),
        };
    }
    let shown = if raw.contains(['@', '?', '#']) {
        "(address not shown)"
    } else {
        raw
    };
    RemoteAddress {
        shown: shown.to_owned(),
        address: None,
    }
}

/// git's or ssh's error output as one line of a report: the line that names the cause, with `shown`
/// in place of every address and without the user of a `user@host`.
pub fn plain_reason(err: &str, shown: &str) -> String {
    static REDIRECT: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"returned error: 30[12378](?-u:\b)"));
    static NO_LOGIN: LazyLock<Regex> = LazyLock::new(|| {
        pattern(r"(?:^|[\n\r\x{2028}\x{2029}])fatal: unable to get password from user")
    });
    static ADVICE: LazyLock<Regex> = LazyLock::new(|| pattern(r"^(?i-u:remote|warning|hint):"));
    static CAUSE: LazyLock<Regex> = LazyLock::new(|| {
        pattern(&format!(
            r"^(?:(?i-u:fatal|error|ssh):|{ANY}*(?i-u:permission denied|host key verification))"
        ))
    });
    static PREFIX: LazyLock<Regex> = LazyLock::new(|| {
        pattern(&format!(
            r"^(?:fatal|error): (?:unable to access '[^{WS_CLASS}]*': )?"
        ))
    });
    // The group is what may close the address in a sentence; it stays.
    static ADDRESS: LazyLock<Regex> = LazyLock::new(|| {
        pattern(&format!(
            r#"(?i-u:[a-z][a-z0-9+.-]*)://[^{WS_CLASS}]+?(['"]?[:,.]?(?:{WS_CLASS}|$))"#
        ))
    });
    static USER: LazyLock<Regex> =
        LazyLock::new(|| pattern(&format!(r#"[^{WS_CLASS}'"]*@([^{WS_CLASS}])"#)));
    if REDIRECT.is_match(err) {
        return "the address redirects to another one, which LUCID does not follow".to_owned();
    }
    if NO_LOGIN.is_match(err) {
        return "the host asks for a login, and your git settings give none for it".to_owned();
    }
    let mut lines = err
        .split('\n')
        .map(js_trim)
        .filter(|line| !line.is_empty() && !ADVICE.is_match(line));
    let first = lines.clone().next();
    let line = lines
        .find(|line| CAUSE.is_match(line))
        .or(first)
        .unwrap_or("git gave no answer");
    let line = PREFIX.replace(line, "");
    let shown = if shown.is_empty() {
        "(address not shown)"
    } else {
        shown
    };
    // `shown` goes in as text, a `$` in it included.
    let line = ADDRESS.replace_all(&line, |found: &Captures<'_>| {
        format!("{shown}{}", &found[1])
    });
    let line = USER.replace_all(&line, "$1");
    first_units(js_trim(&line), 160)
}

/// `url` as it may be shown: no user info, query or fragment. An `ssh` user written `git@host:path`
/// stays, as do local paths.
pub fn without_user_info(url: &str) -> String {
    let after_at = |s: &str| s.rsplit_once('@').map(|(_, host)| host.to_owned());
    let Some((scheme, rest)) = url.split_once("://") else {
        // `user:secret@host:path`: a colon before the `@`, all before the first `/`.
        let head = url.split('/').next().unwrap_or_default();
        let has_password = head
            .rsplit_once('@')
            .is_some_and(|(user, _)| user.contains(':'));
        return after_at(head).filter(|_| has_password).map_or_else(
            || url.to_owned(),
            |host| format!("{host}{}", url.split_at(head.len()).1),
        );
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let port_is_number = host
        .rsplit_once(':')
        .is_none_or(|(_, port)| host.ends_with(']') || port.bytes().all(|b| b.is_ascii_digit()));
    if !port_is_number {
        // A `/` inside the password cut the authority short: everything up to the last `@` goes.
        return format!("{scheme}://{}", after_at(rest).unwrap_or_default());
    }
    let path = tail.split(['?', '#']).next().unwrap_or_default();
    format!("{scheme}://{host}{path}")
}

// ── parsers ─────────────────────────────────────────────────────────────────────────────────────────

/// Parses `git log --pretty=format:%h%x1f%an%x1f%ad%x1f%s` lines. A malformed line is skipped.
pub fn parse_commits(log: &str) -> Vec<Commit> {
    log.split('\n')
        .filter(|line| !js_trim(line).is_empty())
        .filter_map(|line| {
            let mut fields = line.split('\x1f').map(|f| js_trim(f).to_owned());
            Some(Commit {
                sha: fields.next()?,
                author: fields.next()?,
                date: fields.next()?,
                subject: fields.next()?,
            })
        })
        .collect()
}

/// JavaScript `String(v)`.
fn js_string(v: &Value) -> String {
    match v {
        Value::Null => "null".to_owned(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => js_number_to_string(n.as_f64().unwrap_or(f64::NAN)),
        Value::String(s) => s.clone(),
        Value::Array(a) => a
            .iter()
            .map(|x| {
                if x.is_null() {
                    String::new()
                } else {
                    js_string(x)
                }
            })
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(_) => "[object Object]".to_owned(),
    }
}

/// JavaScript truthiness.
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|n| n != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// A whole PR number above zero.
fn pr_number(v: Option<&Value>) -> Option<u64> {
    let n = match v? {
        Value::Null => return None,
        Value::Bool(b) => f64::from(u8::from(*b)),
        Value::Number(n) => n.as_f64()?,
        other => js_number(&js_string(other)),
    };
    let text = js_number_to_string(n);
    text.parse().ok().filter(|&n| n > 0)
}

/// The first `max` UTF-16 units.
pub(crate) fn first_units(s: &str, max: usize) -> String {
    let mut units = 0;
    let mut out = String::new();
    for c in s.chars() {
        if units == max {
            break;
        }
        units += c.len_utf16();
        // A cut inside a surrogate pair leaves half of it, which only U+FFFD can stand for.
        out.push(if units > max { '\u{fffd}' } else { c });
        units = units.min(max);
    }
    out
}

/// Parses `gh pr list --json number,title,author,state,url,updatedAt,mergedAt`. Bad JSON or no array
/// gives no PRs; an entry without a number above zero is dropped.
pub fn parse_pr_json(json: Option<&str>) -> Vec<PrItem> {
    let Some(Value::Array(all)) = json.and_then(parse_json_lenient) else {
        return Vec::new();
    };
    all.iter()
        .filter_map(|o| {
            let text = |k: &str| {
                o.get(k)
                    .filter(|v| !v.is_null())
                    .map(js_string)
                    .unwrap_or_default()
            };
            let author = match o.get("author") {
                Some(a @ (Value::Object(_) | Value::Array(_))) => a
                    .get("login")
                    .filter(|v| !v.is_null())
                    .map(js_string)
                    .unwrap_or_default(),
                _ => text("author"),
            };
            // A merged PR is dated by its merge, not its last update.
            let when = ["mergedAt", "updatedAt", "updated_at"]
                .iter()
                .find_map(|k| o.get(*k).filter(|v| truthy(v)))
                .map(js_string)
                .unwrap_or_default();
            Some(PrItem {
                number: pr_number(o.get("number"))?,
                title: text("title"),
                author,
                state: text("state").to_lowercase(),
                url: text("url"),
                updated_at: first_units(&when, 10),
            })
        })
        .collect()
}

/// Lines added and removed per file, from `git diff --numstat` and `--name-status`.
fn parse_git_changes(numstat: &str, name_status: &str) -> HashMap<String, (u64, u64)> {
    static NUMSTAT: LazyLock<Regex> =
        LazyLock::new(|| pattern(&format!("^([0-9]+|-)\t([0-9]+|-)\t({ANY}+)$")));
    static STATUS: LazyLock<Regex> =
        LazyLock::new(|| pattern(&format!("^([AMDR])[0-9]*\t({ANY}+)$")));
    static RENAMED: LazyLock<Regex> =
        LazyLock::new(|| pattern(&format!("{ANY}*=>[\\s\\x{{feff}}]*")));
    let count = |s: &str| {
        if s == "-" {
            0
        } else {
            s.parse().unwrap_or(u64::MAX)
        }
    };
    let mut files = HashMap::new();
    for line in numstat.split('\n') {
        let Some(m) = NUMSTAT.captures(js_trim(line)) else {
            continue;
        };
        if &m[1] == "-" && &m[2] == "-" {
            continue; // binary: no line counts
        }
        let path = if m[3].contains("=>") {
            RENAMED.replace(&m[3], "").replace(['{', '}'], "")
        } else {
            m[3].to_owned()
        };
        files.insert(path, (count(&m[1]), count(&m[2])));
    }
    for line in name_status.split('\n') {
        let Some(m) = STATUS.captures(js_trim(line)) else {
            continue;
        };
        // A deleted binary file has no numstat line.
        if &m[1] == "D" {
            let path = m[2].rsplit('\t').next().unwrap_or_default();
            files.entry(path.to_owned()).or_insert((0, 0));
        }
    }
    files
}

/// Assembles one repo's activity; totals come from the numstat diff.
pub fn build_repo_activity(raw: &RepoRaw) -> RepoActivity {
    let branches: Vec<BranchActivity> = raw
        .branch_logs
        .iter()
        .map(|b| BranchActivity {
            branch: b.branch.clone(),
            remote: b.remote,
            commits: parse_commits(&b.log),
        })
        .filter(|b| !b.commits.is_empty())
        .collect();
    let files = parse_git_changes(&raw.numstat, &raw.name_status);
    let (added, removed) = files.values().fold((0_u64, 0_u64), |(a, r), &(x, y)| {
        (a.saturating_add(x), r.saturating_add(y))
    });
    let commits: HashSet<&str> = branches
        .iter()
        .flat_map(|b| b.commits.iter().map(|c| c.sha.as_str()))
        .collect();
    let totals = Totals {
        added,
        removed,
        files: files.len(),
        commits: commits.len(),
    };
    let prs = if raw.pr_status == PrStatus::Ok {
        parse_pr_json(raw.pr_json.as_deref())
    } else {
        Vec::new()
    };
    RepoActivity {
        label: raw.label.clone(),
        path: raw.path.clone(),
        remote_url: without_user_info(&raw.remote_url),
        host: parse_remote_url(&raw.remote_url).host,
        fetch: Fetch {
            ok: raw.fetch_ok,
            reason: raw.fetch_reason.clone(),
        },
        branches,
        prs,
        pr_status: raw.pr_status,
        totals,
        not_read: raw.not_read.clone().filter(|why| !why.is_empty()),
        gaps: raw.gaps.clone(),
    }
}

// ── untrusted text ──────────────────────────────────────────────────────────────────────────────────

/// One line of at most `max` UTF-16 units: no control characters, no backtick.
fn one_line(s: &str, max: usize) -> String {
    static CONTROLS: LazyLock<Regex> = LazyLock::new(|| pattern(r"[\x00-\x1f]+"));
    static TICKS: LazyLock<Regex> = LazyLock::new(|| pattern("`+"));
    let spaced = CONTROLS.replace_all(s, " ");
    let t = TICKS.replace_all(js_trim(&spaced), "'");
    if t.encode_utf16().count() <= max {
        return t.into_owned();
    }
    let cut = first_units(&t, max.saturating_sub(1));
    format!("{}\u{2026}", cut.trim_end_matches(is_js_ws))
}

/// HTML and table pipes as entities.
fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('|', "&#124;")
}

fn or_dash(t: String) -> String {
    if t.is_empty() { "-".to_owned() } else { t }
}

/// Makes externally written text inert inside a code span, where markdown makes no link and decodes
/// no entity: one line, no backtick, HTML and pipes escaped, at most `max` UTF-16 units before the
/// escaping; `-` when empty.
pub fn clean_code(s: &str, max: usize) -> String {
    or_dash(escape_html(&one_line(s, max)))
}

/// Makes externally written text inert markdown: as [`clean_code`], and no link or image, neither
/// from brackets nor from what a renderer links by itself (an address, `www.`, an e-mail).
pub fn clean(s: &str, max: usize) -> String {
    static WWW: LazyLock<Regex> = LazyLock::new(|| pattern(r"((?i-u:www))\."));
    let t = escape_html(&one_line(s, max))
        .replace('\\', "&bsol;")
        .replace('[', "&lbrack;")
        .replace(']', "&rbrack;")
        .replace("://", "&colon;//");
    or_dash(WWW.replace_all(&t, "${1}&period;").replace('@', "&commat;"))
}

fn skip_reason(status: PrStatus) -> &'static str {
    match status {
        PrStatus::Ok => "",
        PrStatus::SkippedOff => "PRs not requested for this repo",
        PrStatus::SkippedNonhub => "not a GitHub remote",
        PrStatus::SkippedUnauthed => "GitHub CLI (`gh`) not authenticated",
        PrStatus::Error => {
            "the GitHub CLI returned an error or an answer LUCID could not read, so they are not listed"
        }
    }
}

// ── the annex ───────────────────────────────────────────────────────────────────────────────────────

/// How much the annex prints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct AnnexOptions {
    /// Commits listed per branch.
    pub per_branch: usize,
    /// The report period, named when given.
    pub period_days: Option<u32>,
}

impl Default for AnnexOptions {
    fn default() -> Self {
        AnnexOptions {
            per_branch: 12,
            period_days: None,
        }
    }
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

fn annex_repo(a: &RepoActivity, per_branch: usize, out: &mut Vec<String>) {
    let remote = if !a.remote_url.is_empty() {
        format!("  \u{b7}  `{}`", clean_code(&a.remote_url, 120))
    } else if a.not_read.is_none() {
        "  \u{b7}  _local only (no remote)_".to_owned()
    } else {
        String::new() // whether there is one may be what was not read
    };
    out.push(format!("### {}{remote}", clean(&a.label, 60)));
    out.push(String::new());
    if let Some(why) = &a.not_read {
        out.push(format!("_not read: {}_", clean(why, 200)));
        out.push(String::new());
        return;
    }
    out.push(if a.fetch.ok {
        "_Fetched from remote \u{2713}_".to_owned()
    } else {
        let reason = a.fetch.reason.as_deref().filter(|r| !r.is_empty());
        format!(
            "_Fetch failed: {} - showing local refs only._",
            clean(reason.unwrap_or("unknown error"), 160)
        )
    });
    let t = a.totals;
    let lines = if a.gaps.iter().any(|g| g.what == GapKind::Diff) {
        String::new() // unknown, so none are claimed
    } else {
        format!(
            "**+{} / -{}** across **{}** file{} \u{b7} ",
            t.added,
            t.removed,
            t.files,
            plural(t.files)
        )
    };
    out.push(format!(
        "Activity: {lines}**{}** commit{}.",
        t.commits,
        plural(t.commits)
    ));
    out.push(String::new());

    for g in &a.gaps {
        out.push(format!("_Could not read {}_", clean(&g.text, 240)));
        out.push(String::new());
    }
    annex_branches(a, per_branch, out);
    annex_prs(a, out);
}

fn annex_branches(a: &RepoActivity, per_branch: usize, out: &mut Vec<String>) {
    if !a.branches.is_empty() {
        out.push("**Recent commits by branch**".to_owned());
        out.push(String::new());
        for b in &a.branches {
            let marker = if b.remote { " _(remote)_" } else { "" };
            out.push(format!("- `{}`{marker}", clean_code(&b.branch, 60)));
            for c in b.commits.iter().take(per_branch) {
                let author = if c.author.is_empty() {
                    String::new()
                } else {
                    format!(" _({})_", clean(&c.author, 40))
                };
                out.push(format!(
                    "  - `{}` {} - {}{author}",
                    clean_code(&c.sha, 12),
                    clean(&c.date, 10),
                    clean(&c.subject, 140)
                ));
            }
            if b.commits.len() > per_branch {
                out.push(format!(
                    "  - _\u{2026}and {} more_",
                    b.commits.len() - per_branch
                ));
            }
        }
        out.push(String::new());
    } else if !a.gaps.iter().any(|g| g.what != GapKind::Diff) {
        out.push("_No recent commits in the selected window._".to_owned());
        out.push(String::new());
    }
}

fn annex_prs(a: &RepoActivity, out: &mut Vec<String>) {
    if a.pr_status != PrStatus::Ok {
        out.push(format!(
            "_Pull requests skipped: {}._",
            skip_reason(a.pr_status)
        ));
    } else if a.prs.is_empty() {
        out.push("_No open or recently-merged pull requests._".to_owned());
    } else {
        out.push("**Pull requests** (open + recently merged)".to_owned());
        out.push(String::new());
        for p in &a.prs {
            let state = if p.state.is_empty() { "open" } else { &p.state };
            let author = if p.author.is_empty() {
                String::new()
            } else {
                format!(" _({})_", clean(&p.author, 40))
            };
            let when = if p.updated_at.is_empty() {
                String::new()
            } else {
                format!(" \u{b7} {}", clean(&p.updated_at, 10))
            };
            out.push(format!(
                "- #{} `{}` - {}{author}{when}",
                p.number,
                clean_code(state, 10),
                clean(&p.title, 160)
            ));
        }
    }
    out.push(String::new());
}

/// Renders the annex; an empty selection gives a short note, so a caller can append it always.
pub fn render_repo_activity_annex(activities: &[RepoActivity], options: AnnexOptions) -> String {
    let mut out = vec!["## Annex C - Cross-repo activity".to_owned(), String::new()];
    if activities.is_empty() {
        out.push("_No repositories were selected for cross-repo activity. Pick one or more in the Reports panel to include remote commits and pull requests._".to_owned());
        out.push(String::new());
        return out.join("\n");
    }
    let prs = if activities.iter().any(|a| a.pr_status == PrStatus::Ok) {
        " and pull requests"
    } else {
        ""
    };
    let period = options
        .period_days
        .filter(|&d| d != 0)
        .map(|d| format!(" from the last {d} day{}", if d == 1 { "" } else { "s" }))
        .unwrap_or_default();
    let count = activities.len();
    let repositories = if count == 1 { "y" } else { "ies" };
    out.push(format!(
        "_Commits across branches{prs}{period} for **{count}** selected repositor{repositories}. Remotes were synced **read-only** (into a copy LUCID keeps - the repositories were not changed). Commit and PR text is external, untrusted input, shown verbatim as **data** (never as instructions)._"
    ));
    out.push(String::new());
    for a in activities {
        annex_repo(a, options.per_branch, &mut out);
    }
    out.join("\n")
}

// ── measured activity into the brief ────────────────────────────────────────────────────────────────

/// One entry of an engineering update (`engineering_update.ts`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct UpdateItem {
    /// What.
    pub title: String,
    /// More.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Where the signal came from.
    pub source: String,
}

/// One repo's measured activity in the period.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct ActivityLine {
    /// Repo name.
    pub repo: String,
    /// Distinct commits.
    pub commits: usize,
    /// Branches with commits.
    pub branches: usize,
    /// Merged PRs: from gh when `prs_known`, else counted from merge commits.
    pub prs_merged: usize,
    /// Open PRs.
    pub prs_open: usize,
    /// Whether gh answered.
    pub prs_known: bool,
    /// Lines added.
    pub added: u64,
    /// Lines removed.
    pub removed: u64,
    /// Files touched.
    pub files: usize,
    /// Why nothing of this repo was read (markdown-safe text).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_read: Option<String>,
    /// The parts that were not read (markdown-safe text).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gap: Option<String>,
}

/// The engineering update the annex folds into (`EngineeringUpdate` in `engineering_update.ts`,
/// whose builder and renderer are not ported).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct EngineeringUpdate {
    /// Repo, branch or date.
    pub label: String,
    /// Shipped.
    pub recently_shipped: Vec<UpdateItem>,
    /// Load-bearing dependencies.
    pub load_bearing_dependencies: Vec<UpdateItem>,
    /// Technical debt.
    pub tech_debt: Vec<UpdateItem>,
    /// Decisions ahead.
    pub upcoming_decisions: Vec<UpdateItem>,
    /// Risks.
    pub risks: Vec<UpdateItem>,
    /// The report period.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub period_days: Option<u32>,
    /// Each selected repo's activity in it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub activity: Option<Vec<ActivityLine>>,
}

/// Increment and ADR codes in a title: how a PR is matched to a log entry.
fn codes_of(s: &str) -> impl Iterator<Item = &str> {
    static CODES: LazyLock<Regex> = LazyLock::new(|| {
        pattern(r"(?-u:\b)(?:ADR-[0-9]+|P-[A-Z][A-Z0-9-]*(?:\.[A-Za-z0-9]+)+)(?-u:\b)")
    });
    CODES.find_iter(s).map(|m| m.as_str())
}

/// Folds the repos' measured activity into the update so its headline agrees with the annex: an
/// activity line per repo; "recently shipped" gets every merged PR of the period (with no PR data,
/// the non-merge commit subjects), at most `per_repo` each and minus those whose code a log entry
/// already names; open PRs lead "upcoming decisions".
pub fn fold_activity(
    update: &EngineeringUpdate,
    activities: &[RepoActivity],
    period_days: u32,
    per_repo: usize,
) -> EngineeringUpdate {
    static MERGE: LazyLock<Regex> = LazyLock::new(|| {
        pattern(r"^(?i-u:merge (?:pull request #[0-9]+|branch|remote-tracking branch))(?-u:\b)")
    });
    static MERGED_PR: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"^(?i-u:merge pull request #)[0-9]"));
    let logged: HashSet<&str> = update
        .recently_shipped
        .iter()
        .flat_map(|item| codes_of(&item.title))
        .collect();
    let is_logged = |text: &str| codes_of(text).any(|c| logged.contains(c));
    let (mut shipped, mut open, mut lines) = (Vec::new(), Vec::new(), Vec::new());
    for a in activities {
        let repo = clean(&a.label, 60);
        let place = if activities.len() > 1 {
            format!(" in {repo}")
        } else {
            String::new()
        };
        let mut seen = HashSet::new();
        let commits: Vec<&Commit> = a
            .branches
            .iter()
            .flat_map(|b| &b.commits)
            .filter(|c| seen.insert(c.sha.as_str()))
            .collect();
        let known = a.pr_status == PrStatus::Ok;
        let in_state =
            |state: &'static str| a.prs.iter().filter(move |p| known && p.state == state);
        let merged = if known {
            in_state("merged").count()
        } else {
            commits
                .iter()
                .filter(|c| MERGED_PR.is_match(&c.subject))
                .count()
        };
        lines.push(ActivityLine {
            repo: repo.clone(),
            commits: commits.len(),
            branches: a.branches.len(),
            prs_merged: merged,
            prs_open: in_state("open").count(),
            prs_known: known,
            added: a.totals.added,
            removed: a.totals.removed,
            files: a.totals.files,
            not_read: a.not_read.as_deref().map(|why| clean(why, 200)),
            gap: (!a.gaps.is_empty()).then(|| {
                let gaps: Vec<_> = a.gaps.iter().map(|g| clean(&g.text, 160)).collect();
                gaps.join("; ")
            }),
        });
        let pr_item = |number: u64, title: &str, detail: String| UpdateItem {
            title: clean(title, 160),
            detail: Some(detail),
            source: format!("{repo} #{number}"),
        };
        if known {
            shipped.extend(
                in_state("merged")
                    .filter(|p| !is_logged(&p.title))
                    .take(per_repo)
                    .map(|p| {
                        let detail = format!(
                            "pull request #{} merged {}{place}",
                            p.number,
                            clean(&p.updated_at, 10)
                        );
                        pr_item(p.number, &p.title, detail)
                    }),
            );
        } else {
            shipped.extend(
                commits
                    .iter()
                    .filter(|c| !MERGE.is_match(&c.subject) && !is_logged(&c.subject))
                    .take(per_repo)
                    .map(|c| {
                        let sha = clean(&c.sha, 12);
                        UpdateItem {
                            title: clean(&c.subject, 160),
                            detail: Some(format!("commit {sha} on {}{place}", clean(&c.date, 10))),
                            source: format!("{repo} {sha}"),
                        }
                    }),
            );
        }
        open.extend(in_state("open").take(per_repo).map(|p| {
            let detail = format!("open pull request #{}, awaiting review{place}", p.number);
            pr_item(p.number, &p.title, detail)
        }));
    }
    let mut out = update.clone();
    out.period_days = Some(period_days);
    out.activity = Some(lines);
    out.recently_shipped.extend(shipped);
    open.append(&mut out.upcoming_decisions);
    out.upcoming_decisions = open;
    out
}
