// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The commit gate's pure half (P-OWN.1).
//!
//! `git add -A` does not care who wrote a file. When several sessions share a checkout, a sweeping
//! stage, commit or stash from one agent carries the others' uncommitted edits along. The gate refuses
//! exactly those commands while the tree holds dirty files owned by someone else, names the owner and
//! says to stage explicit paths.
//!
//! No I/O, and nothing is deleted here. `git_sweeps` reads a bash command line (compound commands,
//! quotes, `git -C dir`, global `-c k=v`); `sweep_decision` weighs the sweeps against the
//! ownership picture. The parse is conservative rather than a full shell: this is a coordination guard
//! between cooperating sessions, not a trust boundary, so a missed exotic spelling costs a collision,
//! not a breach.

use std::fmt;
use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;

use crate::js::{WS_CLASS, is_js_ws, js_cmp, js_trim};

/// What a sweeping git call does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
#[expect(clippy::exhaustive_enums, reason = "the four TS kinds")]
pub enum SweepKind {
    /// Stages everything, new files included.
    AddAll,
    /// Stages every tracked change.
    AddUpdate,
    /// `commit -a`.
    CommitAll,
    /// A stash with no pathspec.
    StashAll,
}

/// One sweeping git call. `Debug` prints no part of the command line.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct GitSweep {
    /// What it does.
    pub kind: SweepKind,
    /// The command segment it came from.
    pub text: String,
    /// The `-C <dir>` the call named (the last one wins, as in git), relative to the cwd when
    /// relative, so the gate resolves the checkout the sweep lands in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dir: Option<String>,
    /// The literal pathspecs an `add -A|-u` named (relative to `dir` or the cwd), present only when
    /// every one is a plain path: the gate then weighs only the dirty files under them. Absent means
    /// the whole tree.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paths: Option<Vec<String>>,
}

impl fmt::Debug for GitSweep {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GitSweep")
            .field("kind", &self.kind)
            .field("text_bytes", &self.text.len())
            .field("has_dir", &self.dir.is_some())
            .field("paths", &self.paths.as_ref().map(Vec::len))
            .finish()
    }
}

/// Inside double quotes bash honors a backslash only before these; elsewhere `\P` stays two chars,
/// which keeps a quoted Windows path like `"C:\Program Files\Git\bin\git.exe"` whole.
fn dq_escapable(c: char) -> bool {
    matches!(c, '$' | '`' | '"' | '\\' | '\n')
}

/// Splits a command line into simple-command segments on unquoted `&&`, `||`, `|`, `;`, `&`,
/// newlines, parentheses and backticks, so a `;` inside a commit message does not split. Stricter than
/// the original: a comment is dropped, and the `&` or `|` of a redirection (`2>&1`, `&>f`, `>|f`) does
/// not split.
fn split_segments(command: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote = None;
    // Whether the last character belongs to a word, and whether it was a redirection sign.
    let (mut in_word, mut redirects) = (false, false);
    let mut chars = command.chars().peekable();
    while let Some(ch) = chars.next() {
        if let Some(q) = quote {
            cur.push(ch);
            if ch == '\\'
                && q == '"'
                && let Some(next) = chars.next_if(|&c| dq_escapable(c))
            {
                cur.push(next);
                continue;
            }
            if ch == q {
                quote = None;
            }
            continue;
        }
        let after_redirect = std::mem::take(&mut redirects);
        match ch {
            '\\' => {
                cur.push(ch);
                let next = chars.next();
                cur.extend(next);
                // A continued line adds nothing to a word.
                in_word |= next != Some('\n');
            }
            '\'' | '"' => {
                quote = Some(ch);
                cur.push(ch);
                in_word = true;
            }
            '#' if !in_word => while chars.next_if(|&c| c != '\n').is_some() {},
            '<' | '>' => {
                cur.push(ch);
                (in_word, redirects) = (false, true);
            }
            '&' | '|' if after_redirect => cur.push(ch),
            '&' if chars.peek() == Some(&'>') => cur.push(ch),
            '&' | '|' | ';' | '\n' | '(' | ')' | '`' => {
                out.push(std::mem::take(&mut cur));
                in_word = false;
                if ch == '&' || ch == '|' {
                    chars.next_if_eq(&ch);
                }
            }
            _ => {
                cur.push(ch);
                in_word = !matches!(ch, ' ' | '\t' | '\r');
            }
        }
    }
    out.push(cur);
    out.iter()
        .map(|s| js_trim(s))
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The words a segment is split into.
#[derive(Default)]
struct Words {
    out: Vec<String>,
    cur: String,
    /// A word has started, if only with an empty quote.
    has: bool,
    /// Every character of it was written plainly: `2` before `>` is a file descriptor, `'2'` is not.
    plain: bool,
    /// The next word is where a redirection goes.
    target: bool,
}

impl Words {
    /// A character that was escaped or quoted.
    fn push(&mut self, c: char) {
        self.quote();
        self.cur.push(c);
    }
    fn push_plain(&mut self, c: char) {
        self.plain |= !self.has;
        self.has = true;
        self.cur.push(c);
    }
    fn quote(&mut self) {
        (self.has, self.plain) = (true, false);
    }
    fn end(&mut self) {
        let word = std::mem::take(&mut self.cur);
        if std::mem::take(&mut self.has) && !std::mem::take(&mut self.target) {
            self.out.push(word);
        }
    }
    /// A redirection sign: the descriptor written against it is part of it.
    fn redirect(&mut self) {
        let is_fd = self.plain && is_descriptor(&self.cur);
        if self.has && is_fd {
            self.cur.clear();
            self.has = false;
        } else {
            self.end();
        }
        self.target = true;
    }
}

/// `2`, or `{name}` for a descriptor the shell picks and keeps in a variable.
fn is_descriptor(word: &str) -> bool {
    let name = word.strip_prefix('{').and_then(|w| w.strip_suffix('}'));
    word.bytes().all(|b| b.is_ascii_digit())
        || name.is_some_and(|name| is_assignment(&format!("{name}=")))
}

/// Whitespace tokenizer that strips quotes and resolves backslash escapes. Stricter than the original:
/// redirections are no words, and a backslash before a line's end joins the two lines.
fn tokenize(segment: &str) -> Vec<String> {
    let mut words = Words::default();
    let mut quote = None;
    let mut chars = segment.chars().peekable();
    while let Some(ch) = chars.next() {
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            } else if ch == '\\'
                && q == '"'
                && let Some(next) = chars.next_if(|&c| dq_escapable(c))
            {
                if next != '\n' {
                    words.push(next);
                }
            } else {
                words.push(ch);
            }
            continue;
        }
        match ch {
            '\\' if chars.peek().is_some() => {
                if let Some(next) = chars.next_if(|&c| c != '\n') {
                    words.push(next);
                } else {
                    chars.next();
                }
            }
            '\'' | '"' => {
                quote = Some(ch);
                words.quote();
            }
            ' ' | '\t' | '\r' => words.end(),
            // Left in a segment only as part of a redirection.
            '&' if chars.peek() == Some(&'>') => words.end(),
            '<' | '>' => {
                words.redirect();
                chars.next_if(|&c| c == '&' || c == '|');
            }
            _ => words.push_plain(ch),
        }
    }
    words.end();
    words.out
}

fn takes_value(global: &str) -> bool {
    matches!(
        global,
        "-C" | "-c"
            | "--git-dir"
            | "--work-tree"
            | "--namespace"
            | "--super-prefix"
            | "--config-env"
    )
}

fn is_git_program(tok: &str) -> bool {
    let base = tok.rsplit(['/', '\\']).next().unwrap_or(tok).to_lowercase();
    base == "git" || base == "git.exe"
}

/// How a prefix command's options behave.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Wrapper {
    /// `env`'s own flags: `-u NAME`, `-C DIR` and `-S STRING` take a value.
    Env,
    /// `-x` style options that take no value (`command -p`, `nohup`, `time -p`).
    Flags,
    /// Flags, and `-n N`.
    Nice,
}

/// Prefix commands that run the next word as the program.
fn wrapper(word: &str) -> Option<Wrapper> {
    match word {
        "env" => Some(Wrapper::Env),
        "command" | "builtin" | "exec" | "nohup" | "time" => Some(Wrapper::Flags),
        "nice" => Some(Wrapper::Nice),
        _ => None,
    }
}

/// `/^[A-Za-z_][A-Za-z0-9_]*=/`
fn is_assignment(tok: &str) -> bool {
    tok.split_once('=').is_some_and(|(name, _)| {
        name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

enum Program {
    At(usize),
    /// A lookup (`command -v git`) or nothing to run.
    None,
    /// A form this parser does not follow (`env -S "git add -A"`).
    Unknown,
}

/// Skips `NAME=value` assignments and wrapper commands, in any order and depth.
fn program_index(tokens: &[String]) -> Program {
    let mut i = 0;
    while let Some(t) = tokens.get(i) {
        if is_assignment(t) {
            i += 1;
            continue;
        }
        let Some(mode) = wrapper(t) else {
            return Program::At(i);
        };
        i += 1;
        while let Some(o) = tokens.get(i).filter(|o| o.starts_with('-') && *o != "-") {
            if o == "--" {
                i += 1;
                break;
            }
            if mode == Wrapper::Flags && (o == "-v" || o == "-V") {
                return Program::None;
            }
            if mode == Wrapper::Env
                && (o.starts_with("--split-string") || (!o.starts_with("--") && o.contains('S')))
            {
                return Program::Unknown;
            }
            let value = (mode == Wrapper::Env
                && matches!(o.as_str(), "-u" | "--unset" | "-C" | "--chdir"))
                || (mode == Wrapper::Nice && o == "-n");
            i += if value { 2 } else { 1 };
        }
    }
    Program::None
}

struct Invocation<'a> {
    /// `?` for a git run behind a form this parser does not follow: the caller treats it as a sweep,
    /// so an unclassifiable git call does not slip past the gate.
    sub: &'a str,
    args: &'a [String],
    dir: Option<&'a str>,
}

static MENTIONS_GIT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(?:^|{WS_CLASS}|[/\\])(?i-u:git)(?-u:\.(?i:exe))?(?:{WS_CLASS}|$)"
    ))
    .expect("static pattern compiles")
});

fn git_invocation(tokens: &[String]) -> Option<Invocation<'_>> {
    let mut i = match program_index(tokens) {
        Program::At(i) => i,
        Program::None => return None,
        Program::Unknown => {
            return tokens
                .iter()
                .any(|t| MENTIONS_GIT.is_match(t))
                .then_some(Invocation {
                    sub: "?",
                    args: &[],
                    dir: None,
                });
        }
    };
    if !is_git_program(tokens.get(i)?) {
        return None;
    }
    i += 1;
    let mut dir = None;
    while let Some(t) = tokens.get(i).filter(|t| t.starts_with('-')) {
        if t == "-C" {
            dir = tokens.get(i + 1).map(String::as_str);
        } else if let Some(attached) = t.strip_prefix("-C") {
            dir = Some(attached);
        }
        i += if takes_value(t) { 2 } else { 1 };
    }
    let sub = tokens.get(i)?;
    Some(Invocation {
        sub,
        args: &tokens[i + 1..],
        dir: dir.filter(|d| !d.is_empty()),
    })
}

/// A pathspec that names the whole tree, or one whose reach a plain path check cannot bound (git's
/// magic `:(...)` forms and globs).
fn wide_spec(a: &str) -> bool {
    matches!(a, "." | "./") || a.starts_with(':') || a.contains(['*', '?', '['])
}

/// `/^-[A-Za-z]+$/`
fn is_short_cluster(a: &str) -> bool {
    a.strip_prefix('-')
        .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_alphabetic()))
}

/// `git add`: a sweep when it stages everything under its pathspecs without naming files (`-A`, `-u`,
/// their long forms, or a whole-tree pathspec). With plain paths only, the sweep is scoped to them.
fn classify_add(args: &[String]) -> Option<(SweepKind, Option<Vec<String>>)> {
    let mut kind = None;
    let mut after_dash_dash = false;
    let mut wide = false;
    let mut paths = Vec::new();
    for a in args {
        if !after_dash_dash && a == "--" {
            after_dash_dash = true;
            continue;
        }
        if !after_dash_dash && a.starts_with('-') {
            if a == "--all" || a == "--no-ignore-removal" {
                kind = Some(SweepKind::AddAll);
            } else if a == "--update" {
                kind = kind.or(Some(SweepKind::AddUpdate));
            } else if is_short_cluster(a) {
                if a.contains('A') {
                    kind = Some(SweepKind::AddAll);
                } else if a.contains('u') {
                    kind = kind.or(Some(SweepKind::AddUpdate));
                }
            }
            continue;
        }
        if wide_spec(a) {
            wide = true;
        } else {
            paths.push(a.clone());
        }
    }
    if wide {
        return Some((kind.unwrap_or(SweepKind::AddAll), None));
    }
    Some((kind?, (!paths.is_empty()).then_some(paths)))
}

fn classify_commit(args: &[String]) -> Option<SweepKind> {
    args.iter()
        .take_while(|a| *a != "--")
        .any(|a| a == "--all" || (is_short_cluster(a) && a.contains('a')))
        .then_some(SweepKind::CommitAll)
}

fn classify_stash(args: &[String]) -> Option<SweepKind> {
    let mut i = 0;
    if let Some(first) = args.first().filter(|a| !a.starts_with('-')) {
        match first.as_str() {
            "save" => return Some(SweepKind::StashAll),
            "push" => i = 1,
            // list, show, pop, apply and the rest sweep nothing.
            _ => return None,
        }
    }
    // Implicit or explicit `push`: any pathspec narrows the stash to those paths.
    while let Some(a) = args.get(i) {
        if a == "--" {
            return (i + 1 >= args.len()).then_some(SweepKind::StashAll);
        }
        if a == "-m" || a == "--message" {
            i += 2;
            continue;
        }
        if !a.starts_with('-') {
            return None;
        }
        i += 1;
    }
    Some(SweepKind::StashAll)
}

/// Every sweeping git call in `command`, in order.
pub fn git_sweeps(command: &str) -> Vec<GitSweep> {
    split_segments(command)
        .into_iter()
        .filter_map(|segment| {
            let tokens = tokenize(&segment);
            let inv = git_invocation(&tokens)?;
            let (kind, paths) = match inv.sub {
                "add" => classify_add(inv.args)?,
                "commit" => (classify_commit(inv.args)?, None),
                "stash" => (classify_stash(inv.args)?, None),
                "?" => (SweepKind::AddAll, None),
                _ => return None,
            };
            let dir = inv.dir.map(str::to_owned);
            Some(GitSweep {
                kind,
                text: segment,
                dir,
                paths,
            })
        })
        .collect()
}

/// A session that owns uncommitted edits.
// Belongs to desktop/checkout_owners.ts (`Owner`), which is not ported yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct Owner {
    /// Session id.
    pub id: String,
    /// Session name.
    pub name: String,
}

/// A dirty file and the session on record for it; `None` is likely the operator.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct DirtyFile {
    /// Path as git reports it.
    pub path: String,
    /// Who last wrote it.
    pub owner: Option<Owner>,
}

/// The command as the refusal quotes it. Stricter than the original: anything but plain words, flags
/// and paths is named by the kind of sweep instead, so no value in it travels with the text.
fn quoted(sweep: &GitSweep) -> &str {
    let plain = sweep
        .text
        .chars()
        .all(|c| c.is_alphanumeric() || " -_./".contains(c));
    if plain {
        return &sweep.text;
    }
    match sweep.kind {
        SweepKind::AddAll => "git add -A",
        SweepKind::AddUpdate => "git add -u",
        SweepKind::CommitAll => "git commit -a",
        SweepKind::StashAll => "git stash",
    }
}

const OWNER_FILES_CAP: usize = 8;
const UNOWNED_CAP: usize = 8;
const MINE_CAP: usize = 12;

fn file_list(files: &mut [&str], cap: usize) -> String {
    files.sort_by(|a, b| js_cmp(a, b));
    let shown = files[..files.len().min(cap)].join(", ");
    if files.len() > cap {
        format!("{shown} (+{} more)", files.len() - cap)
    } else {
        shown
    }
}

/// Why the sweeps must not run, or `None` to allow them. Refused iff `sweeps` is non-empty and some
/// dirty file belongs to a session other than `me`. The text names each foreign owner with its files,
/// warns about unowned dirty files and ends with the explicit `git add` to run instead.
pub fn sweep_decision(sweeps: &[GitSweep], me: &Owner, dirty: &[DirtyFile]) -> Option<String> {
    let first = sweeps.first()?;
    // In first-seen order, which breaks ties between equal names.
    let mut foreign: Vec<(&Owner, Vec<&str>)> = Vec::new();
    let mut unowned = Vec::new();
    let mut mine = Vec::new();
    for d in dirty {
        match &d.owner {
            None => unowned.push(d.path.as_str()),
            Some(o) if o.id == me.id => mine.push(d.path.as_str()),
            Some(o) => match foreign.iter_mut().find(|(f, _)| f.id == o.id) {
                Some((_, files)) => files.push(&d.path),
                None => foreign.push((o, vec![&d.path])),
            },
        }
    }
    if foreign.is_empty() {
        return None;
    }
    foreign.sort_by(|a, b| js_cmp(&a.0.name, &b.0.name));
    let mut lines = vec![format!(
        "Refused: `{}` would sweep uncommitted edits owned by another session in this checkout.",
        quoted(first)
    )];
    for (o, mut files) in foreign {
        let list = file_list(&mut files, OWNER_FILES_CAP);
        lines.push(format!("- \"{}\" ({}): {list}", o.name, o.id));
    }
    if !unowned.is_empty() {
        lines.push(format!(
            "Warning: unowned dirty files (no session on record; likely the operator): {}",
            file_list(&mut unowned, UNOWNED_CAP)
        ));
    }
    let suggestion = if mine.is_empty() {
        "you have no recorded edits in this checkout".to_owned()
    } else {
        mine.sort_by(|a, b| js_cmp(a, b));
        mine.iter()
            .take(MINE_CAP)
            .fold("git add".to_owned(), |mut line, p| {
                let quote = if p.contains(is_js_ws) { "\"" } else { "" };
                line.extend([" ", quote, p, quote]);
                line
            })
    };
    lines.push(format!(
        "Stage explicit paths you own instead: {suggestion}"
    ));
    Some(lines.join("\n"))
}
