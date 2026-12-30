// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of the PURE policy of desktop/git_broker.ts.
//!
//! Paths are Windows strings with node `path.win32` semantics on any host (hand-written in `w`, see PORTING.md).
//! Not ported: runBrokeredGit/run/serialize/realish (process spawn, Bun runtime). `hold` and
//! `emptyHooksDir` are in `host_git`.

use regex::RegexSet;
use serde::Serialize;
use std::collections::BTreeMap;
use std::sync::LazyLock;

/// Keys of the TS SUBCOMMANDS table, in table order.
pub const BROKERED_SUBCOMMANDS: &[&str] = &[
    "add",
    "apply",
    "blame",
    "branch",
    "cat-file",
    "checkout",
    "cherry",
    "cherry-pick",
    "clean",
    "clone",
    "commit",
    "config",
    "count-objects",
    "describe",
    "diff",
    "diff-tree",
    "fetch",
    "for-each-ref",
    "format-patch",
    "fsck",
    "gc",
    "grep",
    "init",
    "log",
    "ls-files",
    "ls-remote",
    "ls-tree",
    "merge",
    "merge-base",
    "mv",
    "name-rev",
    "pull",
    "push",
    "range-diff",
    "rebase",
    "reflog",
    "remote",
    "reset",
    "restore",
    "rev-list",
    "rev-parse",
    "revert",
    "rm",
    "shortlog",
    "show",
    "show-branch",
    "show-ref",
    "stash",
    "status",
    "switch",
    "symbolic-ref",
    "tag",
    "update-index",
    "version",
    "whatchanged",
];

/// The SUBCOMMANDS spec of `sub`: (repo, network, unheld). Only own keys of the table
/// (see PORTING.md).
fn sub_spec(sub: &str) -> Option<(SubRepo, bool, bool)> {
    if !BROKERED_SUBCOMMANDS.contains(&sub) {
        return None;
    }
    let repo = match sub {
        "clone" | "init" | "version" => SubRepo::None,
        "diff" | "ls-remote" | "rev-parse" => SubRepo::Optional,
        _ => SubRepo::Required,
    };
    let network = matches!(sub, "clone" | "fetch" | "ls-remote" | "pull" | "push");
    let unheld = matches!(sub, "branch" | "config");
    Some((repo, network, unheld))
}

/// Long options that make git run a program, read config from the command line, or recurse into repos
/// the broker never validated. `--opt` and `--opt=value` are both refused.
const DENY_LONG: &[&str] = &[
    "--upload-pack",
    "--receive-pack",
    "--exec",
    "--config",
    "--config-env",
    "--template",
    "--separate-git-dir",
    "--open-files-in-pager",
    "--recurse-submodules",
    "--recursive",
    "--unsafe-paths",
];

/// Short option letters that run a program, per subcommand (also inside clusters like `-ix`).
fn deny_short(sub: &str) -> Option<&'static str> {
    match sub {
        "rebase" => Some("x"),
        "grep" => Some("O"),
        "clone" => Some("uc"),
        _ => None,
    }
}

/// Options whose next argument (or `=value`) is prose or a search string, not a path.
const TEXT_OPTS: &[&str] = &[
    "-m",
    "--message",
    "--grep",
    "--author",
    "--committer",
    "-S",
    "-G",
    "--format",
    "--pretty",
];

/// `CONFIG_ALLOW`, lowercased. JS `/i` without the `u` flag folds ASCII letters only, so keys are ASCII-lowered
/// and matched case-sensitively. `ANY` is JS `.` (every char except the four JS line terminators).
static CONFIG_ALLOW: LazyLock<RegexSet> = LazyLock::new(|| {
    const ANY: &str = r"[^\n\r\x{2028}\x{2029}]";
    RegexSet::new([
            r"^core\.(repositoryformatversion|filemode|bare|logallrefupdates|symlinks|ignorecase|autocrlf|eol|safecrlf|precomposeunicode|longpaths|quotepath|checkstat|trustctime|untrackedcache|fscache|preloadindex|abbrev|commentchar|whitespace|sparsecheckout|sparsecheckoutcone)$".to_string(),
            format!(r"^remote\.{ANY}+\.(url|pushurl|fetch|push|tagopt|prune|prunetags|mirror|skipdefaultupdate|skipfetchall|promisor|partialclonefilter)$"),
            format!(r"^branch\.{ANY}+\.(remote|merge|rebase|pushremote|description)$"),
            r"^user\.(name|email|signingkey|useconfigonly)$".to_string(),
            r"^init\.defaultbranch$".to_string(),
            r"^pull\.(rebase|ff)$".to_string(),
            r"^push\.(default|autosetupremote|followtags)$".to_string(),
            r"^fetch\.(prune|prunetags|writecommitgraph)$".to_string(),
            r"^merge\.(ff|conflictstyle)$".to_string(),
            r"^rebase\.(autostash|autosquash|updaterefs)$".to_string(),
            r"^commit\.(gpgsign|verbose)$".to_string(),
            r"^tag\.gpgsign$".to_string(),
            r"^gc\.(auto|autodetach|autopacklimit)$".to_string(),
            r"^maintenance\.(auto|strategy)$".to_string(),
            r"^extensions\.(objectformat|refstorage|partialclone|preciousobjects|noop)$".to_string(),
            r"^lfs\.(repositoryformatversion|url|locksverify|fetchinclude|fetchexclude)$".to_string(),
            format!(r"^lfs\.{ANY}+\.(access|locksverify)$"),
            r"^color\.[^.]+(\.[^.]+)?$".to_string(),
            r"^advice\.[^.]+$".to_string(),
            r"^status\.(showuntrackedfiles|short|branch|relativepaths)$".to_string(),
            r"^log\.(date|decorate|follow|abbrevcommit)$".to_string(),
            r"^diff\.(renames|algorithm|colormoved|mnemonicprefix|noprefix|context|indentheuristic|renamelimit)$".to_string(),
            r"^gui\.[^.]+$".to_string(),
            r"^i18n\.(commitencoding|logoutputencoding)$".to_string(),
            r"^index\.(version|skiphash)$".to_string(),
            r"^feature\.(manyfiles|experimental)$".to_string(),
            r"^checkout\.(defaultremote|workers)$".to_string(),
            r"^rerere\.(enabled|autoupdate)$".to_string(),
        ])
        .expect("CONFIG_ALLOW compiles")
});

/// The first config key not on the allowlist (case-insensitive patterns), or None.
pub fn refused_config_key<'a>(keys: &[&'a str]) -> Option<&'a str> {
    keys.iter()
        .copied()
        .find(|k| !CONFIG_ALLOW.is_match(&k.to_ascii_lowercase()))
}

/// Whether git may not take `value` for `key`, a key that [`refused_config_key`] passes by its name.
/// `None` is a bare key. `extensions.refStorage` may only name one of git's two formats.
pub fn refused_config_value(key: &str, value: Option<&str>) -> bool {
    key.eq_ignore_ascii_case("extensions.refstorage")
        && !matches!(value, Some("files" | "reftable"))
}

/// A config key as a message may name it: the part between section and name can be an address with a
/// login in it.
pub fn key_label(key: &str) -> std::borrow::Cow<'_, str> {
    match (key.find('.'), key.rfind('.')) {
        (Some(first), Some(last)) if first < last => {
            format!("{}.<...>{}", &key[..first], &key[last..]).into()
        }
        _ => key.into(),
    }
}

/// A call's first argument as a refusal or an audit event may name it: the subcommand or the option,
/// without a value.
fn sub_name(arg: &str) -> String {
    let word = |c: u8| c.is_ascii_lowercase() || c == b'-';
    if arg.as_bytes().first().is_some_and(u8::is_ascii_lowercase) && arg.bytes().all(word) {
        arg.to_owned()
    } else if arg.starts_with("--") {
        arg.split('=')
            .next()
            .unwrap_or_default()
            .chars()
            .take(40)
            .collect()
    } else if arg.starts_with('-') {
        arg.chars().take(2).collect()
    } else if arg.is_empty() {
        String::new()
    } else {
        "(other)".to_owned()
    }
}

/// node `path.win32`, hand-written (byte indices are safe: every boundary is an ASCII separator, dot or colon).
pub(crate) mod w {
    fn sep(c: u8) -> bool {
        c == b'/' || c == b'\\'
    }
    fn device_root(c: u8) -> bool {
        c.is_ascii_alphabetic()
    }

    /// node normalizeString with `\` as separator.
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "mirrors node's normalizeString(path, allowAboveRoot) signature"
    )]
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_wrap,
        clippy::cast_sign_loss,
        reason = "JS-parity signed indices (-1 sentinel); string lengths never exceed isize::MAX"
    )]
    fn normalize_string(path: &str, allow_above_root: bool) -> String {
        let b = path.as_bytes();
        let mut res = String::new();
        let mut last_segment_length: isize = 0;
        let mut last_slash: isize = -1;
        let mut dots: i32 = 0;
        let mut code: u8 = 0;
        for i in 0..=b.len() {
            if i < b.len() {
                code = b[i];
            } else if sep(code) {
                break;
            } else {
                code = b'/';
            }
            let ii = i as isize;
            if sep(code) {
                if last_slash == ii - 1 || dots == 1 {
                    // NOOP
                } else if dots == 2 {
                    let r = res.as_bytes();
                    if res.len() < 2
                        || last_segment_length != 2
                        || r[r.len() - 1] != b'.'
                        || r[r.len() - 2] != b'.'
                    {
                        if res.len() > 2 {
                            match res.rfind('\\') {
                                None => {
                                    res.clear();
                                    last_segment_length = 0;
                                }
                                Some(k) => {
                                    res.truncate(k);
                                    last_segment_length = res.len() as isize
                                        - 1
                                        - res.rfind('\\').map_or(-1, |x| x as isize);
                                }
                            }
                            last_slash = ii;
                            dots = 0;
                            continue;
                        } else if !res.is_empty() {
                            res.clear();
                            last_segment_length = 0;
                            last_slash = ii;
                            dots = 0;
                            continue;
                        }
                    }
                    if allow_above_root {
                        res.push_str(if res.is_empty() { ".." } else { "\\.." });
                        last_segment_length = 2;
                    }
                } else {
                    if !res.is_empty() {
                        res.push('\\');
                    }
                    res.push_str(&path[(last_slash + 1) as usize..i]);
                    last_segment_length = ii - last_slash - 1;
                }
                last_slash = ii;
                dots = 0;
            } else if code == b'.' && dots != -1 {
                dots += 1;
            } else {
                dots = -1;
            }
        }
        res
    }

    pub(crate) fn is_absolute(p: &str) -> bool {
        let b = p.as_bytes();
        !b.is_empty()
            && (sep(b[0]) || (b.len() > 2 && device_root(b[0]) && b[1] == b':' && sep(b[2])))
    }

    pub(super) fn normalize(path: &str) -> String {
        let b = path.as_bytes();
        let len = b.len();
        if len == 0 {
            return ".".into();
        }
        let mut root_end = 0;
        let mut device: Option<String> = None;
        let mut is_abs = false;
        let code = b[0];
        if path.chars().count() == 1 {
            return if code == b'/' {
                "\\".into()
            } else {
                path.into()
            };
        }
        if sep(code) {
            is_abs = true;
            if sep(b[1]) {
                let mut j = 2;
                let mut last = j;
                while j < len && !sep(b[j]) {
                    j += 1;
                }
                if j < len && j != last {
                    let first_part = &path[last..j];
                    last = j;
                    while j < len && sep(b[j]) {
                        j += 1;
                    }
                    if j < len && j != last {
                        last = j;
                        while j < len && !sep(b[j]) {
                            j += 1;
                        }
                        if j == len {
                            return format!("\\\\{first_part}\\{}\\", &path[last..]);
                        }
                        if j != last {
                            device = Some(format!("\\\\{first_part}\\{}", &path[last..j]));
                            root_end = j;
                        }
                    }
                }
            } else {
                root_end = 1;
            }
        } else if device_root(code) && b[1] == b':' {
            device = Some(path[..2].to_string());
            root_end = 2;
            if len > 2 && sep(b[2]) {
                is_abs = true;
                root_end = 3;
            }
        }
        let mut tail = if root_end < len {
            normalize_string(&path[root_end..], !is_abs)
        } else {
            String::new()
        };
        if tail.is_empty() && !is_abs {
            tail = ".".into();
        }
        if !tail.is_empty() && sep(b[len - 1]) {
            tail.push('\\');
        }
        match device {
            None if is_abs => format!("\\{tail}"),
            None => tail,
            Some(d) if is_abs => format!("{d}\\{tail}"),
            Some(d) => format!("{d}{tail}"),
        }
    }

    pub(crate) fn join(args: &[&str]) -> String {
        let mut joined: Option<String> = None;
        let mut first_part = "";
        for a in args.iter().filter(|a| !a.is_empty()) {
            match joined.as_mut() {
                None => {
                    joined = Some(a.to_string());
                    first_part = a;
                }
                Some(j) => {
                    j.push('\\');
                    j.push_str(a);
                }
            }
        }
        let Some(mut joined) = joined else {
            return ".".into();
        };
        let fp = first_part.as_bytes();
        let mut needs_replace = true;
        let mut slash_count = 0;
        if sep(fp[0]) {
            slash_count += 1;
            if fp.len() > 1 && sep(fp[1]) {
                slash_count += 1;
                if fp.len() > 2 {
                    if sep(fp[2]) {
                        slash_count += 1;
                    } else {
                        needs_replace = false;
                    }
                }
            }
        }
        if needs_replace {
            let jb = joined.as_bytes();
            while slash_count < jb.len() && sep(jb[slash_count]) {
                slash_count += 1;
            }
            if slash_count >= 2 {
                joined = format!("\\{}", &joined[slash_count..]);
            }
        }
        normalize(&joined)
    }

    /// `process.cwd()`. Node's `process.env["=X:"]` per-drive cwd lookup is not consulted: it only exists on
    /// Windows hosts, and the fixtures were generated where it is unset.
    fn process_cwd() -> String {
        std::env::current_dir().map_or_else(|_| "/".into(), |p| p.to_string_lossy().into_owned())
    }

    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_wrap,
        clippy::cast_sign_loss,
        reason = "JS-parity loop down to -1 (the cwd slot); arg counts never exceed isize::MAX"
    )]
    pub(crate) fn resolve(args: &[&str]) -> String {
        let mut resolved_device = String::new();
        let mut resolved_tail = String::new();
        let mut resolved_absolute = false;
        for i in (-1..args.len() as isize).rev() {
            let path: String = if i >= 0 {
                let a = args[i as usize];
                if a.is_empty() {
                    continue;
                }
                a.to_string()
            } else if resolved_device.is_empty() {
                process_cwd()
            } else {
                let p = process_cwd();
                let head: String = p.chars().take(2).collect();
                if head.to_lowercase() != resolved_device.to_lowercase()
                    && p.as_bytes().get(2) == Some(&b'\\')
                {
                    format!("{resolved_device}\\")
                } else {
                    p
                }
            };
            let b = path.as_bytes();
            let len = b.len();
            let mut root_end = 0;
            let mut device = String::new();
            let mut is_abs = false;
            let code = b[0];
            if path.chars().count() == 1 {
                if sep(code) {
                    root_end = 1;
                    is_abs = true;
                }
            } else if sep(code) {
                is_abs = true;
                if sep(b[1]) {
                    let mut j = 2;
                    let mut last = j;
                    while j < len && !sep(b[j]) {
                        j += 1;
                    }
                    if j < len && j != last {
                        let first_part = &path[last..j];
                        last = j;
                        while j < len && sep(b[j]) {
                            j += 1;
                        }
                        if j < len && j != last {
                            last = j;
                            while j < len && !sep(b[j]) {
                                j += 1;
                            }
                            if j == len || j != last {
                                device = format!("\\\\{first_part}\\{}", &path[last..j]);
                                root_end = j;
                            }
                        }
                    }
                } else {
                    root_end = 1;
                }
            } else if device_root(code) && b[1] == b':' {
                device = path[..2].to_string();
                root_end = 2;
                if len > 2 && sep(b[2]) {
                    is_abs = true;
                    root_end = 3;
                }
            }
            if !device.is_empty() {
                if resolved_device.is_empty() {
                    resolved_device = device;
                } else if device.to_lowercase() != resolved_device.to_lowercase() {
                    continue;
                }
            }
            if resolved_absolute {
                if !resolved_device.is_empty() {
                    break;
                }
            } else {
                resolved_tail = format!("{}\\{resolved_tail}", &path[root_end..]);
                resolved_absolute = is_abs;
                if is_abs && !resolved_device.is_empty() {
                    break;
                }
            }
        }
        let tail = normalize_string(&resolved_tail, !resolved_absolute);
        if resolved_absolute {
            format!("{resolved_device}\\{tail}")
        } else {
            let r = format!("{resolved_device}{tail}");
            if r.is_empty() { ".".into() } else { r }
        }
    }

    /// JS `s.slice(a, b)` over UTF-16 code units (clamped; a split surrogate becomes U+FFFD).
    fn slice16(v: &[u16], a: usize, b: usize) -> String {
        let b = b.min(v.len());
        if a >= b {
            return String::new();
        }
        String::from_utf16_lossy(&v[a..b])
    }

    /// node win32.relative. Indices come from the LOWERCASED strings and are applied to the original, in UTF-16
    /// code units, exactly as node does (lowercasing can change the length).
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_wrap,
        clippy::cast_sign_loss,
        reason = "JS-parity signed lastCommonSep (-1 sentinel); lengths never exceed isize::MAX"
    )]
    pub(super) fn relative(from: &str, to: &str) -> String {
        const BS: u16 = b'\\' as u16;
        if from == to {
            return String::new();
        }
        let from_orig = resolve(&[from]);
        let to_orig = resolve(&[to]);
        if from_orig == to_orig {
            return String::new();
        }
        let f: Vec<u16> = from_orig.to_lowercase().encode_utf16().collect();
        let t: Vec<u16> = to_orig.to_lowercase().encode_utf16().collect();
        if f == t {
            return String::new();
        }
        let to_o: Vec<u16> = to_orig.encode_utf16().collect();
        let mut from_start = 0;
        while from_start < f.len() && f[from_start] == BS {
            from_start += 1;
        }
        let mut from_end = f.len();
        while from_end > from_start + 1 && f[from_end - 1] == BS {
            from_end -= 1;
        }
        let from_len = from_end - from_start;
        let mut to_start = 0;
        while to_start < t.len() && t[to_start] == BS {
            to_start += 1;
        }
        let mut to_end = t.len();
        while to_end > to_start + 1 && t[to_end - 1] == BS {
            to_end -= 1;
        }
        let to_len = to_end - to_start;
        let length = from_len.min(to_len);
        let mut last_common_sep: isize = -1;
        let mut i = 0;
        while i < length {
            let c = f[from_start + i];
            if c != t[to_start + i] {
                break;
            } else if c == BS {
                last_common_sep = i as isize;
            }
            i += 1;
        }
        if i == length {
            if to_len > length {
                if t[to_start + i] == BS {
                    return slice16(&to_o, to_start + i + 1, to_o.len());
                }
                if i == 2 {
                    return slice16(&to_o, to_start + i, to_o.len());
                }
            }
            if from_len > length {
                if f[from_start + i] == BS {
                    last_common_sep = i as isize;
                } else if i == 2 {
                    last_common_sep = 3;
                }
            }
            if last_common_sep == -1 {
                last_common_sep = 0;
            }
        } else if last_common_sep == -1 {
            return to_orig;
        }
        let mut out = String::new();
        let mut k = from_start + last_common_sep as usize + 1;
        while k <= from_end {
            if k == from_end || f[k] == BS {
                out.push_str(if out.is_empty() { ".." } else { "\\.." });
            }
            k += 1;
        }
        let mut ts = to_start + last_common_sep as usize;
        if !out.is_empty() {
            out.push_str(&slice16(&to_o, ts, to_end));
            return out;
        }
        if to_o.get(ts) == Some(&BS) {
            ts += 1;
        }
        slice16(&to_o, ts, to_end)
    }

    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_wrap,
        clippy::cast_sign_loss,
        reason = "JS-parity signed rootEnd/end (-1 sentinel); lengths never exceed isize::MAX"
    )]
    pub(super) fn dirname(path: &str) -> String {
        let b = path.as_bytes();
        let len = b.len();
        if len == 0 {
            return ".".into();
        }
        let mut root_end: isize = -1;
        let mut offset = 0;
        let code = b[0];
        if path.chars().count() == 1 {
            return if sep(code) { path.into() } else { ".".into() };
        }
        if sep(code) {
            root_end = 1;
            offset = 1;
            if sep(b[1]) {
                let mut j = 2;
                let mut last = j;
                while j < len && !sep(b[j]) {
                    j += 1;
                }
                if j < len && j != last {
                    last = j;
                    while j < len && sep(b[j]) {
                        j += 1;
                    }
                    if j < len && j != last {
                        last = j;
                        while j < len && !sep(b[j]) {
                            j += 1;
                        }
                        if j == len {
                            return path.into();
                        }
                        if j != last {
                            root_end = j as isize + 1;
                            offset = j + 1;
                        }
                    }
                }
            }
        } else if device_root(code) && b[1] == b':' {
            offset = if len > 2 && sep(b[2]) { 3 } else { 2 };
            root_end = offset as isize;
        }
        let mut end: isize = -1;
        let mut matched_slash = true;
        for i in (offset..len).rev() {
            if sep(b[i]) {
                if !matched_slash {
                    end = i as isize;
                    break;
                }
            } else {
                matched_slash = false;
            }
        }
        if end == -1 {
            if root_end == -1 {
                return ".".into();
            }
            end = root_end;
        }
        path[..end as usize].into()
    }

    pub(crate) fn basename(path: &str) -> String {
        let b = path.as_bytes();
        let mut start = 0;
        let mut end: Option<usize> = None;
        let mut matched_slash = true;
        if b.len() >= 2 && device_root(b[0]) && b[1] == b':' {
            start = 2;
        }
        for i in (start..b.len()).rev() {
            if sep(b[i]) {
                if !matched_slash {
                    start = i + 1;
                    break;
                }
            } else if end.is_none() {
                matched_slash = false;
                end = Some(i + 1);
            }
        }
        end.map_or_else(String::new, |e| path[start..e].into())
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn node_win32_samples() {
            assert_eq!(normalize("C:/a/../b/"), "C:\\b\\");
            assert_eq!(
                join(&["C:\\r", ".git", "worktrees", "s"]),
                "C:\\r\\.git\\worktrees\\s"
            );
            assert_eq!(resolve(&["C:\\a", "..\\..\\x"]), "C:\\x");
            assert_eq!(relative("C:\\a\\b", "c:\\A\\B\\c"), "c");
            assert_eq!(relative("C:\\a\\b", "C:\\a\\x"), "..\\x");
            assert_eq!(dirname("\\\\srv\\sh\\x"), "\\\\srv\\sh\\");
            assert_eq!(basename("C:\\t\\s\\"), "s");
        }
    }
}

// A path that is not absolute (a drive-relative `D:x` on another drive, see arg_path) has no fixed place on
// disk, so it is never inside.
fn within(p: &str, root: &str) -> bool {
    if !w::is_absolute(p) {
        return false;
    }
    let rel = w::relative(root, p);
    rel.is_empty() || (!rel.starts_with("..") && !w::is_absolute(&rel))
}

fn same_dir(a: &str, b: &str) -> bool {
    w::is_absolute(a) && w::is_absolute(b) && w::relative(a, b).is_empty()
}

/// `/^[a-z][a-z0-9+.-]*:\/\//i`
fn is_url(v: &str) -> bool {
    let b = v.as_bytes();
    if b.first().is_none_or(|c| !c.is_ascii_alphabetic()) {
        return false;
    }
    let n = 1 + b[1..]
        .iter()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'.' | b'-'))
        .count();
    v[n..].starts_with("://")
}

/// `v.replace(/^:(\([^)]*\)|[/!^]*)/, "")`
fn strip_pathspec_magic(v: &str) -> &str {
    let Some(rest) = v.strip_prefix(':') else {
        return v;
    };
    if let Some(inner) = rest.strip_prefix('(')
        && let Some(k) = inner.find(')')
    {
        return &inner[k + 1..];
    }
    rest.trim_start_matches(['/', '!', '^'])
}

fn is_sep(c: u8) -> bool {
    c == b'/' || c == b'\\'
}

/// Where a path-like argument lands (win32 resolve), or None when it is not path-like.
pub fn arg_path(value: &str, cwd: &str) -> Option<String> {
    if value.is_empty() || is_url(value) {
        return None;
    }
    let v = strip_pathspec_magic(value);
    let b = v.as_bytes();
    if b.len() >= 2 && is_sep(b[0]) && is_sep(b[1]) {
        return Some(v.into());
    }
    if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
        if b.len() > 2 && is_sep(b[2]) {
            return Some(w::resolve(&[v]));
        }
        let cwd_drive = cwd
            .chars()
            .next()
            .map_or(String::new(), |c| c.to_lowercase().collect());
        if char::from(b[0].to_ascii_lowercase()).to_string() != cwd_drive {
            return Some(v.into());
        }
        return Some(w::resolve(&[cwd, &v[2..]]));
    }
    if v.bytes().any(is_sep) || v.starts_with("..") {
        return Some(w::resolve(&[cwd, v]));
    }
    None
}

/// Whether a subcommand needs a repository.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum SubRepo {
    /// Must run inside a repository.
    Required,
    /// Runs inside a repository when one is found.
    Optional,
    /// Never uses a repository.
    None,
}

/// Upstreams to set after a `push -u`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PushUpstream {
    /// Remote pushed to.
    pub remote: String,
    /// Refspecs pushed (empty means the current branch).
    pub refs: Vec<String>,
}

/// `Some("")` is kept apart from `None`: TS keeps "" (falsy) in the plan, and its checks treat it as unset.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Track {
    /// New branch name.
    pub branch: Option<String>,
    /// Start point.
    pub start: Option<String>,
    /// `--track` was given.
    pub explicit: bool,
    /// `--no-track` was given.
    pub none: bool,
    /// Remote-tracking branch guessed from the start point.
    pub guess: Option<String>,
}

/// An accepted git call: what to run and what it needs.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitPlan {
    /// Subcommand.
    pub sub: String,
    /// Arguments after the subcommand.
    pub args: Vec<String>,
    /// Repository requirement.
    pub repo: SubRepo,
    /// Needs network access.
    pub network: bool,
    /// Runs under the repository hold.
    pub held: bool,
    /// Upstreams to set after a `push -u`.
    pub push_upstream: Option<PushUpstream>,
    /// Branch tracking for a branch-creating call.
    pub track: Option<Track>,
    /// Resolved path arguments.
    pub paths: Vec<String>,
}

/// JS truthiness of an optional string.
fn truthy(s: Option<&str>) -> bool {
    s.is_some_and(|s| !s.is_empty())
}

/// `/^-[^-]/`
fn is_short_opt(a: &str) -> bool {
    a.strip_prefix('-')
        .and_then(|r| r.chars().next())
        .is_some_and(|c| c != '-')
}

/// `/^-[^-<stop>]*<letter>/`
fn short_cluster_has(a: &str, stop: char, letter: char) -> bool {
    a.strip_prefix('-').is_some_and(|r| {
        r.chars()
            .take_while(|&c| c != '-' && c != stop)
            .any(|c| c == letter)
    })
}

/// JS `a.slice(2)` (UTF-16 code units).
fn slice_from_2(a: &str) -> String {
    if a.is_char_boundary(2.min(a.len())) {
        return a[2.min(a.len())..].into();
    }
    String::from_utf16_lossy(&a.encode_utf16().skip(2).collect::<Vec<_>>())
}

/// `s.replace(/^(refs\/remotes\/)?[^/]+\//, "")`
fn strip_remote_prefix(s: &str) -> String {
    let strip = |t: &str| {
        t.find('/')
            .filter(|&k| k > 0)
            .map(|k| t[k + 1..].to_string())
    };
    s.strip_prefix("refs/remotes/")
        .and_then(strip)
        .or_else(|| strip(s))
        .unwrap_or_else(|| s.into())
}

/// Ok(plan) or Err(the refusal text the agent reads).
///
/// # Errors
/// The refusal text when the call is not allowed.
#[expect(
    clippy::too_many_lines,
    reason = "line-for-line port of planGitCall; splitting would obscure parity"
)]
#[expect(
    clippy::similar_names,
    reason = "`argv`/`args` names mirror the TS source"
)]
pub fn plan_git_call(argv: &[&str], cwd: &str, workspace: &str) -> Result<GitPlan, String> {
    if argv.is_empty() {
        return Err("usage: git <subcommand> [<args>]".into());
    }
    if argv == ["--version"] {
        return plan_git_call(&["version"], cwd, workspace);
    }
    let sub = argv[0];
    if sub.starts_with('-') {
        return Err(format!(
            "global options ({}) are not accepted: LUCID sets git's directory, config and pager itself",
            sub_name(sub)
        ));
    }
    let Some((repo, spec_network, unheld)) = sub_spec(sub) else {
        return Err(format!(
            "`{}` is not one of the git subcommands LUCID runs outside the sandbox (aliases and external git-* commands never run). Allowed: {}",
            sub_name(sub),
            BROKERED_SUBCOMMANDS.join(", ")
        ));
    };
    let mut args: Vec<String> = argv[1..].iter().map(ToString::to_string).collect();
    let mut paths: Vec<String> = Vec::new();
    let mut skip_next = false;
    for a in &args {
        let a = a.as_str();
        if skip_next {
            skip_next = false;
            continue;
        }
        if a == "--" {
            continue;
        }
        if let Some(long) = DENY_LONG
            .iter()
            .find(|d| a == **d || a.strip_prefix(**d).is_some_and(|r| r.starts_with('=')))
        {
            return Err(format!(
                "`{long}` can make git run a program or reach an unvalidated repository, so LUCID refuses it"
            ));
        }
        if let Some(deny) = deny_short(sub)
            && is_short_opt(a)
            && let Some(letter) = deny.chars().find(|&c| a[1..].contains(c))
        {
            return Err(format!(
                "`{sub} -{letter}` can make git run a program, so LUCID refuses it"
            ));
        }
        let eq = a.find('=');
        let opt = if a.starts_with('-') {
            match eq {
                Some(k) if k > 0 => &a[..k],
                _ => a,
            }
        } else {
            ""
        };
        if !opt.is_empty() && TEXT_OPTS.contains(&opt) {
            if eq.is_none() {
                skip_next = true;
            }
            continue;
        }
        // `-am "message"`: /^-[a-zA-Z]*m$/
        if sub == "commit"
            && a.len() >= 2
            && a.starts_with('-')
            && a.ends_with('m')
            && a[1..].bytes().all(|c| c.is_ascii_alphabetic())
        {
            skip_next = true;
            continue;
        }
        let value: String = if a.starts_with("--") {
            match eq {
                Some(k) if k > 0 => a[k + 1..].into(),
                _ => String::new(),
            }
        } else if a.starts_with('-') {
            slice_from_2(a)
        } else {
            a.into()
        };
        if let Some(p) = arg_path(&value, cwd) {
            paths.push(p);
        }
    }
    if let Some(p) = paths.iter().find(|p| !within(p, workspace)) {
        return Err(format!(
            "{p} is outside the workspace, and git here runs with your full file access"
        ));
    }

    let mut held = !unheld && repo != SubRepo::None;
    let mut network = spec_network;
    if sub == "remote" {
        let verb = args
            .iter()
            .find(|a| !a.starts_with('-'))
            .map(String::as_str);
        match verb {
            None | Some("get-url") => held = false,
            Some("add" | "rename" | "remove" | "rm" | "set-url" | "set-branches") => {
                if args
                    .iter()
                    .any(|a| a == "-f" || a == "--fetch" || short_cluster_has(a, '-', 'f'))
                {
                    return Err("`remote add -f` fetches while it rewrites .git/config; run `git remote add` and then `git fetch`".into());
                }
                held = false;
            }
            Some("show" | "prune" | "update" | "set-head") => network = true,
            Some(verb) => {
                return Err(format!(
                    "`remote {verb}` is not supported by LUCID's git broker"
                ));
            }
        }
    }
    if sub == "config"
        && let Some(scope) = args.iter().find(|a| {
            [
                "--global", "--system", "--file", "-f", "--blob", "--edit", "-e",
            ]
            .contains(&a.as_str())
                || a.starts_with("--file=")
                || a.starts_with("--blob=")
        })
    {
        return Err(format!(
            "`config {scope}` reaches beyond this repository's own config"
        ));
    }
    if (sub == "fetch" || sub == "pull") && args.iter().any(|a| a == "--set-upstream") {
        return Err(format!(
            "`{sub} --set-upstream` rewrites .git/config mid-call; set it with `git branch --set-upstream-to`"
        ));
    }

    let mut push_upstream = None;
    if sub == "push"
        && args
            .iter()
            .any(|a| a == "--set-upstream" || short_cluster_has(a, 'o', 'u'))
    {
        if args
            .iter()
            .any(|a| short_cluster_has(a, 'o', 'u') && a != "-u")
        {
            return Err("write `-u` on its own (not inside a flag cluster) so LUCID can set the upstream after the push".into());
        }
        args.retain(|a| a != "-u" && a != "--set-upstream");
        let mut pos: Vec<String> = Vec::new();
        let mut i = 0;
        while i < args.len() {
            let a = &args[i];
            if a == "-o" || a == "--push-option" || a == "--repo" {
                i += 2;
                continue;
            }
            if !a.starts_with('-') {
                pos.push(a.clone());
            }
            i += 1;
        }
        if pos.is_empty() {
            return Err("`push -u` needs the remote named: git push -u <remote> [<branch>]".into());
        }
        let remote = pos.remove(0);
        push_upstream = Some(PushUpstream { remote, refs: pos });
    }

    let mut track = None;
    if sub == "checkout" || sub == "switch" {
        let create: &[&str] = if sub == "checkout" {
            &["-b", "-B"]
        } else {
            &["-c", "-C", "--create", "--force-create"]
        };
        let mut branch: Option<String> = None;
        let mut start: Option<String> = None;
        let mut explicit = false;
        let mut none = false;
        let mut pos: Vec<String> = Vec::new();
        let mut kept: Vec<String> = Vec::new();
        let mut i = 0;
        while i < args.len() {
            let a = &args[i];
            if a == "--" {
                kept.extend(args[i..].iter().cloned());
                break;
            }
            if a == "-t" || a == "--track" || a.starts_with("--track=") {
                explicit = true;
                i += 1;
                continue;
            }
            if a == "--no-track" {
                none = true;
                kept.push(a.clone());
                i += 1;
                continue;
            }
            kept.push(a.clone());
            if create.contains(&a.as_str()) {
                branch = args.get(i + 1).cloned();
                if truthy(branch.as_deref()) {
                    kept.push(branch.clone().unwrap_or_default());
                }
                i += 2;
                continue;
            }
            if !a.starts_with('-') {
                pos.push(a.clone());
            }
            i += 1;
        }
        args = kept;
        if truthy(branch.as_deref()) {
            start = pos.first().cloned();
        } else if explicit && pos.first().is_some_and(|p| !p.is_empty()) {
            let p0 = pos[0].clone();
            let b = strip_remote_prefix(&p0);
            args.retain(|a| *a != p0);
            args.push(if sub == "checkout" { "-b" } else { "-c" }.into());
            args.push(b.clone());
            args.push(p0.clone());
            start = Some(p0);
            branch = Some(b);
        }
        let guess = (!truthy(branch.as_deref())
            && !explicit
            && pos.len() == 1
            && !args.iter().any(|a| a == "--"))
        .then(|| pos[0].clone());
        if explicit && !truthy(branch.as_deref()) {
            return Err(format!("`{sub} --track` needs a start point"));
        }
        track = Some(Track {
            branch,
            start,
            explicit,
            none,
            guess,
        });
    }
    Ok(GitPlan {
        sub: sub.into(),
        args,
        repo,
        network,
        held,
        push_upstream,
        track,
        paths,
    })
}

/// `-c k=v` pairs (flattened) then "--no-pager".
pub fn forced_config(hooks_dir: &str, proxy_url: Option<&str>) -> Vec<String> {
    let mut kv = vec![
        format!("core.hooksPath={hooks_dir}"),
        "core.fsmonitor=false".into(),
        "protocol.allow=never".into(),
        "protocol.https.allow=always".into(),
        "submodule.recurse=false".into(),
        "diff.ignoreSubmodules=all".into(),
        "fetch.recurseSubmodules=false".into(),
        "push.recurseSubmodules=no".into(),
        "branch.autoSetupMerge=false".into(),
        "gc.autoDetach=false".into(),
        "maintenance.autoDetach=false".into(),
    ];
    if let Some(p) = proxy_url.filter(|p| !p.is_empty()) {
        kv.push(format!("http.proxy={p}"));
    }
    let mut out: Vec<String> = kv.into_iter().flat_map(|c| ["-c".to_string(), c]).collect();
    out.push("--no-pager".into());
    out
}

/// Git locations and proxy for [`broker_env`].
#[derive(Debug, Clone, Copy, Default)]
pub struct BrokerEnvOpts<'a> {
    /// `GIT_DIR`.
    pub git_dir: Option<&'a str>,
    /// `GIT_COMMON_DIR` (defaults to `git_dir`).
    pub common_dir: Option<&'a str>,
    /// `GIT_WORK_TREE`.
    pub work_tree: Option<&'a str>,
    /// Proxy URL for HTTP(S).
    pub proxy_url: Option<&'a str>,
}

/// The environment git runs with. `base` entries with an undefined value in TS are simply absent here.
pub fn broker_env(
    base: &BTreeMap<String, String>,
    o: BrokerEnvOpts<'_>,
) -> BTreeMap<String, String> {
    fn nonempty(s: Option<&str>) -> Option<&str> {
        s.filter(|s| !s.is_empty())
    }
    let is_proxy = |k: &str| {
        let k = k.to_ascii_lowercase();
        matches!(
            k.as_str(),
            "http_proxy" | "https_proxy" | "all_proxy" | "no_proxy"
        )
    };
    let mut env: BTreeMap<String, String> = base
        .iter()
        .filter(|(k, _)| {
            !k.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("GIT_")) && !is_proxy(k)
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let mut set = |k: &str, v: &str| {
        env.insert(k.into(), v.into());
    };
    for (k, v) in [
        ("GIT_TERMINAL_PROMPT", "0"),
        ("GIT_PAGER", "cat"),
        ("PAGER", "cat"),
        ("GIT_EDITOR", ":"),
        ("GIT_SEQUENCE_EDITOR", ":"),
    ] {
        set(k, v);
    }
    if let (Some(git_dir), Some(work_tree)) = (nonempty(o.git_dir), nonempty(o.work_tree)) {
        set("GIT_DIR", git_dir);
        set("GIT_COMMON_DIR", o.common_dir.unwrap_or(git_dir));
        set("GIT_WORK_TREE", work_tree);
    }
    if let Some(p) = nonempty(o.proxy_url) {
        set("HTTPS_PROXY", p);
        set("HTTP_PROXY", p);
        set("NO_PROXY", "");
    }
    env
}

/// `branch --set-upstream-to` calls to run after a `push -u`.
pub fn push_upstream_calls(up: &PushUpstream, current: Option<&str>) -> Vec<Vec<String>> {
    let refs: Vec<&str> = if up.refs.is_empty() {
        current.filter(|c| !c.is_empty()).into_iter().collect()
    } else {
        up.refs.iter().map(String::as_str).collect()
    };
    let mut out = Vec::new();
    for r in refs {
        let spec = r.strip_prefix('+').unwrap_or(r);
        let (src_raw, dst_raw) = match spec.split_once(':') {
            // split(":", 2): the second piece stops at the next colon.
            Some((s, rest)) => (s, rest.split(':').next().unwrap_or("")),
            None => (spec, spec),
        };
        let side = |raw: &str| {
            let v = if raw == "HEAD" { current } else { Some(raw) };
            v.map(|v| v.strip_prefix("refs/heads/").unwrap_or(v).to_string())
                .filter(|v| !v.is_empty())
        };
        if let (Some(src), Some(dst)) = (side(src_raw), side(dst_raw)) {
            out.push(vec![
                "branch".into(),
                format!("--set-upstream-to={}/{dst}", up.remote),
                src,
            ]);
        }
    }
    out
}

/// The worktree the engine created for a lane.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineWorktree {
    /// Worktree top folder.
    pub top: String,
    /// Its git directory under `.git\worktrees`.
    pub git_dir: String,
    /// The main repository's `.git`.
    pub common_dir: String,
}

/// The record of a worktree at `top` made from the repository at `root`.
pub fn worktree_record(root: &str, top: &str) -> EngineWorktree {
    let common_dir = w::join(&[root, ".git"]);
    EngineWorktree {
        top: w::normalize(top),
        git_dir: w::join(&[&common_dir, "worktrees", &w::basename(top)]),
        common_dir,
    }
}

/// `v` is the JSON of a record read back from disk ({top, gitDir, commonDir}).
pub fn is_engine_worktree(v: &serde_json::Value) -> bool {
    let Some(o) = v.as_object() else {
        return false;
    };
    let field = |k: &str| o.get(k).and_then(|x| x.as_str());
    let (Some(top), Some(git_dir), Some(common_dir)) =
        (field("top"), field("gitDir"), field("commonDir"))
    else {
        return false;
    };
    if !w::is_absolute(top) || w::basename(common_dir).to_lowercase() != ".git" {
        return false;
    }
    let made = worktree_record(&w::dirname(common_dir), top);
    w::relative(&made.git_dir, git_dir).is_empty()
        && w::relative(&made.common_dir, common_dir).is_empty()
}

/// A repository git may run in.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FoundRepo {
    /// Work tree top.
    pub top: String,
    /// Git directory.
    pub git_dir: String,
    /// Common git directory.
    pub common_dir: String,
}

/// What a path on disk is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum PathKind {
    /// A real directory.
    Dir,
    /// A regular file.
    File,
    /// A link or other reparse point.
    Reparse,
}

/// What `find_repo` may ask of the disk. `read` defaults to "unreadable".
pub trait RepoIo {
    /// Kind of `p`, or None when absent.
    fn kind(&self, p: &str) -> Option<PathKind>;
    /// Text of `p`, or None when unreadable.
    fn read(&self, _p: &str) -> Option<String> {
        None
    }
}

/// Outcome of [`find_repo`].
#[derive(Debug, Clone, PartialEq)]
#[expect(clippy::exhaustive_enums, reason = "tests match FindRepo exhaustively")]
pub enum FindRepo {
    /// A repository to run in.
    Found(FoundRepo),
    /// Refused, with the reason.
    Refuse(String),
    /// No repository found.
    NotFound,
}

/// Finds the repository for `cwd` inside `workspace` (or the lane's worktree).
pub fn find_repo(
    cwd: &str,
    workspace: &str,
    io: &dyn RepoIo,
    worktree: Option<&EngineWorktree>,
) -> FindRepo {
    let mut d = cwd.to_string();
    loop {
        let git_dir = w::join(&[&d, ".git"]);
        match io.kind(&git_dir) {
            Some(PathKind::Reparse) => {
                return FindRepo::Refuse(format!(
                    "{git_dir} is a link; LUCID runs git only on a real .git directory"
                ));
            }
            Some(PathKind::File) => return worktree_repo(&d, worktree, io),
            Some(PathKind::Dir) => {
                if io.kind(&w::join(&[&git_dir, "commondir"])).is_some() {
                    return FindRepo::Refuse(format!(
                        "{git_dir}\\commondir redirects git elsewhere; LUCID refuses it"
                    ));
                }
                return FindRepo::Found(FoundRepo {
                    top: d,
                    git_dir: git_dir.clone(),
                    common_dir: git_dir,
                });
            }
            None => {}
        }
        if w::relative(workspace, &d).is_empty() {
            break;
        }
        let up = w::dirname(&d);
        if up == d || !within(&up, workspace) {
            break;
        }
        d = up;
    }
    let Some(wt) = worktree else {
        return FindRepo::NotFound;
    };
    if same_dir(workspace, &wt.top) || !within(workspace, &wt.top) {
        return FindRepo::NotFound;
    }
    let gitfile = w::join(&[&wt.top, ".git"]);
    match io.kind(&gitfile) {
        Some(PathKind::File) => worktree_repo(&wt.top, Some(wt), io),
        Some(_) => FindRepo::Refuse(format!(
            "{gitfile} is not the gitfile of the worktree LUCID created for this agent"
        )),
        None => FindRepo::NotFound,
    }
}

/// `/^gitdir:[ \t]*(.+?)[ \t]*$/m.exec(text)?.[1]`: JS line terminators are \n, \r, U+2028 and U+2029, `.`
/// matches none of them, and a line of only blanks still captures its last blank (`.+?` needs one char).
fn gitdir_line(text: &str) -> Option<&str> {
    text.split(['\n', '\r', '\u{2028}', '\u{2029}'])
        .find_map(|line| {
            let rest = line.strip_prefix("gitdir:")?;
            let blank = |c: char| c == ' ' || c == '\t';
            let body = rest.trim_start_matches(blank);
            if !body.is_empty() {
                Some(body.trim_end_matches(blank))
            } else if !rest.is_empty() {
                Some(&rest[rest.len() - 1..])
            } else {
                None
            }
        })
}

/// The gitfile at `d\.git` as the engine's own lane worktree, or why it is refused.
fn worktree_repo(d: &str, wt: Option<&EngineWorktree>, io: &dyn RepoIo) -> FindRepo {
    let gitfile = w::join(&[d, ".git"]);
    let Some(wt) = wt else {
        return FindRepo::Refuse(format!(
            "{gitfile} is a gitfile (a linked worktree or a submodule); LUCID's git broker runs only plain repositories and a worktree LUCID created for this agent"
        ));
    };
    if !same_dir(d, &wt.top) {
        return FindRepo::Refuse(format!(
            "{gitfile} is a gitfile, and {d} is not the worktree LUCID created for this agent ({}); LUCID runs git only in that worktree and in plain repositories",
            wt.top
        ));
    }
    let text = io.read(&gitfile).unwrap_or_default();
    let Some(named) = gitdir_line(&text) else {
        return FindRepo::Refuse(format!("{gitfile} does not name a git directory"));
    };
    if !same_dir(&w::resolve(&[d, named]), &wt.git_dir) {
        return FindRepo::Refuse(format!(
            "{gitfile} points to {named}, not to {}, the git directory of the worktree LUCID created for this agent; LUCID never follows a gitfile anywhere else",
            wt.git_dir
        ));
    }
    for p in [
        wt.common_dir.clone(),
        w::join(&[&wt.common_dir, "worktrees"]),
        wt.git_dir.clone(),
    ] {
        match io.kind(&p) {
            Some(PathKind::Reparse) => {
                return FindRepo::Refuse(format!(
                    "{p} is a link; LUCID runs git on this worktree only through real directories"
                ));
            }
            Some(PathKind::Dir) => {}
            _ => {
                return FindRepo::Refuse(format!(
                    "{p} is missing, so the worktree LUCID created for this agent is no longer registered in its repository"
                ));
            }
        }
    }
    FindRepo::Found(FoundRepo {
        top: wt.top.clone(),
        git_dir: wt.git_dir.clone(),
        common_dir: wt.common_dir.clone(),
    })
}

/// A lane's folder and worktree.
#[derive(Debug, Clone, PartialEq)]
pub struct LaneGitScope {
    /// Lane folder.
    pub folder: String,
    /// Lane worktree, if any.
    pub worktree: Option<EngineWorktree>,
}

/// Who is calling the broker, and from where.
#[derive(Debug, Clone, Copy)]
pub struct BrokerCall<'a> {
    /// Lane id of the calling channel.
    pub lane_id: Option<&'a str>,
    /// Agent the call targets.
    pub target: &'a str,
    /// Working directory.
    pub cwd: &'a str,
}

/// Where a broker call may run git.
#[derive(Debug, Clone, PartialEq)]
pub struct BrokerScope {
    /// Workspace root.
    pub workspace: String,
    /// Engine worktree, if any.
    pub worktree: Option<EngineWorktree>,
}

/// Ok(scope) or Err(reason).
///
/// # Errors
/// The reason when the call has no scope to run in.
pub fn broker_scope(
    call: BrokerCall<'_>,
    lane_scope: &dyn Fn(&str) -> Option<LaneGitScope>,
    main_workspace: &str,
) -> Result<BrokerScope, String> {
    let Some(lane_id) = call.lane_id else {
        if !call.target.is_empty() && lane_scope(call.target).is_some() {
            return Err(format!(
                "agent \"{}\" runs git over its own channel to LUCID; this call came without it, and LUCID does not run it in the main workspace",
                call.target
            ));
        }
        return Ok(BrokerScope {
            workspace: main_workspace.into(),
            worktree: None,
        });
    };
    let Some(scope) = lane_scope(lane_id) else {
        return Err(format!(
            "agent \"{lane_id}\" is not running in this engine, so it has no folder to run git in"
        ));
    };
    if !within(
        &w::resolve(&[&scope.folder, call.cwd]),
        &w::resolve(&[&scope.folder]),
    ) {
        return Err(format!(
            "the working directory {} is outside this agent's folder {}",
            call.cwd, scope.folder
        ));
    }
    Ok(BrokerScope {
        workspace: scope.folder,
        worktree: scope.worktree,
    })
}

/// What a brokered git call returned.
#[derive(Debug, Clone, PartialEq)]
pub struct BrokerResult {
    /// Exit code.
    pub code: i32,
    /// Standard output.
    pub stdout: Vec<u8>,
    /// Standard error.
    pub stderr: String,
    /// Refusal reason, if refused.
    pub refused: Option<String>,
    /// Subcommand.
    pub sub: String,
}

/// The result of a refused call.
pub fn refused_git_call(args: &[&str], why: &str) -> BrokerResult {
    BrokerResult {
        code: 128,
        stdout: Vec::new(),
        stderr: format!("lucid-git: refused: {why}\n"),
        refused: Some(why.into()),
        sub: sub_name(args.first().copied().unwrap_or_default()),
    }
}
