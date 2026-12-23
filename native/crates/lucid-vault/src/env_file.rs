// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The pure half of `.env` import (port of `env_file.ts`): no file system, no vault, no logging. Values
//! pass through these functions and are never written anywhere by them.
//!
//! - [`parse_dot_env`]: `NAME=value` lines, an optional `export ` prefix, comments, single, double and
//!   backtick quotes, multi-line quoted values, double-quote escapes.
//! - [`blank_dot_env`]: rewrite chosen assignments to `NAME=` placeholders.
//! - [`map_env_name`]: which vault slot a name lands in.

use std::collections::{BTreeSet, HashMap};

use lucid_base::git_url::{git_cred_ref, git_token_env_name};

use crate::vault_types::{VaultKind, is_identifier};
use crate::{is_js_space, js_trim};

/// One `NAME=value` occurrence. Lines are 1-based and inclusive (a multi-line value spans several).
#[derive(Clone, PartialEq, Eq)]
pub struct DotEnvAssignment {
    /// Variable name.
    pub name: String,
    /// Decoded value: a secret.
    pub value: String,
    /// First line.
    pub start_line: usize,
    /// Last line.
    pub end_line: usize,
    /// Had an `export ` prefix.
    pub exported: bool,
}

impl std::fmt::Debug for DotEnvAssignment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DotEnvAssignment")
            .field("name", &self.name)
            .field("start_line", &self.start_line)
            .field("end_line", &self.end_line)
            .field("exported", &self.exported)
            .finish_non_exhaustive()
    }
}

/// A line the parser could not read: its number only, never its text (it may hold a secret).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DotEnvProblem {
    /// Line number.
    pub line: usize,
    /// What is wrong with it.
    pub reason: &'static str,
}

/// What [`parse_dot_env`] read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DotEnvParse {
    /// Every assignment in file order, duplicates included.
    pub assignments: Vec<DotEnvAssignment>,
    /// Lines that could not be read.
    pub problems: Vec<DotEnvProblem>,
}

impl DotEnvParse {
    /// One per name, the LAST assignment of that name, in order of first appearance.
    pub fn entries(&self) -> Vec<&DotEnvAssignment> {
        let mut at: HashMap<&str, usize> = HashMap::new();
        let mut out: Vec<&DotEnvAssignment> = Vec::new();
        for a in &self.assignments {
            if let Some(&i) = at.get(a.name.as_str()) {
                out[i] = a;
            } else {
                at.insert(&a.name, out.len());
                out.push(a);
            }
        }
        out
    }
}

/// JS `split(/\r?\n/)`: a CR is part of the break only when a LF follows it.
fn js_lines(text: &str) -> Vec<&str> {
    let mut lines: Vec<&str> = text.split('\n').collect();
    let last = lines.len() - 1;
    for line in &mut lines[..last] {
        *line = line.strip_suffix('\r').unwrap_or(line);
    }
    lines
}

/// What JS `.` does not match.
fn has_terminator(s: &str) -> bool {
    s.contains(['\n', '\r', '\u{2028}', '\u{2029}'])
}

fn skip_space(s: &str) -> &str {
    s.trim_start_matches(is_js_space)
}

/// `NAME\s*=\s?(.*)$`: the name and the text after `=`.
fn name_and_rest(s: &str) -> Option<(&str, &str)> {
    let end = s
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(s.len());
    let (name, after) = s.split_at(end);
    if name.is_empty() || name.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let after = skip_space(after).strip_prefix('=')?;
    let rest = after.strip_prefix(is_js_space).unwrap_or(after);
    (!has_terminator(rest)).then_some((name, rest))
}

/// `^\s*(export\s+)?NAME\s*=\s?(.*)$`: exported, name, rest.
fn assignment(line: &str) -> Option<(bool, &str, &str)> {
    let s = skip_space(line);
    let exported = s
        .strip_prefix("export")
        .filter(|t| t.starts_with(is_js_space))
        .and_then(|t| name_and_rest(skip_space(t)));
    match exported {
        Some((name, rest)) => Some((true, name, rest)),
        None => name_and_rest(s).map(|(name, rest)| (false, name, rest)),
    }
}

/// Byte index of the closing quote, honoring backslash escapes for double quotes.
fn closing_quote(s: &str, quote: char) -> Option<usize> {
    let mut chars = s.char_indices();
    while let Some((i, c)) = chars.next() {
        if quote == '"' && c == '\\' {
            chars.next();
        } else if c == quote {
            return Some(i);
        }
    }
    None
}

/// The escapes a double-quoted value understands; anything else keeps its backslash.
fn unescape_double(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some(e @ ('"' | '\\' | '$' | '`' | '\'')) => out.push(e),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

/// Reads the assignments of a `.env` file.
pub fn parse_dot_env(text: &str) -> DotEnvParse {
    let lines = js_lines(text.strip_prefix('\u{feff}').unwrap_or(text));
    let mut assignments = Vec::new();
    let mut problems = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let start = i;
        i += 1;
        let raw = lines[start];
        let trimmed = js_trim(raw);
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((exported, name, rest)) = assignment(raw) else {
            problems.push(DotEnvProblem {
                line: start + 1,
                reason: "not a NAME=value line",
            });
            continue;
        };
        let rest = skip_space(rest);
        let mut push = |value: String, end: usize| {
            assignments.push(DotEnvAssignment {
                name: name.to_owned(),
                value,
                start_line: start + 1,
                end_line: end + 1,
                exported,
            });
        };
        let Some(quote) = rest
            .chars()
            .next()
            .filter(|c| matches!(c, '"' | '\'' | '`'))
        else {
            // Unquoted: an inline comment starts at a `#` preceded by whitespace (`a#b` keeps its `#`).
            let comment = rest
                .char_indices()
                .find(|&(at, c)| is_js_space(c) && rest[at + c.len_utf8()..].starts_with('#'));
            let value = match comment {
                Some((at, _)) => &rest[..at],
                None if rest.starts_with('#') => "",
                None => rest,
            };
            push(value.trim_end_matches(is_js_space).to_owned(), start);
            continue;
        };
        // A quoted value closes on this line or a following one. Each line is searched once: a
        // backslash at the end of one only swallows the line break.
        let mut inner = String::new();
        let mut segment = &rest[1..];
        let mut j = start;
        let close = loop {
            if let Some(at) = closing_quote(segment, quote) {
                break Some(at);
            }
            if j + 1 >= lines.len() {
                break None;
            }
            inner.push_str(segment);
            inner.push('\n');
            j += 1;
            segment = lines[j];
        };
        let Some(at) = close else {
            problems.push(DotEnvProblem {
                line: start + 1,
                reason: "a quoted value is never closed",
            });
            continue;
        };
        inner.push_str(&segment[..at]);
        i = j + 1;
        // After the closing quote: nothing, whitespace, or a `#` comment.
        let tail = skip_space(&segment[at + 1..]);
        if !(tail.is_empty() || tail.starts_with('#') && !has_terminator(tail)) {
            problems.push(DotEnvProblem {
                line: j + 1,
                reason: "unexpected text after the closing quote",
            });
            continue;
        }
        push(
            if quote == '"' {
                unescape_double(&inner)
            } else {
                inner
            },
            j,
        );
    }
    DotEnvParse {
        assignments,
        problems,
    }
}

/// Replaces the assignments `pick` chooses with `NAME=` placeholders. Indentation and an `export `
/// prefix are kept; every other line is untouched, and the line-ending style is kept.
pub fn blank_dot_env(text: &str, pick: impl Fn(&DotEnvAssignment) -> bool) -> String {
    let (bom, body) = match text.strip_prefix('\u{feff}') {
        Some(body) => ("\u{feff}", body),
        None => ("", text),
    };
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let lines = js_lines(body);
    let parsed = parse_dot_env(text);
    // In file order, as `parse_dot_env` reports them.
    let mut chosen = parsed.assignments.iter().filter(|a| pick(a)).peekable();
    let mut out = String::with_capacity(text.len());
    out.push_str(bom);
    let mut i = 0;
    while i < lines.len() {
        if i > 0 {
            out.push_str(eol);
        }
        if let Some(a) = chosen.next_if(|a| a.start_line == i + 1) {
            let line = lines[i];
            out.push_str(&line[..line.len() - skip_space(line).len()]);
            if a.exported {
                out.push_str("export ");
            }
            out.push_str(&a.name);
            out.push('=');
            i = a.end_line;
        } else {
            out.push_str(lines[i]);
            i += 1;
        }
    }
    out
}

/// The git-host token names `hostTokenForUrl` already reads, and the host whose saved token slot each
/// one fills.
pub const GIT_HOST_ENV: [(&str, &str); 4] = [
    ("GITHUB_TOKEN", "github.com"),
    ("GH_TOKEN", "github.com"),
    ("GITLAB_TOKEN", "gitlab.com"),
    ("AZURE_DEVOPS_EXT_PAT", "dev.azure.com"),
];

/// Which kind of slot a name imports into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirroring a fixed TS string union"
)]
pub enum EnvSlotKind {
    /// `git-host`: the per-host git token slot.
    GitHost,
    /// `provider-key`: `key:<ENV>`.
    ProviderKey,
    /// `workspace`: `ws:<hash>:<ENV>`.
    Workspace,
}

/// Where a name's value is stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvSlot {
    /// The kind of slot.
    pub slot: EnvSlotKind,
    /// The vault ref the value is stored under.
    pub reference: String,
    /// The env var the engine injects it as.
    pub env_name: String,
    /// What the entry holds.
    pub kind: VaultKind,
    /// Git host for a git slot.
    pub host: Option<&'static str>,
}

/// A reasonable kind for a workspace secret from its name and shape (metadata only; never decisive).
pub fn guess_kind(name: &str, value: &str) -> VaultKind {
    let pem = js_trim(value).strip_prefix("-----BEGIN ").is_some_and(|t| {
        let label = t
            .find(|c: char| !(c.is_ascii_uppercase() || c == ' '))
            .unwrap_or(t.len());
        label > 0 && t[label..].starts_with("-----")
    });
    if pem {
        return VaultKind::Pem;
    }
    let base64url = |s: &str| {
        s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    };
    let mut parts = value.split('.');
    if let (Some(head), Some(body), Some(signature), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
        && head.len() > 3
        && head.starts_with("eyJ")
        && !body.is_empty()
        && [head, body, signature].into_iter().all(base64url)
    {
        return VaultKind::Jwt;
    }
    let n = name.to_uppercase();
    let ends = |suffixes: &[&str]| suffixes.iter().any(|s| n.ends_with(s));
    if n == "PAT" || n.ends_with("_PAT") {
        VaultKind::Pat
    } else if ends(&["APIKEY", "API_KEY", "_KEY"]) {
        VaultKind::Apikey
    } else if ends(&["TOKEN", "BEARER"]) {
        VaultKind::Token
    } else if ends(&["PASSWORD", "PASSWD", "PASS", "PWD"]) {
        VaultKind::Password
    } else {
        VaultKind::Other
    }
}

/// The name is not an environment variable name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidEnvName;

impl std::fmt::Display for InvalidEnvName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("invalid environment variable name")
    }
}

impl std::error::Error for InvalidEnvName {}

/// The slot `name` imports into. `provider_envs` holds the provider key env names;
/// `workspace_ref_of` is `vault_store.workspaceRef` bound to the workspace realpath.
///
/// # Errors
///
/// [`InvalidEnvName`] when `name` is not an identifier (TS checks no length here).
pub fn map_env_name(
    name: &str,
    value: &str,
    provider_envs: &BTreeSet<&str>,
    workspace_ref_of: impl FnOnce(&str) -> String,
) -> Result<EnvSlot, InvalidEnvName> {
    // TS `NAME_RE` has no length limit, unlike `isEnvName`.
    if !is_identifier(name) {
        return Err(InvalidEnvName);
    }
    if let Some(&(_, host)) = GIT_HOST_ENV.iter().find(|(env, _)| *env == name) {
        return Ok(EnvSlot {
            slot: EnvSlotKind::GitHost,
            reference: git_cred_ref(host),
            env_name: git_token_env_name(host),
            kind: VaultKind::Pat,
            host: Some(host),
        });
    }
    let provider = provider_envs.contains(name);
    Ok(EnvSlot {
        slot: if provider {
            EnvSlotKind::ProviderKey
        } else {
            EnvSlotKind::Workspace
        },
        reference: if provider {
            format!("key:{name}")
        } else {
            workspace_ref_of(name)
        },
        env_name: name.to_owned(),
        kind: if provider {
            VaultKind::Apikey
        } else {
            guess_kind(name, value)
        },
        host: None,
    })
}
