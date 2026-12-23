// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/exec_policy.ts` (ADR-0066, ADR-0067): the shell command classifier, the verdict for a
//! classified call, the managed clamp and the omp approval form answer. A command that is not known to be safe is
//! risky; a managed denylist or a store that cannot be read never auto-allows.
//!
//! The patterns are the TS ones with JS classes spelled out (`\s`, ASCII `\b` and `\w`, ASCII-only `i` folding).
//! The `regex` crate has no lookahead, so the `rm -rf` pattern is split into its conditions (`rm_force_delete`).

use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use crate::fsread::{FileRead, read_bounded};
use crate::json::Value;
use crate::jsutil::{Json, WS_CLASS, js_trim, os_home_dir};
use crate::managed_config::{ManagedExecPolicy, PolicyList, RiskTier, managed_config, truthy};

/// The longest command that is analysed; a longer one is never auto-allowed or pinned.
const MAX_COMMAND_BYTES: usize = 64 * 1024;

/// The most pipes into an interpreter that are looked at one by one, since each reads on into the text after it;
/// past this many the input counts as code.
const MAX_CHECKED_PIPES: usize = 64;

/// A regex built once. `{s}` in the pattern is the body of JS `\s`, for use inside `[...]`.
macro_rules! re {
    ($pattern:literal) => {{
        static RE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(&$pattern.replace("{s}", WS_CLASS)).expect("constant pattern")
        });
        &*RE
    }};
}

// ---- types --------------------------------------------------------------------------------------

/// The answer the user gave the approval dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
pub enum ExecChoice {
    /// Approve this call only.
    AllowOnce,
    /// Approve matching calls for the rest of the turn (held in memory by the caller).
    AllowTurn,
    /// Approve and auto-allow this program from now on.
    AllowProgram,
    /// Auto-allow all exec.
    Danger,
    /// Block.
    Deny,
}

impl ExecChoice {
    /// The TS string literal.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AllowOnce => "allow-once",
            Self::AllowTurn => "allow-turn",
            Self::AllowProgram => "allow-program",
            Self::Danger => "danger",
            Self::Deny => "deny",
        }
    }
}

impl std::str::FromStr for ExecChoice {
    type Err = ();
    fn from_str(s: &str) -> Result<Self, ()> {
        [
            Self::AllowOnce,
            Self::AllowTurn,
            Self::AllowProgram,
            Self::Danger,
            Self::Deny,
        ]
        .into_iter()
        .find(|c| c.as_str() == s)
        .ok_or(())
    }
}

/// What happens to a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
pub enum ExecVerdict {
    /// Runs unasked.
    Allow,
    /// Goes to the user.
    Prompt,
    /// Refused (nobody to ask).
    Block,
}

impl ExecVerdict {
    /// The TS string literal.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Prompt => "prompt",
            Self::Block => "block",
        }
    }
}

/// Safe or risky.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
pub enum ExecRisk {
    /// Read only: auto-approved.
    Safe,
    /// Gated.
    Risky,
}

impl ExecRisk {
    /// The TS string literal.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Safe => "safe",
            Self::Risky => "risky",
        }
    }
}

/// The user's standing choices (`~/.omp/lucid-exec.json`), after [`clamp_exec`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "plain data mirrored from the TS interface"
)]
pub struct ExecStore {
    /// Allow all exec.
    pub danger_mode: bool,
    /// Programs auto-allowed.
    pub allow_programs: Vec<String>,
    /// Programs that may never be auto-allowed (the managed denylist).
    pub deny_programs: Vec<String>,
    /// The managed denylist cannot be read, so nothing is auto-allowed. Set by [`clamp_exec`], never saved.
    pub managed_unreadable: bool,
}

/// The classification of one command. `Debug` leaves out the key and reason, which quote the command.
#[derive(Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the TS `ExecClass` object")]
pub struct ExecClass {
    /// Safe or risky.
    pub risk: ExecRisk,
    /// The graded tier the loop dial reads.
    pub tier: RiskTier,
    /// The program a standing allow pins; `None` for a compound or unreadable command.
    pub key: Option<String>,
    /// Catastrophic: no standing allow silences it.
    pub always_prompt: bool,
    /// Why, for the dialog and the audit log.
    pub reason: String,
}

impl fmt::Debug for ExecClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExecClass")
            .field("risk", &self.risk)
            .field("tier", &self.tier)
            .field("always_prompt", &self.always_prompt)
            .finish_non_exhaustive()
    }
}

impl ExecClass {
    fn risky(tier: RiskTier, key: Option<String>, reason: impl Into<String>) -> Self {
        Self {
            risk: ExecRisk::Risky,
            tier,
            key,
            always_prompt: false,
            reason: reason.into(),
        }
    }

    fn safe(key: String, reason: impl Into<String>) -> Self {
        Self {
            risk: ExecRisk::Safe,
            tier: RiskTier::T0,
            key: Some(key),
            always_prompt: false,
            reason: reason.into(),
        }
    }
}

// ---- the classifier -----------------------------------------------------------------------------

const SAFE_PROGRAMS: &[&str] = &[
    "ls", "cat", "head", "tail", "grep", "egrep", "fgrep", "rg", "ag", "pwd", "echo", "printf",
    "wc", "which", "type", "file", "stat", "true", "false", "dirname", "basename", "realpath",
    "readlink", "date", "whoami", "id", "uname", "hostname", "df", "du", "tree", "env", "find",
    "sort",
];

/// `git` subcommands treated as read only.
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

const REACH_OUT: &[&str] = &[
    "curl", "wget", "nc", "ncat", "netcat", "scp", "sftp", "rsync", "telnet", "ftp",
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
const LOCAL_MUTATE: &[&str] = &[
    "mkdir", "touch", "ln", "cp", "mv", "tee", "sed", "awk", "patch",
];

/// `officecli` subcommands (ADR-0306): tier and why.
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

/// The text up to the first pipe or list operator.
fn segment(s: &str) -> &str {
    &s[..s.find(['|', ';', '&']).unwrap_or(s.len())]
}

/// `(^|\s)rm\b(?=[^|;&]*\s-)[^|;&]*\b(?:-[a-z]*r[a-z]*f|-[a-z]*f[a-z]*r|(?=[^|;&]*\s-[a-z]*r)(?=[^|;&]*\s-[a-z]*f))`.
/// An earlier `rm` of a segment sees everything a later one sees, so each segment is tested once.
fn rm_force_delete(s: &str) -> bool {
    let mut tested_to = 0;
    for m in re!("(?:^|[{s}])[Rr][Mm](?-u:\\b)").find_iter(s) {
        if m.end() < tested_to {
            continue;
        }
        let rest = segment(&s[m.end()..]);
        tested_to = m.end() + rest.len();
        // From the `m` of `rm`, so `\b` sees the character before a `-`.
        let from_m = &s[m.end() - 1..tested_to];
        let flags = re!("[{s}]-").is_match(rest)
            && re!("(?-u:\\b)-[A-Za-z]*(?:[Rr][A-Za-z]*[Ff]|[Ff][A-Za-z]*[Rr])").is_match(from_m);
        let both =
            re!("[{s}]-[A-Za-z]*[Rr]").is_match(rest) && re!("[{s}]-[A-Za-z]*[Ff]").is_match(rest);
        if flags || both {
            return true;
        }
    }
    false
}

/// The catastrophic (T4) pattern `s` matches, as its reason.
fn catastrophic_match(s: &str) -> Option<&'static str> {
    if re!("(?:^|[{s}])(?i-u:sudo|doas)(?-u:\\b)").is_match(s) {
        return Some("runs as root (sudo/doas)");
    }
    if rm_force_delete(s) {
        return Some("recursive force-delete (rm -rf)");
    }
    let pipe = re!(
        "\\|[{s}]*(?:(?i-u:sudo)[{s}]+)?(?i-u:sh|bash|zsh|dash|ksh|python[0-9.]*|node|perl|ruby)(?-u:\\b)"
    );
    if pipe.is_match(s) && !pipes_only_data(s) {
        return Some("pipes downloaded code into an interpreter");
    }
    let rest: [(&Regex, &str); 12] = [
        (re!("(?:^|[{s}])(?i-u:dd)(?-u:\\b)"), "raw disk write (dd)"),
        (
            re!("(?:^|[{s}])(?i-u:mkfs)(?-u:\\b)"),
            "formats a filesystem (mkfs)",
        ),
        (
            re!(
                ":[{s}]*\\([{s}]*\\)[{s}]*\\{[{s}]*:[{s}]*\\|[{s}]*:[{s}]*&[{s}]*\\}[{s}]*;[{s}]*:"
            ),
            "fork bomb",
        ),
        (
            re!(
                "(?:^|[{s}])(?i-u:git)(?-u:\\b)[^|;&]*(?-u:\\b)(?i-u:reset)(?-u:\\b)[^|;&]*(?i-u:--hard)"
            ),
            "git reset --hard (discards work)",
        ),
        (
            re!(
                "(?:^|[{s}])(?i-u:git)(?-u:\\b)[^|;&]*(?-u:\\b)(?i-u:clean)(?-u:\\b)[^|;&]*[{s}]-[A-Za-z]*[Ff]"
            ),
            "git clean -f (deletes untracked files)",
        ),
        (
            re!(
                "(?:^|[{s}])(?i-u:git)(?-u:\\b)[^|;&]*(?-u:\\b)(?i-u:push)(?-u:\\b)[^|;&]*(?:(?i-u:--force(?:-with-lease)?)|[{s}]-[Ff](?-u:\\b))"
            ),
            "git push --force (rewrites remote history)",
        ),
        (
            re!("(?:^|[{s}])(?i-u:del|erase)(?-u:\\b)[^|;&]*[{s}]/[Ss](?-u:\\b)"),
            "recursive delete (del /s)",
        ),
        (
            re!("(?:^|[{s}])(?i-u:rd|rmdir)(?-u:\\b)[^|;&]*[{s}]/[Ss](?-u:\\b)"),
            "recursive directory delete (rd /s)",
        ),
        (
            re!("(?:^|[{s}])(?i-u:remove-item|ri)(?-u:\\b)[^|;&]*[{s}]-[Rr][A-Za-z]*(?-u:\\b)"),
            "recursive delete (Remove-Item -Recurse)",
        ),
        (
            re!(
                "(?:^|[{s}])(?i-u:rm|rmdir|rd|del|erase)(?-u:\\b)[^|;&]*[{s}]-(?i-u:rec)[A-Za-z]*(?-u:\\b)"
            ),
            "recursive delete (Remove-Item -Recurse)",
        ),
        (
            re!("(?:^|[{s}])(?i-u:format(?:\\.com)?)[{s}]+[A-Za-z]:"),
            "formats a drive (format)",
        ),
        (
            re!("(?:^|[{s}])(?i-u:format-volume|clear-disk)(?-u:\\b)"),
            "formats or wipes a disk",
        ),
    ];
    rest.iter()
        .find(|(r, _)| r.is_match(s))
        .map(|(_, why)| *why)
}

/// The command a launcher (`bash -c`, `cmd /c`, `powershell -Command`) would run.
fn launcher_payload(prog: &str, rest: &[&str]) -> Option<String> {
    if matches!(prog, "sh" | "bash" | "zsh" | "dash" | "ksh" | "fish") {
        let flag = re!("^-[A-Za-z]*[Cc][A-Za-z]*$");
        let i = rest.iter().position(|t| flag.is_match(t))?;
        return rest.get(i + 1).map(|t| (*t).to_owned());
    }
    if prog == "cmd" {
        let i = rest
            .iter()
            .position(|t| t.eq_ignore_ascii_case("/c") || t.eq_ignore_ascii_case("/k"))?;
        return Some(rest[i + 1..].join(" "));
    }
    if prog == "powershell" || prog == "pwsh" {
        // -e, -ec and every prefix of -EncodedCommand from -en.
        let encoded = |t: &&str| {
            let t = t.to_ascii_lowercase();
            t == "-e" || t == "-ec" || (t.len() >= 3 && "-encodedcommand".starts_with(&t))
        };
        if let Some(i) = rest.iter().position(encoded) {
            return Some(utf16le_from_base64(
                rest.get(i + 1).copied().unwrap_or_default(),
            ));
        }
        return Some(rest.join(" "));
    }
    None
}

/// `Buffer.from(s, "base64").toString("utf16le")`: either alphabet, other characters skipped, stops at `=`.
fn utf16le_from_base64(s: &str) -> String {
    let mut bytes = Vec::with_capacity(s.len() / 4 * 3);
    let (mut bits, mut count) = (0u32, 0u32);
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

/// The catastrophic pattern `raw` matches: the raw text, then each command segment with its program resolved to a
/// bare name, then what a launcher would run.
fn catastrophic_in(raw: &str, depth: u8) -> Option<&'static str> {
    if let Some(why) = catastrophic_match(raw) {
        return Some(why);
    }
    if depth > 4 {
        return None;
    }
    for seg in raw.split([';', '&', '|', '\r', '\n']) {
        let spans: Vec<(&str, usize)> = token_spans(seg).collect();
        let texts: Vec<&str> = spans.iter().map(|s| s.0).collect();
        let Some((prog, at)) = argv0(&texts).filter(|(p, _)| !p.is_empty()) else {
            continue;
        };
        if let Some(why) = catastrophic_match(&format!("{prog}{}", &seg[spans[at].1..])) {
            return Some(why);
        }
        if let Some(payload) = launcher_payload(&prog, &texts[at + 1..])
            && let Some(why) = catastrophic_in(&payload, depth + 1)
        {
            return Some(why);
        }
    }
    None
}

/// Every pipe into an interpreter hands it its program some other way, so what arrives on stdin is data
/// (ADR-0610).
fn pipes_only_data(cmd: &str) -> bool {
    let into = re!(
        "\\|[{s}]*(?:(?i-u:sudo)[{s}]+)?((?i-u:sh|bash|zsh|dash|ksh|python[0-9.]*|node|perl|ruby))(?-u:\\b)"
    );
    for (checked, m) in into.captures_iter(cmd).enumerate() {
        if checked == MAX_CHECKED_PIPES {
            return false;
        }
        let end = m.get(0).map_or(cmd.len(), |g| g.end());
        let mut open = true;
        // Read on demand, so a pipe costs only the words that decide it.
        let words = token_spans(&cmd[end..])
            .map_while(move |(text, _)| {
                if !open || matches!(text, "|" | "||" | "&&" | ";" | "&") {
                    return None;
                }
                // A trailing quote closes the string this pipe sits in (`bash -lc 'curl x | sh'`), along with
                // one backslash before it.
                let cut = text.trim_end_matches(['"', '\'', '`', ')']);
                let word = if cut.len() < text.len() {
                    cut.strip_suffix('\\').unwrap_or(cut)
                } else {
                    text
                };
                open = word.len() == text.len() && !text.ends_with([';', '|', '&']);
                Some(word)
            })
            .filter(|word| !word.is_empty())
            .fuse();
        if !has_own_program(&m[1].to_lowercase(), words) {
            return false;
        }
    }
    true
}

/// Whether an interpreter run with `args` takes its program from an argument rather than stdin.
fn has_own_program<'a>(prog: &str, mut args: impl Iterator<Item = &'a str>) -> bool {
    let shell = matches!(prog, "sh" | "bash" | "zsh" | "dash" | "ksh");
    let python = prog.starts_with("python");
    let code_flag = if shell {
        re!("^-[A-Za-z]*[Cc][A-Za-z]*$")
    } else if python {
        re!("^-[A-Za-z]*[CcMm][A-Za-z]*$")
    } else if prog == "node" {
        re!("^(?:-[A-Za-z]*[EePp][A-Za-z]*|(?i-u:--eval|--print))$")
    } else {
        re!("^-[A-Za-z]*[Ee][A-Za-z]*$")
    };
    let takes_value = if shell {
        re!("^[-+]o$")
    } else if python {
        re!("^-[WXQ]$")
    } else if prog == "node" {
        re!("^(?:-r|--require|--import|--loader|--experimental-loader)$")
    } else {
        re!("^-[IrM]$")
    };
    // Code built at run time is as unknown as stdin.
    let evaluates_input = if shell {
        re!("\\$\\(|`|(?-u:\\b)eval(?-u:\\b)|(?-u:\\b)source(?-u:\\b)|(?:^|[{s}])\\.[{s}]")
    } else {
        re!("\\$\\(|`|(?-u:\\b)exec[{s}]*\\(|(?-u:\\b)eval(?-u:\\b)")
    };
    while let Some(a) = args.next() {
        if a == "-" || (shell && re!("^-[A-Za-z]*[Ss][A-Za-z]*$").is_match(a)) {
            return false;
        }
        if python && re!("^-m[A-Za-z0-9_.]+$").is_match(a) {
            return true;
        }
        if code_flag.is_match(a) {
            if python && a.contains(['m', 'M']) && !a.contains(['c', 'C']) {
                return true;
            }
            return args
                .next()
                .is_some_and(|code| !evaluates_input.is_match(code));
        }
        if takes_value.is_match(a) {
            args.next();
            continue;
        }
        if !a.starts_with('-') && !a.starts_with('+') {
            return true;
        }
    }
    false
}

/// The whitespace separated tokens of `cmd`, honoring simple quotes, each with the offset just past it.
fn token_spans(cmd: &str) -> impl Iterator<Item = (&str, usize)> {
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

/// Basename without `.exe`, lowercased.
fn base(token: &str) -> String {
    let name = token.rsplit(['/', '\\']).next().unwrap_or_default();
    let stem = name
        .len()
        .checked_sub(4)
        .and_then(|at| name.split_at_checked(at))
        .filter(|(_, ext)| ext.eq_ignore_ascii_case(".exe"))
        .map_or(name, |(stem, _)| stem);
    stem.to_lowercase()
}

/// The real program and its index: `VAR=val` assignments and `env`, `nice`, `time` wrappers are stripped.
fn argv0(tokens: &[&str]) -> Option<(String, usize)> {
    let assignment = re!("^[A-Za-z_][A-Za-z0-9_]*=");
    let mut i = 0;
    while tokens.get(i).is_some_and(|t| assignment.is_match(t)) {
        i += 1;
    }
    while tokens.get(i).is_some_and(|t| {
        matches!(
            base(t).as_str(),
            "env" | "command" | "nice" | "time" | "nohup" | "stdbuf" | "setsid" | "exec"
        )
    }) {
        i += 1;
        while tokens
            .get(i)
            .is_some_and(|t| assignment.is_match(t) || t.starts_with('-'))
        {
            i += 1;
        }
    }
    tokens.get(i).map(|t| (base(t), i))
}

/// Classifies a shell command into risk, tier, pin key and the catastrophic flag.
pub fn classify_command(cmd: &str) -> ExecClass {
    let raw = js_trim(cmd);
    if raw.is_empty() {
        return ExecClass::risky(RiskTier::T3, None, "empty/unparseable command");
    }
    let tokens: Vec<&str> = token_spans(raw).map(|s| s.0).collect();
    let program = argv0(&tokens);

    // The program is still named, so the managed denylist applies to it.
    if raw.len() > MAX_COMMAND_BYTES {
        return ExecClass {
            always_prompt: true,
            ..ExecClass::risky(
                RiskTier::T4,
                program.map(|p| p.0),
                "command too long to analyse",
            )
        };
    }

    // Catastrophic patterns win over everything.
    if let Some(why) = catastrophic_in(raw, 0) {
        return ExecClass {
            always_prompt: true,
            ..ExecClass::risky(RiskTier::T4, program.map(|p| p.0), why)
        };
    }

    // Compound or write-capable.
    if raw.contains(['|', ';', '&', '`', '>']) || raw.contains("$(") || raw.contains("<(") {
        return ExecClass::risky(RiskTier::T3, None, "compound or redirecting command");
    }

    let Some((prog, at)) = program.filter(|(p, _)| !p.is_empty()) else {
        return ExecClass::risky(RiskTier::T3, None, "no resolvable program");
    };
    classify_program(raw, &tokens, prog, at)
}

fn classify_program(raw: &str, tokens: &[&str], prog: String, at: usize) -> ExecClass {
    let subcommand = |from: usize| {
        tokens
            .iter()
            .skip(from)
            .find(|t| !t.starts_with('-'))
            .map_or_else(String::new, |t| t.to_lowercase())
    };
    if prog == "git" {
        // The TS looks for the exact token `git`, so for `/usr/bin/git` the first token is the subcommand.
        let sub = subcommand(tokens.iter().position(|t| *t == "git").map_or(0, |i| i + 1));
        if GIT_READONLY.contains(&sub.as_str()) {
            return ExecClass::safe(prog, format!("read-only git {sub}"));
        }
        let tier = if matches!(
            sub.as_str(),
            "push" | "pull" | "clone" | "remote" | "submodule"
        ) {
            RiskTier::T2
        } else {
            RiskTier::T1
        };
        let shown = if sub.is_empty() { "(subcommand)" } else { &sub };
        return ExecClass::risky(tier, Some(prog), format!("git {shown} may mutate the repo"));
    }

    if prog == "officecli" {
        let sub = subcommand(at + 1);
        if let Some((_, tier, why)) = OFFICECLI_SUBS.iter().find(|s| s.0 == sub) {
            let risk = if *tier == RiskTier::T0 {
                ExecRisk::Safe
            } else {
                ExecRisk::Risky
            };
            return ExecClass {
                risk,
                ..ExecClass::risky(*tier, Some(prog), format!("officecli {sub}: {why}"))
            };
        }
    }

    if SAFE_PROGRAMS.contains(&prog.as_str()) {
        let writes = match prog.as_str() {
            "find" => {
                re!("(?:^|[{s}])-(?:delete|exec|execdir|ok|okdir|fprint|fprintf|fls)(?-u:\\b)")
                    .is_match(raw)
            }
            "sort" => re!("(?:^|[{s}])(?:-o|--output)(?-u:\\b)").is_match(raw),
            _ => false,
        };
        if writes {
            let tier = if prog == "find" {
                RiskTier::T3
            } else {
                RiskTier::T1
            };
            let reason = format!("{prog} with a writing/executing flag");
            return ExecClass::risky(tier, Some(prog), reason);
        }
        let reason = format!("read-only {prog}");
        return ExecClass::safe(prog, reason);
    }

    let reason = format!("{prog} is not a known read-only command");
    ExecClass::risky(risky_tier(&prog, raw), Some(prog), reason)
}

/// The tier of a risky single program; an unknown one is T3.
fn risky_tier(prog: &str, raw: &str) -> RiskTier {
    let package_manager = re!(
        "^(?:npm|pnpm|yarn|pip|pip3|pipx|apt|apt-get|yum|dnf|brew|gem|cargo|go|bundle|composer)$"
    );
    let package_change =
        re!("(?-u:\\b)(?:install|add|upgrade|update|i|get|remove|uninstall)(?-u:\\b)");
    if REACH_OUT.contains(&prog) || (package_manager.is_match(prog) && package_change.is_match(raw))
    {
        RiskTier::T2
    } else if DESTRUCTIVE.contains(&prog) {
        RiskTier::T3
    } else if LOCAL_MUTATE.contains(&prog) {
        RiskTier::T1
    } else {
        RiskTier::T3
    }
}

/// The `eval` tool runs arbitrary code: risky, pinnable as `eval`.
pub fn classify_eval() -> ExecClass {
    ExecClass::risky(
        RiskTier::T3,
        Some("eval".to_owned()),
        "eval executes arbitrary code",
    )
}

// ---- the unattended loop dial -------------------------------------------------------------------

/// A command or tool type the dial matrix has a row for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
pub enum DialType {
    /// Shell commands.
    Shell,
    /// File edits.
    Edit,
    /// Deletes.
    Delete,
    /// Web fetches.
    WebFetch,
    /// Web searches.
    WebSearch,
    /// Subagents.
    Subagent,
}

impl DialType {
    /// Every row (`DIAL_TYPES`).
    pub const ALL: [Self; 6] = [
        Self::Shell,
        Self::Edit,
        Self::Delete,
        Self::WebFetch,
        Self::WebSearch,
        Self::Subagent,
    ];

    /// The TS string literal.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Shell => "shell",
            Self::Edit => "edit",
            Self::Delete => "delete",
            Self::WebFetch => "web-fetch",
            Self::WebSearch => "web-search",
            Self::Subagent => "subagent",
        }
    }

    /// The intrinsic tier (`TOOL_TYPE_TIER`); a real shell call carries its own.
    pub fn tier(self) -> RiskTier {
        match self {
            Self::Edit => RiskTier::T1,
            Self::Delete => RiskTier::T3,
            Self::Shell | Self::WebFetch | Self::WebSearch | Self::Subagent => RiskTier::T2,
        }
    }
}

/// The configured dial rows.
pub type LoopDial = BTreeMap<DialType, RiskTier>;

/// Whether an unattended call runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
pub enum LoopVerdict {
    /// Runs.
    Auto,
    /// Refused.
    Block,
}

/// Auto when `tier` is within the dial; an absent dial is T0, and T4 runs only under a T4 dial (ADR-0639).
///
/// This reads the tier only: a caller checks [`managed_denied`] first and blocks on it.
pub fn loop_verdict(dial_max: Option<RiskTier>, tier: RiskTier) -> LoopVerdict {
    if tier <= dial_max.unwrap_or(RiskTier::T0) {
        LoopVerdict::Auto
    } else {
        LoopVerdict::Block
    }
}

/// A dial row tightened by the managed loop ceiling; an absent row is T0.
pub fn clamp_dial_row(row: Option<RiskTier>, managed_max: Option<RiskTier>) -> RiskTier {
    let row = row.unwrap_or(RiskTier::T0);
    managed_max.map_or(row, |max| row.min(max))
}

// ---- verdict and approval asks ------------------------------------------------------------------

/// The circumstances of a call.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the TS options object")]
pub struct ExecOpts {
    /// No human to ask: a gate blocks instead of prompting.
    pub unattended: bool,
    /// The user allowed this turn.
    pub turn_allowed: bool,
}

fn pinned_in(key: Option<&str>, list: &[String]) -> bool {
    key.is_some_and(|k| !k.is_empty() && list.iter().any(|p| p == k))
}

/// Whether the managed policy refuses `cls` whatever the user or a dial allows: its program is on the denylist, or
/// the denylist cannot be read.
pub fn managed_denied(store: &ExecStore, cls: &ExecClass) -> bool {
    store.managed_unreadable || pinned_in(cls.key.as_deref(), &store.deny_programs)
}

/// The verdict for a classified call.
pub fn exec_verdict(store: &ExecStore, cls: &ExecClass, opts: ExecOpts) -> ExecVerdict {
    let gate = if opts.unattended {
        ExecVerdict::Block
    } else {
        ExecVerdict::Prompt
    };
    if store.managed_unreadable {
        return gate;
    }
    if cls.risk == ExecRisk::Safe {
        return ExecVerdict::Allow;
    }
    // A managed denylisted program beats danger mode and pins.
    if pinned_in(cls.key.as_deref(), &store.deny_programs) {
        return gate;
    }
    // Danger mode is full auto, catastrophic commands included (ADR-0639).
    if store.danger_mode {
        return ExecVerdict::Allow;
    }
    if cls.always_prompt {
        return gate;
    }
    if opts.turn_allowed || pinned_in(cls.key.as_deref(), &store.allow_programs) {
        return ExecVerdict::Allow;
    }
    gate
}

/// Whether a tool name is one of omp's exec tools (`EXEC_TOOLS`).
pub fn is_exec_tool(name: &str) -> bool {
    re!("(?-u:\\b)(?:bash|eval|shell|execute|terminal)(?-u:\\b)").is_match(name)
}

/// The lowercased names a permission ask goes by: the tool call's kind, title and name, plus request-level tool
/// names.
pub fn ask_tool_name(tool_call: &Value, request_tools: &[&Value]) -> String {
    ["kind", "title", "name", "toolName"]
        .iter()
        .filter_map(|k| tool_call.get(k))
        .chain(request_tools.iter().copied())
        .filter_map(Value::as_str)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// The command an exec call will run, from its `rawInput`; `code`, `source` and `input` count only on an exec tool.
pub fn exec_command(tool_call: &Value, tool_name: &str) -> Option<String> {
    let input = tool_call
        .get("rawInput")
        .filter(|v| !matches!(v, Value::Null))
        .or_else(|| tool_call.get("input"))?;
    let keys: &[&str] = if is_exec_tool(tool_name) {
        &["command", "cmd", "script", "code", "source", "input"]
    } else {
        &["command", "cmd", "script"]
    };
    keys.iter()
        .filter_map(|k| input.get(k).and_then(Value::as_str))
        .map(js_trim)
        .find(|v| !v.is_empty())
        .map(str::to_owned)
}

/// The class of an exec permission ask, or `None` when it is not one.
fn classify_ask(tool_call: &Value, request_tools: &[&Value]) -> Option<ExecClass> {
    let name = ask_tool_name(tool_call, request_tools);
    let command = exec_command(tool_call, &name);
    if command.is_none() && !is_exec_tool(&name) {
        return None;
    }
    Some(if re!("(?-u:\\b)eval(?-u:\\b)").is_match(&name) {
        classify_eval()
    } else {
        classify_command(command.as_deref().unwrap_or(&name))
    })
}

/// The floor a lane's session grant does not cross: why the ask must reach a human, or `None` when it is not an
/// exec ask or may run unasked.
pub fn exec_floor(
    tool_call: &Value,
    store: &ExecStore,
    request_tools: &[&Value],
) -> Option<String> {
    let cls = classify_ask(tool_call, request_tools)?;
    let strict = ExecStore {
        danger_mode: false,
        ..store.clone()
    };
    let turn = ExecOpts {
        unattended: false,
        turn_allowed: true,
    };
    (exec_verdict(&strict, &cls, turn) != ExecVerdict::Allow).then_some(cls.reason)
}

/// The part of the floor Fleet full auto mode keeps: a program the organization denies (ADR-0611).
pub fn exec_managed_deny(
    tool_call: &Value,
    store: &ExecStore,
    request_tools: &[&Value],
) -> Option<String> {
    let cls = classify_ask(tool_call, request_tools)?;
    if !managed_denied(store, &cls) {
        return None;
    }
    Some(if store.managed_unreadable {
        "your organization's exec policy cannot be read".to_owned()
    } else {
        format!(
            "{} is denied by your organization's policy",
            cls.key.unwrap_or_default()
        )
    })
}

/// The affirmative option of omp's approval form, or `None` for a form that is not an approval.
pub fn elicitation_approval<'a>(options: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let yes = re!("(?-u:\\b)(?i-u:approve|allow|yes|proceed|accept)(?-u:\\b)");
    options.into_iter().find(|o| yes.is_match(o))
}

/// The response to omp's form elicitation; omp reads anything but an explicit accept as a denial.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
pub enum ElicitationAnswer {
    /// Accept, choosing this offered option.
    Accept(String),
    /// Decline.
    Decline,
}

impl ElicitationAnswer {
    /// The wire shape: `{action: "accept", content: {value}}` or `{action: "decline"}`.
    pub fn to_value(&self) -> Value {
        let text = |s: &str| Value::String(s.to_owned());
        match self {
            Self::Accept(value) => Value::Object(vec![
                ("action".to_owned(), text("accept")),
                (
                    "content".to_owned(),
                    Value::Object(vec![("value".to_owned(), text(value))]),
                ),
            ]),
            Self::Decline => Value::Object(vec![("action".to_owned(), text("decline"))]),
        }
    }
}

/// The option strings omp offered, from `requestedSchema.properties.value.enum`.
pub fn elicitation_options(params: &Value) -> Vec<String> {
    ["requestedSchema", "properties", "value", "enum"]
        .iter()
        .try_fold(params, |v, key| v.get(key))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}

/// Accepts the affirmative option of an approval form (a redundant inner gate, after our own allowed the call).
pub fn elicitation_answer(params: &Value) -> ElicitationAnswer {
    let options = elicitation_options(params);
    elicitation_approval(options.iter().map(String::as_str))
        .map_or(ElicitationAnswer::Decline, |v| {
            ElicitationAnswer::Accept(v.to_owned())
        })
}

// ---- store updates, the managed ceiling, persistence --------------------------------------------

/// Keeps the first of each value, in order (a JS `Set`).
fn unique(list: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = HashSet::new();
    list.into_iter()
        .filter(|x| seen.insert(x.clone()))
        .collect()
}

/// A new store with the user's choice folded in; a catastrophic or compound command is never pinned.
pub fn apply_exec_choice(store: &ExecStore, cls: &ExecClass, choice: ExecChoice) -> ExecStore {
    let mut next = ExecStore {
        allow_programs: unique(store.allow_programs.iter().cloned()),
        ..store.clone()
    };
    match choice {
        ExecChoice::AllowProgram if !cls.always_prompt => {
            if let Some(key) = cls.key.as_ref().filter(|k| !k.is_empty())
                && !next.allow_programs.contains(key)
            {
                next.allow_programs.push(key.clone());
            }
        }
        ExecChoice::Danger => next.danger_mode = true,
        _ => {}
    }
    next
}

/// The user's store tightened by the managed ceiling: denylisted programs leave the allow list and are pinned to
/// prompt, and `disableDangerMode` ends allow-all. A denylist that cannot be read allows nothing.
pub fn clamp_exec(store: &ExecStore, managed: Option<&ManagedExecPolicy>) -> ExecStore {
    let Some(managed) = managed else {
        return store.clone();
    };
    let norm = |p: &String| js_trim(p).to_lowercase();
    let denied: Vec<String> = match &managed.denylist {
        PolicyList::Unset => Vec::new(),
        PolicyList::Strings(list) => list.iter().map(norm).filter(|p| !p.is_empty()).collect(),
        PolicyList::Malformed => {
            return ExecStore {
                danger_mode: false,
                allow_programs: Vec::new(),
                deny_programs: store.deny_programs.clone(),
                managed_unreadable: true,
            };
        }
    };
    ExecStore {
        danger_mode: !managed.disable_danger_mode && store.danger_mode,
        allow_programs: unique(
            store
                .allow_programs
                .iter()
                .map(norm)
                .filter(|p| !denied.contains(p)),
        ),
        deny_programs: unique(
            store
                .deny_programs
                .iter()
                .map(norm)
                .chain(denied.iter().cloned()),
        ),
        managed_unreadable: store.managed_unreadable,
    }
}

/// `~/.omp/lucid-exec.json`.
pub fn default_exec_path() -> Option<PathBuf> {
    Some(os_home_dir()?.join(".omp").join("lucid-exec.json"))
}

/// Reads the store. A missing, unreadable or mistyped file is the empty store, so risky calls prompt.
pub fn load_exec(path: &Path) -> ExecStore {
    let FileRead::Text { text, .. } = read_bounded(path) else {
        return ExecStore::default();
    };
    Value::parse(&text)
        .ok()
        .and_then(|v| store_from(&v))
        .unwrap_or_default()
}

fn store_from(v: &Value) -> Option<ExecStore> {
    if !v.is_object() {
        return None;
    }
    let list = |key: &str| match PolicyList::from_value(v.get(key)) {
        PolicyList::Unset => Some(Vec::new()),
        PolicyList::Strings(programs) => Some(programs),
        PolicyList::Malformed => None,
    };
    Some(ExecStore {
        danger_mode: truthy(v.get("dangerMode")),
        allow_programs: list("allowPrograms")?,
        deny_programs: list("denyPrograms")?,
        managed_unreadable: false,
    })
}

/// Writes the store by temp file and rename. Best effort: a failed write never breaks a turn.
pub fn save_exec(path: &Path, store: &ExecStore) {
    let list = |v: &[String]| Json::Arr(v.iter().map(|x| Json::Str(x.clone())).collect());
    let mut members = vec![
        ("dangerMode", Json::Bool(store.danger_mode)),
        ("allowPrograms", list(&store.allow_programs)),
    ];
    if !store.deny_programs.is_empty() {
        members.push(("denyPrograms", list(&store.deny_programs)));
    }
    let _ = lucid_base::atomic_file::write_atomic(path, Json::Obj(members).pretty().as_bytes());
}

fn live_store(path: Option<&Path>) -> ExecStore {
    path.map_or_else(ExecStore::default, load_exec)
}

/// The user's store clamped by the live policy (`execStore`).
pub fn exec_store() -> ExecStore {
    let managed = managed_config()
        .config
        .as_ref()
        .and_then(crate::managed_config::ManagedConfig::exec_policy);
    clamp_exec(
        &live_store(default_exec_path().as_deref()),
        managed.as_ref(),
    )
}

/// Persists the user's choice (`recordExec`).
pub fn record_exec(cls: &ExecClass, choice: ExecChoice) {
    if let Some(path) = default_exec_path() {
        save_exec(&path, &apply_exec_choice(&load_exec(&path), cls, choice));
    }
}
