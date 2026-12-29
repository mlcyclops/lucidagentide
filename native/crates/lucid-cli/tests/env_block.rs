// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! An environment that two readers can take differently starts nothing: a name that is there twice with another
//! value, or an entry without `=`. `Command` cannot make such a block, so the test starts itself again and puts
//! the built `lucid` in its place with a block of its own.
#![cfg(target_os = "linux")]

#[path = "../../lucid-base/tests/support/exec_file.rs"]
mod exec_file;

use std::ffi::CString;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Output};

const NAME: &str = "an_environment_that_can_be_read_two_ways_starts_nothing";
/// Set in the second run: the file that holds the block and the arguments for `lucid`.
const GIVEN: &str = "LUCID_ENV_BLOCK_GIVEN";

const FAKE_OMP: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fake_omp.sh");
const FAKE_SIDECAR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fake_sidecar.sh");

/// Replaces this process with `lucid`. `given` holds the program and its arguments, an empty line, then the
/// entries.
fn become_lucid(given: &str) {
    let c = |text: &str| CString::new(text).expect("no NUL");
    let (args, block) = given.split_once("\n\n").expect("two parts");
    let args: Vec<_> = args.lines().map(c).collect();
    let exe = args.first().expect("the program").clone();
    let block: Vec<_> = block.lines().map(c).collect();
    let pointers = |list: &[CString]| {
        list.iter()
            .map(|s| s.as_ptr())
            .chain([std::ptr::null()])
            .collect::<Vec<_>>()
    };
    let (argument_list, environment) = (pointers(&args), pointers(&block));
    // SAFETY: both arrays end in null and point into strings that live until the call returns, which it does only
    // when it failed.
    unsafe { libc::execve(exe.as_ptr(), argument_list.as_ptr(), environment.as_ptr()) };
    panic!("execve: {}", std::io::Error::last_os_error());
}

/// A home folder, a data folder and a project of the test's own.
struct World {
    root: PathBuf,
    /// The built `lucid`, or a copy of it.
    program: String,
}

impl World {
    /// `lucid` with `args` in the project, its environment the plain one followed by `more`.
    fn lucid(&self, args: &[&str], more: &[String]) -> Output {
        let dir = |name: &str| self.root.join(name).display().to_string();
        let mut lines = vec![self.program.clone()];
        lines.extend(args.iter().map(|a| (*a).to_owned()));
        lines.push(String::new());
        lines.extend([
            "PATH=/usr/bin:/bin".to_owned(),
            format!("HOME={}", dir("home")),
            format!("LUCID_DATA_ROOT={}", dir("data")),
            format!("LUCID_OMP_BIN={FAKE_OMP}"),
            format!("SCANNER_PYTHON={FAKE_SIDECAR}"),
            "SCANNER_FAKE=ok".to_owned(),
            "LUCID_TUI_ENGINE=0".to_owned(),
        ]);
        lines.extend_from_slice(more);
        let given = self.root.join("given");
        std::fs::write(&given, lines.join("\n")).expect("the block");
        Command::new(std::env::current_exe().expect("this test"))
            .args(["--exact", NAME, "--nocapture"])
            .env(GIVEN, given.as_os_str())
            .current_dir(self.root.join("project"))
            .output()
            .expect("start")
    }
}

#[test]
fn an_environment_that_can_be_read_two_ways_starts_nothing() {
    if let Some(given) = std::env::var_os(GIVEN) {
        let given = std::fs::read(given).expect("the block");
        become_lucid(std::str::from_utf8(&given).expect("text"));
    }
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("env-block-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    for dir in ["home", "data", "project"] {
        std::fs::create_dir_all(root.join(dir)).expect("scratch folder");
    }
    let mut world = World {
        root: root.canonicalize().expect("scratch folder"),
        program: env!("CARGO_BIN_EXE_lucid").to_owned(),
    };
    let only = format!("LUCID_OMP_ONLY={FAKE_OMP}");
    let owned =
        |entries: &[&str]| -> Vec<String> { entries.iter().map(|e| (*e).to_owned()).collect() };
    let twice = "twice with different values";
    let refused = [
        (owned(&["PATH=/hidden-value"]), "PATH", twice),
        (
            owned(&["TMPDIR=/tmp", "TMPDIR=/hidden-value"]),
            "TMPDIR",
            twice,
        ),
        (
            owned(&[&only, "LUCID_OMP_ONLY=/hidden-value"]),
            "LUCID_OMP_ONLY",
            twice,
        ),
        (
            owned(&["LUCID_OMP_ONLY"]),
            "LUCID_OMP_ONLY",
            "without \"=\"",
        ),
    ];
    let starts: [&[&str]; 9] = [
        &["-p", "hi"],
        &["acp"],
        &["--mode", "rpc"],
        &["check"],
        &["job", "wake", "none"],
        // What the TypeScript launcher runs.
        &["browser-relay", "native-host"],
        &["agent-firewall", "--conn", "none"],
        &["herd"],
        &["kb", "list"],
    ];
    for (more, name, how) in &refused {
        for args in starts {
            let out = world.lucid(args, more);
            let stdout = String::from_utf8_lossy(&out.stdout);
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert_eq!(out.status.code(), Some(1), "{name} {args:?}: {stderr}");
            assert!(!stdout.contains("cwd="), "omp ran: {name} {args:?}");
            let said =
                format!("the environment holds {name} {how}, so what it is set to is not certain");
            let line = if args == ["check"] {
                format!("[lucid check] FAIL-CLOSED: {said}\n")
            } else {
                format!("lucid: {said}.\n")
            };
            let all = format!("{stdout}{stderr}");
            assert!(all.contains(&line), "{name} {args:?}: {all}");
            assert!(!all.contains("hidden-value"), "a value was said: {all}");
        }
    }
    // A program that may be run and not read cannot open its own files of `/proc`.
    let copy = world.root.join("lucid-run-only");
    exec_file::executable(
        &copy,
        std::fs::read(env!("CARGO_BIN_EXE_lucid")).expect("lucid"),
    );
    std::fs::set_permissions(&copy, std::fs::Permissions::from_mode(0o111)).expect("mode");
    world.program = copy.display().to_string();
    for args in starts {
        let out = world.lucid(args, &owned(&["SCANNER_FAKE"]));
        let all = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(out.status.code(), Some(1), "{args:?}: {all}");
        assert!(
            all.contains("holds SCANNER_FAKE without \"=\""),
            "{args:?}: {all}"
        );
    }
    world.program = env!("CARGO_BIN_EXE_lucid").to_owned();
    // The same value twice is read one way only.
    let same = owned(&[&only, &only, "PATH=/usr/bin:/bin"]);
    for args in [&["-p", "hi"][..], &["acp"], &["--mode", "rpc"]] {
        let out = world.lucid(args, &same);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(0), "{args:?}: {stderr}");
        assert!(
            String::from_utf8_lossy(&out.stdout).contains("cwd="),
            "{args:?}"
        );
    }
    // What starts nothing does not look.
    let out = world.lucid(&["--help"], &owned(&["PATH=/hidden-value"]));
    assert_eq!(out.status.code(), Some(0));
    let _ = std::fs::remove_dir_all(&world.root);
}
