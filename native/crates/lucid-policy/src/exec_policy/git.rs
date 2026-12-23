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
pub(super) fn runs_program(sub: &str, args: &[&str]) -> bool {
    if matches!(
        sub,
        "filter-branch" | "difftool" | "mergetool" | "verify-commit" | "verify-tag"
    ) || (sub == "bisect" && args.first() == Some(&"run"))
        || (sub == "submodule" && args.contains(&"foreach"))
    {
        return true;
    }
    // git checks a signature with the program the settings name.
    if sub == "tag"
        && args
            .iter()
            .any(|a| re!("^-[^-Fmun]*v").is_match(a) || is_long(a, "verify", 3))
    {
        return true;
    }
    let prints = !matches!(sub, "commit" | "notes" | "merge" | "grep");
    let sorts_by = |i: usize| i.checked_sub(1).is_some_and(|at| args[at] == "--sort");
    if args.contains(&"--show-signature")
        || (prints && args.iter().any(|a| is_long(a, "show-signature", 6)))
    {
        return true;
    }
    if prints
        && args.iter().enumerate().any(|(i, a)| {
            re!("%[+ -]?G|%\\(\\*?signature|(?s:^--sort=.*signature)").is_match(a)
                || (sorts_by(i) && a.contains("signature"))
        })
    {
        return true;
    }
    args.iter().any(|a| {
        // a remote that is a command
        re!("(?:^|=)(?:ext|fd)::").is_match(a)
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
            // the hooks of a template folder
            || (matches!(sub, "clone" | "init") && is_long(a, "template", 2))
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

/// The options before the subcommand that take the next word as their value, beside `-C`.
pub(super) fn takes_value(a: &str) -> bool {
    matches!(
        a,
        "-c" | "--git-dir"
            | "--work-tree"
            | "--namespace"
            | "--super-prefix"
            | "--config-env"
            | "--attr-source"
    )
}

/// `NAME` or `NAME=value` of a setting that neither names a program nor makes git start one.
pub(super) fn is_plain_setting(setting: &str) -> bool {
    let name = setting.split('=').next().unwrap_or_default();
    let name = name.to_ascii_lowercase();
    match name.split_once('.') {
        Some(("user", key)) => matches!(key, "name" | "email"),
        Some(("commit" | "tag", key)) => key == "gpgsign",
        Some(("color" | "advice", _)) => true,
        Some(("core", key)) => matches!(
            key,
            "quotepath" | "autocrlf" | "abbrev" | "eol" | "ignorecase" | "filemode" | "longpaths"
        ),
        Some(("pull", key)) => matches!(key, "rebase" | "ff"),
        Some(("push", key)) => matches!(key, "default" | "autosetupremote"),
        Some(("log", key)) => key != "showsignature",
        _ => matches!(
            name.as_str(),
            "fetch.prune"
                | "rerere.enabled"
                | "merge.conflictstyle"
                | "init.defaultbranch"
                | "protocol.version"
                | "safe.directory"
        ),
    }
}

/// Does this setting name a program, a file with more settings, or a folder of hooks?
fn names_a_program(setting: &str) -> bool {
    re!(
        "(?s)^(?:(?:alias|browser|credential|difftool|filter|guitool|hook|include|includeif|instaweb|man|mergetool|pager|sendemail|trailer|uploadpack|url)(?:\\.|$)|core\\.(?:alternaterefscommand|askpass|editor|fsmonitor|gitproxy|hookspath|pager|sshcommand|worktree)$|diff\\.(?:external|.*\\.(?:command|textconv)|.*\\.process)$|merge\\..*\\.driver$|gpg\\.|log\\.showsignature$|(?:remote\\..*|receive)\\.(?:uploadpack|receivepack|vcs|procreceiverefs)$|protocol\\..*allow$|sequence\\.editor$|web\\.browser$|interactive\\.difffilter$|init\\.templatedir$|submodule\\..*\\.update$|tar\\..*\\.(?:command|remote)$)"
    )
    .is_match(&setting.to_ascii_lowercase())
}

/// Does this `git config` call only read, or write a setting that is plain? Hooks are scripts, not a setting that
/// starts a program by itself.
pub(super) fn writes_plain_setting(args: &[&str]) -> bool {
    let value_of = re!("^(?:-f|--(?:file|blob|type|comment|default|value|url))$");
    let setting = args.iter().enumerate().find(|(i, a)| {
        let before = i.checked_sub(1).map_or("", |at| args[at]);
        !a.starts_with('-') && **a != "set" && !value_of.is_match(before)
    });
    let setting = setting.map_or("", |(_, a)| *a);
    reads_config(args)
        || is_plain_setting(setting)
        || setting.eq_ignore_ascii_case("core.hookspath")
}

/// Why this `git config` call can make a later git command start a program.
fn sets_a_program(args: &[&str]) -> bool {
    !reads_config(args)
        && args
            .iter()
            .any(|a| names_a_program(a) || *a == "--rename-section" || *a == "rename-section")
}

/// Is this one of git's own subcommands? Any other one is an alias, or a program named after it.
pub(super) fn is_own_subcommand(sub: &str) -> bool {
    const OWN: &str = " add am annotate apply archive bisect blame branch bugreport bundle cat-file check-attr check-ignore check-mailmap check-ref-format checkout checkout-index cherry cherry-pick clean clone column commit commit-graph commit-tree config count-objects describe diagnose diff diff-files diff-index diff-tree difftool fast-export fast-import fetch fetch-pack filter-branch for-each-ref for-each-repo format-patch fsck gc get-tar-commit-id grep hash-object help hook imap-send index-pack init init-db interpret-trailers log ls-files ls-remote ls-tree mailinfo mailsplit maintenance merge merge-base merge-file merge-index merge-tree mergetool mktag mktree multi-pack-index mv name-rev notes p4 pack-objects pack-refs patch-id prune prune-packed pull push range-diff read-tree rebase reflog remote repack replace request-pull rerere reset restore rev-list rev-parse revert rm send-email send-pack shortlog show show-branch show-index show-ref sparse-checkout stash status stripspace submodule svn switch symbolic-ref tag unpack-file unpack-objects update-index update-ref update-server-info var verify-commit verify-pack verify-tag version whatchanged worktree write-tree ";
    !sub.contains(' ') && OWN.contains(&format!(" {sub} "))
}

/// Does this call throw away changes in the whole folder, or delete a branch on the remote by an empty source?
fn discards(sub: &str, args: &[&str]) -> bool {
    let every = |a: &&str| matches!(*a, "." | "./" | ":" | ":/" | ":/*" | "*" | ":(top)");
    let any = |found: &dyn Fn(&str) -> bool| args.iter().any(|a| found(a));
    let forced = any(&|a| re!("^-[qdtlm]*f").is_match(a) || is_long(a, "force", 2));
    match sub {
        "checkout" => forced || args.iter().any(every),
        "switch" => forced || any(&|a| is_long(a, "discard-changes", 2)),
        "restore" => {
            let staged = any(&|a| re!("^-[qpmW]*S").is_match(a) || is_long(a, "staged", 2));
            let folder = any(&|a| re!("^-[qpmS]*W").is_match(a) || is_long(a, "worktree", 1));
            args.iter().any(every) && (folder || !staged)
        }
        "push" => any(&|a| a.len() > 1 && a.starts_with(':')),
        _ => false,
    }
}

/// The rating of a call.
pub(super) struct Rating {
    pub(super) tier: RiskTier,
    pub(super) why: String,
    /// It can start a program that the call or a setting names.
    pub(super) starts: bool,
}

/// Rates `git` with these arguments. `address`: the call reads its input from an address.
pub(super) fn rate(args: &[&str], address: bool, windows: bool) -> Rating {
    let (tier, why, starts) = rated(args, address, windows);
    Rating { tier, why, starts }
}

fn rated(args: &[&str], address: bool, windows: bool) -> (RiskTier, String, bool) {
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
            if takes_value(a) {
                i += 1;
            }
        }
    }
    let at = i.min(args.len());
    let sub = args.get(at).copied().unwrap_or_default();
    let rest = args.get(at + 1..).unwrap_or_default();
    if !other.is_empty() && !sub.is_empty() {
        let why = format!("git {other} changes what git runs or where");
        return (RiskTier::T3, why, true);
    }
    // git knows its subcommands in lower case only.
    if sub.bytes().any(|b| b.is_ascii_uppercase()) {
        let why = "a git subcommand in capitals, which is an alias".to_owned();
        return (RiskTier::T3, why, true);
    }
    if sub == "config" && sets_a_program(rest) {
        let why = "git config with a setting that can name a program".to_owned();
        return (RiskTier::T3, why, true);
    }
    if runs_program(sub, rest) {
        let why = format!("git {sub} with an option that can start a program");
        return (RiskTier::T3, why, true);
    }
    let opens = |a: &&str| opens_address(a, windows);
    if address || args[..at].iter().any(opens) || files(sub, rest).iter().any(opens) {
        let why = format!("git {sub} opens an address on another machine");
        return (RiskTier::T2, why, false);
    }
    if discards(sub, rest) {
        let why = format!("git {sub} throws away changes or a remote branch");
        return (RiskTier::T3, why, false);
    }
    if GIT_READONLY.contains(&sub) {
        if rest.iter().any(|a| is_long(a, "output", 2)) {
            return (RiskTier::T1, format!("git {sub} writes a file"), false);
        }
        if reads_in_this_form(sub, rest) {
            // The settings of the other folder's repository can name programs that git starts.
            return if folder {
                (RiskTier::T1, format!("git {sub} in another folder"), false)
            } else {
                (RiskTier::T0, format!("read-only git {sub}"), false)
            };
        }
    }
    let tier = if matches!(
        sub,
        "push"
            | "pull"
            | "clone"
            | "remote"
            | "submodule"
            | "fetch"
            | "send-email"
            | "imap-send"
            | "svn"
            | "p4"
    ) {
        RiskTier::T2
    } else {
        RiskTier::T1
    };
    let shown = if sub.is_empty() { "(subcommand)" } else { sub };
    (tier, format!("git {shown} may mutate the repo"), false)
}
