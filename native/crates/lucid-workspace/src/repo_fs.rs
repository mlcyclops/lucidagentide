// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/repo_fs.ts` (P-PERF.IDLE1): a repo's identity (top-level folder, branch, HEAD,
//! push target) read straight from the files git keeps on disk, with no child process.
//!
//! Known limits, as in the TS: `[include]` / `[includeIf]` files are not followed, the system config
//! is not read, `core.worktree`, `GIT_DIR` and `.git/remotes` files are ignored, and a reftable repo
//! reports no branch or head. The calls block on file I/O.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt;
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
fn resolve(base: &Path, p: impl AsRef<Path>) -> PathBuf {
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
fn text_of(bytes: Vec<u8>) -> String {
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

/// The `url.<base>.<variable>` entry git applies to `url`: the base and the length of the prefix it
/// replaces. The longest matching prefix wins, and on a tie the first one read, as in git's
/// `remote.c`.
pub(crate) fn alias_rule<'a>(
    url: &str,
    entries: &'a [GitConfigEntry],
    variable: &str,
) -> Option<(&'a str, usize)> {
    let mut best: Option<(&str, usize)> = None;
    for e in entries {
        if e.section != "url" || e.name != variable {
            continue;
        }
        let (Some(base), Some(prefix)) = (&e.sub, &e.value) else {
            continue;
        };
        if url.starts_with(prefix.as_str()) && best.is_none_or(|(_, len)| prefix.len() > len) {
            best = Some((base, prefix.len()));
        }
    }
    best
}

/// `url` rewritten by [`alias_rule`].
fn alias_url(url: &str, entries: &[GitConfigEntry], variable: &str) -> Option<String> {
    alias_rule(url, entries, variable)
        .and_then(|(base, len)| Some(format!("{base}{}", url.get(len..)?)))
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
        |url: &str| alias_url(url, entries, "insteadof").unwrap_or_else(|| url.to_owned());
    if let Some(push_url) = values("pushurl").next() {
        return rewritten(push_url);
    }
    values("url")
        .find_map(|u| alias_url(u, entries, "pushinsteadof"))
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

// ---------------------------------------------------------------------------------------- origin

/// What the Reports panel and the report read of a repository's settings without starting git.
/// `Debug` prints no address.
#[derive(Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS record")]
pub struct RepoOrigin {
    /// The common git dir.
    pub common: PathBuf,
    /// The `remote.origin.url` git fetches from (an empty value drops those before it), as the
    /// repository writes it; "" without one.
    pub raw_url: String,
    /// `raw_url` with the user's own `insteadOf` applied, included files left out. One of the
    /// repository's is never applied.
    pub url: String,
    /// SHA-256 object ids.
    pub sha256: bool,
    /// The branches are kept in the reftable format, which [`branch_tips`] does not read.
    pub reftable: bool,
    /// A partial clone: some of its objects are only at its remote.
    pub partial: bool,
}

impl fmt::Debug for RepoOrigin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RepoOrigin")
            .field("sha256", &self.sha256)
            .field("reftable", &self.reftable)
            .field("partial", &self.partial)
            .finish_non_exhaustive()
    }
}

/// The origin of the repository at `root` (its own `.git`, never a parent's), or `None` when there
/// is none to read.
pub fn read_repo_origin(root: &Path, global_configs: &[PathBuf]) -> Option<RepoOrigin> {
    let git_dir = git_dir_of(root)?;
    let common = read(&git_dir.join("commondir"))
        .as_deref()
        .map(js_trim)
        .filter(|c| !c.is_empty())
        .map_or_else(|| git_dir.clone(), |c| resolve(&git_dir, c));
    let local = parse_git_config(&read(&common.join("config"))?);
    let urls: Vec<&str> = local
        .iter()
        .filter(|e| e.section == "remote" && e.sub.as_deref() == Some("origin") && e.name == "url")
        .filter_map(|e| e.value.as_deref())
        .collect();
    let first = urls.iter().rposition(|u| u.is_empty()).map_or(0, |i| i + 1);
    let raw_url = urls.get(first).copied().unwrap_or_default().to_owned();
    let extension = |name: &str| {
        local
            .iter()
            .rfind(|e| e.section == "extensions" && e.sub.is_none() && e.name == name)
            .and_then(|e| e.value.as_deref())
            .unwrap_or_default()
            .to_lowercase()
    };
    let globals: Vec<GitConfigEntry> = global_configs
        .iter()
        .filter_map(|p| read(p))
        .flat_map(|t| parse_git_config(&t))
        .collect();
    let url = alias_url(&raw_url, &globals, "insteadof").unwrap_or_else(|| raw_url.clone());
    let sha256 = extension("objectformat") == "sha256";
    let reftable = extension("refstorage") == "reftable";
    let partial = local.iter().any(|e| {
        (e.section == "extensions" && e.name == "partialclone")
            || (e.section == "remote" && e.name == "promisor")
    });
    Some(RepoOrigin {
        common,
        raw_url,
        url,
        sha256,
        reftable,
        partial,
    })
}

/// The commit of every local and remote-tracking branch, from the loose ref files and
/// `packed-refs` (not for a reftable repository). Only regular files are read, and only object ids
/// are returned.
pub fn branch_tips(common: &Path) -> Vec<String> {
    let mut tips = BTreeMap::new();
    let packed = read(&common.join("packed-refs")).unwrap_or_default();
    for line in packed.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if let Some((id, name)) = line.split_once(' ')
            && is_sha(id)
            && (name.starts_with("refs/heads/") || name.starts_with("refs/remotes/"))
        {
            tips.insert(name.to_owned(), id.to_owned());
        }
    }
    let mut folders = vec![common.join("refs/heads"), common.join("refs/remotes")];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() {
                folders.push(path);
            } else if kind.is_file()
                && let Some(text) = read(&path)
                && is_sha(js_trim(&text))
                && let Ok(name) = path.strip_prefix(common)
            {
                let name = name.to_string_lossy().replace('\\', "/");
                tips.insert(name, js_trim(&text).to_owned());
            }
        }
    }
    let mut ids: Vec<String> = tips.into_values().collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

// ---------------------------------------------------------------------------------------- view

/// The git dir for a work tree root: the `.git` folder, or the target of a `.git` file's `gitdir:`
/// line (a relative path resolves against the folder holding the file).
pub(crate) fn git_dir_of(root: &Path) -> Option<PathBuf> {
    let dot_git = root.join(".git");
    if dot_git.metadata().ok()?.is_dir() {
        return Some(dot_git);
    }
    let text = read(&dot_git)?;
    let target = js_trim(text.split('\n').next()?.strip_prefix("gitdir:")?);
    (!target.is_empty() && !target.contains(['\r', '\u{2028}', '\u{2029}']))
        .then(|| resolve(root, target))
}

/// A repo's view from its files alone. `None` when `root` is not a work tree root with a readable
/// HEAD. `global_configs` are read before the repo's own config; pass
/// [`global_config_paths`] outside tests.
pub fn read_repo_view(root: &Path, global_configs: &[PathBuf]) -> Option<RepoView> {
    let git_dir = git_dir_of(root)?;
    let head_text = read(&git_dir.join("HEAD"))?;
    let common = read(&git_dir.join("commondir"))
        .as_deref()
        .map(js_trim)
        .filter(|c| !c.is_empty())
        .map_or_else(|| git_dir.clone(), |c| resolve(&git_dir, c));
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
