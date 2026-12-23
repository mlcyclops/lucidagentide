// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/command_words.ts` (ADR-0841): a command line as the words a shell would pass, and which program
//! they start. It is not a shell: it expands nothing. Every word carries how well it is known ([`Word::level`]), and
//! each caller decides how much of that it accepts. The input is read once, from left to right.
//!
//! Offsets are bytes here and UTF-16 units in the TS; both are only compared with offsets of ASCII text.

#![expect(
    clippy::fn_params_excessive_bools,
    reason = "facts about the input (piped, windows), as in the TS"
)]

use crate::jsutil::is_js_ws;

/// One word, quotes removed.
#[derive(Debug, Clone, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent facts about the word, as in the TS"
)]
pub(crate) struct Word {
    pub(crate) text: String,
    /// How well it is known. 0: plain text, quotes and globs. 1: also one of the forms a shell passes on as text or
    /// as a path (`~/x`, `stash@{0}`, an escape inside double quotes, `\(`). 2: holds a `"$NAME"`, so it is ONE word
    /// of unknown text. 3: anything else a shell would interpret.
    pub(crate) level: u8,
    /// The same for the part outside double quotes: 3 when the word can become several.
    pub(crate) bare: u8,
    /// Offset of the first `$NAME`.
    pub(crate) var_at: Option<usize>,
    /// Offset of the first quoted character.
    pub(crate) quoted_at: Option<usize>,
    /// A glob that can turn into an option: it starts the word, or stands in a word that starts with "-".
    pub(crate) glob: bool,
    /// Holds the output of a command (`$(...)`, backticks); `cmds[from..to]` are the commands.
    pub(crate) sub: bool,
    pub(crate) from: usize,
    pub(crate) to: usize,
    /// Holds a file made from a command (`<(...)`).
    pub(crate) proc: bool,
    /// Holds quoted text with a `$(` or a backtick. A builtin that evaluates its words runs it.
    pub(crate) code: bool,
}

/// One simple command.
#[derive(Debug, Clone, Default)]
pub(crate) struct Cmd<'a> {
    pub(crate) words: Vec<Word>,
    /// Its standard input is the output of another command.
    pub(crate) piped: bool,
    /// A "(" follows its words: an argument to `PowerShell` (`iex (...)`).
    pub(crate) group: bool,
    /// Files it is redirected to (`>`).
    pub(crate) into: Vec<Word>,
    /// Files it reads (`<`).
    pub(crate) from: Vec<Word>,
    /// Text it is given (`<<<`).
    pub(crate) here: Vec<Word>,
    /// The line from its last `<<` on, or "".
    pub(crate) doc: &'a str,
}

/// A command line.
#[derive(Debug, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent facts about the line, as in the TS"
)]
pub(crate) struct Line<'a> {
    /// Every simple command, those inside groups and substitutions included.
    pub(crate) cmds: Vec<Cmd<'a>>,
    /// More than one plain command: an operator, a group, a substitution, a line break or an output redirect.
    pub(crate) compound: bool,
    /// A quote or a group that never ends, or a redirect to nothing.
    pub(crate) unclosed: bool,
    /// Holds a `<<` document, whose lines are read here as if they were commands.
    pub(crate) heredoc: bool,
    /// Nested deeper than this reader follows; the rest was not read.
    pub(crate) deep: bool,
    /// Has a comment or an escaped character, which only a POSIX shell reads this way.
    pub(crate) posix: bool,
    /// Has a `{` or `}` outside quotes that is not around digits only: `PowerShell` reads code there.
    pub(crate) block: bool,
    /// Start and end of each closed quoted text and each escaped character. In order when `compound` is false.
    pub(crate) quoted: Vec<(usize, usize)>,
}

const MAX_NESTING: u32 = 32;

/// Characters an unquoted word may hold and still be read as written. Globs are allowed: they match under the
/// directory the word names. `^` is literal to a shell (`HEAD^`).
fn is_bare(c: char) -> bool {
    c.is_ascii_alphanumeric() || "_@%+=:,./*?[]^-".contains(c)
}

/// Whether `$` before `next` starts an expansion (`$HOME`, `${x}`, `$(...)`, `$1`, `$?`); any other `$` is text.
fn expands(next: Option<char>) -> bool {
    next.is_some_and(|c| c.is_ascii_alphanumeric() || "_{([@*#?$!-".contains(c))
}

fn is_name_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Does this quoted text hold what a builtin that evaluates its words would run?
fn holds_code(body: &str) -> bool {
    body.contains("$(") || body.contains('`') || body.ends_with('$')
}

/// The length of the `$NAME` or `${NAME}` that `s` starts with.
fn plain_variable(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    let braced = b.get(1) == Some(&b'{');
    let start = if braced { 2 } else { 1 };
    if b.get(start)
        .is_none_or(|c| !is_name_char(*c) || c.is_ascii_digit())
    {
        return None;
    }
    let len = b[start..].iter().take_while(|c| is_name_char(**c)).count();
    let end = start + len;
    match (braced, b.get(end)) {
        (false, _) => Some(end),
        (true, Some(b'}')) => Some(end + 1),
        (true, _) => None,
    }
}

/// The length of the braces a shell leaves alone that `s` starts with: no comma and no range (`{}`, `stash@{0}`).
fn literal_braces(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    let len = b[1..].iter().take_while(|c| is_name_char(**c)).count();
    (b.get(len + 1) == Some(&b'}')).then_some(len + 2)
}

/// Where the next word goes when it follows a redirect.
#[derive(Clone, Copy, PartialEq)]
enum Slot {
    Into,
    From,
    Here,
    /// The end mark of a `<<` document.
    Mark,
}

/// One list of commands: the line, a group or a substitution.
struct List<'a> {
    cmd: Cmd<'a>,
    word: Option<Word>,
    slot: Option<Slot>,
    /// The standard input of each open `while ... done`, `{ ... }` and so on.
    outer: Vec<bool>,
    base: bool,
}

fn fresh<'a>(piped: bool) -> Cmd<'a> {
    Cmd {
        piped,
        ..Cmd::default()
    }
}

impl List<'_> {
    fn open(&mut self) -> &mut Word {
        self.word.get_or_insert_default()
    }

    fn add(&mut self, text: &str, level: u8) {
        let w = self.open();
        w.text.push_str(text);
        w.level = w.level.max(level);
        w.bare = w.bare.max(level);
    }

    /// [`List::add`] for text inside double quotes, which stays one word.
    fn add_quoted(&mut self, text: &str, level: u8) {
        let w = self.open();
        w.text.push_str(text);
        w.level = w.level.max(level);
    }

    fn quote(&mut self) {
        let w = self.open();
        w.quoted_at.get_or_insert(w.text.len());
    }
}

struct Reader<'a> {
    src: &'a str,
    i: usize,
    out: Line<'a>,
    /// No closing single quote follows, so the search runs once.
    single_open: bool,
}

/// Reads `src`. `piped` says the whole line gets its standard input from another command.
pub(crate) fn read_line(src: &str, piped: bool) -> Line<'_> {
    let mut r = Reader {
        src,
        i: 0,
        out: Line::default(),
        single_open: false,
    };
    r.list(None, piped, 0);
    r.out
}

impl<'a> Reader<'a> {
    fn rest(&self) -> &'a str {
        &self.src[self.i..]
    }

    fn find(&self, c: char) -> Option<usize> {
        self.rest().find(c).map(|at| self.i + at)
    }

    fn end_word(&mut self, l: &mut List<'a>) {
        let Some(w) = l.word.take() else { return };
        if let Some(slot) = l.slot.take() {
            match slot {
                Slot::Into => l.cmd.into.push(w),
                Slot::From => l.cmd.from.push(w),
                Slot::Here => l.cmd.here.push(w),
                Slot::Mark => {}
            }
            return;
        }
        if l.cmd.words.is_empty() && w.quoted_at.is_none() {
            match w.text.as_str() {
                "{" | "if" | "while" | "until" | "for" | "case" | "select" => {
                    l.outer.push(l.base);
                    l.base = l.cmd.piped;
                    self.out.compound = true;
                    return;
                }
                "}" | "fi" | "done" | "esac" => {
                    l.base = l.outer.pop().unwrap_or(l.base);
                    self.out.compound = true;
                    return;
                }
                "!" | "then" | "do" | "else" | "elif" | "coproc" | "function" => {
                    self.out.compound = true;
                    return;
                }
                _ => {}
            }
        }
        l.cmd.words.push(w);
    }

    fn end_cmd(&mut self, l: &mut List<'a>, next_piped: bool) {
        self.end_word(l);
        self.out.unclosed |= l.slot.take().is_some();
        let cmd = std::mem::replace(&mut l.cmd, fresh(next_piped));
        if !(cmd.words.is_empty()
            && cmd.into.is_empty()
            && cmd.from.is_empty()
            && cmd.here.is_empty())
        {
            self.out.cmds.push(cmd);
        }
    }

    /// [`Reader::nested`] inside double quotes: its output stays in one word.
    fn nested_quoted<'l>(
        &mut self,
        l: &'l mut List<'a>,
        skip: usize,
        close: char,
        gets: bool,
        depth: u32,
    ) -> &'l mut Word {
        let bare = l.open().bare;
        let w = self.nested(l, skip, close, gets, depth);
        w.bare = bare;
        w
    }

    /// Reads the commands of a substitution whose body starts `skip` bytes from here, up to `close`. Returns its word.
    fn nested<'l>(
        &mut self,
        l: &'l mut List<'a>,
        skip: usize,
        close: char,
        gets: bool,
        depth: u32,
    ) -> &'l mut Word {
        let (start, from) = (self.i, self.out.cmds.len());
        l.open();
        self.i += skip;
        self.list(Some(close), gets, depth + 1);
        l.add(&self.src[start..self.i], 3);
        self.out.compound = true;
        let w = l.open();
        if !w.sub && !w.proc {
            w.from = from;
        }
        w.to = self.out.cmds.len();
        w
    }

    /// Ends the word before a redirect: the `2` of `2>` belongs to it. A longer number or a `{name}` is read
    /// differently by different shells.
    fn before_redirect(&mut self, l: &mut List<'a>) {
        if let Some(w) = l.word.as_mut().filter(|w| w.quoted_at.is_none()) {
            let digits = !w.text.is_empty() && w.text.bytes().all(|b| b.is_ascii_digit());
            let name = w
                .text
                .strip_prefix('{')
                .and_then(|t| t.strip_suffix('}'))
                .is_some_and(|t| !t.is_empty() && t.bytes().all(is_name_char));
            if w.level == 0 && digits && w.text.len() <= 9 {
                l.word = None;
            } else if digits || name {
                w.level = 3;
            }
        }
        self.end_word(l);
        self.out.unclosed |= l.slot.is_some(); // the redirect before this one names no file
    }

    fn redirect(&mut self, l: &mut List<'a>, slot: Slot, skip: usize) {
        self.before_redirect(l);
        l.slot = Some(slot);
        self.i += skip;
    }

    /// Reads commands up to `end`, or to the end of the text.
    fn list(&mut self, end: Option<char>, stdin: bool, depth: u32) {
        if depth > MAX_NESTING {
            self.out.deep = true;
            self.i = self.src.len();
            return;
        }
        let mut l = List {
            cmd: fresh(stdin),
            word: None,
            slot: None,
            outer: Vec::new(),
            base: stdin,
        };
        while let Some(ch) = self.rest().chars().next() {
            if Some(ch) == end {
                self.end_cmd(&mut l, false);
                self.i += 1;
                return;
            }
            self.step(&mut l, ch, end, depth);
        }
        self.out.unclosed |= end.is_some();
        self.end_cmd(&mut l, false);
    }

    /// Reads what starts with `ch`.
    #[expect(
        clippy::too_many_lines,
        reason = "one arm per character that means something"
    )]
    fn step(&mut self, l: &mut List<'a>, ch: char, end: Option<char>, depth: u32) {
        let rest = self.rest();
        let next = rest[ch.len_utf8()..].chars().next();
        let base = l.base;
        match ch {
            '\n' | '\r' | ';' | ')' => {
                self.out.compound = true;
                self.end_cmd(l, base);
                self.i += 1;
            }
            ' ' | '\t' => {
                self.end_word(l);
                self.i += 1;
            }
            // A comment, up to the line feed.
            '#' if l.word.is_none() => {
                self.out.posix = true;
                let tick = (end == Some('`')).then(|| self.find('`')).flatten();
                self.i = [self.find('\n'), tick]
                    .into_iter()
                    .flatten()
                    .min()
                    .unwrap_or(self.src.len());
            }
            '\'' => {
                l.quote();
                let start = self.i + 1;
                let close = if self.single_open {
                    None
                } else {
                    self.src[start..].find('\'').map(|at| start + at)
                };
                if let Some(close) = close {
                    let body = &self.src[start..close];
                    l.open().code |= holds_code(body);
                    l.add(body, 0);
                    self.out.quoted.push((self.i, close + 1));
                    self.i = close + 1;
                } else {
                    self.single_open = true;
                    self.out.unclosed = true;
                    l.add(&self.src[start..], 3);
                    self.i = self.src.len();
                }
            }
            '"' => self.double_quoted(l, depth),
            // The line goes on: no text, and no end of a word.
            '\\' if next == Some('\n') => {
                self.out.compound = true;
                if l.word.is_some() {
                    l.add("", 3);
                }
                self.i += 2;
            }
            '\\' => {
                let plain = next.is_some_and(|c| "()[];*?! ".contains(c));
                let len = next.map_or(0, char::len_utf8);
                if plain {
                    self.out.posix = true;
                    self.out.quoted.push((self.i, self.i + 2));
                    l.quote();
                }
                l.open().code |= matches!(next, Some('$' | '`'));
                l.add(&rest[1..=len], if plain { 1 } else { 3 });
                self.out.compound |= next == Some('\r');
                self.i += 1 + len;
            }
            '`' => self.nested(l, 1, '`', false, depth).sub = true,
            '$' if next == Some('(') => self.nested(l, 2, ')', false, depth).sub = true,
            '$' if next == Some('\'') => self.escaped_quote(l),
            '$' => {
                // The `$` before a quote is not part of the word.
                if next == Some('"') {
                    l.add("", 3);
                } else {
                    l.add("$", if expands(next) { 3 } else { 1 });
                }
                self.i += 1;
            }
            '|' => {
                self.out.compound = true;
                self.end_cmd(l, next != Some('|') || base);
                self.i += if matches!(next, Some('|' | '&')) {
                    2
                } else {
                    1
                };
            }
            '&' => {
                self.out.compound = true;
                if next == Some('>') {
                    self.end_word(l);
                } else {
                    self.end_cmd(l, base);
                }
                self.i += if next == Some('&') { 2 } else { 1 };
            }
            '(' => {
                let gets = l.cmd.piped;
                l.cmd.group = true;
                self.out.compound = true;
                self.end_cmd(l, base);
                self.i += 1;
                self.list(Some(')'), gets, depth + 1);
            }
            '<' | '>' => self.angle(l, ch, next, depth),
            '{' => {
                let braces = literal_braces(rest);
                let len = braces.unwrap_or(1);
                self.out.block |= !rest[1..len]
                    .bytes()
                    .all(|b| b.is_ascii_digit() || b == b'}')
                    || braces.is_none();
                l.add(&rest[..len], if braces.is_some() { 1 } else { 3 });
                self.i += len;
            }
            '~' => {
                // It expands only at the start of a word or after `=` or `:`; elsewhere it is text (`HEAD~1`).
                let before = &l.open().text;
                let mid = !before.is_empty() && !before.ends_with(['=', ':']);
                let home = next.is_none_or(|c| c == '/' || is_js_ws(c));
                l.add(
                    "~",
                    if mid {
                        0
                    } else if home {
                        1
                    } else {
                        3
                    },
                );
                self.i += 1;
            }
            _ => {
                if matches!(ch, '*' | '?' | '[') {
                    let w = l.open();
                    w.glob |= w.text.is_empty() || w.text.starts_with('-');
                }
                let level = if is_bare(ch) {
                    0
                } else if ch == '}' || is_js_ws(ch) {
                    3
                } else {
                    1
                };
                self.out.block |= ch == '}';
                l.add(ch.encode_utf8(&mut [0; 4]), level);
                self.i += ch.len_utf8();
            }
        }
    }

    /// `$'...'`, in which a backslash keeps the quote after it. Not every shell knows this form, so a text with a kept
    /// quote also counts as one that may end elsewhere.
    fn escaped_quote(&mut self, l: &mut List<'a>) {
        l.quote();
        let start = self.i + 2;
        let bytes = self.src.as_bytes();
        let (mut close, mut kept) = (start, false);
        while bytes.get(close).is_some_and(|b| *b != b'\'') {
            if bytes[close] == b'\\' {
                kept |= bytes.get(close + 1) == Some(&b'\'');
                close += 1;
            }
            close += 1;
        }
        let closed = close < bytes.len();
        let body = self.src.get(start..close).unwrap_or(&self.src[start..]);
        l.open().code |= holds_code(body)
            || body.split('\\').skip(1).any(|t| {
                t.starts_with(['x', 'u', 'U', 'c']) || t.starts_with(|c| ('0'..'8').contains(&c))
            });
        l.add(body, 3);
        self.out.unclosed |= kept || !closed;
        if closed {
            self.out.quoted.push((self.i + 1, close + 1));
        }
        self.i = (close + 1).min(self.src.len());
    }

    fn double_quoted(&mut self, l: &mut List<'a>, depth: u32) {
        l.quote();
        self.i += 1;
        let start = self.i;
        let mut closed = false;
        while let Some(c) = self.rest().chars().next() {
            let rest = self.rest();
            let after = rest[c.len_utf8()..].chars().next();
            match (c, after) {
                ('"', _) => {
                    closed = true;
                    break;
                }
                ('\\', Some('\n')) => {
                    l.add_quoted("", 3);
                    self.i += 2;
                }
                ('\\', Some('$' | '`' | '"' | '\\')) => {
                    let opens = matches!(rest[2..].chars().next(), Some('(' | '"'));
                    l.open().code |= after == Some('`') || (after == Some('$') && opens);
                    l.add_quoted(&rest[1..2], 1);
                    self.i += 2;
                }
                ('`', _) => self.nested_quoted(l, 1, '`', false, depth).sub = true,
                ('$', Some('(')) => self.nested_quoted(l, 2, ')', false, depth).sub = true,
                ('$', _) if expands(after) => {
                    let name = plain_variable(rest);
                    if name.is_some() {
                        let w = l.open();
                        w.var_at.get_or_insert(w.text.len());
                    }
                    let len = name.unwrap_or(1);
                    l.add_quoted(&rest[..len], if name.is_some() { 2 } else { 3 });
                    self.i += len;
                }
                _ => {
                    l.add_quoted(&rest[..c.len_utf8()], 0);
                    self.i += c.len_utf8();
                }
            }
        }
        if closed {
            self.out.quoted.push((start - 1, self.i + 1));
        } else {
            self.out.unclosed = true;
            l.add("", 3);
        }
        // Quoted text over several lines is one word only when the shell has nothing to replace in it.
        let body = &self.src[start..self.i];
        if body.contains(['\n', '\r']) && body.contains(['$', '`', '\\']) {
            self.out.compound = true;
            l.add_quoted("", 3);
        }
        self.i += usize::from(closed);
    }

    /// A redirect, or a file made from a command.
    fn angle(&mut self, l: &mut List<'a>, ch: char, next: Option<char>, depth: u32) {
        let rest = self.rest();
        if next == Some('(') {
            self.nested(l, 2, ')', ch == '>', depth).proc = true;
            return;
        }
        if rest.starts_with("<<<") {
            self.redirect(l, Slot::Here, 3);
            return;
        }
        if next == Some('&') {
            self.out.compound = true;
            if rest[2..].starts_with('-') {
                self.before_redirect(l); // complete as it is: a new word follows
                self.i += 3;
                return;
            }
        }
        if ch == '<' && next == Some('<') {
            self.out.heredoc = true;
            self.out.compound = true;
            self.redirect(l, Slot::Mark, 2);
            l.cmd.doc = rest;
        } else if ch == '<' && next != Some('>') {
            self.redirect(l, Slot::From, if next == Some('&') { 2 } else { 1 });
        } else {
            self.out.compound = true;
            let two = matches!(next, Some('>' | '|' | '&'));
            self.redirect(l, Slot::Into, if two { 2 } else { 1 });
        }
    }
}

/// Basename without a path or `.exe` suffix, lowercased. `/usr/bin/RM` is `rm`.
pub(crate) fn base_name(word: &str) -> String {
    let name = word.rsplit(['/', '\\']).next().unwrap_or_default();
    let stem = name
        .len()
        .checked_sub(4)
        .and_then(|at| name.split_at_checked(at))
        .filter(|(_, ext)| ext.eq_ignore_ascii_case(".exe"))
        .map_or(name, |(stem, _)| stem);
    stem.to_lowercase()
}

/// The length of the `NAME=`, `NAME+=` or `NAME[..]=` that sets a variable for the command after it.
pub(crate) fn assignment(word: &str) -> Option<usize> {
    let b = word.as_bytes();
    if b.first()
        .is_none_or(|c| !is_name_char(*c) || c.is_ascii_digit())
    {
        return None;
    }
    let mut at = b.iter().take_while(|c| is_name_char(**c)).count();
    if b.get(at) == Some(&b'[') {
        at += word[at..].find(']')? + 1;
    }
    if b.get(at) == Some(&b'+') {
        at += 1;
    }
    (b.get(at) == Some(&b'=')).then_some(at + 1)
}

/// Variables that change how output looks, not what runs, with a plain value.
fn harmless_assignment(word: &str) -> bool {
    let Some((name, value)) = word.split_once('=') else {
        return false;
    };
    let known = matches!(
        name,
        "LANG" | "CI" | "NO_COLOR" | "FORCE_COLOR" | "CLICOLOR" | "TZ" | "NODE_ENV"
    ) || name
        .strip_prefix("LC_")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_uppercase()));
    known
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.,:@+-".contains(&b))
}

/// Programs that start the command given as their arguments, in the same place and with the same input.
pub(crate) fn is_wrapper(prog: &str) -> bool {
    matches!(
        prog,
        "env" | "command" | "nice" | "time" | "nohup" | "stdbuf" | "setsid" | "exec"
    )
}

/// True when `word` names a program without a path, or by its path in a system folder. A drive letter names one only
/// on Windows; elsewhere `c:/windows/...` is a folder below the current one.
fn is_system_program(word: &str, windows: bool) -> bool {
    let Some(cut) = word.rfind(['/', '\\']) else {
        return true;
    };
    let (folder, name) = (&word[..cut], &word[cut + 1..]);
    if name.is_empty() {
        return false;
    }
    let posix = matches!(
        folder,
        "/bin" | "/usr/bin" | "/usr/local/bin" | "/sbin" | "/usr/sbin" | "/opt/homebrew/bin"
    ) && word.as_bytes()[cut] == b'/';
    posix
        || (windows && {
            let folder = folder.to_ascii_lowercase().replace('\\', "/");
            folder.split_once(":/windows/").is_some_and(|(drive, sub)| {
                drive.len() == 1
                    && drive.as_bytes()[0].is_ascii_lowercase()
                    && matches!(sub, "system32" | "syswow64")
            })
        })
}

/// Which word is the program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Resolved {
    /// Where it is.
    pub(crate) at: Program,
    /// Only harmless variables are set, and each program on the way is named plainly or in a system folder.
    pub(crate) plain: bool,
    /// Sets a variable that is not one of the harmless ones, which can change what the command starts.
    pub(crate) sets: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Program {
    /// This word.
    At(usize),
    /// A wrapper was given an option or an unknown word: the program is one of the words from here on.
    After(usize),
    None,
}

/// Which word is the program: leading `NAME=value` words and the wrappers are stepped over.
pub(crate) fn resolve_program(words: &[Word], windows: bool) -> Resolved {
    let mut i = 0;
    let mut plain = true;
    let mut sets = false;
    let mut assignments = |i: &mut usize, plain: &mut bool| {
        while let Some(w) = words.get(*i) {
            let Some(len) = assignment(&w.text) else {
                return;
            };
            if w.level > 0
                || w.quoted_at.is_some_and(|at| at < len)
                || !harmless_assignment(&w.text)
            {
                *plain = false;
                sets = true;
            }
            *i += 1;
        }
    };
    assignments(&mut i, &mut plain);
    while let Some(w) = words.get(i).filter(|w| is_wrapper(&base_name(&w.text))) {
        plain &= is_system_program(&w.text, windows);
        i += 1;
        assignments(&mut i, &mut plain);
        if words
            .get(i)
            .is_some_and(|w| w.text.starts_with('-') || w.level > 1)
        {
            return Resolved {
                at: Program::After(i),
                plain: false,
                sets,
            };
        }
    }
    match words.get(i) {
        Some(w) => Resolved {
            at: Program::At(i),
            plain: plain && is_system_program(&w.text, windows),
            sets,
        },
        None => Resolved {
            at: Program::None,
            plain: false,
            sets,
        },
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::read_line;
    use std::fmt::Write as _;

    /// Each line is handed to a real shell that prints its words. Where the reader says a word is known, the two agree.
    #[test]
    fn known_words_are_the_words_a_posix_shell_passes() {
        let parts = [
            "a", "-x", " ", "  ", "'b c'", "'$X'", "\"d e\"", "\"\\\"\"", "\"\\$X\"", "\"\\q\"",
            "\"e$\"", "''", "\"\"", "^", "%", "=", "HEAD~1", "@{0}", "{}", "#", "!", ",", ":", "é",
        ];
        let mut seed: u32 = 11;
        let mut next = |n: usize| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345) & 0x7fff_ffff;
            usize::try_from(seed >> 8).expect("fits") % n
        };
        let lines: Vec<String> = (0..400)
            .map(|_| {
                let mut line = "x".to_owned();
                for _ in 0..=next(8) {
                    line.push_str(parts[next(parts.len())]);
                }
                line
            })
            .collect();
        let mut script = String::new();
        let mut want = Vec::new();
        for line in &lines {
            let read = read_line(line, false);
            // A word that starts with "#" starts a comment.
            if read.compound
                || read.unclosed
                || line.contains(" #")
                || read.cmds[0].words.iter().any(|w| w.level > 1)
            {
                continue;
            }
            writeln!(script, "printf '%s\\n' {line}; printf '\\001\\n'").expect("a string");
            let mut words = String::new();
            for w in &read.cmds[0].words {
                writeln!(words, "{}", w.text).expect("a string");
            }
            want.push(words);
        }
        assert!(want.len() > 200, "{}", want.len());
        let run = std::process::Command::new("/bin/sh")
            .args(["-c", &script])
            .env("X", "expanded")
            .env("LC_ALL", "C")
            .output()
            .expect("sh runs");
        let printed = String::from_utf8(run.stdout).expect("utf-8");
        let mut got: Vec<&str> = printed.split("\u{1}\n").collect();
        assert_eq!(got.pop(), Some(""));
        assert_eq!(got, want);
    }
}
