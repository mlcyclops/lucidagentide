// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/repo_identity.ts` (P-REPO.1, ADR-0406): which repository a session works on, and
//! where its commits go. Pure: no file system, no spawn.

use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::sync::LazyLock;

use lucid_base::git_url::{GitProvider, parse_git_remote, provider_label};
use regex::Regex;
use serde::{Serialize, Serializer};
use serde_json::Value;

use crate::js::{WS_CLASS, decode_uri_component, js_trim};

/// Where `git push` on the current branch goes. `host` is "" for a remote that is a local path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS record")]
pub struct RepoPush {
    /// The git remote name (`origin`, `upstream`, ...).
    pub remote: String,
    /// The remote branch the push updates; "" on a detached HEAD.
    pub branch: String,
    /// Lowercase host.
    pub host: String,
    /// Provider inferred from the host.
    #[serde(serialize_with = "provider_name")]
    pub provider: GitProvider,
    /// Owner / group path; "" when there is none.
    pub owner: String,
    /// Repository name.
    pub repo: String,
    /// The repo's web page, or "" when the host has no known web layout.
    pub web_url: String,
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's serialize_with signature"
)]
fn provider_name<S: Serializer>(p: &GitProvider, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(p.as_str())
}

/// One git repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS record")]
pub struct RepoView {
    /// The repository's top-level folder.
    pub root: String,
    /// Folder name of `root`.
    pub name: String,
    /// Current branch; "" on a detached HEAD.
    pub branch: String,
    /// Short commit id of HEAD; "" in a repo with no commits yet.
    pub head: String,
    /// A linked worktree (its git dir differs from the common one).
    pub worktree: bool,
    /// How many remotes the repo has; 0 means commits can only stay on this machine.
    pub remotes: usize,
    /// Where a push goes.
    pub push: Option<RepoPush>,
}

/// Why the shown repo was picked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirrored from the TS union"
)]
pub enum RepoSource {
    /// The repo the session's own tool calls touched last.
    Activity,
    /// The session folder's repo.
    Folder,
}

/// The repo a session works on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS record")]
pub struct RepoContext {
    /// The session's working folder.
    pub cwd: String,
    /// The repo to show.
    pub repo: Option<RepoView>,
    /// Why `repo` was picked.
    pub source: Option<RepoSource>,
    /// Other repos this session touched, most recent first (the shown one excluded).
    pub others: Vec<RepoView>,
}

// ---------------------------------------------------------------------------------------- git config

/// One `remote.<name>` section. `Debug` never prints the URLs: they may hold a token.
#[derive(Clone, Default, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS record")]
pub struct GitRemoteConfig {
    /// First `url`.
    pub url: Option<String>,
    /// First `pushurl`.
    pub push_url: Option<String>,
}

/// `<set>` or `<unset>`, never the value.
fn redacted(v: Option<&String>) -> &'static str {
    if v.is_some() { "<set>" } else { "<unset>" }
}

impl fmt::Debug for GitRemoteConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GitRemoteConfig")
            .field("url", &redacted(self.url.as_ref()))
            .field("push_url", &redacted(self.push_url.as_ref()))
            .finish()
    }
}

/// One `branch.<name>` section. git accepts a URL as `remote`, so `Debug` prints no value.
#[derive(Clone, Default, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS record")]
pub struct GitBranchConfig {
    /// `branch.<b>.remote`.
    pub remote: Option<String>,
    /// `branch.<b>.pushRemote`.
    pub push_remote: Option<String>,
    /// `branch.<b>.merge`.
    pub merge: Option<String>,
}

impl fmt::Debug for GitBranchConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GitBranchConfig")
            .field("remote", &redacted(self.remote.as_ref()))
            .field("push_remote", &redacted(self.push_remote.as_ref()))
            .field("merge", &redacted(self.merge.as_ref()))
            .finish()
    }
}

/// The config keys the push rules read.
#[derive(Clone, Default, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS record")]
pub struct PushConfig {
    /// Remotes by name.
    pub remotes: BTreeMap<String, GitRemoteConfig>,
    /// Branches by name.
    pub branches: BTreeMap<String, GitBranchConfig>,
    /// `remote.pushDefault`: the remote every branch pushes to unless it names its own.
    pub push_default: Option<String>,
    /// `push.default`, lowercased (`simple` when unset).
    pub push_mode: Option<String>,
}

// Remote names and `pushDefault` can themselves be URLs, so only counts are printed.
impl fmt::Debug for PushConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PushConfig")
            .field("remotes", &self.remotes.len())
            .field("branches", &self.branches.len())
            .field("push_default", &redacted(self.push_default.as_ref()))
            .field("push_mode", &self.push_mode)
            .finish()
    }
}

/// The regexp handed to `git config -z --get-regexp`: exactly the keys the push rules read.
pub const PUSH_CONFIG_REGEXP: &str = r"^(remote\..*\.(url|pushurl)|branch\..*\.(remote|pushremote|merge)|remote\.pushdefault|push\.default)$";

/// Parses `git config -z --get-regexp` output: entries end in NUL, key and value split at the first
/// LF. git keeps the subsection (remote or branch name) as written, so the name is everything between
/// the first and the last dot. The first URL wins for a multi-valued remote key.
pub fn parse_git_config_z(out: &str) -> PushConfig {
    let mut cfg = PushConfig::default();
    for entry in out.split('\0').filter(|e| !e.is_empty()) {
        let (key, value) = entry.split_once('\n').unwrap_or((entry, ""));
        let lower = key.to_lowercase();
        // Later scopes print later (system, global, local), and the last scalar wins.
        if lower == "remote.pushdefault" {
            if !value.is_empty() {
                cfg.push_default = Some(value.to_owned());
            }
            continue;
        }
        if lower == "push.default" {
            if !value.is_empty() {
                cfg.push_mode = Some(value.to_lowercase());
            }
            continue;
        }
        let (Some(first), Some(last)) = (key.find('.'), key.rfind('.')) else {
            continue;
        };
        if last <= first {
            continue;
        }
        let name = &key[first + 1..last];
        if name.is_empty() || value.is_empty() {
            continue;
        }
        let variable = key[last + 1..].to_lowercase();
        match key[..first].to_lowercase().as_str() {
            "remote" => {
                let r = cfg.remotes.entry(name.to_owned()).or_default();
                let slot = match variable.as_str() {
                    "url" => &mut r.url,
                    "pushurl" => &mut r.push_url,
                    _ => continue,
                };
                slot.get_or_insert_with(|| value.to_owned());
            }
            "branch" => {
                let b = cfg.branches.entry(name.to_owned()).or_default();
                let slot = match variable.as_str() {
                    "remote" => &mut b.remote,
                    "pushremote" => &mut b.push_remote,
                    "merge" => &mut b.merge,
                    _ => continue,
                };
                *slot = Some(value.to_owned());
            }
            _ => {}
        }
    }
    cfg
}

/// The remote and remote branch of a bare `git push`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS record")]
pub struct PushTarget {
    /// Remote name.
    pub remote: String,
    /// Remote branch; "" on a detached HEAD.
    pub branch: String,
}

/// The remote and remote branch a bare `git push` targets, by git's own precedence. `None` when the
/// repo has no usable remote (none configured, or the branch tracks `.`). On a detached HEAD
/// (`branch` "") the remote is still named, with branch "".
pub fn push_target(cfg: &PushConfig, branch: &str) -> Option<PushTarget> {
    let b = (!branch.is_empty())
        .then(|| cfg.branches.get(branch))
        .flatten();
    let fallback = if cfg.remotes.contains_key("origin") {
        Some("origin")
    } else if cfg.remotes.len() == 1 {
        cfg.remotes.keys().next().map(String::as_str)
    } else {
        None
    };
    let remote = b
        .and_then(|b| b.push_remote.as_deref())
        .or(cfg.push_default.as_deref())
        .or_else(|| b.and_then(|b| b.remote.as_deref()))
        .or(fallback)?;
    if remote.is_empty() || remote == "." || !cfg.remotes.contains_key(remote) {
        return None;
    }
    // Only push.default=upstream pushes to a differently named tracked branch.
    let upstream_mode = matches!(cfg.push_mode.as_deref(), Some("upstream" | "tracking"));
    let tracked = b
        .filter(|b| upstream_mode && b.remote.as_deref() == Some(remote))
        .and_then(|b| b.merge.as_deref())
        .map(|m| m.strip_prefix("refs/heads/").unwrap_or(m))
        .filter(|m| !m.is_empty());
    Some(PushTarget {
        remote: remote.to_owned(),
        branch: if branch.is_empty() {
            String::new()
        } else {
            tracked.unwrap_or(branch).to_owned()
        },
    })
}

/// `^(prefix)?<domain>(-|$)`: the public host, or an ssh config alias of it.
fn is_public_host(host: &str, ssh_prefix: &str, domain: &str) -> bool {
    host.strip_prefix(ssh_prefix)
        .unwrap_or(host)
        .strip_prefix(domain)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
}

/// The repo's web page for hosts with a known layout; "" otherwise. ssh host aliases such as
/// `github.com-work` still point at github.com.
pub fn web_url_for(host: &str, provider: GitProvider, owner: &str, repo: &str) -> String {
    if host.is_empty() || repo.is_empty() {
        return String::new();
    }
    let path = if owner.is_empty() {
        repo.to_owned()
    } else {
        format!("{owner}/{repo}")
    };
    let site = match provider {
        GitProvider::Github if is_public_host(host, "ssh.", "github.com") => "github.com",
        GitProvider::Gitlab if is_public_host(host, "altssh.", "gitlab.com") => "gitlab.com",
        GitProvider::Github | GitProvider::Gitlab => host,
        GitProvider::Bitbucket => "bitbucket.org",
        GitProvider::Azure if host == "dev.azure.com" => "dev.azure.com",
        GitProvider::Azure | GitProvider::Other => return String::new(),
    };
    format!("https://{site}/{path}")
}

/// Builds the push half from a remote name, a branch and the remote's push URL.
pub fn push_from(remote: &str, branch: &str, url: &str) -> RepoPush {
    let mut push = RepoPush {
        remote: remote.to_owned(),
        branch: branch.to_owned(),
        host: String::new(),
        provider: GitProvider::Other,
        owner: String::new(),
        repo: String::new(),
        web_url: String::new(),
    };
    if let Some(r) = parse_git_remote(url) {
        push.web_url = web_url_for(&r.host, r.provider, &r.owner, &r.repo);
        (push.host, push.provider, push.owner, push.repo) = (r.host, r.provider, r.owner, r.repo);
        return push;
    }
    // A local-path remote: name it by its last folder, never echo the path.
    let tail = url
        .trim_end_matches(['\\', '/'])
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or("");
    let tail = match tail
        .len()
        .checked_sub(4)
        .and_then(|i| tail.split_at_checked(i))
    {
        Some((head, ext)) if ext.eq_ignore_ascii_case(".git") => head,
        _ => tail,
    };
    // Unlike TS: a URL without a path (`https://user:token@host`) ends in its authority, which may
    // hold a credential, so it is named by the remote instead.
    let secret = url.contains("://") && tail.contains(['@', '?', '#']);
    let named = if tail.is_empty() || secret {
        remote
    } else {
        tail
    };
    named.clone_into(&mut push.repo);
    push
}

// ---------------------------------------------------------------------------------------- labels

/// `owner/repo`, or just `repo` when the remote has no owner path.
pub fn push_slug(p: &RepoPush) -> String {
    if p.owner.is_empty() {
        p.repo.clone()
    } else {
        format!("{}/{}", p.owner, p.repo)
    }
}

/// Where commits go, in one line. "No remote at all" reads differently from "remotes exist but this
/// branch has none to push to", because the fixes differ.
pub fn push_label(v: &RepoView) -> String {
    let Some(p) = &v.push else {
        return if v.remotes == 0 {
            "Local only: no remote".to_owned()
        } else {
            "No push target for this branch".to_owned()
        };
    };
    let place = if p.host.is_empty() {
        format!("{}, a folder on disk", p.remote)
    } else {
        let label = match provider_label(p.provider) {
            "Git" => &p.host,
            named => named,
        };
        format!("{label} {}", push_slug(p))
    };
    if p.branch.is_empty() {
        place
    } else {
        format!("{place} ({})", p.branch)
    }
}

/// The short chip text: `repo · branch`, or `repo · @abc1234` on a detached HEAD.
pub fn repo_chip(v: &RepoView) -> String {
    if !v.branch.is_empty() {
        format!("{} \u{b7} {}", v.name, v.branch)
    } else if !v.head.is_empty() {
        format!("{} \u{b7} @{}", v.name, v.head)
    } else {
        v.name.clone()
    }
}

/// The repo to show on repo surfaces: only one whose commits go to a hosted remote.
pub fn hosted_repo(ctx: Option<&RepoContext>) -> Option<&RepoView> {
    ctx?.repo
        .as_ref()
        .filter(|v| v.push.as_ref().is_some_and(|p| !p.host.is_empty()))
}

/// A tooltip: neither part holds a `|` in `body` (the renderer's separator).
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS record")]
pub struct RepoTooltip {
    /// Repo name.
    pub title: String,
    /// One fact per line.
    pub body: String,
}

/// The long tooltip for a hosted repo.
pub fn repo_tooltip(v: &RepoView, ctx: &RepoContext) -> RepoTooltip {
    let branch = if !v.branch.is_empty() {
        v.branch.clone()
    } else if !v.head.is_empty() {
        format!("detached at {}", v.head)
    } else {
        "no commits yet".to_owned()
    };
    let mut lines = vec![
        v.root.clone(),
        format!("Branch: {branch}"),
        format!("Pushes to: {}", push_label(v)),
    ];
    if let Some(p) = v.push.as_ref().filter(|p| !p.web_url.is_empty()) {
        lines.push(p.web_url.clone());
    }
    lines.push(
        if ctx.source == Some(RepoSource::Activity) {
            "Known from the files this session changed"
        } else {
            "From the session's folder"
        }
        .to_owned(),
    );
    if !ctx.cwd.is_empty() && ctx.cwd != v.root {
        lines.push(format!("Session folder: {}", ctx.cwd));
    }
    if !ctx.others.is_empty() {
        let names: Vec<&str> = ctx.others.iter().map(|o| o.name.as_str()).collect();
        lines.push(format!("Also touched: {}", names.join(", ")));
    }
    RepoTooltip {
        title: format!("{}{}", v.name, if v.worktree { " (worktree)" } else { "" }),
        body: lines.join("\n").replace('|', "/"),
    }
}

// ---------------------------------------------------------------------------------------- tool calls

/// One path a tool call touched.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS record")]
pub struct ToolTouch {
    /// Cleaned path; may be relative.
    pub path: String,
    /// The call changes something there or runs a command there; a read or search is weak.
    pub strong: bool,
}

/// Input keys that name one path, and keys that name several.
const PATH_KEYS: [&str; 9] = [
    "path",
    "file",
    "file_path",
    "filePath",
    "oldPath",
    "newPath",
    "target",
    "dir",
    "directory",
];
const LIST_KEYS: [&str; 2] = ["paths", "files"];

/// `[A-Za-z]:` at the start of `s`.
fn starts_with_drive(s: &str) -> bool {
    matches!(s.as_bytes(), [d, b':', ..] if d.is_ascii_alphabetic())
}

/// `/^[A-Za-z][A-Za-z0-9+.-]+:\/\//`: a URL with a scheme of two or more characters.
fn is_url(p: &str) -> bool {
    p.split_once("://").is_some_and(|(scheme, _)| {
        scheme.len() >= 2
            && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
    })
}

fn is_line_terminator(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// The text after a `:` is a read selector: line ranges, `raw`, `conflicts` or `img`, then an
/// optional `:...` rest.
fn is_selector(s: &str) -> bool {
    let after = if s.starts_with(|c: char| c.is_ascii_digit()) {
        s.find(|c: char| !(c.is_ascii_digit() || matches!(c, ',' | '+' | '-')))
            .map_or("", |end| &s[end..])
    } else {
        let Some(word) = ["raw", "conflicts", "img"]
            .into_iter()
            .find(|w| s.get(..w.len()).is_some_and(|h| h.eq_ignore_ascii_case(w)))
        else {
            return false;
        };
        &s[word.len()..]
    };
    after.is_empty() || after.starts_with(':')
}

/// Removes a trailing selector (`:50-90`, `:raw`); two UTF-16 units must precede its colon, so a
/// drive letter stays.
fn strip_selector(p: &str) -> &str {
    // A selector never spans a line, so only the last line can hold one.
    let last_line = p
        .char_indices()
        .rfind(|&(_, c)| is_line_terminator(c))
        .map_or(0, |(i, c)| i + c.len_utf8());
    for (i, _) in p.match_indices(':').filter(|&(i, _)| i >= last_line) {
        let mut before = p[..i].chars().rev();
        let preceded = match before.next() {
            Some(c) if is_line_terminator(c) => false,
            Some(c) if c.len_utf16() == 2 => true,
            Some(_) => before.next().is_some_and(|c| !is_line_terminator(c)),
            None => false,
        };
        if preceded && is_selector(&p[i + 1..]) {
            return &p[..i];
        }
    }
    p
}

/// Drops the selectors and globs this harness's tools accept on a path (`src/a.ts:50-90`,
/// `src/**/*.ts`) and anything that is a URL rather than a file (`https://`, `local://`). A drive
/// colon is kept. Returns "" when nothing path-like is left (including a `file://` URL with a broken
/// percent escape, where the TS throws).
pub fn clean_tool_path(raw: &str) -> String {
    let p = js_trim(raw);
    let p = p.strip_prefix(['"', '\'']).unwrap_or(p);
    let p = p.strip_suffix(['"', '\'']).unwrap_or(p);
    if p.is_empty() {
        return String::new();
    }
    let decoded;
    let p = if p
        .get(..7)
        .is_some_and(|h| h.eq_ignore_ascii_case("file://"))
    {
        let rest = &p[7..];
        let rest = match rest.get(..9) {
            Some(h) if h.eq_ignore_ascii_case("localhost") => &rest[9..],
            _ => rest,
        };
        let Some(d) = decode_uri_component(rest) else {
            return String::new();
        };
        decoded = d;
        match decoded.strip_prefix('/') {
            Some(r) if starts_with_drive(r) => r,
            _ => &decoded,
        }
    } else if is_url(p) {
        return String::new();
    } else {
        p
    };
    let mut p = strip_selector(p);
    let glob = p.find(['*', '?', '[', '{']);
    if let Some(g) = glob {
        p = &p[..p[..g].rfind(['\\', '/']).map_or(0, |s| s + 1)];
    }
    match p.trim_end_matches(['\\', '/']) {
        "" if glob.is_some() => ".".to_owned(),
        p => p.to_owned(),
    }
}

#[expect(
    clippy::unwrap_used,
    reason = "constant regex literal, verified by tests"
)]
static CD_RE: LazyLock<Regex> = LazyLock::new(|| {
    let not_ws = WS_CLASS.replacen('[', "[^", 1);
    Regex::new(&format!(
        r#"^{WS_CLASS}*(?i-u:cd|pushd|Set-Location){WS_CLASS}+(?:"([^"]+)"|'([^']+)'|({not_ws}+)){WS_CLASS}*(?:&&|;|\n)"#
    ))
    .unwrap()
});

#[expect(
    clippy::unwrap_used,
    reason = "constant regex literal, verified by tests"
)]
static GIT_C_RE: LazyLock<Regex> = LazyLock::new(|| {
    let not_ws = WS_CLASS.replacen('[', "[^", 1);
    Regex::new(&format!(
        r#"(?-u:\b)git{WS_CLASS}+(?:-c{WS_CLASS}+{not_ws}+{WS_CLASS}+)*-C{WS_CLASS}+(?:"([^"]+)"|'([^']+)'|({not_ws}+))"#
    ))
    .unwrap()
});

/// The folder a shell command works in, when it says so: a leading `cd <dir> &&` or `git -C <dir>`;
/// "" otherwise.
pub fn command_dir(command: &str) -> String {
    CD_RE
        .captures(command)
        .or_else(|| GIT_C_RE.captures(command))
        .and_then(|c| c.iter().skip(1).flatten().next())
        .map_or_else(String::new, |m| m.as_str().to_owned())
}

/// Every path an ACP `tool_call` names: its `locations`, its path-like inputs, and for a command its
/// `cwd` input or the folder its text changes into. Paths may be relative. Kinds other than read,
/// search, edit, delete, move and execute contribute nothing.
pub fn tool_call_touches(u: &Value) -> Vec<ToolTouch> {
    let kind = u.get("kind").and_then(Value::as_str).unwrap_or("");
    let strong = match kind {
        "edit" | "delete" | "move" | "execute" => true,
        "read" | "search" => false,
        _ => return Vec::new(),
    };
    let mut raw: Vec<&str> = Vec::new();
    if let Some(locations) = u.get("locations").and_then(Value::as_array) {
        raw.extend(locations.iter().filter_map(|l| l.get("path")?.as_str()));
    }
    let input = u
        .get("rawInput")
        .filter(|v| is_truthy(v))
        .or_else(|| u.get("input"));
    let dir;
    if let Some(o) = input.and_then(Value::as_object) {
        for k in PATH_KEYS {
            if let Some(v) = o.get(k).and_then(Value::as_str) {
                raw.extend(v.split(';'));
            }
        }
        for k in LIST_KEYS {
            if let Some(v) = o.get(k).and_then(Value::as_array) {
                raw.extend(v.iter().filter_map(Value::as_str));
            }
        }
        if kind == "execute" {
            raw.extend(o.get("cwd").and_then(Value::as_str));
            let cmd = o
                .get("command")
                .and_then(Value::as_str)
                .or_else(|| o.get("code").and_then(Value::as_str));
            dir = command_dir(cmd.unwrap_or(""));
            raw.push(&dir);
        }
    }
    let mut seen = HashSet::new();
    raw.into_iter()
        .map(clean_tool_path)
        .filter(|path| !path.is_empty() && seen.insert(path.clone()))
        .map(|path| ToolTouch { path, strong })
        .collect()
}

/// JS truthiness of a JSON value.
fn is_truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}
