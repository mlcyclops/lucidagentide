// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Which commands always ask (T4, ADR-0841). Two checks run, and either one is enough: the text as written, wherever
//! it stands ([`fatal_text`]), and each program the line starts with its words read as a shell reads them
//! ([`Reading::program`]).

#![expect(
    clippy::fn_params_excessive_bools,
    reason = "facts about the input (piped, windows), as in the TS"
)]

use std::collections::{HashMap, HashSet};

use regex::Regex;

use super::git::GIT_FATAL;
use super::{is_long, is_reach_out};
use crate::command_words::{
    Cmd, Line, Program, Word, base_name, is_wrapper, read_line, resolve_program,
};
use crate::jsutil::{js_trim, utf16_len};

/// Why a command always asks.
pub(super) type Why = &'static str;

const ROOT: Why = "runs as root (sudo/doas)";
const RM: Why = "recursive force-delete (rm -rf)";
const PIPE: Why = "pipes downloaded code into an interpreter";
const DD: Why = "raw disk write (dd)";
const MKFS: Why = "formats a filesystem (mkfs)";
const FORK: Why = "fork bomb";
const DEL: Why = "recursive delete (del /s)";
const RD: Why = "recursive directory delete (rd /s)";
const RECURSE: Why = "recursive delete (Remove-Item -Recurse)";
const FORMAT: Why = "formats a drive (format)";
const DISK: Why = "formats or wipes a disk";
const DEVICE: Why = "writes to a device";
const NESTED: Why = "nested too deeply to read";
pub(super) const SIZE: Why = "too long to read";

const MAX_DEPTH: u32 = 8;
/// Characters read for one command, all nested texts together.
const MAX_READ: usize = 512 * 1024;
/// The most candidates looked at in one place.
const MAX_CANDIDATES: usize = 32;

// ---- the text as written ------------------------------------------------------------------------

/// Why `text` is catastrophic as written, quotes and all.
fn fatal_text(text: &str) -> Option<Why> {
    fatal_words(text).or_else(|| (!pipes_only_data(text)).then_some(PIPE))
}

/// [`fatal_text`] without the pipe into an interpreter. For each word on the list only its first place in a segment
/// counts, because what follows it includes what follows every later one.
fn fatal_words(text: &str) -> Option<Why> {
    let fork =
        re!(":[{s}]*\\([{s}]*\\)[{s}]*\\{[{s}]*:[{s}]*\\|[{s}]*:[{s}]*&[{s}]*\\}[{s}]*;[{s}]*:");
    if fork.is_match(text) {
        return Some(FORK);
    }
    let word = re!(
        "(?:^|[{s}])((?i-u:sudo|doas|rmdir|rm|dd|mkfs|git|del|erase|rd|remove-item|ri|format-volume|clear-disk))(?-u:\\b)"
    );
    for part in text.split(['|', ';', '&']) {
        let mut after: Vec<(String, usize)> = Vec::new();
        for c in word.captures_iter(part) {
            let name = c[1].to_ascii_lowercase();
            if !after.iter().any(|(w, _)| *w == name) {
                after.push((name, c.get(0).map_or(0, |m| m.end())));
            }
        }
        if re!("(?:^|[{s}])(?i-u:format(?:\\.com)?)[{s}]+[A-Za-z]:").is_match(part) {
            return Some(FORMAT);
        }
        if let Some(why) = after.iter().find_map(|(w, at)| fatal_word(part, w, *at)) {
            return Some(why);
        }
    }
    None
}

/// Why the word `w`, which ends at `at` of the segment `part`, is catastrophic with what follows it.
fn fatal_word(part: &str, w: &str, at: usize) -> Option<Why> {
    let rest = &part[at..];
    match w {
        "sudo" | "doas" => return Some(ROOT),
        "dd" => return Some(DD),
        "mkfs" => return Some(MKFS),
        "format-volume" | "clear-disk" => return Some(DISK),
        "git" => {
            let from = |r: &Regex| r.find(rest).map(|m| &rest[m.start()..]);
            let [hard, clean, push] = GIT_FATAL;
            return if from(re!("(?-u:\\b)(?i-u:reset)(?-u:\\b)"))
                .is_some_and(|t| re!("(?i-u:--hard)").is_match(t))
            {
                Some(hard)
            } else if from(re!("(?-u:\\b)(?i-u:clean)(?-u:\\b)"))
                .is_some_and(|t| re!("[{s}]-[A-Za-z]*[Ff]").is_match(t))
            {
                Some(clean)
            } else if from(re!("(?-u:\\b)(?i-u:push)(?-u:\\b)"))
                .is_some_and(|t| re!("(?i-u:--force)|[{s}]-[Ff](?-u:\\b)").is_match(t))
            {
                Some(push)
            } else {
                None
            };
        }
        "remove-item" | "ri" => return re!("[{s}]-[Rr]").is_match(rest).then_some(RECURSE),
        "rm" => {
            let split = re!("[{s}]-[A-Za-z]*[Rr]").is_match(rest)
                && re!("[{s}]-[A-Za-z]*[Ff]").is_match(rest);
            // Letters after a dash inside a word count together, when an option stands somewhere too.
            let together = || {
                re!("[{s}]-").is_match(rest)
                    && re!("-[A-Za-z]+").find_iter(rest).any(|m| {
                        let before = part.as_bytes()[at + m.start() - 1];
                        (before.is_ascii_alphanumeric() || before == b'_')
                            && m.as_str().contains(['r', 'R'])
                            && m.as_str().contains(['f', 'F'])
                    })
            };
            if split || together() {
                return Some(RM);
            }
        }
        _ if re!("[{s}]/[Ss](?-u:\\b)").is_match(rest) => {
            return Some(if matches!(w, "del" | "erase") {
                DEL
            } else {
                RD
            });
        }
        _ => {}
    }
    re!("[{s}]-(?i-u:rec)").is_match(rest).then_some(RECURSE)
}

// ---- interpreters -------------------------------------------------------------------------------

pub(super) fn is_shell(prog: &str) -> bool {
    matches!(
        prog,
        "sh" | "bash" | "zsh" | "dash" | "ksh" | "ash" | "fish"
    )
}

pub(super) fn is_interpreter(prog: &str) -> bool {
    is_shell(prog)
        || matches!(
            prog,
            "node" | "nodejs" | "bun" | "deno" | "perl" | "ruby" | "php"
        )
        || prog
            .strip_prefix("python")
            .is_some_and(|v| v.bytes().all(|b| b.is_ascii_digit() || b == b'.'))
}

pub(super) fn is_awk(prog: &str) -> bool {
    matches!(prog, "awk" | "gawk" | "mawk" | "nawk")
}

/// A shell's `-c`, alone or in a group.
fn is_shell_code_flag(arg: &str) -> bool {
    letters(arg).is_some_and(|l| l.contains(['c', 'C']))
}

/// The letters of a group of short options (`-abc`).
fn letters(arg: &str) -> Option<&str> {
    arg.strip_prefix('-')
        .filter(|l| !l.is_empty() && l.bytes().all(|b| b.is_ascii_alphabetic()))
}

/// The launchers whose argument is itself a command (#616): a shell's `-c`, `bun exec`, cmd's `/c` or `/k`,
/// `PowerShell`'s `-Command` (any abbreviation) or `-EncodedCommand`. Every text they could run as one.
pub(super) fn launched(prog: &str, rest: &[&str]) -> Vec<String> {
    if is_shell(prog) {
        // Options may stand between -c and its command, some with a value of their own, so every later word counts.
        let Some(i) = rest
            .iter()
            .position(|t| is_shell_code_flag(t) || t.starts_with("--c"))
        else {
            return Vec::new();
        };
        return match re!("(?s)^--c[a-z]*=(.*)$").captures(rest[i]) {
            Some(c) => vec![c[1].to_owned()],
            None => rest[i + 1..].iter().map(|t| (*t).to_owned()).collect(),
        };
    }
    match prog {
        "bun" => match own_program(prog, rest).at {
            Some(at) if rest.get(at) == Some(&"exec") => vec![rest[at + 1..].join(" ")],
            _ => Vec::new(),
        },
        "cmd" => {
            let line = rest.join(" ");
            let switched = re!("(?s)(?:^|[{s}A-Za-z])/[CcKkRr][{s}]*(.*)$").captures(&line);
            let alone = rest.iter().position(
                |t| matches!(t.as_bytes(), [b'/', c] if b"ckr".contains(&c.to_ascii_lowercase())),
            );
            let mut out: Vec<String> = switched.map(|c| c[1].to_owned()).into_iter().collect();
            out.extend(alone.map(|i| rest[i + 1..].join(" ")));
            out
        }
        "powershell" | "pwsh" => {
            // -EncodedCommand is base64 of UTF-16LE text: read the command it carries. Else -Command, or the arguments
            // themselves when no -File names a script (5.1 runs them as a command).
            let encoded = |t: &&str| {
                t.strip_prefix(['-', '/']).is_some_and(|name| {
                    let name = name.to_ascii_lowercase();
                    name == "ec" || (!name.is_empty() && "encodedcommand".starts_with(&name))
                })
            };
            vec![match rest.iter().position(encoded) {
                Some(i) => utf16le_from_base64(rest.get(i + 1).copied().unwrap_or_default()),
                None => rest.join(" "),
            }]
        }
        _ => Vec::new(),
    }
}

/// `Buffer.from(s, "base64").toString("utf16le")`: either alphabet, other characters skipped, stops at `=`.
pub(super) fn utf16le_from_base64(s: &str) -> String {
    let mut bytes = Vec::with_capacity(s.len() / 4 * 3);
    let (mut bits, mut count) = (0_u32, 0_u32);
    for c in s.bytes() {
        let six = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            _ => continue,
        };
        bits = (bits << 6) | u32::from(six);
        count += 6;
        if count >= 8 {
            count -= 8;
            bytes.push(u8::try_from((bits >> count) & 0xff).unwrap_or_default());
        }
        bits &= (1 << count) - 1;
    }
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    String::from_utf16_lossy(&units)
}

/// True when every pipe into an interpreter hands it its program some other way (`-c` or `-e` code, a module, a
/// script file), so what arrives on stdin is data (ADR-0610). A bare interpreter, `-`, `-s`, code that evaluates its
/// input, and more pipes than anyone would read are not that. bun, deno and nodejs are left to the check of the
/// words, so a search for `npm|bun` is not read as a pipe.
fn pipes_only_data(cmd: &str) -> bool {
    let into = re!(
        "\\|[{s}]*(?:(?i-u:sudo)[{s}]+)?((?i-u:sh|bash|zsh|dash|ksh|ash|fish|python[0-9.]*|node|perl|ruby|php))(?-u:\\b)"
    );
    for (pipes, m) in into.captures_iter(cmd).enumerate() {
        if pipes == MAX_CANDIDATES {
            return false;
        }
        let end = m.get(0).map_or(cmd.len(), |g| g.end());
        let mut words = Vec::new();
        for (text, _) in token_spans(&cmd[end..]) {
            if matches!(text, "|" | "||" | "&&" | ";" | "&") {
                break;
            }
            // A trailing quote closes the string this pipe sits in (`bash -lc 'curl x | sh'`), along with one
            // backslash before it: the interpreter's arguments end there.
            let cut = text.trim_end_matches(['"', '\'', '`', ')']);
            let word = if cut.len() < text.len() {
                cut.strip_suffix('\\').unwrap_or(cut)
            } else {
                text
            };
            if !word.is_empty() {
                words.push(word);
            }
            if word.len() != text.len()
                || text.ends_with([';', '|', '&'])
                || words.len() >= MAX_CANDIDATES
            {
                break;
            }
        }
        if !own_program(&m[1].to_ascii_lowercase(), &words).found {
            return false;
        }
    }
    true
}

/// Whether `arg` is the option that is followed by code (`-c`, `-e`; for python also `-m` and a module), alone or in
/// a group. deno has a subcommand for it.
pub(super) fn is_code_flag(prog: &str, arg: &str) -> bool {
    let group = |any: &[char]| letters(arg).is_some_and(|l| l.contains(any));
    if is_shell(prog) {
        return group(&['c', 'C']) || arg.eq_ignore_ascii_case("--command");
    }
    if prog.starts_with("python") {
        return group(&['c', 'C', 'm', 'M']);
    }
    match prog {
        "node" | "nodejs" | "bun" => {
            group(&['e', 'E', 'p', 'P'])
                || arg.eq_ignore_ascii_case("--eval")
                || arg.eq_ignore_ascii_case("--print")
        }
        "deno" => arg == "eval",
        "php" => matches!(
            arg,
            "-r" | "-B"
                | "-R"
                | "-E"
                | "--run"
                | "--process-begin"
                | "--process-code"
                | "--process-end"
        ),
        _ => group(&['e', 'E']),
    }
}

/// Whether an option of the interpreter takes the next argument as its value, so that value is not read as a script
/// name (`bash -o pipefail`, `node -r ts-node/register`).
fn takes_value(prog: &str, arg: &str) -> bool {
    if is_shell(prog) {
        return matches!(arg, "-o" | "+o");
    }
    if prog.starts_with("python") {
        return matches!(arg, "-W" | "-X" | "-Q" | "--check-hash-based-pycs");
    }
    let (short, long): (&str, &[&str]) = match prog {
        "node" | "nodejs" => (
            "rC",
            &[
                "require",
                "import",
                "loader",
                "experimental-loader",
                "env-file",
                "env-file-if-exists",
                "input-type",
                "title",
                "conditions",
                "stack-trace-limit",
                "redirect-warnings",
            ],
        ),
        "bun" => (
            "rcdlF",
            &[
                "preload",
                "require",
                "import",
                "cwd",
                "config",
                "define",
                "loader",
                "filter",
                "port",
                "conditions",
                "title",
                "user-agent",
                "tsconfig-override",
                "shell",
                "env-file",
            ],
        ),
        "deno" => (
            "cL",
            &[
                "config",
                "import-map",
                "log-level",
                "ext",
                "cert",
                "location",
                "seed",
                "lock",
                "preload",
                "import",
            ],
        ),
        "php" => ("cdz", &[]),
        "ruby" => ("IrC", &[]),
        _ => ("IrM", &[]),
    };
    match arg.strip_prefix("--") {
        Some(name) => long.contains(&name),
        None => arg
            .strip_prefix('-')
            .is_some_and(|s| s.len() == 1 && short.contains(s)),
    }
}

/// Where an interpreter takes its program from.
pub(super) struct Own {
    /// From an argument (code, a module or a script file) rather than from stdin.
    pub(super) found: bool,
    /// The argument that names it. It may stand past the last one, when the code is missing.
    pub(super) at: Option<usize>,
    /// That argument is code rather than a file.
    pub(super) code: bool,
}

pub(super) fn is_stdin_file(arg: &str) -> bool {
    arg == "/dev/stdin"
        || arg.starts_with("/dev/fd/")
        || arg
            .strip_prefix("/proc/")
            .and_then(|p| p.split_once('/'))
            .is_some_and(|(pid, below)| !pid.is_empty() && below.starts_with("fd/"))
}

pub(super) fn own_program(prog: &str, args: &[&str]) -> Own {
    let shell = is_shell(prog);
    let python = prog.starts_with("python");
    // Code built at run time (a `$(...)` or backtick the outer shell expands) is as unknown as stdin.
    let evaluates_input = if shell {
        re!("\\$\\(|`|(?-u:\\b)eval(?-u:\\b)|(?-u:\\b)source(?-u:\\b)|(?:^|[{s}])\\.[{s}]")
    } else {
        re!(
            "\\$\\(|`|(?-u:\\b)exec[{s}]*\\(|(?-u:\\b)eval(?-u:\\b)|(?-u:\\b)new[{s}]+Function(?-u:\\b)"
        )
    };
    let own = |found, at, code| Own {
        found,
        at: Some(at),
        code,
    };
    let mut i = 0;
    while let Some(&a) = args.get(i) {
        // The program is read from stdin.
        if a == "-"
            || is_stdin_file(a)
            || (shell && letters(a).is_some_and(|l| l.contains(['s', 'S'])))
        {
            return own(false, i, false);
        }
        // -mjson.tool: a module, attached
        if python && re!("^-m[A-Za-z0-9_.]+$").is_match(a) {
            return own(true, i, false);
        }
        if matches!(prog, "bun" | "deno") && matches!(a, "run" | "repl") {
            i += 1; // the program is still to come
            continue;
        }
        if is_code_flag(prog, a) {
            // -m names a module; -c and -e carry the code, which must not just run what arrived on stdin.
            if python && a.contains(['m', 'M']) && !a.contains(['c', 'C']) {
                return own(true, i, false);
            }
            let mut at = i + 1;
            if prog == "deno" {
                while let Some(option) = args.get(at).filter(|a| a.starts_with('-')) {
                    at += if takes_value(prog, option) { 2 } else { 1 };
                }
            }
            let code = args.get(at).copied().unwrap_or_default();
            return own(
                !code.is_empty() && !evaluates_input.is_match(code),
                at,
                true,
            );
        }
        if takes_value(prog, a) {
            i += 2;
            continue;
        }
        if !a.starts_with(['-', '+']) {
            return own(true, i, false); // a script file: stdin is its input
        }
        i += 1;
    }
    // A bare interpreter: stdin is the program.
    Own {
        found: false,
        at: None,
        code: false,
    }
}

/// The arguments of an interpreter that hold code: its options (`-eCODE`, `--eval=CODE`), the code itself, and any
/// further code option. What looks like the script may be the value of an option, so options after it count too.
fn code_of<'a>(prog: &str, args: &[&'a str], own: &Own) -> Vec<&'a str> {
    let python = prog.starts_with("python");
    // python's -m names a module
    let flag = |a: &str| {
        if python {
            is_shell_code_flag(a)
        } else {
            is_code_flag(prog, a)
        }
    };
    let Some(own_at) = own.at.filter(|_| own.code) else {
        return args
            .iter()
            .enumerate()
            .filter(|(i, a)| a.starts_with('-') || (*i > 0 && flag(args[i - 1])))
            .map(|(_, a)| *a)
            .collect();
    };
    let head = args.len().min(own_at + 1);
    let mut texts = args[..head].to_vec();
    if python {
        return texts; // the rest belongs to the code
    }
    let mut i = head;
    while let Some(&a) = args.get(i) {
        if a.starts_with('-') {
            texts.push(a);
            if flag(a) {
                i += 1;
                texts.push(args.get(i).copied().unwrap_or_default());
            }
        }
        i += 1;
    }
    texts
}

// ---- devices and written files ------------------------------------------------------------------

/// Is `path` a device other than the harmless ones? `/dev/shm` is ordinary temp space.
fn is_device(path: &str) -> bool {
    if !path.starts_with('/') || !path.contains("/dev") {
        return false;
    }
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    let folder = path.ends_with('/');
    match parts.as_slice() {
        ["dev", "null" | "stdout" | "stderr" | "tty"] => folder,
        ["dev", "fd", n] => folder || n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()),
        ["dev", "shm", ..] => false,
        ["dev", ..] => true,
        _ => false,
    }
}

/// The files a call writes, as far as its options and operands say.
pub(super) fn write_targets<'a>(prog: &str, args: &[&'a str]) -> Vec<&'a str> {
    let values = |short: Option<&Regex>, long: &str, min: usize| -> Vec<&'a str> {
        args.iter()
            .enumerate()
            .filter_map(|(i, a)| {
                let attached = short
                    .and_then(|r| r.captures(a))
                    .and_then(|c| c.get(1))
                    .map(|m| m.as_str());
                let attached = match attached {
                    Some(v) => v,
                    None if is_long(a, long, min) => a.split_once('=').map_or("", |(_, v)| v),
                    None => return None,
                };
                Some(if attached.is_empty() {
                    args.get(i + 1).copied().unwrap_or_default()
                } else {
                    attached
                })
            })
            .collect()
    };
    let before = |i: usize| i.checked_sub(1).map_or("", |at| args[at]);
    let operands = |skip: &[&str]| -> Vec<&'a str> {
        args.iter()
            .enumerate()
            .filter(|(i, a)| !a.starts_with('-') && !skip.contains(&before(*i)))
            .map(|(_, a)| *a)
            .collect()
    };
    match prog {
        "cp" | "mv" | "install" | "rsync" | "scp" => {
            let mut out = values(Some(re!("(?s)^-[a-zA-Z]*t(.*)$")), "target-directory", 1);
            let skip = [
                "-S",
                "-t",
                "-m",
                "-o",
                "-g",
                "--suffix",
                "--target-directory",
            ];
            out.extend(operands(&skip).last().copied());
            out
        }
        "tee" | "shred" | "truncate" => operands(&[]),
        "sort" => values(Some(re!("(?s)^-[bdfgiMhnRrVcCmszu]*o(.*)$")), "output", 1),
        "tree" => values(Some(re!("(?s)^-[^-]*o(.*)$")), "output", 1),
        "curl" => values(Some(re!("(?s)^-[a-zA-Z]*o(.*)$")), "output", 6),
        "wget" => values(Some(re!("(?s)^-[a-zA-Z]*O(.*)$")), "output-document", 8),
        "git" => values(None, "output", 2),
        "find" => args
            .iter()
            .enumerate()
            .filter(|(i, _)| matches!(before(*i), "-fprint" | "-fprint0" | "-fprintf" | "-fls"))
            .map(|(_, a)| *a)
            .collect(),
        "sed" => {
            let in_place = args
                .iter()
                .any(|a| re!("^-[nErsuz]*i").is_match(a) || is_long(a, "in-place", 2));
            let mut out = if in_place { operands(&[]) } else { Vec::new() };
            out.extend(args.iter().flat_map(|a| sed_writes(a)));
            out
        }
        _ if is_awk(prog) => args
            .iter()
            .flat_map(|a| re!(">[{s}]*\"([^\"\n]*)\"").captures_iter(a))
            .filter_map(|c| c.get(1).map(|m| m.as_str()))
            .collect(),
        _ => Vec::new(),
    }
}

/// The files the `w` commands and flags of a sed script name by an absolute path. The name runs to the end of the
/// line.
fn sed_writes(script: &str) -> impl Iterator<Item = &str> {
    // What may stand between the last other character and a `w` flag.
    let flags = |b: u8| b.is_ascii_digit() || b"gpiImMe".contains(&b);
    re!("[wW][{s}]*/").find_iter(script).filter_map(move |m| {
        let before = &script.as_bytes()[..m.start()];
        let starts = before.is_empty()
            || (0..=4).any(|n| {
                before.len() > n && {
                    let (head, tail) = before.split_at(before.len() - n);
                    tail.iter().all(|b| flags(*b))
                        && head.last().is_some_and(|b| !b.is_ascii_alphabetic())
                }
            });
        let name = &script[m.end() - 1..];
        let end = name
            .char_indices()
            .nth(512_usize.saturating_sub(m.len() - 1))
            .map_or(name.len(), |(at, _)| at);
        starts.then(|| js_trim(name[..end].split('\n').next().unwrap_or_default()))
    })
}

/// The lines of the document that starts at the `<<` of `doc`, or the rest of the text when its end is not found.
fn document_in(doc: &str) -> &str {
    let mark = re!(
        "^<<(-?)[ \\t]*((?:'[^']*'|\"[^\"]*\"|\\\\[^\\n\\r\\x{2028}\\x{2029}]|[^{s}|&;<>()'\"\\\\])+)"
    )
    .captures(doc);
    let Some(start) = doc.find('\n').map(|at| at + 1) else {
        return "";
    };
    let Some(mark) = mark else {
        return &doc[start..];
    };
    let end = mark[2].replace(['"', '\'', '\\'], "");
    let tabs = !mark[1].is_empty();
    let mut at = start;
    for row in doc[start..].split_inclusive('\n') {
        let line = row.strip_suffix('\n').unwrap_or(row);
        let line = line.strip_suffix('\r').unwrap_or(line);
        let line = if tabs {
            line.trim_start_matches('\t')
        } else {
            line
        };
        if line == end {
            return &doc[start..at];
        }
        at += row.len();
    }
    &doc[start..]
}

// ---- the words ----------------------------------------------------------------------------------

/// Programs that start the command in their arguments in another way than the wrappers do (their own operands first,
/// another machine, a container). Every later word is taken as a possible program.
pub(super) fn is_runner(prog: &str) -> bool {
    matches!(
        prog,
        "timeout"
            | "xargs"
            | "watch"
            | "ssh"
            | "chroot"
            | "flock"
            | "parallel"
            | "strace"
            | "ltrace"
            | "ionice"
            | "taskset"
            | "chrt"
            | "unshare"
            | "nsenter"
            | "runuser"
            | "su"
            | "busybox"
            | "toybox"
            | "systemd-run"
            | "script"
            | "trap"
            | "builtin"
            | "start"
            | "call"
            | "docker"
            | "podman"
    )
}

/// The names [`Reading::program`] has a rule for that can apply to a later word.
fn is_fatal_name(prog: &str) -> bool {
    matches!(
        prog,
        "sudo"
            | "doas"
            | "rm"
            | "rmdir"
            | "rd"
            | "del"
            | "erase"
            | "remove-item"
            | "ri"
            | "dd"
            | "format"
            | "format.com"
            | "format-volume"
            | "clear-disk"
            | "git"
            | "eval"
            | "source"
            | "."
            | "iex"
            | "invoke-expression"
            | "cmd"
            | "powershell"
            | "pwsh"
            | "cp"
            | "mv"
            | "install"
            | "tee"
            | "shred"
            | "truncate"
            | "sort"
            | "sed"
    ) || is_mkfs(prog)
        || is_awk(prog)
        || is_interpreter(prog)
}

fn is_mkfs(prog: &str) -> bool {
    prog.strip_prefix("mkfs")
        .is_some_and(|t| t.is_empty() || t.starts_with('.'))
}

/// cmd takes its switches without a space (`rd/s/q`): the verb and the switches.
fn glued_switches(word: &str) -> Option<(&str, &str)> {
    re!("^((?i-u:rd|rmdir|del|erase))((?:/[A-Za-z](?::[^/{s}]*)?)+)$")
        .captures(word)
        .and_then(|c| Some((c.get(1)?.as_str(), c.get(2)?.as_str())))
}

fn has_switch_s(word: &str) -> bool {
    word.contains("/s") || word.contains("/S")
}

/// Does the output of this program come from another machine?
fn is_download(prog: &str) -> bool {
    is_reach_out(prog)
        || matches!(
            prog,
            "ssh" | "irm" | "iwr" | "invoke-restmethod" | "invoke-webrequest"
        )
}

/// Does one of these commands bring text from another machine? One that starts its arguments is read word by word.
fn downloads_in(cmds: &[Cmd<'_>]) -> bool {
    cmds.iter().any(|c| {
        let starts_others = match resolve_program(&c.words, false).at {
            Program::At(at) => {
                let prog = base_name(&c.words[at].text);
                if is_download(&prog) {
                    return true;
                }
                is_runner(&prog)
                    || is_shell(&prog)
                    || matches!(
                        prog.as_str(),
                        "cmd" | "powershell" | "pwsh" | "eval" | "sudo" | "doas"
                    )
            }
            _ => true,
        };
        starts_others
            && c.words.iter().any(|w| {
                re!("[{s};|&()]+")
                    .split(&w.text)
                    .any(|t| is_download(&base_name(t)))
            })
    })
}

/// Does the output of a command make up a program's name in this shell code?
fn names_program_by_output(code: &str) -> bool {
    read_line(code, false)
        .cmds
        .iter()
        .any(|c| match resolve_program(&c.words, false).at {
            Program::At(at) => c.words[at].sub,
            Program::After(from) => c.words[from..].iter().any(|w| w.sub),
            Program::None => false,
        })
}

/// What one command has read so far, all nested texts together.
pub(super) struct Reading {
    left: usize,
    seen: HashSet<(bool, String)>,
}

impl Reading {
    pub(super) fn new() -> Self {
        Self {
            left: MAX_READ,
            seen: HashSet::new(),
        }
    }

    /// Counts `text`; false when there is no room for it. A text seen before costs too: looking it up is work.
    fn take(&mut self, text: &str) -> bool {
        match self.left.checked_sub(utf16_len(text) + 16) {
            Some(left) => {
                self.left = left;
                true
            }
            None => false,
        }
    }

    /// Why the command line `text` is catastrophic. `piped`: it reads the output of another command. `line`: the same
    /// text, when the caller has read it already.
    pub(super) fn line(
        &mut self,
        text: &str,
        piped: bool,
        depth: u32,
        line: Option<&Line<'_>>,
    ) -> Option<Why> {
        if !self.take(text) || depth > MAX_DEPTH {
            return Some(NESTED);
        }
        if !self.seen.insert((piped, text.to_owned())) {
            return None;
        }
        if let Some(why) = fatal_text(text) {
            return Some(why);
        }
        // Each segment with its program resolved to a bare name (`/bin/rm`, `env X=1 rm`), #616. Only the program
        // position is rewritten, so a quoted argument (`grep "rm -rf" log`) is not read as a command.
        for seg in text.split([';', '&', '|', '\r', '\n']) {
            if re!("^[{s}]*[A-Za-z0-9_.-]*[{s}]*$").is_match(seg) {
                continue; // one bare word: read above
            }
            let spans: Vec<(&str, usize)> = token_spans(seg).collect();
            let texts: Vec<&str> = spans.iter().map(|s| s.0).collect();
            let Some((prog, at)) = argv0(&texts).filter(|(p, _)| !p.is_empty()) else {
                continue;
            };
            // A segment that starts with its bare program was read as it stands above.
            let read = at == 0
                && texts[0] == prog
                && seg
                    .trim_start_matches(crate::jsutil::is_js_ws)
                    .starts_with(&prog);
            if !read && let Some(why) = fatal_text(&format!("{prog}{}", &seg[spans[at].1..])) {
                return Some(why);
            }
            for inner in launched(&prog, &texts[at + 1..]) {
                if let Some(why) = self.line(&inner, false, depth + 1, None) {
                    return Some(why);
                }
            }
        }
        let read;
        let line = if let Some(line) = line {
            line
        } else {
            read = read_line(text, piped);
            &read
        };
        if line.deep {
            return Some(NESTED);
        }
        for cmd in &line.cmds {
            if let Some(why) = self.command(cmd, &line.cmds, depth) {
                return Some(why);
            }
        }
        // Where a quote never closes, or quotes stand in a `<<` document, the words above may be wrong: read it again
        // with a space for each quote, and, when a quote stands inside a word, with the quotes taken out.
        if !line.unclosed && !line.heredoc {
            return None;
        }
        // A shell that does not know `$'...'` ends that text at the first quote.
        if text.contains("$'")
            && let Some(why) = self.line(&text.replace("$'", "'"), piped, depth + 1, None)
        {
            return Some(why);
        }
        let quotes = ['"', '\'', '`'];
        if let Some(why) = self.line(&text.replace(quotes, " "), piped, depth + 1, None) {
            return Some(why);
        }
        if re!("[A-Za-z0-9_.+/-][\"'`][A-Za-z0-9_.+/-]|[\"'`]{2}").is_match(text) {
            return self.line(&text.replace(quotes, ""), piped, depth + 1, None);
        }
        None
    }

    /// Why one simple command is catastrophic. `all` holds the commands of its substitutions.
    fn command(&mut self, cmd: &Cmd<'_>, all: &[Cmd<'_>], depth: u32) -> Option<Why> {
        if cmd.into.iter().any(|w| is_device(&w.text)) {
            return Some(DEVICE);
        }
        match resolve_program(&cmd.words, false).at {
            Program::After(from) => self.later(&cmd.words[from..], cmd, cmd.piped, all, depth),
            Program::At(at) => self.program(&cmd.words[at..], cmd, cmd.piped, all, depth),
            Program::None => None,
        }
    }

    /// Any of `words` may be the program, or a whole command in one word.
    fn later(
        &mut self,
        words: &[Word],
        cmd: &Cmd<'_>,
        piped: bool,
        all: &[Cmd<'_>],
        depth: u32,
    ) -> Option<Why> {
        let mut tried = 0;
        for (i, w) in words.iter().enumerate() {
            if w.text.contains(crate::jsutil::is_js_ws)
                && let Some(why) = self.line(&w.text, piped, depth + 1, None)
            {
                return Some(why);
            }
            if !is_fatal_name(&base_name(&w.text)) && glued_switches(&w.text).is_none() {
                continue;
            }
            tried += 1;
            if tried > MAX_CANDIDATES {
                return Some(NESTED);
            }
            if let Some(why) = self.program(&words[i..], cmd, piped, all, depth) {
                return Some(why);
            }
        }
        None
    }

    fn lines<'t>(
        &mut self,
        texts: impl IntoIterator<Item = &'t str>,
        piped: bool,
        depth: u32,
    ) -> Option<Why> {
        texts
            .into_iter()
            .find_map(|t| self.line(t, piped, depth + 1, None))
    }

    fn codes<'t>(&mut self, texts: impl IntoIterator<Item = &'t str>, depth: u32) -> Option<Why> {
        texts.into_iter().find_map(|t| self.code(t, depth + 1))
    }

    /// Why the program `words[0]` with the arguments after it is catastrophic.
    fn program(
        &mut self,
        words: &[Word],
        cmd: &Cmd<'_>,
        piped: bool,
        all: &[Cmd<'_>],
        depth: u32,
    ) -> Option<Why> {
        let (word, rest) = words.split_first()?;
        let prog = base_name(&word.text);
        let args: Vec<&str> = rest.iter().map(|w| w.text.as_str()).collect();
        let downloads = |w: &Word| w.sub && downloads_in(&all[w.from..w.to]);
        if let Some((verb, _)) = glued_switches(&word.text).filter(|(_, s)| has_switch_s(s)) {
            return Some(if verb.starts_with(['r', 'R']) {
                RD
            } else {
                DEL
            });
        }
        if downloads(word) {
            return Some(PIPE);
        }
        if let Some(why) = fatal_verb(&prog, &args) {
            return Some(why);
        }
        if write_targets(&prog, &args).iter().any(|p| is_device(p)) {
            return Some(DEVICE);
        }
        match prog.as_str() {
            // PowerShell runs what it is given as text: from the pipe, from a group, or as an argument.
            "iex" | "invoke-expression" | "eval" => {
                let given = prog != "eval" && (piped || cmd.group);
                if given || rest.iter().any(|w| w.proc || downloads(w)) {
                    return Some(PIPE);
                }
                return self.line(&args.join(" "), piped, depth + 1, None);
            }
            "source" | "." => {
                let first = rest.first()?;
                return (first.proc || (piped && is_stdin_file(&first.text))).then_some(PIPE);
            }
            "find" => {
                let i = args
                    .iter()
                    .position(|a| matches!(*a, "-exec" | "-execdir" | "-ok" | "-okdir"))?;
                return self.later(&rest[i + 1..], cmd, false, all, depth);
            }
            _ => {}
        }
        if is_interpreter(&prog) {
            return self.interpreter(&prog, rest, &args, cmd, piped, all, depth);
        }
        if is_awk(&prog) {
            return self.codes(args, depth);
        }
        // xargs keeps the pipe for itself: the program it starts reads nothing.
        if is_runner(&prog) {
            return self.later(rest, cmd, piped && prog != "xargs", all, depth);
        }
        let inner = launched(&prog, &args);
        self.lines(inner.iter().map(String::as_str), piped, depth)
    }

    #[expect(clippy::too_many_arguments, reason = "the state of one command")]
    fn interpreter(
        &mut self,
        prog: &str,
        rest: &[Word],
        args: &[&str],
        cmd: &Cmd<'_>,
        piped: bool,
        all: &[Cmd<'_>],
        depth: u32,
    ) -> Option<Why> {
        let shell = is_shell(prog);
        let own = own_program(prog, args);
        let read = own.at.map_or(rest.len(), |at| rest.len().min(at + 1));
        // Code that a command writes: all of it, the name of a program in it, or any part that comes from another
        // machine.
        let written = |i: usize, w: &Word| {
            let code = if own.code && own.at == Some(i) {
                Some(w.text.as_str())
            } else {
                re!("(?s)^-[^=]*=(.*)$")
                    .captures(&w.text)
                    .and_then(|c| c.get(1))
                    .map(|m| m.as_str())
            };
            w.sub
                && code.is_some_and(|code| {
                    re!("(?s)^[{s}]*(?:\\$\\(|`).*(?:\\)|`)[{s}]*$").is_match(code)
                        || downloads_in(&all[w.from..w.to])
                        || (shell && names_program_by_output(code))
                })
        };
        if rest[..read]
            .iter()
            .enumerate()
            .any(|(i, w)| w.proc || written(i, w))
        {
            return Some(PIPE);
        }
        if !own.found
            && (piped || cmd.here.iter().any(|w| w.sub) || cmd.from.iter().any(|w| w.proc))
        {
            return Some(PIPE);
        }
        let inner = launched(prog, args);
        if let Some(why) = self.lines(inner.iter().map(String::as_str), piped, depth) {
            return Some(why);
        }
        let here = cmd.here.iter().map(|w| w.text.as_str());
        if shell {
            return self.lines(here, piped, depth);
        }
        let document = (!own.found && !cmd.doc.is_empty()).then(|| document_in(cmd.doc));
        let texts = code_of(prog, args, &own).into_iter().chain(here);
        self.codes(texts.chain(document), depth)
    }

    /// Why code in a programming language is catastrophic: it holds one of those commands, as it stands, as a list of
    /// words, or in a string.
    pub(super) fn code(&mut self, code: &str, depth: u32) -> Option<Why> {
        if !self.take(code) || depth > MAX_DEPTH {
            return Some(NESTED);
        }
        // The whole text with the marks around strings and lists taken out, so `["rm", "-rf", "x"]` reads as a
        // command. A "|" between two names is an operator here, so a pipe counts only inside a string.
        let flat = re!("\\\\[nrt]|[\"'`()\\[\\]{},\\\\]").replace_all(code, " ");
        if let Some(why) = fatal_words(code).or_else(|| fatal_words(&flat)) {
            return Some(why);
        }
        // Then each string as a command line of its own. A quote with no partner (an apostrophe in a comment) starts
        // none: a single or double quote closes on its own line, unless it is tripled.
        let bytes = code.as_bytes();
        // Up to where a kind of quote is known to have no partner.
        let mut none: HashMap<&str, usize> = HashMap::new();
        // Strings with only commas, opening brackets and names between them are also the words of one command
        // (`["rm", "--recursive"]`, `spawn("rm", ["--recursive"])`).
        let mut list: Vec<Word> = Vec::new();
        let (mut after, mut i) = (0, 0);
        while i < bytes.len() {
            let start = i;
            let quote = &bytes[i..=i];
            i += 1;
            if !matches!(quote, b"\"" | b"'" | b"`") {
                continue;
            }
            let triple = quote != b"`" && bytes[i..].starts_with(&[quote[0]; 2]);
            if triple {
                i += 2;
            }
            let mark = &code[start..i];
            if i <= none.get(mark).copied().unwrap_or(0) {
                continue;
            }
            let lines = triple || quote == b"`";
            let mut end = i;
            while end < bytes.len()
                && !bytes[end..].starts_with(mark.as_bytes())
                && (lines || bytes[end] != b'\n')
            {
                end += if bytes[end] == b'\\' { 2 } else { 1 };
            }
            if !bytes
                .get(end..)
                .is_some_and(|t| t.starts_with(mark.as_bytes()))
            {
                none.insert(mark, end);
                continue;
            }
            let text = unescape(&code[i..end]);
            let joins = re!("^[{s},\\[(A-Za-z0-9_.]*$").is_match(&code[after..start]);
            if !joins && let Some(why) = self.listed(&mut list, depth) {
                return Some(why);
            }
            if let Some(why) = self.line(&text, false, depth, None) {
                return Some(why);
            }
            list.push(Word {
                text,
                quoted_at: Some(0),
                ..Word::default()
            });
            after = end + mark.len();
            i = after;
        }
        self.listed(&mut list, depth)
    }

    /// Takes the strings that stood in one list, read as the words of one command.
    fn listed(&mut self, list: &mut Vec<Word>, depth: u32) -> Option<Why> {
        let words = std::mem::take(list);
        if words.len() < 2 {
            return None;
        }
        let cmd = Cmd {
            words,
            ..Cmd::default()
        };
        self.command(&cmd, &[], depth)
    }
}

/// The text of a string in code: `\n` and `\r` are line breaks, `\t` a space, any other escaped character itself.
fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n' | 'r') => out.push('\n'),
            Some('t') => out.push(' '),
            Some(c) => out.push(c),
            None => out.push('\\'),
        }
    }
    out
}

/// The programs that are catastrophic by their name, or with one of these options.
fn fatal_verb(prog: &str, args: &[&str]) -> Option<Why> {
    let any = |r: &Regex| args.iter().any(|a| r.is_match(a));
    match prog {
        "sudo" | "doas" => return Some(ROOT),
        "dd" => return Some(DD),
        "format-volume" | "clear-disk" => return Some(DISK),
        "format" | "format.com" => return any(re!("^[A-Za-z]:")).then_some(FORMAT),
        "remove-item" | "ri" => return any(re!("^-[Rr]")).then_some(RECURSE),
        "git" => return fatal_git(args),
        _ if is_mkfs(prog) => return Some(MKFS),
        _ => {}
    }
    if prog == "rm" {
        let has = |letter: &Regex, long| {
            args.iter()
                .any(|a| letter.is_match(a) || is_long(a, long, 1))
        };
        if has(re!("^-[A-Za-z]*[Rr]"), "recursive") && has(re!("^-[A-Za-z]*[Ff]"), "force") {
            return Some(RM);
        }
    }
    if matches!(prog, "rm" | "rmdir" | "rd" | "del" | "erase") {
        if any(re!("^-(?i-u:rec)")) {
            return Some(RECURSE);
        }
        let switches = re!("^(?:/[A-Za-z](?::[^/]*)?)+$");
        if prog != "rm" && args.iter().any(|a| switches.is_match(a) && has_switch_s(a)) {
            return Some(if prog.starts_with('r') { RD } else { DEL });
        }
    }
    None
}

fn fatal_git(args: &[&str]) -> Option<Why> {
    let from = |sub: &str| {
        let at = args.iter().position(|a| a.to_lowercase() == sub);
        at.map_or(&[][..], |at| &args[at + 1..])
    };
    let [hard, clean, push] = GIT_FATAL;
    if from("reset").iter().any(|a| is_long(a, "hard", 1)) {
        return Some(hard);
    }
    let forced = |a: &&str| re!("^-[A-Za-z]*[Ff]").is_match(a) || is_long(a, "force", 1);
    if from("clean").iter().any(forced) {
        return Some(clean);
    }
    from("push")
        .iter()
        .any(|a| re!("^-[a-z]*f").is_match(a) || a.starts_with("--forc") || a.starts_with('+'))
        .then_some(push)
}

// ---- tokens of the text as written --------------------------------------------------------------

/// The tokens of `cmd`, split at whitespace and honoring simple quotes, each with the offset just past it.
pub(super) fn token_spans(cmd: &str) -> impl Iterator<Item = (&str, usize)> {
    re!("\"([^\"]*)\"|'([^']*)'|([^{s}]+)")
        .captures_iter(cmd)
        .map(|c| {
            let text = c.get(1).or_else(|| c.get(2)).or_else(|| c.get(3));
            (
                text.map_or("", |m| m.as_str()),
                c.get(0).map_or(0, |m| m.end()),
            )
        })
}

/// The program of the text as written, and its index: leading `VAR=val` and a wrapper with its options are skipped.
/// For the check that stays beside the word check, where [`resolve_program`] finds the program.
pub(super) fn argv0(tokens: &[&str]) -> Option<(String, usize)> {
    let assignment = re!("^[A-Za-z_][A-Za-z0-9_]*=");
    let mut i = 0;
    while tokens.get(i).is_some_and(|t| assignment.is_match(t)) {
        i += 1;
    }
    while tokens.get(i).is_some_and(|t| is_wrapper(&base_name(t))) {
        i += 1;
        while tokens
            .get(i)
            .is_some_and(|t| assignment.is_match(t) || t.starts_with('-'))
        {
            i += 1;
        }
    }
    tokens.get(i).map(|t| (base_name(t), i))
}
