// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The classifier (ADR-0841): a command is rated by the words a shell would pass. A command that is unknown, holds
//! more than one command, or has a word this policy cannot read is T3.

#![expect(
    clippy::fn_params_excessive_bools,
    reason = "facts about the input (piped, windows), as in the TS"
)]

use std::collections::HashSet;

use super::fatal::{Reading, SIZE, argv0, token_spans, write_targets};
use super::programs::{every_program, option_command, program_name};
use super::{ExecClass, ExecRisk, Shell, git, is_long, is_reach_out, opens_address};
use crate::command_words::{Line, Program, Resolved, Word, base_name, read_line, resolve_program};
use crate::jsutil::js_trim;
use crate::managed_config::RiskTier;

/// The longest command that is read, in bytes.
const MAX_COMMAND: usize = 64 * 1024;

/// Read-only programs, safe without a flag that writes or runs. An unknown program is risky.
const SAFE_PROGRAMS: &[&str] = &[
    "ls", "cat", "head", "tail", "grep", "egrep", "fgrep", "rg", "ag", "pwd", "echo", "printf",
    "wc", "which", "type", "file", "stat", "true", "false", "dirname", "basename", "realpath",
    "readlink", "date", "whoami", "id", "uname", "hostname", "df", "du", "tree", "env", "find",
    "sort",
];

const DESTRUCTIVE: &[&str] = &[
    "rm",
    "rmdir",
    "chmod",
    "chown",
    "chgrp",
    "kill",
    "killall",
    "pkill",
    "shred",
    "truncate",
    "ssh",
    "del",
    "erase",
    "rd",
    "remove-item",
    "ri",
];

const LOCAL_MUTATE: &[&str] = &["mkdir", "touch", "ln", "cp", "mv", "tee", "patch"];

/// `officecli` subcommands (ADR-0306): tier and why. Any other one is an unknown program (T3).
const OFFICECLI_SUBS: &[(&str, RiskTier, &str)] = &[
    (
        "view",
        RiskTier::T0,
        "read-only inspection (html/outline/text)",
    ),
    ("get", RiskTier::T0, "read-only element query"),
    (
        "create",
        RiskTier::T1,
        "creates a document file in the workspace",
    ),
    (
        "add",
        RiskTier::T1,
        "writes elements into a workspace document",
    ),
    (
        "set",
        RiskTier::T1,
        "edits elements in a workspace document",
    ),
    (
        "remove",
        RiskTier::T1,
        "deletes elements from a workspace document",
    ),
    (
        "close",
        RiskTier::T1,
        "finalizes and closes a workspace document",
    ),
    (
        "install",
        RiskTier::T2,
        "copies a binary onto PATH and writes agent config dirs outside the workspace",
    ),
    (
        "watch",
        RiskTier::T2,
        "binds a localhost live-preview server",
    ),
];

/// Whether `prog` is a known destructive program (a remote lane refuses these outright, ADR-0531).
pub fn is_destructive_program(prog: &str) -> bool {
    DESTRUCTIVE.contains(&prog)
}

/// The programs that read, or change local files, when they are used in their plain form.
pub fn is_rated_program(prog: &str) -> bool {
    SAFE_PROGRAMS.contains(&prog)
        || LOCAL_MUTATE.contains(&prog)
        || matches!(prog, "git" | "sed" | "awk")
}

// ---- read-only programs with options ------------------------------------------------------------

/// `date` prints the time only in these forms; every other word can set the clock.
fn date_tier(args: &[&str]) -> Option<RiskTier> {
    let keeps_clock = args.iter().any(|a| re!("^-[uRn]*j").is_match(a)); // BSD: -j never sets
    let mut i = 0;
    while let Some(&a) = args.get(i) {
        i += 1;
        if a.starts_with('+') || re!("^(?:-[uRjn]+$|-u?I)").is_match(a) {
            continue;
        }
        if re!("^--(?:(?:utc|universal|rfc-email|rfc-2822|debug|help|version)$|(?:iso-8601|rfc-3339|date|reference)(?:=|$))")
            .is_match(a)
        {
            if matches!(a, "--date" | "--reference" | "--rfc-3339") {
                i += 1;
            }
            continue;
        }
        if let Some(c) = re!("(?s)^-[uRjn]*[drv](.*)$").captures(a) {
            if c[1].is_empty() {
                i += 1;
            }
            continue;
        }
        if keeps_clock && (a == "-f" || !a.starts_with('-')) {
            continue;
        }
        return Some(RiskTier::T3);
    }
    None
}

/// The tier an option gives a read-only program: T3 when it starts a program or changes the machine, T1 when it
/// writes a file, `None` when the call only reads. Options are looked for in every word: one may follow the operands.
fn option_tier(prog: &str, args: &[&str], windows: bool) -> Option<RiskTier> {
    let any = |found: &dyn Fn(&str) -> bool| args.iter().any(|a| found(a));
    let tier = |found: bool, tier| found.then_some(tier);
    match prog {
        "find" => tier(
            any(&|a| re!("^-(?:delete|exec|execdir|ok|okdir|fprint0?|fprintf|fls)$").is_match(a)),
            RiskTier::T3,
        ),
        "sort" => tier(any(&|a| is_long(a, "compress-program", 2)), RiskTier::T3).or_else(|| {
            let writes = |a: &str| {
                re!("^-[bdfgiMhnRrVcCmszu]*o").is_match(a)
                    || is_long(a, "output", 1)
                    || (windows && (a.starts_with("/o") || a.starts_with("/O")))
            };
            tier(any(&writes), RiskTier::T1)
        }),
        "rg" => tier(
            // -z reads a compressed file through the program for its format.
            any(&|a| {
                re!("^(?:--(?:pre|hostname-bin)(?:=|$)|--search-zip$|-[^ABCEMTdefgjmrt-]*z)")
                    .is_match(a)
            }),
            RiskTier::T3,
        ),
        "ag" => tier(any(&|a| is_long(a, "pager", 3)), RiskTier::T3),
        // -R runs tree again in each folder and writes a page there.
        "tree" => tier(
            any(&|a| re!("^-[^-]*[oR]").is_match(a) || is_long(a, "output", 1)),
            RiskTier::T1,
        ),
        // -z reads a compressed file through the program for its format.
        "file" => tier(
            any(&|a| re!("^-[^-FefmP]*[zZ]").is_match(a) || is_long(a, "uncompress-noreport", 1)),
            RiskTier::T3,
        )
        .or_else(|| {
            let writes =
                |a: &str| re!("^-[bcdEhiklLNnprsSvzZ0]*C").is_match(a) || is_long(a, "compile", 2);
            tier(any(&writes), RiskTier::T1)
        }),
        "date" => date_tier(args),
        "hostname" => {
            let reads = re!(
                "^(?:-[fsiIdAayVh]+|--(?:fqdn|long|short|ip-address|all-ip-addresses|domain|all-fqdns|alias|help|version))$"
            );
            tier(any(&|a| !reads.is_match(a)), RiskTier::T3)
        }
        // bash's own printf stores its result with -v, and the name it stores to can hold a command.
        "printf" => tier(
            args.first().is_some_and(|a| a.starts_with("-v")),
            RiskTier::T3,
        ),
        _ => None,
    }
}

/// Whether `rg` or `file` is told to unpack what it reads, or names a program.
pub(super) fn has_unpacking_option(prog: &str, args: &[&str]) -> bool {
    option_tier(prog, args, false) == Some(RiskTier::T3)
}

/// Whether [`option_tier`] has a rule for this program.
fn has_option_rule(prog: &str) -> bool {
    matches!(
        prog,
        "find" | "sort" | "rg" | "ag" | "tree" | "file" | "date" | "hostname" | "printf"
    )
}

/// Programs whose words are text, not files to open.
fn takes_text(prog: &str) -> bool {
    matches!(
        prog,
        "echo" | "printf" | "basename" | "dirname" | "true" | "false"
    )
}

/// The reading programs that omp's own shell has built in. They open omp's internal addresses.
fn is_omp_reader(prog: &str) -> bool {
    matches!(
        prog,
        "cat"
            | "head"
            | "tail"
            | "ls"
            | "grep"
            | "rg"
            | "wc"
            | "stat"
            | "file"
            | "find"
            | "du"
            | "sort"
            | "readlink"
            | "realpath"
    )
}

/// An internal address of omp that stays on this machine, as a word or as the value of a long option.
fn is_omp_local(a: &str) -> bool {
    re!(
        "^(?:--[A-Za-z0-9_-]+=)?(?:skill|rule|local|memory|artifact|agent|history)://(?:[^/\\\\]|$)"
    )
    .is_match(a)
}

/// Which words of a search are the pattern, so text that looks like an address is not one. The first plain word is
/// it only when every option is known and none of them gives the pattern.
pub(super) fn pattern_words(prog: &str, args: &[&str]) -> HashSet<usize> {
    let mut at = HashSet::new();
    // The short options with a value, those that give the pattern or are not known to leave it open, and the long ones
    // with a value.
    let (value, gives, value_long) = match prog {
        "grep" | "egrep" | "fgrep" => (
            "ABCmdDef",
            "ef",
            re!(
                "^(?:after-context|before-context|context|max-count|directories|devices|binary-files|label|include|exclude|exclude-dir|exclude-from)$"
            ),
        ),
        "rg" => (
            "ABCEMTdefgjmrt",
            "ef",
            re!(
                "^(?:after-context|before-context|context|max-count|max-depth|max-columns|max-filesize|glob|iglob|type|type-not|threads|encoding|replace|sort|sortr|ignore-file|engine)$"
            ),
        ),
        // ag reads the number after -A, -B and -C only when there is one.
        "ag" => (
            "GgmpW",
            "gABC",
            re!("^(?:depth|ignore|ignore-dir|max-count|path-to-ignore|workers)$"),
        ),
        _ => return at,
    };
    let flag = re!(
        "^(?:ignore-case|no-ignore-case|smart-case|case-sensitive|line-number|no-line-number|files-with-matches|files-without-match|count|count-matches|only-matching|invert-match|word-regexp|line-regexp|fixed-strings|extended-regexp|basic-regexp|perl-regexp|recursive|dereference-recursive|quiet|silent|no-messages|no-filename|with-filename|heading|no-heading|column|hidden|no-ignore|no-ignore-vcs|follow|multiline|multiline-dotall|pcre2|text|null|json|stats|trim|vimgrep|color|colour|no-config|literal|nocolor)$"
    );
    let mut first = None;
    let mut has_pattern = false;
    let mut i = 0;
    while let Some(&a) = args.get(i) {
        let here = i;
        i += 1;
        if a == "--" {
            first = first.or(Some(i));
            break;
        }
        if !a.starts_with('-') || a == "-" {
            first = first.or(Some(here));
            continue;
        }
        if let Some(long) = a.strip_prefix("--") {
            let (name, attached) = match long.split_once('=') {
                Some((name, _)) => (name, true),
                None => (long, false),
            };
            let pattern = name == "regexp";
            let takes = pattern || name == "file" || value_long.is_match(name);
            if pattern {
                at.insert(if attached { here } else { i });
            }
            has_pattern |= pattern || name == "file" || !(takes || flag.is_match(name));
            if takes && !attached {
                i += 1;
            }
            continue;
        }
        for (j, c) in a.char_indices().skip(1) {
            has_pattern |= gives.contains(c);
            if !value.contains(c) {
                continue;
            }
            let attached = j + c.len_utf8() < a.len();
            if c == 'e' {
                at.insert(if attached { here } else { i });
            }
            if !attached {
                i += 1;
            }
            break;
        }
    }
    if !has_pattern {
        at.extend(first);
    }
    at
}

// ---- sed ----------------------------------------------------------------------------------------

/// The addresses in front of a sed command. sed programs differ on a "/" inside `[...]`, so an address that has one
/// is not read.
fn sed_addresses(script: &str) -> usize {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        let ws = format!("[{}]", crate::jsutil::WS_CLASS);
        let one = r"(?:[0-9]+(?:~[0-9]+)?|\$|/(?:[^/\\\n\[]|\\[^\n]|\[[^/\]\n]+\])*/[IM]*)";
        regex::Regex::new(&format!(
            "^{ws}*(?:{one}(?:{ws}*,{ws}*(?:{one}|[+~][0-9]+))?)?{ws}*!?{ws}*"
        ))
        .expect("constant pattern")
    });
    RE.find(script).map_or(0, |m| m.end())
}

/// One plain `s` command with no flag that runs or writes, or p, d or q; either may have an address.
pub(super) fn is_plain_sed(text: &str) -> bool {
    if text.contains('\n') {
        return false;
    }
    let script = &text[sed_addresses(text)..];
    if re!("^[pdq][{s}]*$").is_match(script) {
        return true;
    }
    let mut chars = script.chars();
    if chars.next() != Some('s') {
        return false;
    }
    let Some(delimiter) = chars.next() else {
        return false;
    };
    // A delimiter outside the 16-bit characters is not one, as in the TS.
    if delimiter.len_utf16() > 1
        || delimiter == '\\'
        || delimiter == '_'
        || delimiter.is_ascii_alphanumeric()
        || crate::jsutil::is_js_ws(delimiter)
    {
        return false;
    }
    let mut seen = 0;
    while seen < 2 {
        match chars.next() {
            None => return false,
            Some('\\') => {
                chars.next();
            }
            Some(c) => seen += u32::from(c == delimiter),
        }
    }
    chars.all(|c| c.is_ascii_digit() || "gpiIM".contains(c))
}

/// The scripts of a sed call; `None` when an option is not known.
pub(super) fn sed_scripts<'a>(args: &[&'a str]) -> Option<Vec<&'a str>> {
    read_sed(args).map(|(scripts, _)| scripts)
}

/// T1 when every script of a sed call is plain, else T3, and the words that are not a script.
fn sed_tier<'a>(args: &[&'a str]) -> (RiskTier, Vec<&'a str>) {
    match read_sed(args) {
        Some((scripts, files))
            if !scripts.is_empty() && scripts.iter().all(|s| is_plain_sed(s)) =>
        {
            (RiskTier::T1, files)
        }
        Some((_, files)) => (RiskTier::T3, files),
        None => (RiskTier::T3, Vec::new()),
    }
}

/// The scripts of a sed call and its other words; `None` when an option is not known.
fn read_sed<'a>(args: &[&'a str]) -> Option<(Vec<&'a str>, Vec<&'a str>)> {
    let mut scripts: Vec<&str> = Vec::new();
    let mut operands: Vec<&str> = Vec::new();
    let mut copies: Vec<&str> = Vec::new(); // where -i keeps the old text
    let mut bare_in_place = false;
    let mut i = 0;
    while let Some(&a) = args.get(i) {
        i += 1;
        if !a.starts_with('-') || a == "-" {
            operands.push(a);
            continue;
        }
        if let Some(suffix) = a.strip_prefix("--in-place=") {
            copies.push(suffix);
            continue;
        }
        if re!("^--(?:quiet|silent|regexp-extended|separate|unbuffered|null-data|posix|debug|sandbox|follow-symlinks|in-place|line-length=[0-9]+)$")
            .is_match(a)
        {
            continue;
        }
        let mut next = || {
            i += 1;
            args.get(i - 1).copied().unwrap_or_default()
        };
        if let Some(c) = re!("(?s)^--expression(?:=(.*))?$").captures(a) {
            scripts.push(match c.get(1) {
                Some(m) => m.as_str(),
                None => next(),
            });
            continue;
        }
        let c = re!("(?s)^-[nErsuz]*(?:(i)(.*)|e(.*))?$").captures(a)?;
        let group = |n| c.get(n).map(|m| m.as_str());
        if let Some(suffix) = group(2) {
            bare_in_place |= suffix.is_empty();
            copies.push(suffix);
        } else if let Some(script) = group(3) {
            scripts.push(if script.is_empty() { next() } else { script });
        }
    }
    let mut files = operands.as_slice();
    if scripts.is_empty() && !files.is_empty() {
        // `sed -i '' SCRIPT`: BSD reads the empty word as the suffix, so the script is the next one.
        if bare_in_place && files[0].is_empty() && files.len() > 1 {
            files = &files[1..];
        }
        scripts.push(files[0]);
        files = &files[1..];
    }
    let files = [files, &copies].concat();
    Some((scripts, files))
}

// ---- one command --------------------------------------------------------------------------------

fn is_package_manager(prog: &str) -> bool {
    matches!(
        prog,
        "npm"
            | "pnpm"
            | "yarn"
            | "pip"
            | "pip3"
            | "pipx"
            | "apt"
            | "apt-get"
            | "yum"
            | "dnf"
            | "brew"
            | "gem"
            | "cargo"
            | "go"
            | "bundle"
            | "composer"
    )
}

/// Does the subcommand of a package manager fetch or remove packages?
fn changes_packages(args: &[&str]) -> bool {
    let sub = args.iter().find(|a| !a.starts_with('-'));
    sub.is_some_and(|sub| {
        matches!(
            *sub,
            "install" | "add" | "upgrade" | "update" | "i" | "get" | "remove" | "uninstall"
        )
    })
}

/// The programs whose words are files or text, never another program.
pub(super) fn is_reader(prog: &str) -> bool {
    SAFE_PROGRAMS.contains(&prog)
        || LOCAL_MUTATE.contains(&prog)
        || DESTRUCTIVE.contains(&prog)
        || (is_package_manager(prog) && prog != "go")
}

/// The tier of a risky single program; an unknown one is T3.
fn risky_tier(prog: &str, args: &[&str]) -> RiskTier {
    if is_reach_out(prog) || (is_package_manager(prog) && changes_packages(args)) {
        RiskTier::T2
    } else if LOCAL_MUTATE.contains(&prog) {
        RiskTier::T1
    } else {
        RiskTier::T3
    }
}

/// Does a program that reaches out start a local program that an option or a batch file names? `rsync -e ssh` only says
/// what rsync does anyway.
fn starts_local_program(prog: &str, args: &[&str]) -> bool {
    let named = option_command(prog).is_some_and(|option| {
        args.iter().enumerate().any(|(i, a)| {
            option.captures(a).is_some_and(|c| {
                let value = c.get(1).map_or("", |m| m.as_str());
                let value = if value.is_empty() {
                    args.get(i + 1).copied().unwrap_or_default()
                } else {
                    value
                };
                !(prog == "rsync" && re!("^ssh(?: -p ?[0-9]+)?$").is_match(value))
            })
        })
    });
    let any = |re: &regex::Regex| args.iter().any(|a| re.is_match(a));
    named
        || match prog {
            // A setting or a file of settings can name a program to connect with.
            "scp" | "sftp" => {
                any(re!("(?i-u:command)[{s}]*[={s}]|^-[a-zA-Z0-9]*F"))
                    || (prog == "sftp" && any(re!("^-[1346AaCfNpqrv]*b")))
            }
            "wget" => any(re!(
                "^(?:-[a-zA-Z]*e|--exe[a-z]*(?:=|$)|--conf[a-z]*(?:=|$))"
            )),
            _ => false,
        }
}

/// Is `word` a path at or below a `.git` folder or file, or one of git's own settings files? Windows and macOS do not
/// tell letters of different case apart.
fn is_git_path(word: &str, windows: bool) -> bool {
    let lower;
    let word = if windows || cfg!(target_os = "macos") {
        lower = word.to_ascii_lowercase();
        &lower
    } else {
        word
    };
    // An option may hold its value (`-o.git/x`, `--output=.git/x`). Windows drops dots and blanks at the end of a name
    // and reads `git~1` as the short name.
    re!(
        "(?s)^(?:-[A-Za-z]+|.*[/\\\\=])?(?:(?:\\.git|git~[0-9]+)[. ]*(?::[^/\\\\]*)?(?:[/\\\\]|$)|\\.?gitconfig$|\\.config[/\\\\]+git(?:[/\\\\]|$))"
    )
    .is_match(word)
}

/// Does this call change something at or below `.git`? What stands there can make a later git command start a program.
fn changes_git_files(prog: &str, args: &[&str], windows: bool) -> bool {
    let git = |a: &&str| is_git_path(a, windows) && !a.contains("://");
    // cp only reads its sources, unless it makes links to them.
    let links = |a: &&str| re!("^-[a-zA-Z]*[ls]|^--(?:l|sy)").is_match(a);
    let every = match prog {
        "cp" => args.iter().any(links),
        "git" => false,
        _ => LOCAL_MUTATE.contains(&prog),
    };
    if every {
        args.iter().any(git)
    } else {
        write_targets(prog, args).iter().any(git)
    }
}

/// Can `word` be the name of a program? Not a number (the 10 of `nice -n 10`), nor one with an operator in it.
pub(super) fn is_name(word: &str) -> bool {
    !word.bytes().all(|b| b.is_ascii_digit()) && !word.contains([';', '|', '&', '<', '>', '(', ')'])
}

/// The names of the program a command starts, or of every word that may be it.
fn programs_of(words: &[Word], at: Program) -> Vec<String> {
    match at {
        Program::At(at) => vec![base_name(&words[at].text)],
        Program::After(from) => words[from..]
            .iter()
            .filter(|w| !w.text.starts_with('-') && !w.text.contains('='))
            .map(|w| base_name(&w.text))
            .filter(|name| is_name(name))
            .collect(),
        Program::None => Vec::new(),
    }
}

/// `command -v NAME` and `command -V NAME` only say where a program is.
fn is_lookup(words: &[Word]) -> bool {
    match words {
        [command, option, names @ ..] if !names.is_empty() => {
            command.text == "command"
                && matches!(option.text.as_str(), "-v" | "-V")
                && option.level == 0
                && names.iter().all(|w| {
                    w.level == 0 && re!("^[A-Za-z0-9_][A-Za-z0-9_.+-]*$").is_match(&w.text)
                })
        }
        _ => false,
    }
}

/// Does an operator stand in `text`? A line break separates commands too.
fn has_operator(text: &str) -> bool {
    text.contains(['|', ';', '&', '\n', '\r', '`', '>'])
        || text.contains("$(")
        || text.contains("<(")
}

/// `raw` with its closed quoted texts and escaped characters taken out. Only for a line that is not compound.
fn without_quoted(raw: &str, line: &Line<'_>) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut from = 0;
    for &(start, end) in &line.quoted {
        out.push_str(&raw[from..start]);
        out.push('_');
        from = end;
    }
    out.push_str(&raw[from..]);
    out
}

fn risky(tier: RiskTier, key: Option<String>, reason: &str, programs: Vec<String>) -> ExecClass {
    ExecClass {
        risk: ExecRisk::Risky,
        tier,
        key,
        always_prompt: tier == RiskTier::T4,
        reason: reason.to_owned(),
        programs,
        starts_program: false,
    }
}

/// Do the shells of Windows pass a word on in another way than it is written? cmd takes `^` out and replaces `%NAME%`,
/// `PowerShell` runs what stands in `{...}` and reads curved quotes as quotes. A `^` at the end of a word that is no
/// option (`HEAD^`) changes nothing here.
fn changes_on_windows(raw: &str, line: &Line<'_>) -> bool {
    let (mut quoted, mut option, mut start) = (false, false, true);
    let mut rest = raw.chars().peekable();
    while let Some(c) = rest.next() {
        if start {
            option = matches!(c, '-' | '/' | '^');
        }
        start = crate::jsutil::is_js_ws(c);
        match c {
            '"' => quoted = !quoted,
            '^' if !quoted => {
                let last = rest
                    .peek()
                    .is_none_or(|n| *n == '^' || crate::jsutil::is_js_ws(*n));
                if option || !last {
                    return true;
                }
            }
            '\u{2018}'..='\u{201e}' if !quoted => return true,
            _ => {}
        }
    }
    line.block || holds_cmd_variable(raw)
}

/// Does cmd replace a `%NAME%` or `%NAME:a=b%` in `raw`? It leaves a name that is not set as it is written, so a name of
/// one or two letters (`date +%Y%m%d`) is not one, except the two that are always there.
fn holds_cmd_variable(raw: &str) -> bool {
    // Between the first `%` and the last one.
    let inside = raw
        .split_once('%')
        .and_then(|(_, rest)| rest.rsplit_once('%'))
        .map(|(inside, _)| inside);
    inside.into_iter().flat_map(|t| t.split('%')).any(|part| {
        let name = part.split(':').next().unwrap_or_default();
        let set = name.len() > 2
            || name.starts_with('=')
            || ["cd", "os"].iter().any(|n| name.eq_ignore_ascii_case(n));
        set && !name.contains(crate::jsutil::is_js_ws)
    })
}

/// Classifies a shell command, read by the kind of shell this system has.
pub fn classify_command(cmd: &str) -> ExecClass {
    classify_command_in(cmd, Shell::HOST)
}

/// Classifies a shell command into risk, tier, the key a standing allow pins, and whether it always asks. In a POSIX
/// shell an operator or a line break inside closed quotes is text; cmd and `PowerShell` read quotes another way, so
/// there it always counts.
pub fn classify_command_in(cmd: &str, shell: Shell) -> ExecClass {
    let raw = js_trim(cmd);
    if raw.is_empty() {
        let why = "empty/unparseable command";
        return risky(RiskTier::T3, None, why, vec![UNKNOWN_PROGRAM.to_owned()]);
    }
    let windows = shell == Shell::Windows;
    let tokens: Vec<&str> = token_spans(raw).map(|s| s.0).collect();
    let written = argv0(&tokens)
        .map(|(prog, _)| prog)
        .filter(|prog| is_name(prog));
    drop(tokens);

    // 0. A command too long to read always asks.
    if raw.len() > MAX_COMMAND {
        let known = written.iter().map(|p| program_name(p));
        let programs = known.chain([UNKNOWN_PROGRAM.to_owned()]).collect();
        return risky(RiskTier::T4, None, SIZE, programs);
    }

    let line = read_line(raw, false);
    let words = line.cmds.first().map_or(&[][..], |c| &c.words);
    let program = resolve_program(words, windows);
    let mut programs = every_program(raw, &line);

    // 1. Commands that always ask come first: they win over everything, even inside a compound command. Dashes
    //    PowerShell accepts for "-" and cmd's escape character are read as cmd and PowerShell read them, in a second
    //    look.
    let mut reading = Reading::new();
    let fatal = reading.line(raw, false, 0, Some(&line)).or_else(|| {
        let dashes = ['\u{2013}', '\u{2014}', '\u{2015}'];
        let windows_text = raw.replace(dashes, "-").replace('^', "");
        reading.line(&windows_text, false, 0, None)
    });
    if let Some(why) = fatal {
        let key = written.or_else(|| programs_of(words, program.at).into_iter().next());
        return risky(RiskTier::T4, key, why, programs);
    }

    // 2. More than one command, or a redirect: the reader says so, or an operator stands outside the quoted text.
    if line.compound
        || if windows {
            has_operator(raw)
        } else {
            has_operator(&without_quoted(raw, &line))
        }
    {
        let why = "compound or redirecting command";
        return risky(RiskTier::T3, None, why, programs);
    }
    if windows && line.posix {
        let why = "a comment or an escape that this shell reads differently";
        return risky(RiskTier::T3, None, why, programs);
    }
    if windows && changes_on_windows(raw, &line) {
        let why = "a word that the shells of Windows change before they pass it on";
        if !programs.iter().any(|p| p == UNKNOWN_PROGRAM) {
            programs.push(UNKNOWN_PROGRAM.to_owned());
        }
        return risky(RiskTier::T3, None, why, programs);
    }
    classify_simple(raw, &line, program, programs, windows)
}

/// Rates a line that is one simple command.
#[expect(clippy::too_many_lines, reason = "the numbered steps")]
fn classify_simple(
    raw: &str,
    line: &Line<'_>,
    program: Resolved,
    programs: Vec<String>,
    windows: bool,
) -> ExecClass {
    let unread = |why: &str, programs| risky(RiskTier::T3, None, why, programs);
    let first = line.cmds.first();
    let words = first.map_or(&[][..], |c| &c.words);

    // 3. The program must be named plainly, and every word must be one a shell passes on as written.
    if is_lookup(words) {
        return ExecClass {
            risk: ExecRisk::Safe,
            tier: RiskTier::T0,
            key: Some("command".to_owned()),
            always_prompt: false,
            reason: "looks up a program".to_owned(),
            programs,
            starts_program: false,
        };
    }
    let at = match program.at {
        Program::At(at) => at,
        Program::After(_) => {
            return unread("runs its command through a wrapper with options", programs);
        }
        Program::None => return unread("no resolvable program", programs),
    };
    if !program.plain {
        let why = "sets a variable for the command, or names its program by path";
        return unread(why, programs);
    }
    let word = &words[at];
    let rest = &words[at + 1..];
    let (input, here) = first.map_or((&[][..], &[][..]), |c| (&c.from, &c.here));
    let prog = base_name(&word.text);
    let args: Vec<&str> = rest.iter().map(|w| w.text.as_str()).collect();
    // A POSIX shell tells `Git` from `git`, so a rating for the one says nothing about the other. In a system folder
    // both are installed programs.
    if !windows
        && !word.text.contains('/')
        && word.text.bytes().any(|b| b.is_ascii_uppercase())
        && (is_rated_program(&prog)
            || prog == "officecli"
            || is_reach_out(&prog)
            || is_package_manager(&prog))
    {
        return unread("a program name in capitals", programs);
    }
    let options_matter = prog == "git" || (has_option_rule(&prog) && prog != "printf");
    let may_be_option =
        |w: &Word| w.glob || (w.level == 2 && (w.var_at == Some(0) || w.text.starts_with('-')));
    // A `"$NAME"` is one word of unknown text. It is fine where no option can write or run; else it must start with a
    // character that makes it an operand. A glob can turn into an option the same way.
    let unclear = line.unclosed
        || word.level > 1
        || (word.text.contains(['*', '?', '[']) && word.text != "[")
        || rest.iter().chain(input).chain(here).any(|w| w.level > 2)
        // bash opens a connection for these
        || input.iter().any(|w| re!("^/+dev/+(?:tcp|udp)/").is_match(&w.text))
        || if options_matter {
            rest.iter().any(may_be_option)
        } else if prog == "printf" {
            // its -v is always its first word
            rest.len() > 1 && may_be_option(&rest[0])
        } else {
            !SAFE_PROGRAMS.contains(&prog.as_str())
                && prog != "officecli"
                && rest.iter().any(|w| w.level == 2)
        };
    if unclear {
        let why = "a word this policy cannot read (an expansion, an escape or a glob)";
        return unread(why, programs);
    }
    let rated = |tier: RiskTier, reason: String| ExecClass {
        risk: if tier == RiskTier::T0 {
            ExecRisk::Safe
        } else {
            ExecRisk::Risky
        },
        tier,
        key: Some(prog.clone()),
        always_prompt: false,
        reason,
        programs,
        starts_program: false,
    };
    let starting = |class: ExecClass| ExecClass {
        starts_program: true,
        ..class
    };
    let changes_git = changes_git_files(&prog, &args, windows);
    let git_files = || "changes git's own files, which can name programs".to_owned();

    // In double quotes a POSIX shell passes `\\` on as one backslash; the shells of Windows pass both.
    let quoted_share = windows && re!("\"\\\\\\\\[^{s}\"]").is_match(raw);
    let address = quoted_share || input.iter().any(|w| opens_address(&w.text, windows));

    // 4. git: only the read-only forms are safe; push, pull, fetch, clone and an address reach out.
    if prog == "git" {
        let r = git::rate(&args, address, windows);
        if changes_git && r.tier < RiskTier::T3 {
            return starting(rated(RiskTier::T3, git_files()));
        }
        let class = rated(r.tier, r.why);
        return if r.starts { starting(class) } else { class };
    }

    // 5. officecli (ADR-0306): the tier belongs to the subcommand.
    if prog == "officecli"
        && let Some(sub) = rest.iter().find(|w| !w.text.starts_with('-'))
        && sub.level < 2
    {
        let sub = sub.text.to_lowercase();
        if let Some((_, tier, why)) = OFFICECLI_SUBS.iter().find(|s| s.0 == sub) {
            return rated(*tier, format!("officecli {sub}: {why}"));
        }
    }

    // 6. A safe program, unless an option makes it write or run something, or it opens an address.
    if SAFE_PROGRAMS.contains(&prog.as_str()) {
        let tier = option_tier(&prog, &args, windows);
        let writes = format!("{prog} with a writing/executing flag");
        if tier == Some(RiskTier::T3) {
            return starting(rated(RiskTier::T3, writes));
        }
        if changes_git {
            return starting(rated(RiskTier::T3, git_files()));
        }
        if !takes_text(&prog) {
            let pattern = pattern_words(&prog, &args);
            // omp's own local addresses only read, unless an option writes.
            let local = tier.is_none() && is_omp_reader(&prog);
            let opens = |a: &str| opens_address(a, windows) && !(local && is_omp_local(a));
            if quoted_share
                || input.iter().any(|w| opens(&w.text))
                || args
                    .iter()
                    .enumerate()
                    .any(|(i, a)| !pattern.contains(&i) && opens(a))
            {
                let why = format!("{prog} opens an address on another machine");
                return rated(RiskTier::T2, why);
            }
        }
        if let Some(tier) = tier {
            return rated(tier, writes);
        }
        // nohup keeps the output in a file when it has a terminal.
        if words[..at].iter().any(|w| base_name(&w.text) == "nohup") {
            return rated(RiskTier::T1, "nohup can write nohup.out".to_owned());
        }
        return rated(RiskTier::T0, format!("read-only {prog}"));
    }
    if prog == "sed" {
        let (tier, files) = sed_tier(&args);
        if tier == RiskTier::T3 {
            let why = "sed with a script that can write files or start programs";
            return starting(rated(tier, why.to_owned()));
        }
        if changes_git {
            return starting(rated(RiskTier::T3, git_files()));
        }
        if address || files.iter().any(|a| opens_address(a, windows)) {
            let why = "sed opens an address on another machine";
            return rated(RiskTier::T2, why.to_owned());
        }
        return rated(tier, "sed edits text".to_owned());
    }

    // 7. Everything else is risky but pinnable by program.
    let tier = risky_tier(&prog, &args);
    if tier == RiskTier::T2 && starts_local_program(&prog, &args) {
        let why = format!("{prog} with an option that can start a program");
        return starting(rated(RiskTier::T3, why));
    }
    if tier < RiskTier::T3 && changes_git {
        return starting(rated(RiskTier::T3, git_files()));
    }
    if tier == RiskTier::T1 && (address || args.iter().any(|a| opens_address(a, windows))) {
        let why = format!("{prog} opens an address on another machine");
        return rated(RiskTier::T2, why);
    }
    rated(tier, format!("{prog} is not a known read-only command"))
}

/// The program name of code that may start any program. For the managed denylist it stands for every program.
pub const UNKNOWN_PROGRAM: &str = "unknown";

/// The `eval` tool runs arbitrary code, and that code can run shell commands without an ask of their own: T3, pinnable
/// as `eval`. T4 when the code holds a command that always asks, also inside a string, or is too long to read.
pub fn classify_eval(code: &str) -> ExecClass {
    let fatal = if code.len() > MAX_COMMAND {
        Some(SIZE)
    } else {
        Reading::new().code(code, 0)
    };
    let (tier, reason) = match fatal {
        Some(why) => (
            RiskTier::T4,
            format!("eval holds a command that always asks: {why}"),
        ),
        None => (RiskTier::T3, "eval executes arbitrary code".to_owned()),
    };
    let programs = vec!["eval".to_owned(), UNKNOWN_PROGRAM.to_owned()];
    risky(tier, Some("eval".to_owned()), &reason, programs)
}
