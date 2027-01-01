// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Standing answers saved by several writers at once, in both languages: each one is kept, and a save that cannot take
//! the lock writes nothing and says so. The TypeScript writers are the real modules, under Bun.

use std::io::{BufRead as _, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::time::Duration;

use lucid_base::common_lock::group_lock;
use lucid_policy::egress_policy::{EgressChoice, load_egress, record_egress_at};
use lucid_policy::exec_policy::{ExecStore, load_exec, update_exec};

/// A file that cannot be read is replaced by the choice, and its text is kept beside it.
#[test]
fn a_damaged_exec_file_is_kept_beside_the_new_one() {
    let home = Home::new("damaged");
    let exec = home.file("lucid-exec.json");
    let text = r#"{"denyPrograms":["never-this""#;
    std::fs::write(&exec, text).expect("seed");
    update_exec(&exec, |store| {
        let mut next = store.clone();
        next.danger_mode = true;
        next
    })
    .expect("saved");
    assert!(load_exec(&exec).danger_mode);
    let kept: Vec<String> = std::fs::read_dir(home.0.join(".omp"))
        .expect("list")
        .map(|e| e.expect("entry").path())
        .filter(|p| p.extension().is_some_and(|x| x == "bad"))
        .map(|p| std::fs::read_to_string(p).expect("copy"))
        .collect();
    assert_eq!(kept, [text]);
}

const ROUNDS: usize = 120;

/// How often a save that found the lock taken for its whole wait is asked again.
const TRIES: usize = 20;

/// As the TypeScript writer: a refused save is asked again, and the last refusal is the test's.
fn saved(mut save: impl FnMut() -> std::io::Result<()>) {
    for _ in 1..TRIES {
        if save().is_ok() {
            return;
        }
    }
    save().expect("saved");
}

struct Home(PathBuf);

impl Home {
    fn new(name: &str) -> Self {
        let home = std::env::temp_dir().join(format!("lucid-policy-{name}-{}", std::process::id()));
        std::fs::create_dir_all(home.join(".omp")).expect("temp home");
        Self(home)
    }

    fn file(&self, name: &str) -> PathBuf {
        self.0.join(".omp").join(name)
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Writer {
    child: Child,
    said: BufReader<ChildStdout>,
}

impl Writer {
    fn start(home: &Path, rounds: usize, name: &str, tries: usize) -> Self {
        let bun = std::env::var_os("LUCID_TEST_BUN").unwrap_or_else(|| "bun".into());
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/ts_policy_writer.ts");
        let mut child = Command::new(bun)
            .arg(script)
            .args([&rounds.to_string(), name, &tries.to_string()])
            .env("HOME", home)
            .env("USERPROFILE", home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("bun runs");
        let mut said = BufReader::new(child.stdout.take().expect("piped"));
        let mut line = String::new();
        said.read_line(&mut line).expect("a line");
        assert_eq!(line.trim(), "ready", "the writer starts");
        Self { child, said }
    }

    fn go(&mut self) {
        let stdin = self.child.stdin.as_mut().expect("piped");
        stdin.write_all(b"go\n").expect("told");
    }

    /// Waits for the end; how many saves were refused.
    fn refused(mut self) -> usize {
        let refused = self
            .said
            .lines()
            .filter(|l| l.as_ref().is_ok_and(|l| l == "not saved"))
            .count();
        assert!(
            self.child.wait().expect("ended").success(),
            "the writer ends"
        );
        refused
    }
}

/// The exec store with an organization-style "never" written by hand, which every save has to keep.
fn seed(home: &Home) -> (PathBuf, PathBuf, PathBuf) {
    let exec = home.file("lucid-exec.json");
    std::fs::write(&exec, r#"{"denyPrograms":["never-this"]}"#).expect("seed");
    (
        exec,
        home.file("lucid-egress.json"),
        home.file("lucid-whitelist.json"),
    )
}

#[test]
fn writers_in_both_languages_keep_every_answer() {
    let home = Home::new("both");
    let (exec, egress, whitelist) = seed(&home);
    let names = ["tsa", "tsb"];
    let mut writers: Vec<Writer> = names
        .iter()
        .map(|n| Writer::start(&home.0, ROUNDS, n, TRIES))
        .collect();
    writers.iter_mut().for_each(Writer::go);
    for i in 0..ROUNDS {
        saved(|| {
            update_exec(&exec, |store| {
                let mut next = store.clone();
                next.allow_programs.push(format!("rs{i}"));
                next
            })
        });
        for (url, choice) in [
            (format!("https://rs{i}.example/"), EgressChoice::AskSite),
            (
                format!("https://ok-rs{i}.example/"),
                EgressChoice::AllowSite,
            ),
        ] {
            saved(|| record_egress_at(&egress, &whitelist, &url, choice, None));
        }
    }
    let refused: usize = writers.into_iter().map(Writer::refused).sum();
    assert_eq!(refused, 0, "a TypeScript save was refused");

    let programs = load_exec(&exec);
    let hosts = load_egress(&egress);
    let mut lost = Vec::new();
    for name in names.iter().chain(&["rs"]) {
        for i in 0..ROUNDS {
            let program = format!("{name}{i}");
            if !programs.allow_programs.contains(&program) {
                lost.push(format!("allow program {program}"));
            }
            if !hosts
                .always_ask_hosts
                .contains(&format!("{name}{i}.example"))
            {
                lost.push(format!("always ask {name}{i}"));
            }
            if !hosts.allow_hosts.contains(&format!("ok-{name}{i}.example")) {
                lost.push(format!("allow site {name}{i}"));
            }
        }
    }
    assert!(
        lost.is_empty(),
        "{} lost, first: {:?}",
        lost.len(),
        &lost[..lost.len().min(5)]
    );
    assert_eq!(programs.deny_programs, ["never-this"]);
}

#[test]
fn a_save_without_the_lock_writes_nothing_and_says_so() {
    let home = Home::new("held");
    let (exec, egress, whitelist) = seed(&home);
    let before = std::fs::read_to_string(&exec).expect("seeded");
    let mut writer = Writer::start(&home.0, 1, "ts", 1);
    let _held = group_lock(&home.0.join(".omp"), "policy-write", Duration::from_secs(5))
        .expect("lock")
        .expect("free");

    writer.go();
    assert_eq!(writer.refused(), 3, "each TypeScript save is refused");
    update_exec(&exec, ExecStore::clone).expect_err("refused");
    record_egress_at(
        &egress,
        &whitelist,
        "https://a.example/",
        EgressChoice::AllowSite,
        None,
    )
    .expect_err("refused");

    assert_eq!(std::fs::read_to_string(&exec).expect("kept"), before);
    assert!(!egress.exists() && !whitelist.exists());
}
