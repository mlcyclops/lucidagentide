// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The rating of a git call (ADR-0841): the subcommands that only read, and the forms of those that can also change
//! something in which they list or get.

#![expect(
    clippy::fn_params_excessive_bools,
    reason = "facts about the input (piped, windows), as in the TS"
)]

use super::classify::pattern_words;
use super::fatal::Why;
use super::{is_long, opens_address};
use crate::managed_config::RiskTier;

/// `git reset --hard`, `git clean -f` and `git push --force`, in this order.
pub(super) const GIT_FATAL: [Why; 3] = [
    "git reset --hard (discards work)",
    "git clean -f (deletes untracked files)",
    "git push --force (rewrites remote history)",
];

/// Read-only subcommands. Those in [`reads_in_this_form`] are read-only only in the forms that list or get.
const GIT_READONLY: &[&str] = &[
    "status",
    "diff",
    "log",
    "show",
    "branch",
    "rev-parse",
    "ls-files",
    "describe",
    "blame",
    "cat-file",
    "remote",
    "config",
    "shortlog",
    "reflog",
    "tag",
    "stash",
    "fetch",
];

/// A remote given by address or by path, where a plain remote name could stand.
fn is_address(a: &str) -> bool {
    a.contains([':', '/', '\\']) || a.starts_with(['.', '~'])
}

/// `git branch` and `git tag` list when they are given nothing, or an option that means "list"; a plain word is a new
/// name otherwise.
fn lists(args: &[&str], plain: &regex::Regex, listing: &regex::Regex) -> bool {
    let takes_next = |a: &str| {
        matches!(
            a,
            "--sort"
                | "--format"
                | "--contains"
                | "--no-contains"
                | "--merged"
                | "--no-merged"
                | "--points-at"
        )
    };
    let (mut lists, mut names) = (false, false);
    let mut i = 0;
    while let Some(&a) = args.get(i) {
        if listing.is_match(a) {
            lists = true;
        } else if !a.starts_with('-') {
            names = true;
        } else if !plain.is_match(a) {
            return false;
        }
        i += 1;
        if takes_next(a) {
            if args.get(i).is_some_and(|v| v.starts_with('-')) {
                return false; // read as the value here, but let a person look at it
            }
            i += 1;
        }
    }
    lists || !names
}

/// The read-only forms of the subcommands that can also change something; true for every other one.
fn reads_in_this_form(sub: &str, args: &[&str]) -> bool {
    match sub {
        "remote" => reads_remote(args),
        "branch" => lists(
            args,
            re!(
                "(?s)^(?:-[arvi]+|--(?:all|remotes|verbose|show-current|ignore-case|omit-empty|(?:no-)?color|(?:no-)?column|no-abbrev|(?:sort|format|color|column|abbrev)(?:=.*)?))$"
            ),
            re!("(?s)^(?:-l|--list|--(?:no-)?(?:contains|merged)(?:=.*)?|--points-at(?:=.*)?)$"),
        ),
        "tag" => lists(
            args,
            re!(
                "(?s)^(?:-i|--(?:ignore-case|omit-empty|(?:no-)?color|(?:no-)?column|(?:sort|format|color|column)(?:=.*)?))$"
            ),
            re!(
                "(?s)^(?:-l|--list|-n[0-9]*|--(?:no-)?(?:contains|merged)(?:=.*)?|--points-at(?:=.*)?)$"
            ),
        ),
        "stash" => matches!(args.first(), Some(&("list" | "show"))),
        "reflog" => {
            let changes = |a: &&str| matches!(*a, "expire" | "delete" | "drop" | "write");
            let first = args.first().copied().unwrap_or_default();
            !args.iter().any(changes)
                && (first.is_empty()
                    || first.starts_with('-')
                    || first.starts_with("HEAD")
                    || matches!(first, "show" | "list" | "exists"))
        }
        "config" => reads_config(args),
        "fetch" => fetches_plainly(args),
        _ => true,
    }
}

fn reads_remote(args: &[&str]) -> bool {
    let args = match args {
        ["-v" | "--verbose", rest @ ..] => rest,
        args => args,
    };
    let Some((form, rest)) = args.split_first() else {
        return true;
    };
    matches!(*form, "show" | "get-url")
        && rest.iter().all(|a| {
            if a.starts_with('-') {
                matches!(*a, "-n" | "--push" | "--all")
            } else {
                !is_address(a)
            }
        })
}

fn reads_config(args: &[&str]) -> bool {
    let mut names: Vec<&str> = Vec::new();
    let mut reads = false;
    let mut i = 0;
    while let Some(&a) = args.get(i) {
        i += 1;
        // After a setting's name every word is a value to write, one that starts with "-" too.
        let after_name = names.first().is_some_and(|n| !matches!(*n, "list" | "get"));
        if !a.starts_with('-') || after_name {
            names.push(a);
        } else if matches!(
            a,
            "-l" | "--list"
                | "--get"
                | "--get-all"
                | "--get-regexp"
                | "--get-urlmatch"
                | "--get-color"
                | "--get-colorbool"
        ) {
            reads = true;
        } else if matches!(
            a,
            "-f" | "--file" | "--blob" | "--type" | "--default" | "--value" | "--url"
        ) {
            i += 1;
        } else if !re!(
            "(?s)^(?:-z|--(?:global|system|local|worktree|show-origin|show-scope|show-names|name-only|null|bool|int|bool-or-int|path|(?:no-)?includes|all|regexp|fixed-value|(?:file|blob|type|default|value|url)=.*))$"
        )
        .is_match(a)
        {
            return false;
        }
    }
    reads
        || match names.as_slice() {
            [one] => *one == "list" || one.contains('.'),
            ["get", _, ..] => true,
            _ => false,
        }
}

/// `git fetch` from a named remote with plain branch names. `--prune` only drops remote-tracking refs whose branch is
/// gone. Not here: the options that delete tags, move other refs, cut the history or write a setting.
fn fetches_plainly(args: &[&str]) -> bool {
    let mut names: Vec<&str> = Vec::new();
    let mut i = 0;
    while let Some(&a) = args.get(i) {
        i += 1;
        if !a.starts_with('-') {
            names.push(a);
        } else if matches!(
            a,
            "-j" | "-o" | "--jobs" | "--negotiation-tip" | "--server-option"
        ) {
            i += 1;
        } else if !re!(
            "(?s)^(?:-[atknpqv46]+|--(?:all|append|atomic|dry-run|porcelain|keep|multiple|(?:no-)?prune|no-tags|tags|(?:no-)?recurse-submodules(?:=[a-z-]+)?|quiet|verbose|(?:no-)?progress|ipv4|ipv6|(?:no-)?auto-gc|(?:no-)?auto-maintenance|(?:no-)?write-fetch-head|(?:no-)?show-forced-updates|(?:jobs|negotiation-tip)=.*))$"
        )
        .is_match(a)
        {
            return false;
        }
    }
    // After the remote come branch names; `a:b` and `+a` move a branch here. `tag a` stands for a refspec with ":",
    // and a pattern can name refs to delete.
    let remotes = if args.contains(&"--multiple") {
        names.len()
    } else {
        names.len().min(1)
    };
    !names[..remotes].iter().any(|n| is_address(n))
        && !names
            .iter()
            .any(|n| *n == "tag" || n.contains([':', '+', '*', '?', '[']))
}

/// Does this call name a program to run, in any spelling git accepts?
fn runs_program(sub: &str, args: &[&str]) -> bool {
    if matches!(sub, "filter-branch" | "difftool" | "mergetool")
        || (sub == "bisect" && args.first() == Some(&"run"))
        || (sub == "submodule" && args.contains(&"foreach"))
    {
        return true;
    }
    args.iter().any(|a| {
        // a remote that is a command
        re!("(?:^|=)(?:ext|fd)::").is_match(a)
            // git checks a signature with the program the settings name
            || *a == "--show-signature"
            || (GIT_READONLY.contains(&sub) && re!("%[+ -]?G|%\\(signature").is_match(a))
            || (*a == "-x" && sub == "rebase")
            || [
                "--exec",
                "--ext-diff",
                "--textconv",
                "--upload-pack",
                "--receive-pack",
                "--open-files-in-pager",
            ]
            .iter()
            .any(|o| a.starts_with(o))
            || re!("^-[abpuwzRs]*O").is_match(a)
            || is_long(a, "ext-diff", 3)
            || (*a != "--text" && is_long(a, "textconv", 4))
            || is_long(a, "exec", 3)
            || is_long(a, "upload-pack", 3)
            || is_long(a, "receive-pack", 3)
            || is_long(a, "open-files-in-pager", 2)
            || (sub == "cat-file" && is_long(a, "filters", 4))
            || (sub == "clone"
                && (a.starts_with("-c") || a.starts_with("-u") || is_long(a, "config", 4)))
    })
}

/// The words of a call that may be files: not a message, not the text of a search, not the value of a setting.
fn files<'a>(sub: &str, args: &[&'a str]) -> Vec<&'a str> {
    if sub == "config" {
        return args
            .iter()
            .enumerate()
            .filter(|(i, a)| {
                a.starts_with('-') || (*i > 0 && matches!(args[i - 1], "-f" | "--file"))
            })
            .map(|(_, a)| *a)
            .collect();
    }
    if sub == "grep" {
        let pattern = pattern_words("grep", args);
        return args
            .iter()
            .enumerate()
            .filter(|(i, _)| !pattern.contains(i))
            .map(|(_, a)| *a)
            .collect();
    }
    let text = match sub {
        "commit" | "tag" | "stash" | "notes" | "merge" => Some(re!(
            "(?s)^(?:-[A-Za-z]*[Mm]|--(?i-u:message|author|trailer)(?:=|$))(.*)$"
        )),
        "log" | "diff" | "show" | "reflog" | "shortlog" => Some(re!(
            "(?s)^(?:-[SG]|--(?:grep|author|committer|format|pretty)(?:=|$))(.*)$"
        )),
        _ => None,
    };
    let mut files = Vec::new();
    let mut i = 0;
    while let Some(&a) = args.get(i) {
        i += 1;
        if a == "--" {
            files.extend(&args[i..]);
            break;
        }
        match text.and_then(|t| t.captures(a)) {
            None => files.push(a),
            // its text is the next word
            Some(c)
                if c[1].is_empty()
                    && !a.ends_with('=')
                    && !matches!(a, "--format" | "--pretty") =>
            {
                i += 1;
            }
            Some(_) => {}
        }
    }
    files
}

/// Rates `git` with these arguments. `address`: the call reads its input from an address.
pub(super) fn rate(args: &[&str], address: bool, windows: bool) -> (RiskTier, String) {
    let mut i = 0;
    let mut other = "";
    let mut folder = false;
    while let Some(&a) = args.get(i).filter(|a| a.starts_with('-')) {
        i += 1;
        if a == "-C" {
            folder = true;
            i += 1;
        } else if !matches!(a, "--no-pager" | "-P" | "--no-optional-locks") {
            if other.is_empty() {
                other = a;
            }
            if matches!(
                a,
                "-c" | "--git-dir"
                    | "--work-tree"
                    | "--namespace"
                    | "--super-prefix"
                    | "--config-env"
                    | "--attr-source"
            ) {
                i += 1;
            }
        }
    }
    let at = i.min(args.len());
    let sub = args.get(at).map_or_else(String::new, |s| s.to_lowercase());
    let sub = sub.as_str();
    let rest = args.get(at + 1..).unwrap_or_default();
    if !other.is_empty() && !sub.is_empty() {
        let why = format!("git {other} changes what git runs or where");
        return (RiskTier::T3, why);
    }
    if runs_program(sub, rest) {
        let why = format!("git {sub} with an option that can start a program");
        return (RiskTier::T3, why);
    }
    let opens = |a: &&str| opens_address(a, windows);
    if address || args[..at].iter().any(opens) || files(sub, rest).iter().any(opens) {
        let why = format!("git {sub} opens an address on another machine");
        return (RiskTier::T2, why);
    }
    if GIT_READONLY.contains(&sub) {
        if rest.iter().any(|a| is_long(a, "output", 2)) {
            return (RiskTier::T1, format!("git {sub} writes a file"));
        }
        if reads_in_this_form(sub, rest) {
            // The settings of the other folder's repository can name programs that git starts.
            return if folder {
                (RiskTier::T1, format!("git {sub} in another folder"))
            } else {
                (RiskTier::T0, format!("read-only git {sub}"))
            };
        }
    }
    let tier = if matches!(
        sub,
        "push" | "pull" | "clone" | "remote" | "submodule" | "fetch"
    ) {
        RiskTier::T2
    } else {
        RiskTier::T1
    };
    let shown = if sub.is_empty() { "(subcommand)" } else { sub };
    (tier, format!("git {shown} may mutate the repo"))
}
