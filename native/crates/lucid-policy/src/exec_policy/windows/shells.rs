// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Runs the same lines through the real shells: cmd, Windows `PowerShell` and `pwsh` on Windows, sh elsewhere (and
//! `pwsh` when `LUCID_PWSH` names it). A small program, `words`, writes down what it was given; `mark` is the same
//! program under another name, and no line that counts as plain may start it.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use super::{is_bare_word, is_prefix, is_quoted_text, readings};
use crate::command_words::read_line;

/// Against a shell that hangs. A run takes about a minute on a busy Windows machine.
const LIMIT: Duration = Duration::from_secs(180);

const PROGRAM: &str = r#"
use std::io::Write;
fn main() {
    let exe = std::env::current_exe().expect("a path");
    let mut text = exe.file_stem().expect("a name").to_string_lossy().into_owned();
    for word in std::env::args_os().skip(1) {
        text.push('\u{1f}');
        text.push_str(&word.to_string_lossy());
    }
    text.push('\u{1e}');
    let to = std::env::var_os("LUCID_WORDS").expect("a file");
    let mut to = std::fs::OpenOptions::new().append(true).create(true).open(to).expect("opens");
    to.write_all(text.as_bytes()).expect("write");
}
"#;

/// The two forms of batch file that package managers put in front of a program.
const SHIM: &str = "@\"%~dp0words.exe\" %*\r\n";
const OLD_SHIM: &str = "@IF EXIST \"%~dp0\\absent.exe\" (\r\n  \"%~dp0\\absent.exe\" \"x.js\" %*\r\n) ELSE (\r\n  \"%~dp0\\words.exe\" %*\r\n)\r\n";

const DRIVER: &str = r"
Import-Module Microsoft.PowerShell.Management, Microsoft.PowerShell.Utility
$PSModuleAutoLoadingPreference = 'None'
$n = 0
foreach ($line in [IO.File]::ReadAllLines((Join-Path $env:LUCID_LAB 'lines.txt'))) {
    $env:LUCID_WORDS = Join-Path (Join-Path $env:LUCID_LAB $env:LUCID_SHELL) ($n.ToString() + '.txt')
    Set-Location -LiteralPath (Join-Path (Join-Path $env:LUCID_LAB $env:LUCID_SHELL) $n.ToString())
    try { & ([scriptblock]::Create($line)) *> $null } catch { }
    $n++
}
";

/// Lines that at least one shell reads in another way than the others.
const OTHERWISE: &[&str] = &[
    r#"words "\",(mark),\"""#,
    r#"words "\",{mark},\"""#,
    r#"words "\"; mark; "\""#,
    r#"words "\"; mark #""#,
    r#"words "\"& mark &\"""#,
    "words '& mark &'",
    "words '| mark'",
    "words a #& mark",
    "words 'a' #' & mark",
    "words (mark)",
    "words a,(mark)",
    "words a$(mark)",
    "words \"$(mark)\"",
    "words a|mark",
    "words a||mark",
    "words a&mark",
    "words a;mark",
    "words `mark`",
    "words \"a\"^ b",
    "words a^b",
    "words %OS%",
    "words %OS:Windows_NT=mark%",
    "words \"%OS%\"",
    "words stash@{0}",
    "words @{u}",
    "words @args",
    "words @-a/b",
    "words a --%",
    "words -a:--",
    "words -- -a:b",
    "words ]a",
    "words a \"--%\"",
    "words -a.b",
    "words -a,b",
    "words a,@b",
    "words a, b",
    "words \"a\"b",
    "words \"a\"\"b\"",
    "words \"\"",
    "words \"a\\\\b\"",
    "words \"a b\\\"",
    "words a\\\"b c\"",
    "words \u{201c}a b\u{201d}",
    "words \"a\u{201d};mark;\u{201c}b\"",
    "words \u{2013}a.b",
    "words $a",
    "words a{mark}",
    "words <a",
    "words a>b",
    "words 'a b'",
    "shim \"a|mark\"",
    "shim \"a&mark\"",
    "oldshim \"a)else(mark\"",
    "return words a",
];

/// Lines everybody writes, which stay plain.
const EVERYDAY: &[&str] = &[
    "words",
    "words status -sb",
    "words log --oneline -20 HEAD~1",
    "words log --format=\"%h %an <%ae>\" -1",
    "words log --pretty=format:\"%h %ad | %s\" --date=short",
    "words --grep=\"^fix(ui): \" -i",
    "words show HEAD^",
    "words diff main...HEAD -- src/a.ts",
    "words -e \"fn \\w+\\(\" src",
    "words \"foo |bar\" src\\a.ts",
    "words \"^import\" C:\\Users\\a\\b.txt",
    "words \"x$\" .\\src ..\\lib",
    "words \"stash@{0}\" \"@{u}\"",
    "words commit -m \"it's one; two (three) & four\"",
    "words +%Y%m%d",
    "words install @types/node a@1.2.3",
    "words a,b,c 1,2 0x10 1.0 1kb .5 -1 -1.5 - --",
    "words /b /s:x //h/s ~/x ~",
    "words get deck.pptx /slide[1]/shape[1]",
    "words *.ts src/*.rs --glob=\"*.md\"",
];

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 >> 33).expect("fits") % n
    }

    fn pick<'a>(&mut self, from: &[&'a str]) -> &'a str {
        from[self.below(from.len())]
    }

    /// Up to `most` of `parts`, tried again until `fits`.
    fn text(&mut self, parts: &[&str], most: usize, fits: impl Fn(&str) -> bool) -> String {
        loop {
            let text: String = (0..=self.below(most)).map(|_| self.pick(parts)).collect();
            if fits(&text) {
                return text;
            }
        }
    }

    /// Any word the rules let through, not only the ones somebody thought of.
    fn word(&mut self) -> String {
        let bare = [
            "a", "Z", "mark", "0", "1", "9", "x", "_", "-", "-", "--", ".", "/", ":", "=", ",",
            "+", "~", "@", "%", "*", "?", "\\", "^", "[", "]",
        ];
        let quoted = [
            "a", "Z", "mark", "0", " ", " ", " mark ", "&", "&mark", "|", "|mark ", ";", ";mark",
            "<", ">", "(", "(mark)", ")", "{mark}", "{", "}", "#", "'", "[", "]", "$", "%", "^",
            "\\", "/", "-", "--", ".", ",", "=", ":", "@", "*", "?", "~", "+", "\u{e9}",
            "\u{4e2d}",
        ];
        if self.below(2) == 0 {
            return self.text(&bare, 7, is_bare_word);
        }
        let prefix = match self.below(3) {
            0 => self.text(&bare, 4, is_prefix),
            _ => String::new(),
        };
        let body = self.text(&quoted, 7, |t| is_quoted_text(&prefix, t));
        format!("{prefix}\"{body}\"")
    }

    fn line(&mut self) -> String {
        let programs: &[&str] = if cfg!(windows) {
            &["words", "words", "words", "words.exe", "shim", "oldshim"]
        } else {
            &["words"]
        };
        let mut line = self.pick(programs).to_owned();
        for _ in 0..=self.below(4) {
            line.push_str(self.pick(&[" ", " ", "  ", "\t"]));
            line.push_str(&self.word());
        }
        line
    }

    /// `line` with something put in at one or two places.
    fn broken(&mut self, mut line: String) -> String {
        let parts = [
            "\"", "\"", "\\\"", "\"\"", "'", "\\", "^", "&mark ", "& mark &", "|mark", ";mark;",
            ",(mark),", "{mark}", "$(mark)", "`", "#", "%OS%", ",", "@", "!", "<", ">", " ",
            "\u{201c}", "\u{2019}", "\u{2013}", "\u{a0}", "=", "~", ".", "(", ")",
        ];
        for _ in 0..=self.below(2) {
            let start = "oldshim".len().min(line.len());
            let places: Vec<usize> = (start..=line.len())
                .filter(|i| line.is_char_boundary(*i))
                .collect();
            line.insert_str(places[self.below(places.len())], self.pick(&parts));
        }
        line
    }
}

/// A temporary folder with the programs in it, removed on drop.
struct Lab(PathBuf);

impl Drop for Lab {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Lab {
    fn new(lines: &[String]) -> Self {
        let lab = Self(std::env::temp_dir().join(format!("lucid-shells-{}", std::process::id())));
        std::fs::create_dir(&lab.0).expect("a folder");
        let bin = lab.0.join("bin");
        std::fs::create_dir(&bin).expect("a folder");
        let source = lab.0.join("words.rs");
        std::fs::write(&source, PROGRAM).expect("write");
        let words = bin.join(format!("words{}", std::env::consts::EXE_SUFFIX));
        let built = Command::new("rustc")
            .args([
                "--edition=2024",
                "--crate-name=words",
                "-Cdebuginfo=0",
                "-o",
            ])
            .arg(&words)
            .arg(&source)
            .output()
            .expect("rustc runs");
        assert!(built.status.success(), "{built:?}");
        let mark = bin.join(format!("mark{}", std::env::consts::EXE_SUFFIX));
        std::fs::copy(&words, mark).expect("copy");
        if cfg!(windows) {
            std::fs::write(bin.join("shim.cmd"), SHIM).expect("write");
            std::fs::write(bin.join("oldshim.cmd"), OLD_SHIM).expect("write");
        }
        // Windows PowerShell reads a script without a mark in the old code page.
        std::fs::write(lab.0.join("driver.ps1"), format!("\u{feff}{DRIVER}")).expect("write");
        std::fs::write(lab.0.join("lines.txt"), lines.join("\n")).expect("write");
        lab
    }

    /// A shell that finds only the programs of this folder, and starts line `n` in a folder of its own.
    fn shell(&self, program: &Path, name: &str, n: usize) -> Command {
        let own = self.0.join(name);
        let mut c = Command::new(program);
        c.env("PATH", self.0.join("bin"))
            // Each PowerShell looks for its own modules.
            .env_remove("PSModulePath")
            .env("LUCID_LAB", &self.0)
            .env("LUCID_SHELL", name)
            .env("LUCID_WORDS", own.join(format!("{n}.txt")))
            .current_dir(own.join(n.to_string()))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        c
    }

    fn folders(&self, name: &str, lines: usize) {
        for n in 0..lines {
            std::fs::create_dir_all(self.0.join(name).join(n.to_string())).expect("a folder");
        }
    }

    /// What each program that line `n` started was given, its name first.
    fn started(&self, name: &str, n: usize) -> Vec<Vec<String>> {
        let text = std::fs::read_to_string(self.0.join(name).join(format!("{n}.txt")));
        text.unwrap_or_default()
            .split_terminator('\u{1e}')
            .map(|run| run.split('\u{1f}').map(str::to_owned).collect())
            .collect()
    }
}

fn wait(mut child: Child, until: Instant, what: &str) {
    while child.try_wait().expect("it can be asked").is_none() {
        if Instant::now() > until {
            let _ = child.kill();
            let _ = child.wait();
            panic!("{what} took too long");
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Starts one shell per line, a few at a time.
fn each_line(
    lab: &Lab,
    name: &str,
    lines: &[String],
    until: Instant,
    shell: &(dyn Fn(usize, &str) -> Command + Sync),
) {
    lab.folders(name, lines.len());
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                while let n = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                    && let Some(line) = lines.get(n)
                {
                    let child = shell(n, line).spawn().expect("the shell starts");
                    wait(child, until, line);
                }
            });
        }
    });
}

fn powershell(lab: &Lab, program: &Path, name: &str, lines: usize, until: Instant) {
    lab.folders(name, lines);
    let mut c = lab.shell(program, name, 0);
    c.args(["-NoProfile", "-NonInteractive"]);
    if cfg!(windows) {
        c.args(["-ExecutionPolicy", "Bypass"]);
    }
    c.arg("-File").arg(lab.0.join("driver.ps1"));
    wait(c.spawn().expect("PowerShell starts"), until, name);
}

/// The words of `line` after the program, as the reader has them, with every `\` as `/`.
fn read_words(reading: &str) -> Vec<String> {
    let line = read_line(reading, false);
    assert!(
        !line.compound && !line.unclosed && line.cmds.len() == 1,
        "{reading}"
    );
    let words = line.cmds[0].words.iter().skip(1);
    words.map(|w| w.text.replace('\\', "/")).collect()
}

/// `got` is `want`, or the same path in the home folder.
fn is_word(got: &str, want: &str) -> bool {
    let got = got.replace('\\', "/");
    got == want
        || want.strip_prefix('~').is_some_and(|rest| {
            let home = std::env::home_dir().unwrap_or_default();
            got.strip_prefix(&home.to_string_lossy().replace('\\', "/")) == Some(rest)
        })
}

/// What is wrong with a plain line in one shell.
fn difference(name: &str, line: &str, runs: &[Vec<String>]) -> Option<String> {
    let all = readings(line)?;
    // sh takes a bare `\` out: that reading is the last one.
    let mut want = match name {
        "sh" => read_words(all.last()?),
        _ => read_words(&line.replace('\\', "/")),
    };
    let mut runs = runs.to_vec();
    // cmd takes a bare `^` out, and one in quotes when a batch file reads the words again.
    if name.starts_with("cmd") || line.contains("shim") {
        for w in runs.iter_mut().flatten().chain(&mut want) {
            w.retain(|c| c != '^');
        }
    }
    let same = matches!(&runs[..], [run] if run[0] == "words"
        && run.len() == want.len() + 1
        && run[1..].iter().zip(&want).all(|(got, want)| is_word(got, want)));
    (!same).then(|| format!("{name}: {line:?}\n  want {want:?}\n  got  {runs:?}"))
}

fn found(name: &str) -> Option<PathBuf> {
    let path: OsString = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|folder| folder.join(name))
        .find(|file| file.is_file())
}

#[test]
fn a_plain_line_gives_a_program_the_same_words_in_every_shell_and_starts_nothing_else() {
    let start = Instant::now();
    let until = start + LIMIT;
    let mut rng = Rng(0x2026_1223);
    let mut lines: Vec<String> = EVERYDAY
        .iter()
        .chain(OTHERWISE)
        .map(|l| (*l).to_owned())
        .collect();
    for _ in 0..100 {
        let line = rng.line();
        // Most of the ones with something put in are not plain. Those that are have to hold too.
        lines.push(rng.broken(line.clone()));
        lines.push(line);
    }
    let plain: Vec<bool> = lines.iter().map(|l| readings(l).is_some()).collect();
    for line in EVERYDAY {
        assert!(readings(line).is_some(), "{line}");
    }
    for line in OTHERWISE {
        assert!(readings(line).is_none(), "{line}");
    }
    let count = plain.iter().filter(|p| **p).count();
    assert!(
        count > 110 && lines.len() - count > 100,
        "{count} of {}",
        lines.len()
    );

    let lab = Lab::new(&lines);
    let mut shells: Vec<&str> = Vec::new();
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        let cmd = std::env::var_os("ComSpec").map_or_else(|| found("cmd.exe"), |c| Some(c.into()));
        let cmd = cmd.expect("cmd");
        let old = found("powershell.exe").expect("Windows PowerShell");
        let new = found("pwsh.exe");
        assert!(new.is_some() || std::env::var_os("CI").is_none(), "no pwsh");
        shells.extend(["cmd", "cmd-s", "powershell"]);
        shells.extend(new.is_some().then_some("pwsh"));
        std::thread::scope(|scope| {
            scope.spawn(|| powershell(&lab, &old, "powershell", lines.len(), until));
            if let Some(new) = &new {
                scope.spawn(|| powershell(&lab, new, "pwsh", lines.len(), until));
            }
            scope.spawn(|| {
                each_line(&lab, "cmd", &lines, until, &|n, line| {
                    let mut c = lab.shell(&cmd, "cmd", n);
                    c.raw_arg(format!("/d /c {line}"));
                    c
                });
                // As node and others start it.
                each_line(&lab, "cmd-s", &lines, until, &|n, line| {
                    let mut c = lab.shell(&cmd, "cmd-s", n);
                    c.raw_arg(format!("/d /s /c \"{line}\""));
                    c
                });
            });
        });
    }
    #[cfg(not(windows))]
    {
        shells.push("sh");
        let sh = found("sh").expect("sh");
        each_line(&lab, "sh", &lines, until, &|n, line| {
            let mut c = lab.shell(&sh, "sh", n);
            // A word with `*` is a word here, whatever lies in the folder.
            c.args(["-f", "-c", line]);
            c
        });
        if let Some(pwsh) = std::env::var_os("LUCID_PWSH") {
            shells.push("pwsh");
            powershell(&lab, Path::new(&pwsh), "pwsh", lines.len(), until);
        }
    }

    let mut wrong = Vec::new();
    for name in shells {
        let mut marked = Vec::new();
        for (n, line) in lines.iter().enumerate() {
            let runs = lab.started(name, n);
            if plain[n] {
                // PowerShell looks for files at a `*` where the system has no other way.
                if !(cfg!(not(windows)) && name == "pwsh" && line.contains(['*', '?'])) {
                    wrong.extend(difference(name, line, &runs));
                }
            } else if runs.iter().any(|run| run[0] == "mark") {
                marked.push(line);
            }
        }
        // The lines beside the plain ones do start something else, so the check above can fail. `OTHERWISE` alone has
        // more than five of them for each shell.
        if marked.len() < 5 {
            wrong.push(format!("{name}: `mark` ran only for {marked:?}"));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} wrong\n{}",
        wrong.len(),
        wrong.join("\n")
    );
    assert!(start.elapsed() < LIMIT, "{:?}", start.elapsed());
}
