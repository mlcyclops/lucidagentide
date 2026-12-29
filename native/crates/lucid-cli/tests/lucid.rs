// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The built `lucid`, run as a user runs it. Bun is `tests/fake_bun.sh`, which prints what it was started with.
#![cfg(unix)]

use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process};

const FAKE_BUN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fake_bun.sh");
const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/lucid-cli");

fn lucid() -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_lucid"));
    cmd.env_remove("LUCID_BUN_BIN");
    cmd
}

/// The checkout this test was built in, which a dev build of `lucid` takes for its repo.
fn repo() -> String {
    let root = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../.."));
    let root = root.canonicalize().expect("repo root");
    root.to_string_lossy().into_owned()
}

/// `lucid` with no Bun beside its repo, where an install ships one (`<repo>/../runtimes/bun`). A dev build takes
/// its checkout for its repo, so a Bun the checkout has there is hidden from this one program by an empty folder
/// mounted over `runtimes`. `None`, outside CI only, when there is one and nothing here can mount for one program.
fn lucid_without_a_bun_beside() -> Option<Command> {
    let runtimes = PathBuf::from(repo()).join("../runtimes");
    if !runtimes.join("bun").is_file() {
        return Some(lucid());
    }
    let bwrap_works = cfg!(target_os = "linux")
        && Command::new("/usr/bin/bwrap")
            .args(["--ro-bind", "/", "/", "/usr/bin/true"])
            .status()
            .is_ok_and(|s| s.success());
    if !bwrap_works {
        assert!(
            std::env::var_os("CI").is_none(),
            "a Bun lies beside the checkout of a CI machine and cannot be hidden from lucid"
        );
        return None;
    }
    let mut cmd = Command::new("/usr/bin/bwrap");
    cmd.args(["--dev-bind", "/", "/", "--tmpfs"])
        .arg(runtimes.canonicalize().expect("runtimes folder"))
        .arg(env!("CARGO_BIN_EXE_lucid"))
        .env_remove("LUCID_BUN_BIN");
    Some(cmd)
}

/// A fresh empty folder, with its links resolved as `pwd -P` prints it.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lucid-cli-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch folder");
    dir.canonicalize().expect("scratch folder")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn code(out: &Output) -> Option<i32> {
    out.status.code()
}

#[test]
fn a_mode_not_ported_runs_the_typescript_launcher_with_the_same_arguments_environment_and_folder() {
    let repo = repo();
    let cwd = scratch("delegate");
    let modes: [&[&str]; 4] = [
        &["herd", "session"],
        &["browser-relay", "native-host"],
        &["kb", "search", "two words", "--limit", "3"],
        &["agent-firewall", "--conn", "c1"],
    ];
    for argv in modes {
        let out = lucid()
            .args(argv)
            .env("LUCID_BUN_BIN", FAKE_BUN)
            .env("LUCID_CLI_TEST_MARK", "kept")
            .env("BUN_OPTIONS", "--preload ./x.ts")
            .current_dir(&cwd)
            .output()
            .expect("run lucid");
        let mut expected = vec![
            format!("--config={repo}/harness/omp/empty_bunfig.toml"),
            "--no-env-file".to_owned(),
            format!("--tsconfig-override={repo}/harness/omp/empty_tsconfig.json"),
            format!("{repo}/harness/launcher/lucid_acp.ts"),
        ];
        expected.extend(argv.iter().map(|a| (*a).to_owned()));
        expected.push("mark=kept".to_owned());
        // Bun reads flags from this variable too, so the child does not get it.
        expected.push("bun_options=unset".to_owned());
        expected.push(format!("cwd={}", cwd.display()));
        let stdout = text(&out.stdout);
        assert_eq!(stdout.lines().collect::<Vec<_>>(), expected, "{argv:?}");
        assert_eq!(code(&out), Some(7), "{argv:?}: the child's exit code");
        assert_eq!(text(&out.stderr), "", "{argv:?}");
    }
    std::fs::remove_dir_all(&cwd).expect("remove scratch");
}

#[test]
fn without_bun_a_mode_not_ported_refuses_with_one_line_and_exits_1() {
    let Some(mut cmd) = lucid_without_a_bun_beside() else {
        eprintln!(
            "skipped: a Bun lies beside the checkout, and only bubblewrap can hide it from lucid"
        );
        return;
    };
    let empty = scratch("no-bun");
    let out = cmd
        .arg("herd")
        .env("PATH", &empty)
        .output()
        .expect("run lucid");
    assert_eq!(
        text(&out.stderr),
        "lucid: Bun was not found (LUCID looked at LUCID_BUN_BIN, the bundled copy and the folders on PATH). Install it from https://bun.sh or set LUCID_BUN_BIN to its path.\n"
    );
    assert_eq!(text(&out.stdout), "");
    assert_eq!(code(&out), Some(1));
    std::fs::remove_dir_all(&empty).expect("remove scratch");
}

#[test]
fn a_bun_that_cannot_start_exits_127() {
    let out = lucid()
        .arg("herd")
        .env("LUCID_BUN_BIN", "/nonexistent/lucid-cli/bun")
        .output()
        .expect("run lucid");
    assert_eq!(code(&out), Some(127));
    let stderr = text(&out.stderr);
    assert!(
        stderr.starts_with("lucid: failed to launch /nonexistent/lucid-cli/bun: "),
        "{stderr}"
    );
}

/// `cmd` started with the fake Bun waiting for a signal, once that has set its traps; and its process id.
fn waiting(cmd: &mut Command) -> (Child, Pid) {
    let mut child = cmd
        .env("LUCID_BUN_BIN", FAKE_BUN)
        .env("FAKE_BUN_WAIT", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .expect("run lucid");
    let mut line = String::new();
    BufReader::new(child.stdout.take().expect("stdout"))
        .read_line(&mut line)
        .expect("read");
    assert_eq!(line, "ready\n", "the child waits with its traps set");
    let pid = Pid::from_raw(i32::try_from(child.id()).expect("pid")).expect("pid");
    (child, pid)
}

/// The exit code of `child`, or `None` when it is still running after `within`: it is then ended.
fn exit_within(child: &mut Child, pid: Pid, within: Duration) -> Option<i32> {
    let end = Instant::now() + within;
    loop {
        if let Some(status) = child.try_wait().expect("wait") {
            return status.code();
        }
        if Instant::now() > end {
            let _ = kill_process(pid, Signal::TERM);
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn sigterm_and_sighup_are_passed_on_to_the_child() {
    for (signal, exit) in [(Signal::TERM, 42), (Signal::HUP, 43)] {
        let (mut child, pid) = waiting(lucid().arg("herd"));
        kill_process(pid, signal).expect("signal lucid");
        let status = child.wait().expect("wait");
        assert_eq!(status.code(), Some(exit), "{signal:?}");
    }
}

#[test]
fn sigint_sent_to_lucid_alone_is_passed_on_when_stdin_is_not_a_terminal() {
    // What a program that started `lucid acp` does to stop it. No terminal sends the child the signal.
    let (mut child, pid) = waiting(lucid().arg("kb"));
    kill_process(pid, Signal::INT).expect("signal lucid");
    assert_eq!(
        exit_within(&mut child, pid, Duration::from_secs(5)),
        Some(44)
    );
}

#[test]
fn a_signal_that_was_ignored_at_the_start_stays_ignored_in_lucid_and_in_the_child() {
    // As `nohup lucid ...` starts it: the shell sets SIGHUP to be ignored and becomes lucid.
    let mut nohup = Command::new("/bin/sh");
    nohup
        .args(["-c", "trap '' HUP; exec \"$0\" herd"])
        .arg(env!("CARGO_BIN_EXE_lucid"));
    let (mut child, pid) = waiting(&mut nohup);
    kill_process(pid, Signal::HUP).expect("signal lucid");
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        child.try_wait().expect("wait").map(|s| s.code()),
        None,
        "the hangup ended it"
    );
    // It still ends on SIGTERM, and the child's own exit code comes back.
    kill_process(pid, Signal::TERM).expect("signal lucid");
    assert_eq!(
        exit_within(&mut child, pid, Duration::from_secs(5)),
        Some(42)
    );
}

#[test]
fn a_child_that_a_signal_ended_gives_128_plus_the_signal() {
    let out = lucid()
        .arg("herd")
        .env("LUCID_BUN_BIN", FAKE_BUN)
        .env("FAKE_BUN_WAIT", "kill")
        .output()
        .expect("run lucid");
    assert_eq!(code(&out), Some(137));
}

#[test]
fn lucid_started_through_a_link_runs_the_launcher_of_its_repo() {
    let dir = scratch("link");
    let link = dir.join("lucid");
    std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_lucid"), &link).expect("link");
    let out = Command::new(&link)
        .arg("herd")
        .env("LUCID_BUN_BIN", FAKE_BUN)
        .output()
        .expect("run lucid");
    let launcher = format!("{}/harness/launcher/lucid_acp.ts", repo());
    let stdout = text(&out.stdout);
    assert!(
        stdout.lines().any(|l| l == launcher),
        "{stdout}{}",
        text(&out.stderr)
    );
    assert_eq!(code(&out), Some(7));
    std::fs::remove_dir_all(&dir).expect("remove scratch");
}

#[test]
fn help_hub_and_stats_need_no_bun() {
    let empty = scratch("own-modes");
    let run = |args: &[&str]| {
        lucid()
            .args(args)
            .env("PATH", &empty)
            .env("HOME", FIXTURES)
            .output()
            .expect("run lucid")
    };
    for flag in ["-h", "--help", "help"] {
        let out = run(&[flag]);
        assert_eq!(text(&out.stderr), lucid_cli::cli::HELP);
        assert_eq!((text(&out.stdout).as_str(), code(&out)), ("", Some(0)));
    }
    let out = run(&["hub", "status"]);
    assert_eq!(
        text(&out.stderr),
        "lucid: the terminal hub was removed (ADR-0803); use the desktop app or lucid herd.\n"
    );
    assert_eq!((text(&out.stdout).as_str(), code(&out)), ("", Some(2)));
    let out = run(&["agent-firewall"]);
    assert_eq!(
        text(&out.stderr),
        "usage: lucid agent-firewall --conn <id>\n"
    );
    assert_eq!(code(&out), Some(2));

    let session = format!("{FIXTURES}/session.jsonl");
    let out = run(&["stats", "--json", "--session", &session]);
    assert_eq!(
        text(&out.stdout),
        include_str!("../../../fixtures/lucid-cli/stats.json")
    );
    assert_eq!((text(&out.stderr).as_str(), code(&out)), ("", Some(0)));
    let out = run(&["stats", "--budgets", "--session", &session]);
    assert_eq!(
        text(&out.stdout),
        include_str!("../../../fixtures/lucid-cli/stats.txt")
    );
    assert_eq!(code(&out), Some(0));
    std::fs::remove_dir_all(&empty).expect("remove scratch");
}
