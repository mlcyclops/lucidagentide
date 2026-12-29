// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/repo_fs.ts` (P-PERF.IDLE1): a repo's identity (top-level folder, branch, HEAD,
//! push target, origin, branch tips) read straight from the files git keeps on disk, with no child
//! process.
//!
//! Known limits: `[include]` / `[includeIf]` files are not followed, the system config
//! is not read, `core.worktree`, `GIT_DIR` and `.git/remotes` files are ignored, and a reftable repo
//! reports no branch, head or tips. The calls block on file I/O.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::fsread::read_text;
use crate::js::{is_js_ws, js_trim};
use crate::repo_identity::{RepoView, parse_git_config_z, push_from, push_target};

/// Largest git file read; a larger one counts as unreadable. `packed-refs` of a very large repo is
/// tens of megabytes.
const MAX_GIT_FILE: u64 = 64 * 1024 * 1024;

/// Case-folded on Windows, where `C:\X` and `c:\x` are one folder.
pub fn key_of(p: &str) -> String {
    if cfg!(windows) {
        p.to_lowercase()
    } else {
        p.to_owned()
    }
}

fn read(p: &Path) -> Option<String> {
    read_text(p, MAX_GIT_FILE).ok()
}

/// `path.resolve(base, p)`: absolute and lexically normalized (`.` and `..` removed). An empty path is
/// the current folder.
pub(crate) fn resolve(base: &Path, p: impl AsRef<Path>) -> PathBuf {
    let joined = base.join(p);
    // `absolute` refuses only an empty path.
    let joined = std::path::absolute(&joined)
        .or_else(|_| std::env::current_dir())
        .unwrap_or(joined);
    let mut out = PathBuf::new();
    for part in joined.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

// ---------------------------------------------------------------------------------------- root

/// The top-level folder of the repo holding `dir` (an existing folder), or `None` when it is in
/// none. A folder inside a `.git` directory is in no work tree, as git says.
pub fn find_repo_root(dir: &Path) -> Option<PathBuf> {
    for cur in resolve(dir, "").ancestors() {
        if cur
            .file_name()
            .is_some_and(|n| key_of(&n.to_string_lossy()) == ".git")
        {
            return None;
        }
        if cur.join(".git").metadata().is_ok() {
            return Some(cur.to_path_buf());
        }
    }
    None
}

// ---------------------------------------------------------------------------------------- config

/// One config entry. `section` and `name` are lowercased; `sub` keeps its case for `[s "Sub"]`, is
/// lowercased for the legacy `[s.sub]` form, and is `None` without a subsection. A `None` value is a
/// bare key, which git reads as true. `Debug` prints neither `sub` nor `value`: URLs and HTTP
/// headers in a git config hold tokens.
#[derive(Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS record")]
pub struct GitConfigEntry {
    /// Section.
    pub section: String,
    /// Subsection.
    pub sub: Option<String>,
    /// Variable name.
    pub name: String,
    /// Value.
    pub value: Option<String>,
}

impl fmt::Debug for GitConfigEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GitConfigEntry")
            .field("section", &self.section)
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// git's `KEY_CHAR`.
fn is_key_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'-'
}

/// The blanks git's parser skips.
fn is_blank(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\r' | b'\n')
}

/// Every delimiter of the config grammar is ASCII, so multi-byte text is copied whole.
pub(crate) fn text_of(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

struct Header {
    section: String,
    sub: Option<String>,
    end: usize,
}

/// `[section]`, `[section "Sub"]` or `[section.sub]`, starting just after the `[`. `None` on a
/// malformed header.
#[expect(clippy::many_single_char_names, reason = "names follow the TS parser")]
fn parse_header(s: &[u8], start: usize) -> Option<Header> {
    let mut i = start;
    let mut next = || {
        let c = s.get(i).copied();
        i += 1;
        c
    };
    let mut name = String::new();
    loop {
        let c = next()?;
        if c == b']' {
            break;
        }
        if is_blank(c) {
            let mut d = c;
            while is_blank(d) {
                if d == b'\n' {
                    return None;
                }
                d = next()?;
            }
            if d != b'"' || name.is_empty() {
                return None;
            }
            let mut sub = Vec::new();
            loop {
                let mut e = next().filter(|&e| e != b'\n')?;
                if e == b'"' {
                    break;
                }
                // In a subsection a backslash escapes any character.
                if e == b'\\' {
                    e = next().filter(|&e| e != b'\n')?;
                }
                sub.push(e);
            }
            if next()? != b']' {
                return None;
            }
            return Some(Header {
                section: name,
                sub: Some(text_of(sub)),
                end: i,
            });
        }
        if !is_key_char(c) && c != b'.' {
            return None;
        }
        name.push(char::from(c.to_ascii_lowercase()));
    }
    if name.is_empty() {
        return None;
    }
    let (section, sub) = match name.split_once('.') {
        Some((section, sub)) => (section.to_owned(), Some(sub.to_owned())),
        None => (name, None),
    };
    Some(Header {
        section,
        sub,
        end: i,
    })
}

/// A value after `=`, git's `parse_value`: leading blanks dropped, inner blanks kept as spaces,
/// trailing blanks dropped, `"` toggles quoting, `#`/`;` outside quotes start a comment,
/// `\t \b \n \\ \"` escapes, a trailing backslash continues the line. `None` on an unknown escape or
/// an unclosed quote. Returns the value and the index after its line.
fn parse_value(s: &[u8], start: usize) -> Option<(String, usize)> {
    let mut i = start;
    let (mut quote, mut comment) = (false, false);
    let mut space = 0usize;
    let mut v = Vec::new();
    while let Some(&c) = s.get(i) {
        i += 1;
        if c == b'\n' {
            return (!quote).then(|| (text_of(v), i));
        }
        if comment {
            continue;
        }
        if !quote && is_blank(c) {
            space += usize::from(!v.is_empty());
            continue;
        }
        if !quote && matches!(c, b'#' | b';') {
            comment = true;
            continue;
        }
        v.resize(v.len() + space, b' ');
        space = 0;
        if c == b'\\' {
            let e = s.get(i).copied();
            i += 1;
            v.push(match e {
                None | Some(b'\n') => continue,
                Some(b't') => b'\t',
                Some(b'b') => 0x08,
                Some(b'n') => b'\n',
                Some(e @ (b'\\' | b'"')) => e,
                Some(_) => return None,
            });
            continue;
        }
        if c == b'"' {
            quote = !quote;
            continue;
        }
        v.push(c);
    }
    (!quote).then(|| (text_of(v), i))
}

/// Parses one git config file the way git's `config.c` does. Includes are not followed. Stops at the
/// first syntax error, keeping the entries before it.
pub fn parse_git_config(text: &str) -> Vec<GitConfigEntry> {
    let mut s = text
        .strip_prefix('\u{FEFF}')
        .unwrap_or(text)
        .replace("\r\n", "\n");
    s.push('\n');
    let s = s.as_bytes();
    let mut out = Vec::new();
    let mut section = String::new();
    let mut sub: Option<String> = None;
    let mut comment = false;
    let mut i = 0;
    while let Some(&c) = s.get(i) {
        i += 1;
        if c == b'\n' {
            comment = false;
            continue;
        }
        if comment || is_blank(c) {
            continue;
        }
        if matches!(c, b'#' | b';') {
            comment = true;
            continue;
        }
        if c == b'[' {
            let Some(h) = parse_header(s, i) else {
                return out;
            };
            (section, sub, i) = (h.section, h.sub, h.end);
            continue;
        }
        if !c.is_ascii_alphabetic() || section.is_empty() {
            return out;
        }
        let mut name = String::from(char::from(c.to_ascii_lowercase()));
        while let Some(&n) = s.get(i).filter(|&&n| is_key_char(n)) {
            name.push(char::from(n.to_ascii_lowercase()));
            i += 1;
        }
        while matches!(s.get(i), Some(b' ' | b'\t')) {
            i += 1;
        }
        let value = match s.get(i) {
            Some(b'=') => {
                let Some((v, end)) = parse_value(s, i + 1) else {
                    return out;
                };
                i = end;
                Some(v)
            }
            Some(b'\n') => None,
            _ => return out,
        };
        out.push(GitConfigEntry {
            section: section.clone(),
            sub: sub.clone(),
            name,
            value,
        });
    }
    out
}

/// Whether `key` matches [`PUSH_CONFIG_REGEXP`](crate::repo_identity::PUSH_CONFIG_REGEXP).
fn is_push_key(key: &str) -> bool {
    if key == "remote.pushdefault" || key == "push.default" {
        return true;
    }
    let scoped = |prefix: &str, variables: &[&str]| {
        key.strip_prefix(prefix)
            .and_then(|rest| rest.rsplit_once('.'))
            .is_some_and(|(name, variable)| {
                variables.contains(&variable)
                    && !name.contains(['\n', '\r', '\u{2028}', '\u{2029}'])
            })
    };
    scoped("remote.", &["url", "pushurl"]) || scoped("branch.", &["remote", "pushremote", "merge"])
}

/// The `git config -z --get-regexp PUSH_CONFIG_REGEXP` stream for these entries, in file order:
/// `key\nvalue\0`, or `key\0` for a bare key, as git prints it. The result can hold tokens.
pub fn push_config_z(entries: &[GitConfigEntry]) -> String {
    let mut out = String::new();
    for e in entries {
        let key = match &e.sub {
            None => format!("{}.{}", e.section, e.name),
            Some(sub) => format!("{}.{sub}.{}", e.section, e.name),
        };
        if is_push_key(&key) {
            out.push_str(&key);
            if let Some(value) = &e.value {
                out.push('\n');
                out.push_str(value);
            }
            out.push('\0');
        }
    }
    out
}

/// Which of git's two URL rewrites applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "git has these two")]
pub enum Alias {
    /// `url.<base>.insteadOf`.
    InsteadOf,
    /// `url.<base>.pushInsteadOf`.
    PushInsteadOf,
}

/// A rewrite that applies to a URL. `Debug` prints no URL.
#[derive(Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS record")]
pub struct AliasRule<'a> {
    /// What replaces the prefix.
    pub base: &'a str,
    /// The bytes of the URL that `base` replaces.
    pub len: usize,
}

impl fmt::Debug for AliasRule<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AliasRule")
            .field("len", &self.len)
            .finish_non_exhaustive()
    }
}

/// The `url.<base>.<variable>` entry git applies to `url`: the longest matching prefix, and on a tie
/// the first one read, as in git's `remote.c`.
pub fn alias_rule<'a>(
    url: &str,
    entries: &'a [GitConfigEntry],
    alias: Alias,
) -> Option<AliasRule<'a>> {
    let variable = match alias {
        Alias::InsteadOf => "insteadof",
        Alias::PushInsteadOf => "pushinsteadof",
    };
    let mut best: Option<AliasRule<'a>> = None;
    for e in entries {
        if e.section != "url" || e.name != variable {
            continue;
        }
        let (Some(base), Some(prefix)) = (&e.sub, &e.value) else {
            continue;
        };
        if url.starts_with(prefix.as_str()) && best.is_none_or(|b| prefix.len() > b.len) {
            best = Some(AliasRule {
                base,
                len: prefix.len(),
            });
        }
    }
    best
}

/// `url` rewritten by [`alias_rule`], or `None` when nothing matches. The result can hold a token.
pub fn alias_url(url: &str, entries: &[GitConfigEntry], alias: Alias) -> Option<String> {
    let rule = alias_rule(url, entries, alias)?;
    Some(format!("{}{}", rule.base, url.get(rule.len..)?))
}

/// The URL `git remote get-url --push <remote>` prints: the first pushurl (`insteadOf` applied);
/// without one, the first url that a `pushInsteadOf` rewrites; else the first url with `insteadOf`
/// applied. "" when the remote has no url. The result can hold a token.
pub fn push_url_of(entries: &[GitConfigEntry], remote: &str) -> String {
    let values = |name: &'static str| {
        entries
            .iter()
            .filter(move |e| {
                e.section == "remote" && e.sub.as_deref() == Some(remote) && e.name == name
            })
            .filter_map(|e| e.value.as_deref().filter(|v| !v.is_empty()))
    };
    let rewritten =
        |url: &str| alias_url(url, entries, Alias::InsteadOf).unwrap_or_else(|| url.to_owned());
    if let Some(push_url) = values("pushurl").next() {
        return rewritten(push_url);
    }
    values("url")
        .find_map(|u| alias_url(u, entries, Alias::PushInsteadOf))
        .or_else(|| values("url").next().map(rewritten))
        .unwrap_or_default()
}

/// The user's global git config files in git's read order: `$XDG_CONFIG_HOME/git/config` (or
/// `~/.config/git/config`), then `~/.gitconfig`. Home is `HOME`, else `USERPROFILE`, as Git for
/// Windows does. `env` is usually `|name| std::env::var_os(name)`.
pub fn global_config_paths(env: impl Fn(&str) -> Option<OsString>) -> [PathBuf; 2] {
    let var = |name: &str| env(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let home = var("HOME")
        .or_else(|| var("USERPROFILE"))
        .or_else(std::env::home_dir)
        .unwrap_or_default();
    let xdg = var("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config"));
    [xdg.join("git").join("config"), home.join(".gitconfig")]
}

// ---------------------------------------------------------------------------------------- refs

/// A SHA-1 or SHA-256 object id.
fn is_sha(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// `^ref:\s*(\S+)$`.
fn symbolic_target(s: &str) -> Option<&str> {
    let target = s.strip_prefix("ref:")?.trim_start_matches(is_js_ws);
    (!target.is_empty() && !target.contains(is_js_ws)).then_some(target)
}

/// Refs git keeps per worktree (in the worktree's own git dir); every other ref is in the common dir.
fn is_per_worktree(name: &str) -> bool {
    ["refs/bisect/", "refs/worktree/", "refs/rewritten/"]
        .iter()
        .any(|p| name.starts_with(p))
}

/// The commit a ref points at, following symbolic refs: loose file first, then `packed-refs`. "" for
/// an unborn branch. Only `refs/...` names without `..` are looked up, so a crafted HEAD cannot point
/// the reader outside the git dir.
fn resolve_ref(git_dir: &Path, common: &Path, name: &str) -> String {
    let mut name = name.to_owned();
    let mut packed: Option<String> = None;
    for _ in 0..5 {
        if !name.starts_with("refs/") || name.contains("..") {
            break;
        }
        let base = if is_per_worktree(&name) {
            git_dir
        } else {
            common
        };
        let loose = read(&base.join(&name)).unwrap_or_default();
        let loose = js_trim(&loose);
        if !loose.is_empty() {
            if let Some(target) = symbolic_target(loose) {
                target.clone_into(&mut name);
                continue;
            }
            return if is_sha(loose) {
                loose.to_owned()
            } else {
                String::new()
            };
        }
        let packed =
            packed.get_or_insert_with(|| read(&common.join("packed-refs")).unwrap_or_default());
        return packed
            .lines()
            .filter(|l| !l.starts_with(['#', '^']))
            .filter_map(|l| l.split_once(' '))
            .find(|(sha, r)| !sha.is_empty() && js_trim(r) == name)
            .filter(|(sha, _)| is_sha(sha))
            .map_or_else(String::new, |(sha, _)| sha.to_owned());
    }
    String::new()
}

// ---------------------------------------------------------------------------------------- view

/// The git dir for a work tree root: the `.git` folder, or the target of a `.git` file's `gitdir:`
/// line (a relative path resolves against the folder holding the file). `None` when there is neither.
pub fn git_dir_of(root: &Path) -> Option<PathBuf> {
    let dot_git = root.join(".git");
    if dot_git.metadata().ok()?.is_dir() {
        return Some(dot_git);
    }
    let text = read(&dot_git)?;
    let target = js_trim(text.split('\n').next()?.strip_prefix("gitdir:")?);
    (!target.is_empty() && !target.contains(['\r', '\u{2028}', '\u{2029}']))
        .then(|| resolve(root, target))
}

/// The common git dir of `git_dir`: where its `commondir` file points, else itself.
fn common_dir_of(git_dir: &Path) -> PathBuf {
    read(&git_dir.join("commondir"))
        .as_deref()
        .map(js_trim)
        .filter(|c| !c.is_empty())
        .map_or_else(|| git_dir.to_path_buf(), |c| resolve(git_dir, c))
}

/// What the Reports panel and the report read of a repository's settings without starting git.
/// `Debug` prints no URL.
#[derive(Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS record")]
pub struct RepoOrigin {
    /// The common git dir (where `objects`, the branches and `shallow` live).
    pub common: PathBuf,
    /// The `remote.origin.url` git fetches from (the first one; an empty value drops those before
    /// it), as the repository writes it; "" without one.
    pub raw_url: String,
    /// `raw_url` with the user's own (global) `insteadOf` applied, included files left out. An
    /// `insteadOf` of the repository's is never applied.
    pub url: String,
    /// Its objects are SHA-256.
    pub sha256: bool,
    /// The branches are kept in the binary reftable format, which [`branch_tips`] does not read.
    pub reftable: bool,
    /// A partial clone: some of its objects are only at its remote.
    pub partial: bool,
}

impl fmt::Debug for RepoOrigin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RepoOrigin")
            .field("common", &self.common)
            .field("sha256", &self.sha256)
            .field("reftable", &self.reftable)
            .field("partial", &self.partial)
            .finish_non_exhaustive()
    }
}

/// The origin of the repository at `root` (its own `.git`, never a parent's), or `None` when there is
/// none to read. `global_configs` as in [`read_repo_view`].
pub fn read_repo_origin(root: &Path, global_configs: &[PathBuf]) -> Option<RepoOrigin> {
    let common = common_dir_of(&git_dir_of(root)?);
    let local = parse_git_config(&read(&common.join("config"))?);
    let urls = local
        .iter()
        .filter(|e| e.section == "remote" && e.sub.as_deref() == Some("origin") && e.name == "url")
        .filter_map(|e| e.value.as_deref());
    // The first url after the last empty one.
    let raw_url = urls
        .fold("", |first, url| {
            if url.is_empty() || first.is_empty() {
                url
            } else {
                first
            }
        })
        .to_owned();
    let user: Vec<GitConfigEntry> = global_configs
        .iter()
        .filter_map(|p| read(p))
        .flat_map(|t| parse_git_config(&t))
        .collect();
    let extension = |name: &str, wanted: &str| {
        local
            .iter()
            .rfind(|e| e.section == "extensions" && e.sub.is_none() && e.name == name)
            .and_then(|e| e.value.as_deref())
            .is_some_and(|v| v.to_lowercase() == wanted)
    };
    Some(RepoOrigin {
        url: alias_url(&raw_url, &user, Alias::InsteadOf).unwrap_or_else(|| raw_url.clone()),
        sha256: extension("objectformat", "sha256"),
        reftable: extension("refstorage", "reftable"),
        partial: local.iter().any(|e| {
            (e.section == "extensions" && e.name == "partialclone")
                || (e.section == "remote" && e.name == "promisor")
        }),
        raw_url,
        common,
    })
}

/// A line of `packed-refs` for a local or remote-tracking branch: `(name, id)`.
fn packed_branch(line: &str) -> Option<(&str, &str)> {
    let (id, name) = line.strip_suffix('\r').unwrap_or(line).split_once(' ')?;
    let branch = name
        .strip_prefix("refs/heads/")
        .or_else(|| name.strip_prefix("refs/remotes/"))?;
    (is_sha(id) && !branch.is_empty() && !name.contains(['\r', '\u{2028}', '\u{2029}']))
        .then_some((name, id))
}

/// A part of a repository's refs could not be read, so no list of its branches can be given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "there is nothing to tell apart")]
pub struct UnreadRefs;

impl fmt::Display for UnreadRefs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the branches could not be read")
    }
}

impl std::error::Error for UnreadRefs {}

/// The commit of every local and remote-tracking branch, from the loose ref files and `packed-refs`
/// (not for a reftable repository), each once, in the order of the branch names. Only regular files
/// in folders that lie in `common` are read, and only object ids are returned.
///
/// # Errors
///
/// [`UnreadRefs`] when a ref folder or file is left unread, a folder outside `common` included: what
/// `packed-refs` says of its branches could be outdated.
pub fn branch_tips(common: &Path) -> Result<Vec<String>, UnreadRefs> {
    let gone = |e: &std::io::Error| e.kind() == std::io::ErrorKind::NotFound;
    let packed = match read_text(&common.join("packed-refs"), MAX_GIT_FILE) {
        Ok(text) => text,
        Err(e) if gone(&e) => String::new(),
        Err(_) => return Err(UnreadRefs),
    };
    let mut tips: BTreeMap<String, String> = packed
        .split('\n')
        .filter_map(packed_branch)
        .map(|(name, id)| (name.to_owned(), id.to_owned()))
        .collect();
    let refs = common.join("refs");
    // A linked folder is listed once however many links lead to it, so a loop of links ends.
    let mut listed = BTreeSet::new();
    let inside = fs::canonicalize(common).ok();
    let mut folders = vec![
        (refs.join("heads"), "refs/heads".to_owned()),
        (refs.join("remotes"), "refs/remotes".to_owned()),
    ];
    while let Some((folder, name)) = folders.pop() {
        let real = match fs::canonicalize(&folder) {
            Ok(real) => real,
            Err(e) if gone(&e) => continue,
            Err(_) => return Err(UnreadRefs),
        };
        if !inside.as_ref().is_some_and(|dir| real.starts_with(dir)) {
            return Err(UnreadRefs);
        }
        if !listed.insert(real) {
            // Read under another name: what is packed under this one would stay as it is.
            let under = format!("{name}/");
            if tips
                .range(under.clone()..)
                .next()
                .is_some_and(|(packed, _)| packed.starts_with(&under))
            {
                return Err(UnreadRefs);
            }
            continue;
        }
        for entry in fs::read_dir(&folder).map_err(|_| UnreadRefs)? {
            let entry = entry.map_err(|_| UnreadRefs)?;
            let kind = entry.file_type().map_err(|_| UnreadRefs)?;
            let path = entry.path();
            let name = format!("{name}/{}", entry.file_name().to_string_lossy());
            if kind.is_dir() || (kind.is_symlink() && path.is_dir()) {
                folders.push((path, name));
            } else if kind.is_file() {
                let text = read(&path).ok_or(UnreadRefs)?;
                if is_sha(js_trim(&text)) {
                    tips.insert(name, js_trim(&text).to_owned());
                }
            } else if path.exists() && tips.contains_key(&name) {
                return Err(UnreadRefs);
            }
        }
    }
    let mut seen = BTreeSet::new();
    Ok(tips
        .into_values()
        .filter(|id| seen.insert(id.clone()))
        .collect())
}

/// A repo's view from its files alone. `None` when `root` is not a work tree root with a readable
/// HEAD. `global_configs` are read before the repo's own config; pass
/// [`global_config_paths`] outside tests.
pub fn read_repo_view(root: &Path, global_configs: &[PathBuf]) -> Option<RepoView> {
    let git_dir = git_dir_of(root)?;
    let head_text = read(&git_dir.join("HEAD"))?;
    let common = common_dir_of(&git_dir);
    let worktree = key_of(&resolve(&git_dir, "").to_string_lossy())
        != key_of(&resolve(&common, "").to_string_lossy());

    let local = read(&common.join("config")).map_or_else(Vec::new, |t| parse_git_config(&t));
    let worktree_on = local
        .iter()
        .rfind(|e| e.section == "extensions" && e.sub.is_none() && e.name == "worktreeconfig")
        .is_some_and(|e| {
            e.value.as_deref().is_none_or(|v| {
                ["true", "yes", "on", "1"]
                    .iter()
                    .any(|t| v.eq_ignore_ascii_case(t))
            })
        });
    // git's precedence order: global, local, worktree. Later wins for single keys.
    let mut entries: Vec<GitConfigEntry> = global_configs
        .iter()
        .filter_map(|p| read(p))
        .flat_map(|t| parse_git_config(&t))
        .collect();
    entries.extend(local);
    if worktree_on && let Some(t) = read(&git_dir.join("config.worktree")) {
        entries.extend(parse_git_config(&t));
    }

    let mut branch = "";
    let mut head = String::new();
    let h = js_trim(&head_text);
    if common.join("reftable").metadata().is_err() && h != "ref: refs/heads/.invalid" {
        if let Some(name) = symbolic_target(h) {
            let short = ["refs/heads/", "refs/tags/", "refs/remotes/"]
                .iter()
                .find_map(|p| name.strip_prefix(p))
                .unwrap_or(name);
            branch = short.strip_prefix("refs/").unwrap_or(short);
            head = resolve_ref(&git_dir, &common, name);
        } else if is_sha(h) {
            h.clone_into(&mut head);
        }
    }
    head.truncate(7);

    let cfg = parse_git_config_z(&push_config_z(&entries));
    let push = push_target(&cfg, branch)
        .map(|t| push_from(&t.remote, &t.branch, &push_url_of(&entries, &t.remote)));
    let root_text = root.to_string_lossy();
    Some(RepoView {
        name: root
            .file_name()
            .map_or_else(|| root_text.clone(), |n| n.to_string_lossy())
            .into_owned(),
        root: root_text.into_owned(),
        branch: branch.to_owned(),
        head,
        worktree,
        remotes: cfg.remotes.len(),
        push,
    })
}
