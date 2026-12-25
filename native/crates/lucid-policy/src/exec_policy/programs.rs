// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The programs a command line names, for the managed denylist: in each command, behind wrappers and launchers, by
//! path, inside `-c`, `/c`, `eval`, `$(...)`, `<(...)`, `find -exec` and `xargs`, and in an option that names a command.
//! [`UNKNOWN_PROGRAM`] stands beside them when they cannot all be known.

#![expect(
    clippy::fn_params_excessive_bools,
    reason = "facts about the input, as in the other parts"
)]

use std::collections::HashSet;

use super::classify::{
    UNKNOWN_PROGRAM, has_unpacking_option, is_name, is_plain_sed, is_reader, sed_scripts,
};
use super::fatal::{
    is_awk, is_code_flag, is_interpreter, is_runner, is_shell, is_stdin_file, launched,
    own_program, utf16le_from_base64,
};
use super::{git, is_reach_out, windows};
use crate::command_words::{Line, Word, assignment, read_line, resolve_program};
use crate::jsutil::{is_js_ws, js_trim};

const MAX_DEPTH: u32 = 8;
/// What is read for one command, all nested texts together.
const MAX_READ: usize = 128 * 1024;
/// The most candidates looked at in one place.
const MAX_CANDIDATES: usize = 32;

/// The form in which a program is compared with the managed denylist: no path, no Windows suffix, lower case. Every
/// suffix at the end goes (`build.exe.cmd` is `build`), so a name that went through this once comes out as it went in.
pub(super) fn program_name(word: &str) -> String {
    let word = js_trim(word);
    let name = word.rsplit(['/', '\\']).next().unwrap_or_default();
    let name = match name.trim_end_matches(['.', ' ']) {
        "" => name,
        kept => kept,
    }
    .to_lowercase();
    let mut stem = name.as_str();
    while let Some(shorter) = [".exe", ".cmd", ".bat", ".com", ".ps1"]
        .iter()
        .find_map(|suffix| stem.strip_suffix(suffix))
    {
        stem = shorter;
    }
    stem.to_owned()
}

// ---- programs that start others -----------------------------------------------------------------

/// How a program that starts another one reads its own arguments. An option that is not listed here makes every later
/// word count as a program.
#[derive(Clone, Copy, Default)]
struct Launcher {
    /// Letters of the options with a value, and of those without.
    value: &'static str,
    flag: &'static str,
    /// Letters of the options whose value, if any, is attached.
    attached: &'static str,
    long_value: &'static [&'static str],
    long_flag: &'static [&'static str],
    /// Words of its own before the program.
    operands: usize,
    after: After,
}

/// What a launcher does with the words after its own.
#[derive(Clone, Copy, Default, PartialEq)]
enum After {
    /// Starts them as a program and its arguments.
    #[default]
    Program,
    /// The same. Without a program it starts a shell, or reads commands.
    ProgramOrShell,
    /// Hands them to a shell as one text, or starts a shell without them.
    ShellText,
    /// Starts a package: a version may follow the name.
    Package,
}

impl Launcher {
    /// Where the words after its options start, or the place of the first option that is not listed.
    fn skip_options(&self, rest: &[Word]) -> Result<usize, usize> {
        let mut i = 0;
        while let Some(w) = rest.get(i).filter(|w| w.level < 2) {
            let a = w.text.as_str();
            if a == "--" {
                return Ok(i + 1);
            }
            if !a.starts_with('-') || a == "-" {
                break;
            }
            // Does the next word belong to this option?
            let mut takes_next = false;
            if let Some(long) = a.strip_prefix("--") {
                let name = long.split('=').next().unwrap_or_default();
                if self.long_value.contains(&name) {
                    takes_next = !a.contains('=');
                } else if !self.long_flag.contains(&name) {
                    return Err(i);
                }
            } else {
                for (j, c) in a.char_indices().skip(1) {
                    if self.attached.contains(c) {
                        break;
                    }
                    if self.value.contains(c) {
                        takes_next = j + 1 == a.len();
                        break;
                    }
                    if !self.flag.contains(c) {
                        return Err(i);
                    }
                }
            }
            i += 1 + usize::from(takes_next);
        }
        Ok(i.min(rest.len()))
    }
}

#[expect(clippy::too_many_lines, reason = "one row per program")]
fn launcher(prog: &str) -> Option<Launcher> {
    let none = Launcher::default();
    let package = Launcher {
        value: "p",
        flag: "yq",
        long_value: &["package"],
        long_flag: &["yes", "no", "no-install", "quiet", "silent", "bun"],
        after: After::Package,
        ..none
    };
    Some(match prog {
        "env" => Launcher {
            value: "uC",
            flag: "i0v",
            long_value: &["unset", "chdir"],
            long_flag: &["ignore-environment", "null", "debug"],
            ..none
        },
        "command" => Launcher { flag: "p", ..none },
        "nice" => Launcher {
            value: "n",
            flag: "0123456789",
            long_value: &["adjustment"],
            ..none
        },
        "time" => Launcher {
            value: "fo",
            flag: "pvaq",
            long_value: &["format", "output"],
            long_flag: &["portability", "verbose", "append", "quiet"],
            ..none
        },
        "nohup" | "builtin" | "busybox" | "toybox" => none,
        "stdbuf" => Launcher {
            value: "ioe",
            long_value: &["input", "output", "error"],
            ..none
        },
        "setsid" => Launcher {
            flag: "cfw",
            long_flag: &["ctty", "fork", "wait"],
            ..none
        },
        "exec" => Launcher {
            value: "a",
            flag: "cl",
            ..none
        },
        "xargs" => Launcher {
            value: "adEILnPsJRS",
            flag: "0rtpxo",
            attached: "eil",
            long_value: &[
                "arg-file",
                "delimiter",
                "max-args",
                "max-procs",
                "max-chars",
                "process-slot-var",
            ],
            long_flag: &[
                "null",
                "no-run-if-empty",
                "verbose",
                "interactive",
                "exit",
                "open-tty",
                "replace",
                "max-lines",
                "eof",
            ],
            ..none
        },
        "timeout" => Launcher {
            value: "ks",
            flag: "v",
            operands: 1,
            long_value: &["kill-after", "signal"],
            long_flag: &["foreground", "preserve-status", "verbose"],
            ..none
        },
        "watch" => Launcher {
            value: "nq",
            flag: "bcegprtwx",
            attached: "d",
            long_value: &["interval", "equexit"],
            long_flag: &[
                "beep",
                "color",
                "differences",
                "errexit",
                "chgexit",
                "no-title",
                "no-wrap",
                "precise",
                "exec",
            ],
            after: After::ShellText,
            ..none
        },
        "sudo" => Launcher {
            value: "ughpCTURDrt",
            flag: "AbBEHknPS",
            long_value: &[
                "user", "group", "host", "prompt", "chdir", "chroot", "role", "type",
            ],
            long_flag: &["preserve-env", "non-interactive", "set-home", "stdin"],
            after: After::ProgramOrShell,
            ..none
        },
        "doas" => Launcher {
            value: "uC",
            flag: "n",
            after: After::ProgramOrShell,
            ..none
        },
        "flock" => Launcher {
            value: "wE",
            flag: "sxeunoF",
            operands: 1,
            long_value: &["timeout", "conflict-exit-code"],
            long_flag: &[
                "shared",
                "exclusive",
                "unlock",
                "nonblock",
                "close",
                "no-fork",
                "verbose",
            ],
            ..none
        },
        "strace" => Launcher {
            value: "aeEIoOpPsSuUXb",
            flag: "cCdfFiknqrtTvVwxyYzZ",
            ..none
        },
        "ionice" => Launcher {
            value: "cnpPu",
            flag: "t",
            long_value: &["class", "classdata"],
            long_flag: &["ignore"],
            ..none
        },
        "taskset" => Launcher {
            flag: "acp",
            operands: 1,
            long_flag: &["all-tasks", "cpu-list", "pid"],
            ..none
        },
        "chrt" => Launcher {
            value: "TPD",
            flag: "abdfioRrv",
            operands: 1,
            ..none
        },
        "chroot" => Launcher {
            operands: 1,
            after: After::ProgramOrShell,
            ..none
        },
        "ssh" => Launcher {
            value: "BbcDEeFIiJLlmOopQRSWw",
            flag: "46AaCfGgKkMNnqsTtVvXxYy",
            operands: 1,
            after: After::ShellText,
            ..none
        },
        "npx" | "bunx" | "pnpx" => package,
        "uvx" => Launcher {
            value: "pw",
            ..package
        },
        _ => return None,
    })
}

/// Programs that start one of their later words, or read commands, in more ways than a [`Launcher`] can say.
fn starts_later(prog: &str) -> bool {
    matches!(
        prog,
        "gtimeout"
            | "setarch"
            | "linux32"
            | "linux64"
            | "choom"
            | "uclampset"
            | "cross-env"
            | "unbuffer"
            | "rlwrap"
            | "setpriv"
            | "prlimit"
            | "numactl"
            | "fakeroot"
            | "firejail"
            | "bwrap"
            | "pkexec"
            | "run0"
            | "sg"
            | "entr"
            | "hyperfine"
            | "perf"
            | "valgrind"
            | "wsl"
            | "xvfb-run"
            | "dbus-run-session"
            | "caffeinate"
            | "at"
            | "batch"
            | "corepack"
            | "start-process"
            | "saps"
            | "invoke-command"
            | "icm"
            | "start-job"
            | "sajb"
            | "foreach-object"
            | "foreach"
            | "where-object"
    )
}

/// The subcommands after which a program starts another one.
fn run_subcommands(prog: &str) -> Option<&'static [&'static str]> {
    Some(match prog {
        "docker" | "podman" | "nerdctl" | "docker-compose" | "kubectl" => {
            &["run", "exec", "create", "debug"]
        }
        "npm" | "pnpm" | "yarn" => &["exec", "x", "dlx"],
        "uv" | "poetry" | "pipenv" | "conda" | "mamba" | "bundle" | "mise" | "rye" | "hatch"
        | "pipx" | "direnv" => &["run", "exec", "x", "tool"],
        "bun" => &["x"],
        _ => return None,
    })
}

/// Matches an option whose value is a command the program starts; the first group is the value when it is attached.
pub(super) fn option_command(prog: &str) -> Option<&'static regex::Regex> {
    Some(match prog {
        "rg" => re!("(?s)^--(?:pre|hostname-bin)(?:=(.*))?$"),
        "sort" => re!("(?s)^--co[a-z-]*(?:=(.*))?$"),
        "ag" => re!("(?s)^--pag[a-z]*(?:=(.*))?$"),
        "rsync" => re!("(?s)^(?:-[a-zA-Z]*?e|--rsh|--rsync-path)=?(.*)$"),
        "scp" => re!("(?s)^-[1346ABCOpqRrTv]*[SD](.*)$"),
        "sftp" => re!("(?s)^-[1346AaCfNpqrv]*[SD](.*)$"),
        "tar" => re!(
            "(?s)^(?:-[A-Za-z]*?[IF]|--(?:us|to-c|inf|new-|rs|rm)[a-z-]*=?|(?:--checkpoint-[a-z]*=)?exec=)(.*)$"
        ),
        "split" => re!("(?s)^--f[a-z]*(?:=(.*))?$"),
        "man" => re!("(?s)^(?:-[PH]|--pager=?|--html=?)(.*)$"),
        "wget" => re!("(?s)^--use-a[a-z-]*(?:=(.*))?$"),
        "nc" | "ncat" | "netcat" => {
            re!("(?s)^(?:-[a-zA-Z0-9]*?[ec]|--(?:ex?e?c?|sh[a-z-]*|lu[a-z-]*)(?:=|$))(.*)$")
        }
        _ => return None,
    })
}

/// Programs that only read what they are given, or whose words are often text, beside those the ratings know. For any
/// other program without a rule here, each name among its words counts as a program.
fn reads_words(prog: &str) -> bool {
    matches!(
        prog,
        "jq" | "gh"
            | "cd"
            | "pushd"
            | "curl"
            | "diff"
            | "cmp"
            | "cut"
            | "tr"
            | "uniq"
            | "nl"
            | "tac"
            | "comm"
            | "column"
            | "md5sum"
            | "sha256sum"
            | "test"
            | "let"
            | "["
            | "[["
    )
}

/// Builtins that evaluate their words, also a `$(...)` in quoted text.
fn evaluates(prog: &str) -> bool {
    matches!(
        prog,
        "let"
            | "declare"
            | "typeset"
            | "local"
            | "readonly"
            | "export"
            | "unset"
            | "test"
            | "["
            | "[["
            | "read"
            | "mapfile"
            | "readarray"
            | "wait"
            | "getopts"
            | "compgen"
            | "complete"
    )
}

/// A setting of a variable that says where programs are found, or which program another one starts.
fn is_program_variable(word: &str) -> bool {
    re!(
        "^(?:PATH|IFS|PS[0-9]|ENV|BASH_ENV|SHELL|EDITOR|VISUAL|PAGER|BROWSER|PROMPT_COMMAND|NODE_OPTIONS|(?:LD|DYLD|GIT|PYTHON|PERL5|RUBY)[A-Z_]*|[A-Z_]+_(?:PAGER|EDITOR|COMMAND|ASKPASS|RSH))\\+?="
    )
    .is_match(word)
}

/// Languages with an option for code that [`is_interpreter`] does not name.
fn is_other_language(prog: &str) -> bool {
    re!(
        "^(?:lua[0-9.]*|luajit|rscript|osascript|tclsh|expect|julia|groovy|elixir|tsx|ts-node|pypy[0-9.]*)$"
    )
    .is_match(prog)
}

/// Does an awk program start another one? `||` is "or".
fn awk_starts(script: &str) -> bool {
    re!("(?-u:\\b)system(?-u:\\b)|getline|[|@]").is_match(&script.replace("||", " "))
}

/// Text a shell runs that the reader does not follow: `${ cmd; }`, a value read as a prompt (`${x@P}`), backticks in
/// backticks, and a program `PowerShell` takes from a group (`& (...)`).
fn holds_other_code(src: &str) -> bool {
    let mut chars = src.chars();
    let mut ticked = false;
    while let Some(c) = chars.next() {
        if c == '`' {
            ticked = true;
        } else if c == '\\' && chars.next() == Some('`') && ticked {
            return true;
        }
    }
    re!("\\$\\{[{s}|]|@P\\}|(?:^|[;|{(\n])[ \\t]*(?:&|\\.[ \\t])[ \\t]*\\(").is_match(src)
}

/// `src` without the bodies of its `<<` documents when each one is plain data for the command it is given to. `None`
/// when that cannot be told: the body may hold a substitution, or the text is not one this reads.
fn without_documents(src: &str) -> Option<String> {
    let mark = re!("^<<(-?)[ \\t]*(?:'([A-Za-z0-9_.-]+)'|\"([A-Za-z0-9_.-]+)\"|([A-Za-z0-9_.-]+))");
    let mut text = src.to_owned();
    for _ in 0..MAX_DEPTH {
        let Some(at) = text.find("<<") else {
            return Some(text);
        };
        let Some(end) = text[at..].find('\n').map(|n| at + n) else {
            break;
        };
        let up_to = &text[..end];
        let Some(m) = mark.captures(&up_to[at..]) else {
            break;
        };
        let rest = &up_to[at + m[0].len()..];
        let ends = rest
            .chars()
            .next()
            .is_none_or(|c| is_js_ws(c) || ";|&)>".contains(c));
        if !ends || rest.contains("<<") || up_to.contains("((") || up_to.ends_with('\\') {
            break;
        }
        // The operator stands outside quotes and comments, in the line itself or in one `$(...)` of it.
        let stands = ["", ")", ")\""].iter().any(|close| {
            let whole = format!("{up_to}{close}");
            let line = read_line(&whole, false);
            line.heredoc && !line.unclosed
        });
        if !stands {
            break;
        }
        let bare = m.get(4).is_some();
        let name = [2, 3, 4].iter().find_map(|i| m.get(*i))?.as_str();
        let tabs = !m[1].is_empty();
        let mut from = end + 1;
        let mut found = None;
        for row in text[from..].split('\n') {
            let next = from + row.len() + 1;
            let line = if tabs {
                row.trim_start_matches('\t')
            } else {
                row
            };
            if line == name {
                found = Some(next);
                break;
            }
            if bare && (row.contains("$(") || row.contains('`')) {
                return None;
            }
            from = next;
        }
        let after = text.get(found?..).unwrap_or_default();
        // A number or a `{name}` before the operator belongs to it.
        let head = re!("(^|[{s};|&(){}<>])(?:[0-9]+|\\{[A-Za-z0-9_]+\\})$")
            .replace(&text[..at], "$1")
            .into_owned();
        text = format!("{head}{rest}\n{after}");
    }
    // A "<<" that is left may be quoted.
    (text != src && !read_line(&text, false).heredoc).then_some(text)
}

/// Can this word turn into an option when the line runs, or into several words?
fn unclear(w: &Word) -> bool {
    w.glob || w.bare > 2 || (w.level > 1 && w.text.starts_with(['-', '$', '`']))
}

/// Stands for a word that is only known when the line runs.
fn input_word() -> Word {
    Word {
        level: 3,
        bare: 3,
        ..Word::default()
    }
}

/// `text` as a word known as well as `like`.
fn word_like(like: &Word, text: &str) -> Word {
    Word {
        text: text.to_owned(),
        ..like.clone()
    }
}

fn texts(words: &[Word]) -> Vec<&str> {
    words.iter().map(|w| w.text.as_str()).collect()
}

// ---- the walk -----------------------------------------------------------------------------------

/// The programs the line `raw` names, wherever they stand, with [`UNKNOWN_PROGRAM`] when they cannot all be known. A
/// script file goes by its name. `line` is `raw` as read. With `windows`, a command inside a word is known only when the
/// shells of Windows all read it the same way.
pub(super) fn every_program(raw: &str, line: &Line<'_>, windows: bool) -> Vec<String> {
    let mut walk = Walk {
        windows,
        out: Vec::new(),
        seen: HashSet::new(),
        left: MAX_READ,
    };
    walk.read(raw, Some(line), 0);
    walk.out
}

struct Walk {
    windows: bool,
    out: Vec<String>,
    seen: HashSet<String>,
    left: usize,
}

impl Walk {
    fn add(&mut self, name: String) {
        if !name.is_empty() && !self.out.contains(&name) {
            // A list this long is not one a person wrote: the rest is not looked at by name.
            if self.out.len() < 256 {
                self.out.push(name);
            } else {
                self.unknown();
            }
        }
    }

    fn unknown(&mut self) {
        if !self.out.iter().any(|p| p == UNKNOWN_PROGRAM) {
            self.out.push(UNKNOWN_PROGRAM.to_owned());
        }
    }

    fn unknown_if(&mut self, unknown: bool) {
        if unknown {
            self.unknown();
        }
    }

    /// Counts work; false, and unknown, when there is no room for it.
    fn take(&mut self, work: usize, depth: u32) -> bool {
        match self.left.checked_sub(work + 16) {
            Some(left) if depth <= MAX_DEPTH => {
                self.left = left;
                true
            }
            _ => {
                self.left = 0;
                self.unknown();
                false
            }
        }
    }

    /// `word` stands where a program's name goes.
    fn named(&mut self, word: &Word, text: &str) {
        let name = program_name(text);
        // A glob, a variable of cmd or an escape of cmd in the name: the shell looks up another one.
        let odd = name.contains(|c: char| {
            "^%!$\"'{}<>|&;()*?,=@".contains(c) || ('\u{2018}'..='\u{201e}').contains(&c)
        }) || (name.contains('[') && !matches!(name.as_str(), "[" | "[["));
        let keyword = matches!(
            name.as_str(),
            "if" | "for" | "while" | "until" | "case" | "select"
        );
        if word.level > 1 || name.is_empty() || keyword || odd {
            self.unknown();
        } else {
            self.add(name);
        }
    }

    fn text(&mut self, src: &str, depth: u32) {
        self.read(src, None, depth);
    }

    fn read(&mut self, src: &str, whole: Option<&Line<'_>>, depth: u32) {
        if js_trim(src).is_empty() || self.seen.contains(src) || !self.take(src.len(), depth) {
            return;
        }
        self.seen.insert(src.to_owned());
        self.unknown_if(holds_other_code(src));
        self.unknown_if(self.windows && whole.is_none() && windows::readings(src).is_none());
        let (own, plain, other);
        let mut line = if let Some(line) = whole {
            line
        } else {
            own = read_line(src, false);
            &own
        };
        if line.heredoc {
            if let Some(rest) = without_documents(src) {
                plain = rest;
                other = read_line(&plain, false);
                line = &other;
            } else {
                self.unknown();
            }
        }
        // The ")" of a `case` inside `$(...)` ends the substitution for this reader.
        let case = re!("(?:^|[{s};(`])case[{s}]+[^{s}]+[{s}]+in[{s}]")
            .find(src)
            .is_some_and(|m| {
                src[..m.start()].contains(['(', '`']) || m.as_str().starts_with(['(', '`'])
            });
        self.unknown_if(line.deep || line.unclosed || case);
        for cmd in &line.cmds {
            if self.left == 0 {
                return;
            }
            if !cmd.words.iter().all(|w| assignment(&w.text).is_some()) {
                self.started(&cmd.words, depth, After::Program);
            } else if cmd
                .words
                .iter()
                .any(|w| w.code || is_program_variable(&w.text))
            {
                // Nothing is started here. A variable set on its own counts for the commands after it.
                self.unknown();
            }
        }
    }

    /// The code a shell is given in one word.
    fn code(&mut self, word: Option<&Word>, depth: u32) {
        match word {
            Some(w) if w.level < 2 => self.text(&w.text, depth + 1),
            _ => self.unknown(),
        }
    }

    /// `words` start a program, after the variables set for it.
    fn started(&mut self, words: &[Word], depth: u32, after: After) {
        if !self.take(words.len(), depth) {
            return;
        }
        self.unknown_if(resolve_program(words, false).sets);
        let Some(i) = words.iter().position(|w| assignment(&w.text).is_none()) else {
            return;
        };
        let word = &words[i];
        let version = word.text.rfind('@').filter(|at| {
            after == After::Package
                && !word.text[*at..].contains('/')
                && word.text[..*at]
                    .chars()
                    .next_back()
                    .is_some_and(|c| c != '@' && c != '/')
        });
        self.named(word, version.map_or(&word.text, |at| &word.text[..at]));
        // `function f { ... }`, and a block that is given to a PowerShell command.
        let block = words
            .iter()
            .skip(i + 1)
            .position(|w| w.text == "{" && w.quoted_at.is_none());
        if let Some(at) = block {
            self.later(&words[i + at + 2..], depth);
        }
        self.program(&program_name(&word.text), &words[i + 1..], depth);
    }

    /// Any of `words` may be the program, or a whole command in one word.
    fn later(&mut self, words: &[Word], depth: u32) {
        let mut tried = 0;
        for (i, word) in words.iter().enumerate() {
            if self.left == 0 {
                return self.unknown();
            }
            self.left -= 1;
            let option = re!("(?s)^-(?:-[^=]*=?|.)")
                .find(&word.text)
                .map_or(0, |m| m.end());
            let value = &word.text[option..];
            if word.level > 1 || (word.quoted_at.is_none() && value.contains(['*', '?', '['])) {
                self.unknown();
                continue;
            }
            if value.contains(|c: char| is_js_ws(c) || "\"'\\`$;|&<>(){}*?[]~!".contains(c)) {
                self.text(value, depth + 1);
                continue;
            }
            if value.is_empty() || assignment(value).is_some() || !is_name(value) {
                continue;
            }
            let name = program_name(value);
            self.add(name.clone());
            if option > 0 || !starts_others(&name) {
                continue;
            }
            tried += 1;
            if tried > MAX_CANDIDATES {
                return self.unknown();
            }
            self.program(&name, &words[i + 1..], depth + 1);
        }
    }

    fn launch(&mut self, l: &Launcher, rest: &[Word], depth: u32) {
        let shell_alone = matches!(l.after, After::ProgramOrShell | After::ShellText);
        let i = match l.skip_options(rest) {
            Ok(i) => i,
            Err(i) => {
                // A shell that is started without a program reads its commands.
                let alone = rest[i..].iter().all(|w| w.text.starts_with('-'));
                self.unknown_if(shell_alone && alone);
                return self.later(&rest[i..], depth);
            }
        };
        // An unknown word among its own operands can hold more than one word, or an option.
        self.unknown_if(rest.iter().skip(i).take(l.operands).any(|w| w.bare > 2));
        let words = rest.get(i + l.operands..).unwrap_or_default();
        let Some(first) = words.first() else {
            return self.unknown_if(shell_alone);
        };
        if first.level < 2 && first.text.starts_with('-') {
            return self.later(words, depth);
        }
        if l.after != After::ShellText {
            return self.started(words, depth + 1, l.after);
        }
        self.unknown_if(words.iter().any(|w| w.level > 1));
        self.text(&texts(words).join(" "), depth + 1);
    }

    /// Each name among the words of a program without a rule.
    fn names(&mut self, rest: &[Word]) {
        for w in rest {
            for t in re!("[^A-Za-z0-9_.+/\\\\-]+").split(&w.text) {
                if t.is_empty() || t.bytes().all(|b| b.is_ascii_digit()) {
                    continue;
                }
                self.add(program_name(t));
                // a value attached to its option
                if re!("^-[A-Za-z0-9_].").is_match(t) {
                    self.add(program_name(&t[2..]));
                }
            }
        }
    }

    #[expect(clippy::too_many_lines, reason = "one rule per kind of interpreter")]
    fn interpreter(&mut self, prog: &str, rest: &[Word], depth: u32) {
        let args = texts(rest);
        let first = args.first().copied().unwrap_or_default();
        let (shell, python) = (is_shell(prog), prog.starts_with("python"));
        let script = matches!(prog, "node" | "nodejs" | "bun" | "deno");
        let info = match first {
            "--version" | "--help" => true,
            "-V" => python,
            "-h" => python || script || matches!(prog, "perl" | "php"),
            "-v" => script || matches!(prog, "perl" | "php"),
            _ => false,
        };
        if info {
            return; // starts nothing
        }
        // `-n` reads the script and runs none of it.
        if shell
            && first == "-n"
            && rest.len() > 1
            && rest[1..]
                .iter()
                .all(|w| w.bare < 3 && !w.text.starts_with(['-', '+']))
        {
            return;
        }
        if shell {
            for w in rest {
                if re!("^--(?:init-)?c[a-z]*=").is_match(&w.text) {
                    let code = w.text.split_once('=').map_or("", |(_, code)| code);
                    self.code(Some(&word_like(w, code)), depth);
                }
            }
        }
        if prog == "bun" {
            for t in launched(prog, &args) {
                self.unknown_if(rest.iter().any(|w| w.level > 1));
                self.text(&t, depth + 1);
            }
        }
        let own = own_program(prog, &args);
        // It reads its program from its input, or takes code in a language this file does not read.
        let before = own.at.map_or(rest, |at| &rest[..rest.len().min(at + 1)]);
        let node = matches!(prog, "node" | "nodejs");
        let tests = node && own.at.is_none() && args.contains(&"--test"); // finds its files by name
        self.unknown_if(
            (own.at.is_none() && !tests)
                || (!shell && own.code)
                || (!own.found && own.at.is_some() && !own.code)
                || before.iter().any(|w| w.level > 1),
        );
        if script {
            for (i, w) in before.iter().enumerate() {
                let loads = re!(
                    "(?s)^(?:-r|--(?:import|require|preload|loader|experimental-loader))(?:=(.*))?$"
                );
                let Some(c) = loads.captures(&w.text) else {
                    continue;
                };
                let next = args.get(i + 1).copied().unwrap_or_default();
                let loaded = c.get(1).map_or(next, |m| m.as_str());
                if loaded.starts_with("data:") {
                    self.unknown();
                } else {
                    self.add(program_name(loaded));
                }
            }
        }
        // "x|" opens a program
        let opens = re!("(?s)^-[mM].*[^A-Za-z0-9_:,=.-]|^[{s}]*\\||\\|[{s}]*$");
        self.unknown_if(prog == "perl" && args.iter().any(|a| opens.is_match(a)));
        // python -i goes on with its input
        self.unknown_if(
            python
                && before
                    .iter()
                    .any(|w| re!("^-[A-VYZa-z]*i").is_match(&w.text)),
        );
        let Some(mut at) = own.at else { return };
        let own_word = args.get(at).copied().unwrap_or_default();
        if !own.code {
            // A script file, or python's module, by its name.
            let module = re!("(?i-u:^-[a-ln-z]*m)([^\n]*)$")
                .captures(own_word)
                .and_then(|c| c.get(1))
                .map(|m| m.as_str());
            let name = match module {
                Some("") => args.get(at + 1).copied().unwrap_or_default(),
                Some(module) => module,
                None => own_word,
            };
            self.add(program_name(name));
            self.unknown_if(
                module.is_some() && matches!(name, "timeit" | "code" | "asyncio" | "pdb"),
            );
            // After an option this file does not know, the "script" may be its value (`bash --rcfile a -c b`).
            let more = (module.is_none() && at > 0)
                .then(|| args.iter().skip(at + 1).position(|a| is_code_flag(prog, a)))
                .flatten();
            let Some(more) = more else { return };
            at += more + 2;
            self.unknown_if(!shell);
        }
        if !shell {
            return;
        }
        while let Some(a) = args
            .get(at)
            .filter(|a| a.len() > 1 && a.starts_with(['-', '+']))
        {
            at += if re!("^[-+][a-z]*o$").is_match(a) {
                2
            } else {
                1
            };
        }
        self.code(rest.get(at), depth);
    }

    fn git(&mut self, rest: &[Word]) {
        let text = |i: usize| rest.get(i).map_or("", |w| w.text.as_str());
        let mut i = 0;
        let mut values = HashSet::new();
        while text(i).starts_with('-') {
            let a = text(i);
            self.unknown_if(if a == "-c" {
                !git::is_plain_setting(text(i + 1))
            } else {
                (a.starts_with("-c") && a.len() > 2)
                    || a.starts_with("--exec-path=")
                    || a.starts_with("--config-env")
            });
            if a == "-C" || git::takes_value(a) {
                i += 1;
                values.insert(i);
            }
            i += 1;
        }
        let sub = text(i);
        let message = |at: usize| {
            at > i
                && matches!(sub, "commit" | "tag" | "merge" | "stash" | "notes")
                && re!("^(?:-[a-zA-Z]*m|--message)$").is_match(text(at - 1))
        };
        let paths = (i + 1..rest.len()).find(|at| text(*at) == "--");
        // One word that is a value, a message or a path cannot turn into an option.
        let odd = rest.iter().enumerate().any(|(at, w)| {
            let operand = values.contains(&at) || message(at) || paths.is_some_and(|p| at > p);
            unclear(w) && (w.bare > 1 || !operand)
        });
        let args = texts(rest.get(i + 1..).unwrap_or_default());
        // A setting that is written can name a program for a later call, and so can an alias. A subcommand that is not
        // git's own is an alias, or a program named after it.
        self.unknown_if(
            odd || sub == "send-email"
                || git::runs_program(sub, &args)
                || (sub == "config" && !git::writes_plain_setting(&args))
                || !(sub.is_empty() || git::is_own_subcommand(sub)),
        );
    }

    fn powershell(&mut self, rest: &[Word], depth: u32) {
        if !self.take(rest.len(), depth) {
            return;
        }
        let args: Vec<String> = rest
            .iter()
            .map(|w| {
                let dash = ['\u{2013}', '\u{2014}', '\u{2015}', '/'];
                w.text
                    .strip_prefix(dash)
                    .map_or_else(|| w.text.clone(), |t| format!("-{t}"))
            })
            .collect();
        self.unknown_if(rest.iter().any(|w| w.level > 1));
        let at = |re: &regex::Regex| args.iter().position(|a| re.is_match(a));
        if let Some(i) = at(re!("^-(?i-u:e(?:c|n[a-z]*)?)$")) {
            let encoded = args.get(i + 1).map_or("", String::as_str);
            return self.text(&utf16le_from_base64(encoded), depth + 1);
        }
        let command = at(re!(
            "^-(?i-u:c|co|com|comm|comma|comman|command|cwa|commandwithargs)$"
        ));
        if let (None, Some(file)) = (command, at(re!("^-(?i-u:f(?:i|il|ile)?)$"))) {
            match args.get(file + 1) {
                Some(name) if name != "-" => self.add(program_name(name)),
                _ => self.unknown(),
            }
            return;
        }
        let first = command
            .map(|c| c + 1)
            .or_else(|| args.iter().position(|a| !a.starts_with('-')));
        let Some(first) = first.filter(|i| args.get(*i).is_some_and(|a| a != "-")) else {
            return self.unknown_if(at(re!("^--?(?i-u:version|help|h|\\?)$")).is_none());
        };
        self.text(&args[first..].join(" "), depth + 1);
        // The first plain word may be the value of an option (`-ExecutionPolicy RemoteSigned npm`).
        if command.is_none() && first > 0 && first + 1 < rest.len() {
            self.powershell(&rest[first + 1..], depth + 1);
        }
    }

    /// All the words as one text a shell runs.
    fn joined(&mut self, rest: &[Word], depth: u32) {
        self.unknown_if(rest.is_empty() || rest.iter().any(|w| w.level > 1));
        self.text(&texts(rest).join(" "), depth + 1);
    }

    /// What the program `prog` starts when it is given `rest`.
    #[expect(clippy::too_many_lines, reason = "one rule per program")]
    fn program(&mut self, prog: &str, rest: &[Word], depth: u32) {
        if !self.take(4 * rest.len(), depth) {
            return;
        }
        let args = texts(rest);
        let first = args.first().copied().unwrap_or_default();
        let any = |re: &regex::Regex| args.iter().any(|a| re.is_match(a));
        let unread = rest.iter().any(|w| w.level > 1);
        match prog {
            "eval" if first == "--" => return self.program(prog, &rest[1..], depth + 1),
            "eval" | "iex" | "invoke-expression" => return self.joined(rest, depth),
            _ => {}
        }
        self.unknown_if(
            (evaluates(prog) || (prog == "printf" && first.starts_with("-v")))
                && rest.iter().any(|w| w.code),
        );
        self.unknown_if(
            matches!(prog, "mapfile" | "readarray" | "compgen" | "complete")
                && any(re!("^-[a-zA-Z]*C")),
        );
        if is_interpreter(prog) {
            self.interpreter(prog, rest, depth);
            if run_subcommands(prog).is_none() {
                return;
            }
        }
        match prog {
            "powershell" | "pwsh" => return self.powershell(rest, depth),
            "cmd" => {
                let texts = launched(prog, &args);
                self.unknown_if(unread || (texts.is_empty() && !args.contains(&"/?")));
                for t in texts {
                    self.unknown_if(re!("(?:^|[{s}&|(])(?i-u:if|for)[{s}]").is_match(&t));
                    // cmd ends a name at these too
                    self.text(
                        &t.replace([',', ';', '='], " ").replace('/', " /"),
                        depth + 1,
                    );
                    self.text(&t, depth + 1);
                }
                return;
            }
            "source" | "." => {
                return match rest.first() {
                    Some(w) if w.level < 2 && !is_stdin_file(&w.text) => {
                        self.add(program_name(&w.text));
                    }
                    _ => self.unknown(),
                };
            }
            // only looks a program up
            "command" if re!("^-[pvV]*[vV]").is_match(first) => return,
            "export" => {
                self.unknown_if(unread || args.iter().any(|a| is_program_variable(a)));
                return self.names(rest);
            }
            "declare" | "typeset" | "local" | "readonly" => {
                return self.unknown_if(args.iter().any(|a| is_program_variable(a)));
            }
            "alias" => {
                for w in rest {
                    if let Some((_, code)) = w.text.split_once('=') {
                        self.code(Some(&word_like(w, code)), depth);
                    }
                }
                return;
            }
            "find" | "fd" | "fdfind" => return self.found(prog, rest, depth),
            "xargs" => return self.xargs(rest, depth),
            "parallel" => {
                let from = args.iter().position(|a| a.starts_with(":::"));
                let words = &rest[..from.unwrap_or(rest.len())];
                if words.iter().all(|w| w.text.starts_with('-')) {
                    self.unknown_if(from.is_none());
                    return self.later(&rest[from.map_or(0, |f| f + 1)..], depth);
                }
                let words: Vec<Word> = words.iter().filter(|w| w.text != "{}").cloned().collect();
                return self.later(&words, depth);
            }
            "ssh" | "scp" | "sftp" => {
                let command = re!("(?s)(?i-u:proxy|local|knownhosts)(?i-u:command)[= ](.*)$");
                for c in args.iter().filter_map(|a| command.captures(a)) {
                    self.text(&c[1], depth + 1);
                }
            }
            _ => {}
        }
        if let Some(l) = launcher(prog) {
            return self.launch(&l, rest, depth);
        }
        if (is_runner(prog) && run_subcommands(prog).is_none()) || starts_later(prog) {
            self.unknown_if(
                rest.is_empty()
                    || matches!(prog, "at" | "batch")
                    || (matches!(prog, "su" | "script") && !any(re!("^(?:-[a-z]*c|--command)")))
                    // cmd reads the variables again
                    || (matches!(prog, "call" | "start") && args.iter().any(|a| a.contains('%'))),
            );
            return self.later(rest, depth);
        }
        if let Some(subs) = run_subcommands(prog) {
            let first = args.iter().position(|a| !a.starts_with('-'));
            self.unknown_if(first.is_some_and(|i| rest[i].level > 1));
            // "npm install x" installs x
            let at = args
                .iter()
                .enumerate()
                .position(|(i, a)| subs.contains(a) && (*a != "x" || Some(i) == first));
            if let Some(at) = at {
                let words = &rest[at + 1..];
                let container = matches!(
                    prog,
                    "docker" | "podman" | "nerdctl" | "docker-compose" | "kubectl"
                );
                if container || words.first().is_some_and(|w| w.text.starts_with('-')) {
                    self.later(words, depth);
                } else {
                    self.started(words, depth + 1, After::Package);
                }
                return;
            }
            // These also start an installed program that is named where a subcommand goes, or after "run".
            if matches!(prog, "pnpm" | "yarn" | "bun")
                && let Some(a) = args.iter().find(|a| !a.starts_with('-') && **a != "run")
            {
                self.add(program_name(a));
            }
        }
        if is_other_language(prog)
            && any(re!(
                "(?s)^(?:-|(?i-u:-[a-z]*[ecp]|--eval|--print|--expression|eval)(?:=.*)?)$"
            ))
        {
            return self.unknown();
        }
        if is_awk(prog) {
            return self.awk(rest);
        }
        match prog {
            "sed" | "gsed" => {
                let starts = re!("(?:^|[^A-Za-z_])[gpiIMm0-9]*e");
                let scripts = sed_scripts(&args);
                return self.unknown_if(scripts.is_none_or(|scripts| {
                    scripts
                        .iter()
                        .any(|s| !is_plain_sed(s) && starts.is_match(s))
                        || rest.iter().any(|w| {
                            w.level > 1 && (w.bare > 2 || scripts.contains(&w.text.as_str()))
                        })
                }));
            }
            "git" => return self.git(rest),
            _ => {}
        }
        self.unknown_if(reads_commands(prog, rest, &args));
        self.unknown_if(matches!(prog, "rg" | "file") && has_unpacking_option(prog, &args));
        let Some(option) = option_command(prog) else {
            if !(is_reader(prog) || run_subcommands(prog).is_some() || reads_words(prog)) {
                self.names(rest);
            }
            return;
        };
        self.unknown_if(rest.iter().any(unclear));
        if is_reach_out(prog) && !matches!(prog, "rsync" | "scp" | "sftp") {
            self.names(rest);
        }
        for (i, a) in args.iter().enumerate() {
            let Some(c) = option.captures(a) else {
                continue;
            };
            let attached = c.get(1).map_or("", |m| m.as_str());
            let value = if attached.is_empty() {
                rest.get(i + 1).cloned()
            } else {
                Some(word_like(&rest[i], attached))
            };
            // `rsync -e ssh` gives ssh a machine and a command, so it does not read commands.
            let value = value.map(|w| {
                if re!("^ssh(?-u:\\b)").is_match(&w.text) {
                    word_like(&w, &format!("{} x x", w.text))
                } else {
                    w
                }
            });
            self.code(value.as_ref(), depth);
        }
    }

    /// `find -exec` and the like: a command up to `;` or `{} +`.
    fn found(&mut self, prog: &str, rest: &[Word], depth: u32) {
        self.unknown_if(rest.iter().any(unclear));
        let exec = if prog == "find" {
            re!("^-(?:exec|execdir|ok|okdir)$")
        } else {
            re!("^(?:-[a-zA-Z]*[xX]|--exec(?:-batch)?)$")
        };
        let mut i = 0;
        while i < rest.len() {
            if !exec.is_match(&rest[i].text) {
                i += 1;
                continue;
            }
            let from = i + 1;
            let mut end = from;
            while end < rest.len()
                && rest[end].text != ";"
                && !(rest[end].text == "+" && rest[end - 1].text == "{}")
            {
                end += 1;
            }
            // A name that find puts in is one word, and starts with the folder it looked in.
            let words: Vec<Word> = rest[from..end]
                .iter()
                .map(|w| Word {
                    level: if w.text.contains("{}") { 2 } else { w.level },
                    ..w.clone()
                })
                .collect();
            self.started(&words, depth + 1, After::Program);
            i = end + 1;
        }
    }

    /// The words from the input of xargs come last, or stand in place of a mark.
    fn xargs(&mut self, rest: &[Word], depth: u32) {
        let Some(l) = launcher("xargs") else { return };
        let replaces = re!("^(?:-[0rtpxo]*I|-i|--replace)");
        let Some(at) = rest.iter().position(|w| replaces.is_match(&w.text)) else {
            let mut words = rest.to_vec();
            if rest.iter().any(|w| !w.text.starts_with('-')) {
                words.push(input_word());
            }
            return self.launch(&l, &words, depth);
        };
        let apart = re!("^-[0rtpxo]*I$").is_match(&rest[at].text);
        let mark = if apart {
            rest.get(at + 1).map_or("", |w| w.text.as_str())
        } else {
            re!("(?s)^(?:-[0rtpxo]*[Ii]|--replace=)(.+)$")
                .captures(&rest[at].text)
                .and_then(|c| c.get(1))
                .map_or("", |m| m.as_str())
        };
        let mark = if mark.is_empty() { "{}" } else { mark };
        let words: Vec<Word> = rest
            .iter()
            .enumerate()
            .map(|(i, w)| {
                let mut w = w.clone();
                if i > at + usize::from(apart) && w.text.contains(mark) {
                    (w.level, w.bare) = (3, 3);
                }
                w
            })
            .collect();
        self.launch(&l, &words, depth);
    }

    fn awk(&mut self, rest: &[Word]) {
        let text = |i: usize| rest.get(i).map_or("", |w| w.text.as_str());
        let mut i = 0;
        while text(i).len() > 1 && text(i).starts_with('-') && text(i) != "--" {
            i += if re!("^-[Fvfiel]$").is_match(text(i)) {
                2
            } else {
                1
            };
        }
        i += usize::from(text(i) == "--");
        // its options and its script
        let own = &rest[..rest.len().min(i + 1)];
        for (at, w) in own.iter().enumerate().skip(1) {
            if own[at - 1].text == "-f" {
                self.add(program_name(&w.text));
            }
        }
        self.unknown_if(
            rest.get(i).is_some_and(|w| w.level > 1)
                || rest.iter().take(i).any(unclear)
                || own
                    .iter()
                    .any(|w| awk_starts(&w.text) || w.text == "-" || is_stdin_file(&w.text)),
        );
    }
}

/// Programs that read commands from their input when they are given these arguments.
fn reads_commands(prog: &str, rest: &[Word], args: &[&str]) -> bool {
    let before = |i: usize| i.checked_sub(1).map_or("", |at| args[at]);
    match prog {
        "make" | "gmake" => args.iter().enumerate().any(|(i, a)| {
            rest[i].proc
                || re!("^(?:-[a-zA-Z]*f|--(?:f|mak)[a-z]*=)(?:-|/dev/stdin)$").is_match(a)
                || ((*a == "-" || is_stdin_file(a))
                    && re!("^(?:-[a-zA-Z]*f|--(?:f|mak)[a-z]*)$").is_match(before(i)))
        }),
        "sqlite3" => {
            let value = re!("^--?(?:init|cmd|separator|newline|nullvalue|maxsize|mmap|heap|vfs)$");
            let operands = args
                .iter()
                .enumerate()
                .filter(|(i, a)| !a.starts_with('-') && !value.is_match(before(*i)));
            operands.count() < 2
        }
        "ed" | "ex" => true,
        "vi" | "vim" | "nvim" | "view" | "rvim" => {
            args.iter().any(|a| re!("^-[eEs]*$").is_match(a))
                || !args
                    .iter()
                    .any(|a| re!("^(?:-c|\\+|--(?:cmd|version|help)$|-h$)").is_match(a))
        }
        // The letters without a dash take their values from the next words.
        "tar" => args
            .first()
            .is_some_and(|a| re!("^[A-Za-z]*[IF][A-Za-z]*$").is_match(a)),
        _ => false,
    }
}

/// Has this program a rule for the programs it starts?
fn starts_others(name: &str) -> bool {
    is_interpreter(name)
        || launcher(name).is_some()
        || is_runner(name)
        || starts_later(name)
        || run_subcommands(name).is_some()
        || option_command(name).is_some()
        || is_other_language(name)
        || is_awk(name)
        || matches!(
            name,
            "eval"
                | "source"
                | "."
                | "alias"
                | "export"
                | "iex"
                | "invoke-expression"
                | "cmd"
                | "powershell"
                | "pwsh"
                | "find"
                | "fd"
                | "fdfind"
                | "git"
                | "sed"
                | "gsed"
        )
}
