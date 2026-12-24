// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Pure git remote-URL parsing (port of `desktop/git_url.ts`).
//!
//! The TS uses three regexes; they are hand-matched here (std only) with the same JS semantics:
//! `.` never matches `\n`, `\r`, U+2028 or U+2029, `\d` is ASCII, and the scheme words are case-insensitive.

use crate::jsnode::js_trim;

/// Git hosting provider (TS `GitProvider` string union).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirrored from the TS union"
)]
pub enum GitProvider {
    /// github.com.
    Github,
    /// gitlab.com.
    Gitlab,
    /// Azure DevOps.
    Azure,
    /// bitbucket.org.
    Bitbucket,
    /// Any other host.
    Other,
}

impl GitProvider {
    /// The TS string value.
    pub fn as_str(self) -> &'static str {
        match self {
            GitProvider::Github => "github",
            GitProvider::Gitlab => "gitlab",
            GitProvider::Azure => "azure",
            GitProvider::Bitbucket => "bitbucket",
            GitProvider::Other => "other",
        }
    }
}

/// Remote URL scheme (TS `"https" | "ssh"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirrored from the TS union"
)]
pub enum GitScheme {
    /// HTTPS remote.
    Https,
    /// SSH remote (scp-like or `ssh://`).
    Ssh,
}

impl GitScheme {
    /// The TS string value.
    pub fn as_str(self) -> &'static str {
        match self {
            GitScheme::Https => "https",
            GitScheme::Ssh => "ssh",
        }
    }
}

/// A parsed git remote (TS `GitRemote`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitRemote {
    /// Lowercase host, port stripped.
    pub host: String,
    /// URL scheme.
    pub scheme: GitScheme,
    /// Provider inferred from the host.
    pub provider: GitProvider,
    /// Last path segment, `.git` removed. Never empty for a parsed remote.
    pub repo: String,
    /// Everything before the repo, or "" when there is none.
    pub owner: String,
}

/// Every host-scoped git credential ref starts with this.
pub const GIT_CRED_PREFIX: &str = "git_pat_";
/// Pre-host-scoping credential ref (TS `GIT_CRED_LEGACY_REF`).
pub const GIT_CRED_LEGACY_REF: &str = "git_pat";

fn is_host_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')
}

/// JS `.+$` (no `s` flag): at least one char, none a line terminator.
fn dot_plus(s: &str) -> bool {
    !s.is_empty() && !s.contains(['\n', '\r', '\u{2028}', '\u{2029}'])
}

/// ASCII-case-insensitive `strip_prefix`.
fn strip_prefix_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let head = s.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &s[prefix.len()..])
}

/// `([A-Za-z0-9._-]+)(?::\d+)?\/(.+)$` on `x`.
fn host_port_rest(x: &str) -> Option<(&str, &str)> {
    let end = x.find(|c: char| !is_host_char(c)).unwrap_or(x.len());
    if end == 0 {
        return None;
    }
    let (host, mut after) = x.split_at(end);
    if let Some(p) = after.strip_prefix(':') {
        let digits = p.find(|c: char| !c.is_ascii_digit()).unwrap_or(p.len());
        if digits == 0 {
            return None;
        }
        after = &p[digits..];
    }
    let rest = after.strip_prefix('/')?;
    dot_plus(rest).then_some((host, rest))
}

/// `^<scheme>:\/\/(?:[^/@]*@)?<host_port_rest>`; `scheme_prefix` is e.g. "https://".
fn url_form<'a>(url: &'a str, scheme_prefix: &str) -> Option<(&'a str, &'a str)> {
    let r = strip_prefix_ci(url, scheme_prefix)?;
    if let Some(at) = r.find('@')
        && !r[..at].contains('/')
        && let Some(hit) = host_port_rest(&r[at + 1..])
    {
        return Some(hit);
    }
    host_port_rest(r)
}

/// `^(?:[A-Za-z0-9._-]+@)?([A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)+)(?::\d+)?:(?!\/)(.+)$`
fn scp_form(url: &str) -> Option<(&str, &str)> {
    let mut starts = vec![];
    if let Some(at) = url.find('@')
        && at > 0
        && url[..at].chars().all(is_host_char)
    {
        starts.push(at + 1);
    }
    starts.push(0);
    starts.into_iter().find_map(|s| scp_host(&url[s..]))
}

fn scp_host(x: &str) -> Option<(&str, &str)> {
    let is_label = |c: char| c.is_ascii_alphanumeric() || c == '-';
    let label_end = |from: usize| {
        from + x[from..]
            .find(|c: char| !is_label(c))
            .unwrap_or(x.len() - from)
    };
    let mut end = label_end(0);
    if end == 0 {
        return None;
    }
    let mut labels = 1;
    while x[end..].starts_with('.') {
        let next = label_end(end + 1);
        if next == end + 1 {
            break;
        }
        end = next;
        labels += 1;
    }
    if labels < 2 {
        return None;
    }
    let (host, after) = x.split_at(end);
    let after = after.strip_prefix(':')?;
    let with_port = {
        let digits = after
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(after.len());
        after[digits..]
            .strip_prefix(':')
            .filter(|r| digits > 0 && !r.starts_with('/') && dot_plus(r))
    };
    // Without a port, the colon already consumed is the separator itself.
    let rest =
        with_port.or_else(|| (!after.starts_with('/') && dot_plus(after)).then_some(after))?;
    Some((host, rest))
}

fn provider_of(host: &str) -> GitProvider {
    let named =
        |name: &str| host.starts_with(&format!("{name}.")) || host.contains(&format!(".{name}."));
    if host == "github.com" || host.ends_with(".github.com") || named("github") {
        return GitProvider::Github;
    }
    if host == "gitlab.com" || host.ends_with(".gitlab.com") || named("gitlab") {
        return GitProvider::Gitlab;
    }
    if host == "dev.azure.com" || host == "ssh.dev.azure.com" || host.ends_with(".visualstudio.com")
    {
        return GitProvider::Azure;
    }
    if host == "bitbucket.org" || host.ends_with(".bitbucket.org") {
        return GitProvider::Bitbucket;
    }
    GitProvider::Other
}

/// The `host[:port]` of an http(s) address as the URL parser reads it, lower case (the default port
/// dropped), and whether it is https. `None` for anything else.
pub fn web_host(address: &str) -> Option<(String, bool)> {
    let url = url::Url::parse(js_trim(address)).ok()?;
    let https = match url.scheme() {
        "https" => true,
        "http" => false,
        _ => return None,
    };
    let host = url.host_str().filter(|h| !h.is_empty())?.to_lowercase();
    let host = url
        .port()
        .map_or_else(|| host.clone(), |port| format!("{host}:{port}"));
    Some((host, https))
}

/// The https `host[:port]` of an address: the host a token may be sent to (TS `tokenHost`,
/// ADR-0846). `None` for ssh, a bad address or none.
pub fn token_host(address: &str) -> Option<String> {
    web_host(address).and_then(|(host, https)| https.then_some(host))
}

/// JavaScript `\s`, a backslash or a control character.
fn breaks_address(c: char) -> bool {
    c == '\\'
        || c <= '\u{1f}'
        || c == '\u{7f}'
        || c == '\u{feff}'
        || (c.is_whitespace() && c != '\u{85}')
}

/// Parse a clone URL, or None when it is not one. Never retains credentials.
///
/// One host for every reader (ADR-0846): a backslash, white space, a control character or a trailing
/// dot in the host is not a remote, and an http(s) address is one only when the URL parser reads the
/// same host and no `?` or `#` stands before the first path slash.
pub fn parse_git_remote(raw: &str) -> Option<GitRemote> {
    let url = js_trim(raw);
    if url.is_empty() || url.contains(breaks_address) {
        return None;
    }
    let (scheme, host, rest) =
        if let Some((h, r)) = url_form(url, "https://").or_else(|| url_form(url, "http://")) {
            let after = url.split_once("://").map_or("", |(_, rest)| rest);
            if after
                .split('/')
                .next()
                .unwrap_or_default()
                .contains(['?', '#'])
            {
                return None;
            }
            let parsed = url::Url::parse(url).ok()?;
            if !parsed
                .host_str()
                .unwrap_or_default()
                .eq_ignore_ascii_case(h)
            {
                return None;
            }
            (GitScheme::Https, h, r)
        } else if let Some((h, r)) = url_form(url, "ssh://") {
            (GitScheme::Ssh, h, r)
        } else if let Some((h, r)) = scp_form(url) {
            (GitScheme::Ssh, h, r)
        } else {
            return None;
        };
    if host.ends_with('.') {
        return None; // a trailing dot is a second spelling of the same host
    }
    let path = rest.split(['?', '#']).next().unwrap_or("");
    let segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    let last = segs.last().copied().unwrap_or("");
    let repo = match last.len().checked_sub(4).and_then(|i| last.get(i..)) {
        Some(tail) if tail.eq_ignore_ascii_case(".git") => &last[..last.len() - 4],
        _ => last,
    };
    if repo.is_empty() {
        return None;
    }
    let host = host.to_lowercase();
    Some(GitRemote {
        provider: provider_of(&host),
        host,
        scheme,
        repo: repo.to_string(),
        owner: segs[..segs.len() - 1].join("/"),
    })
}

/// A filename/env-safe token for a host: `dev.azure.com` becomes `dev_azure_com`. Clamped to 100 chars
/// AFTER trimming, so a trailing `_` can survive the cut (kept quirk).
pub fn git_host_slug(host: &str) -> String {
    let mut out = String::new();
    let mut gap = false;
    for c in host.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
            gap = false;
        } else if !gap {
            out.push('_');
            gap = true;
        }
    }
    out.trim_matches('_').chars().take(100).collect()
}

/// The OS-vault ref that holds this host's token: `git_pat_github_com`. "" for an unusable host.
pub fn git_cred_ref(host: &str) -> String {
    let slug = git_host_slug(host);
    if slug.is_empty() {
        String::new()
    } else {
        format!("{GIT_CRED_PREFIX}{slug}")
    }
}

/// The env var the vault token is injected as: `LUCID_GIT_PAT_GITHUB_COM`. "" for an unusable host.
pub fn git_token_env_name(host: &str) -> String {
    env_name("LUCID_GIT_PAT_", host)
}

/// The env var that carries the host (and port) a saved token was saved for, beside the token
/// (ADR-0846). "" for an unusable host.
pub fn git_saved_host_env_name(host: &str) -> String {
    env_name("LUCID_GIT_HOST_", host)
}

/// The env var that carries the host an older entry's label names. "" for an unusable host.
pub fn git_label_host_env_name(host: &str) -> String {
    env_name("LUCID_GIT_LABEL_HOST_", host)
}

fn env_name(prefix: &str, host: &str) -> String {
    let slug = git_host_slug(host);
    if slug.is_empty() {
        slug
    } else {
        format!("{prefix}{}", slug.to_uppercase())
    }
}

/// The host an older entry's label names: the last "(host)" in labels like
/// "GitHub token (github.com)". "" when there is none.
pub fn host_from_label(label: &str) -> String {
    label
        .trim_end_matches(|c: char| c.is_whitespace())
        .strip_suffix(')')
        .and_then(|rest| rest.rsplit_once('('))
        .map(|(_, host)| host)
        .filter(|host| !host.is_empty() && host.chars().all(is_host_char))
        .map_or_else(String::new, str::to_lowercase)
}

/// Inverse: a stored vault ref back to its env var name; None when it is not a host-scoped credential.
pub fn git_env_name_from_ref(r: &str) -> Option<String> {
    let rest = r.strip_prefix(GIT_CRED_PREFIX)?;
    let slug: String = rest
        .to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '_')
        .collect();
    if slug.is_empty() {
        None
    } else {
        Some(format!("LUCID_GIT_PAT_{}", slug.to_uppercase()))
    }
}

/// Human label for a provider (TS `providerLabel`).
pub fn provider_label(p: GitProvider) -> &'static str {
    match p {
        GitProvider::Github => "GitHub",
        GitProvider::Gitlab => "GitLab",
        GitProvider::Azure => "Azure DevOps",
        GitProvider::Bitbucket => "Bitbucket",
        GitProvider::Other => "Git",
    }
}

/// What credential this remote needs, in one line for the spawn form.
pub fn git_auth_hint(r: &GitRemote) -> String {
    if r.scheme == GitScheme::Ssh {
        return "SSH: authenticated by the ssh keys already on this machine - no token needed."
            .into();
    }
    match r.provider {
        GitProvider::Github => "Private repo? A GitHub personal access token (classic: repo; fine-grained: Contents read).".into(),
        GitProvider::Gitlab => "Private repo? A GitLab personal access token with read_repository.".into(),
        GitProvider::Azure => "Private repo? An Azure DevOps personal access token with Code (Read).".into(),
        GitProvider::Bitbucket => "Private repo? A Bitbucket app password with Repositories read.".into(),
        GitProvider::Other => format!("Private repo? A personal access token for {}.", r.host),
    }
}
