// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The check before a session starts, against sidecars that are really started: `tests/fake_sidecar.sh` for
//! each way a sidecar answers or fails, and `scanner-sidecar/server.py` of this checkout on a real Python.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use lucid_cli::preflight::{check, preflight, resolve_scanner_env};
use lucid_cli::repo::{Env, assets, resolve_omp};
use lucid_cli::scanner_probe::{
    PROBE_TIMEOUT, choose_sidecar_dir, probe_scanner, scanner_spawn_spec,
};
use rustix::io::Errno;
use rustix::process::{Pid, test_kill_process};
use serde_json::Value;

const FAKE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fake_sidecar.sh");
const GOLDEN: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../fixtures/lucid-cli/check.json"
);
const SHORT: Duration = Duration::from_millis(400);

/// The checkout this test was built in.
fn repo() -> String {
    let root = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../.."));
    root.canonicalize()
        .expect("repo root")
        .to_string_lossy()
        .into_owned()
}

/// A fresh empty folder, with its links resolved as `pwd -P` prints it.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lucid-cli-probe-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch folder");
    dir.canonicalize().expect("scratch folder")
}

/// An environment in which the fake sidecar is the scanner's Python and behaves as `mode` says.
fn fake_env(mode: &str) -> Env {
    Env::from([
        ("PATH".to_owned(), std::env::var("PATH").unwrap_or_default()),
        ("SCANNER_PYTHON".to_owned(), FAKE.to_owned()),
        ("SCANNER_FAKE".to_owned(), mode.to_owned()),
    ])
}

fn probe(mode: &str, timeout: Duration) -> Result<(), String> {
    probe_scanner(&fake_env(mode), &repo(), timeout)
}

/// What the TypeScript launcher's `lucid check` printed for `mode`, and its exit code.
fn golden(mode: &str) -> (String, i64) {
    let all: Value =
        serde_json::from_str(&std::fs::read_to_string(GOLDEN).expect("check.json")).expect("JSON");
    let stdout = all[mode]["stdout"].as_str().expect("stdout").to_owned();
    (stdout, all[mode]["code"].as_i64().expect("code"))
}

fn check_with(mut env: Env) -> (String, i64) {
    let mut out = Vec::new();
    let code = check(&mut env, &repo(), "/home/nobody", &mut out);
    (String::from_utf8(out).expect("UTF-8"), i64::from(code))
}

#[test]
fn check_prints_what_the_typescript_launcher_prints_for_each_answer_of_the_sidecar() {
    let modes = [
        "ok",
        "noisy",
        "error",
        "error_null",
        "malformed",
        "no_version",
        "garbage_exit",
        "wrong_id_exit",
        "exit3",
        "killed",
        "bus",
    ];
    for mode in modes {
        assert_eq!(check_with(fake_env(mode)), golden(mode), "{mode}");
    }
}

#[test]
fn check_refuses_after_4000_ms_without_an_answer_and_kills_the_sidecar() {
    let start = Instant::now();
    assert_eq!(check_with(fake_env("hang")), golden("hang"));
    let took = start.elapsed();
    assert!(
        took >= PROBE_TIMEOUT && took < PROBE_TIMEOUT + Duration::from_secs(3),
        "{took:?}"
    );
}

/// A folder with the two files a check looks for and no Python of its own, as the exporter makes it.
fn bare_repo(name: &str) -> PathBuf {
    let dir = scratch(name);
    for file in [
        "harness/omp/security_extension.ts",
        "scanner-sidecar/server.py",
    ] {
        std::fs::create_dir_all(dir.join(file).parent().expect("parent")).expect("folders");
        std::fs::write(dir.join(file), "").expect("file");
    }
    dir
}

#[test]
fn check_refuses_when_scanner_python_names_no_file() {
    let repo = bare_repo("no-python-file");
    let mut env = fake_env("ok");
    env.insert("SCANNER_PYTHON".to_owned(), "/no/such/python".to_owned());
    let mut out = Vec::new();
    let code = check(&mut env, &repo.to_string_lossy(), "/home/nobody", &mut out);
    let printed = String::from_utf8(out).expect("UTF-8");
    assert_eq!((printed, i64::from(code)), golden("no_python_file"));
    let _ = std::fs::remove_dir_all(&repo);
}

#[test]
fn no_answer_in_time_refuses_and_the_sidecar_is_gone_afterwards() {
    let dir = scratch("hang");
    // On a loaded machine the time can be over before the fake has written its process id, and then there is no
    // process to look for: the same again with more time.
    let mut limits = [SHORT, SHORT * 10, SHORT * 50].into_iter();
    let mut limit = limits.next().expect("a limit");
    let mut modes = ["hang", "garbage_hang", "wrong_id_hang", "flood"].into_iter();
    let mut next = modes.next();
    while let Some(mode) = next {
        let pid_file = dir.join(mode);
        let mut env = fake_env(mode);
        env.insert(
            "SCANNER_FAKE_OUT".to_owned(),
            pid_file.to_string_lossy().into_owned(),
        );
        let start = Instant::now();
        assert_eq!(
            probe_scanner(&env, &repo(), limit),
            Err(format!("scan timeout after {}ms", limit.as_millis())),
            "{mode}"
        );
        // The fake sleeps 30 s.
        assert!(
            start.elapsed() < limit + Duration::from_secs(8),
            "{mode}: the sidecar was not killed"
        );
        let Ok(pid) = std::fs::read_to_string(&pid_file).map(|p| p.trim().parse::<i32>()) else {
            limit = limits.next().expect("the fake's process id");
            continue;
        };
        let pid = pid.expect("a number");
        let pid = Pid::from_raw(pid).expect("pid");
        assert_eq!(
            test_kill_process(pid),
            Err(Errno::SRCH),
            "{mode}: the sidecar lives on"
        );
        next = modes.next();
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_repo_or_a_python_named_by_a_relative_path_starts_nothing() {
    // From the folder these tests run in, both relative paths name what an absolute one would.
    let relative_repo = "../../..";
    assert!(
        Path::new(relative_repo)
            .join("scanner-sidecar/server.py")
            .is_file()
    );
    let not_started = |why: &str| {
        Err(format!(
            "scanner not running (last exit: not started: {why}; restart pending)"
        ))
    };
    assert_eq!(
        probe_scanner(&fake_env("ok"), relative_repo, SHORT),
        not_started(
            "no server.py in the probed ../../../scanner-sidecar (LUCID_SCANNER_DIR is not set)"
        )
    );
    let mut env = fake_env("ok");
    env.insert(
        "SCANNER_PYTHON".to_owned(),
        "tests/fake_sidecar.sh".to_owned(),
    );
    let repo = bare_repo("relative-python");
    assert_eq!(
        probe_scanner(&env, &repo.to_string_lossy(), SHORT),
        not_started(
            "SCANNER_PYTHON must be the absolute path of Python, and it is tests/fake_sidecar.sh"
        )
    );
    let _ = std::fs::remove_dir_all(&repo);
}

#[test]
fn an_exit_before_the_answer_refuses() {
    let exited = |code: &str| Err(format!("scanner sidecar unavailable: exited code={code}"));
    // Gone before it read the request.
    assert_eq!(probe("early_exit", PROBE_TIMEOUT), exited("3 signal=null"));
    assert_eq!(probe("exit3", PROBE_TIMEOUT), exited("3 signal=null"));
    assert_eq!(
        probe("killed", PROBE_TIMEOUT),
        exited("null signal=SIGKILL")
    );
    assert_eq!(
        probe("garbage_exit", PROBE_TIMEOUT),
        exited("0 signal=null")
    );
    assert_eq!(
        probe("wrong_id_exit", PROBE_TIMEOUT),
        exited("0 signal=null")
    );
    // A mode the fake does not know: it exits 64.
    assert_eq!(probe("", PROBE_TIMEOUT), exited("64 signal=null"));
}

#[test]
fn an_error_or_a_malformed_answer_refuses() {
    assert_eq!(
        probe("error", SHORT),
        Err("scanner error: scan-failed: ValueError: boom".to_owned())
    );
    assert_eq!(
        probe("error_null", SHORT),
        Err("scanner error: null".to_owned())
    );
    assert_eq!(
        probe("malformed", SHORT),
        Err("malformed scan response".to_owned())
    );
    assert_eq!(
        probe("no_version", SHORT),
        Err("malformed scan response".to_owned())
    );
}

#[test]
fn lines_that_do_not_answer_the_request_are_passed_over() {
    assert_eq!(probe("noisy", PROBE_TIMEOUT), Ok(()));
}

#[test]
fn the_sidecar_is_started_in_its_folder_with_the_fixed_arguments_and_a_filtered_environment() {
    let dir = scratch("spawn");
    let sidecar = dir.join("sidecar");
    std::fs::create_dir_all(&sidecar).expect("sidecar folder");
    std::fs::write(sidecar.join("server.py"), "").expect("server.py");
    let seen = dir.join("seen");
    let mut env = fake_env("spawn");
    let folder = sidecar.to_string_lossy().into_owned();
    for (k, v) in [
        ("LUCID_SCANNER_DIR", folder.as_str()),
        ("SCANNER_FAKE_OUT", &seen.to_string_lossy()),
        ("HOME", "/home/nobody"),
        ("LC_ALL", "C"),
        ("PYTHONPATH", "/tmp/p"),
        ("OPENAI_API_KEY", "k"),
        ("LUCID_TOKEN", "t"),
    ] {
        env.insert(k.to_owned(), v.to_owned());
    }
    assert_eq!(probe_scanner(&env, &repo(), PROBE_TIMEOUT), Ok(()));
    let seen = std::fs::read_to_string(&seen).expect("what the fake saw");
    let lines: Vec<&str> = seen.lines().collect();
    let head = [
        "arg=-E".to_owned(),
        "arg=-s".to_owned(),
        "arg=-B".to_owned(),
        "arg=server.py".to_owned(),
        format!("cwd={folder}"),
        "request={\"id\":\"s1\",\"text\":\"lucid-acp-preflight\",\"policy\":{}}".to_owned(),
    ];
    assert_eq!(lines[..head.len()], head);
    // The rest is the child's environment. The shell adds names of its own; none of the user's others came through.
    let names: Vec<&str> = lines[head.len()..]
        .iter()
        .filter_map(|l| l.split_once('='))
        .map(|(k, _)| k)
        .collect();
    for kept in [
        "PATH",
        "HOME",
        "LC_ALL",
        "SCANNER_PYTHON",
        "SCANNER_FAKE",
        "SCANNER_FAKE_OUT",
    ] {
        assert!(names.contains(&kept), "{kept} is missing in {names:?}");
    }
    for dropped in [
        "PYTHONPATH",
        "OPENAI_API_KEY",
        "LUCID_TOKEN",
        "LUCID_SCANNER_DIR",
        "CARGO_MANIFEST_DIR",
    ] {
        assert!(!names.contains(&dropped), "{dropped} reached the sidecar");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn without_a_folder_that_holds_server_py_nothing_is_started() {
    let dir = scratch("nodir");
    let empty = dir.to_string_lossy().into_owned();
    let mut env = fake_env("ok");
    env.insert("LUCID_SCANNER_DIR".to_owned(), empty.clone());
    let want = format!(
        "scanner not running (last exit: not started: no server.py in LUCID_SCANNER_DIR {empty} nor in the probed {empty}/scanner-sidecar; restart pending)"
    );
    assert_eq!(probe_scanner(&env, &empty, SHORT), Err(want));
    // A stale LUCID_SCANNER_DIR is passed over for the repo's own sidecar.
    assert_eq!(probe_scanner(&env, &repo(), PROBE_TIMEOUT), Ok(()));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn without_a_python_nothing_is_started() {
    let dir = scratch("nopy");
    std::fs::create_dir_all(dir.join("scanner-sidecar")).expect("sidecar folder");
    std::fs::write(dir.join("scanner-sidecar/server.py"), "").expect("server.py");
    let env = Env::from([("PATH".to_owned(), "/nonexistent".to_owned())]);
    let want = "scanner not running (last exit: not started: no Python found (set SCANNER_PYTHON, or create scanner-sidecar/.venv); restart pending)";
    assert_eq!(
        probe_scanner(&env, &dir.to_string_lossy(), SHORT),
        Err(want.to_owned())
    );
    // A Python that cannot be started is the same as no pipe to it.
    let env = Env::from([("SCANNER_PYTHON".to_owned(), "/no/such/python".to_owned())]);
    assert_eq!(
        probe_scanner(&env, &dir.to_string_lossy(), SHORT),
        Err("scanner stdin not writable".to_owned())
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The Python this checkout's scanner runs on: the one `resolve_scanner_env` finds, else `python3` on PATH.
fn real_env() -> Env {
    let mut env = lucid_cli::repo::process_env();
    env.remove("SCANNER_PYTHON");
    env.remove("SCANNER_FAKE");
    let home = env.get("HOME").cloned().unwrap_or_default();
    resolve_scanner_env(&mut env, &repo(), &home).expect("scanner env");
    env
}

#[test]
fn the_real_sidecar_answers_the_probe() {
    let repo = repo();
    let env = real_env();
    let on_path = std::env::split_paths(env.get("PATH").map_or("", String::as_str))
        .any(|d| d.is_absolute() && d.join("python3").exists());
    if !env.contains_key("SCANNER_PYTHON") && !on_path {
        // Where the checks run for everyone there is a Python: without one this test would prove nothing.
        assert!(
            std::env::var_os("CI").is_none(),
            "no Python for the scanner on a CI machine: the real sidecar was not asked"
        );
        println!(
            "skipped: no Python for the scanner (no bundled runtime, no venv, no python3 on PATH)"
        );
        return;
    }
    // A cold Python on a busy machine: more time than a start gives it, so the test tells a slow start from none.
    assert_eq!(probe_scanner(&env, &repo, Duration::from_secs(30)), Ok(()));
    let gate = assets(&repo).gate;
    assert!(Path::new(&gate).exists());
    assert_eq!(
        preflight(&gate, || probe_scanner(
            &env,
            &repo,
            Duration::from_secs(30)
        )),
        Ok(())
    );
}

const CASES: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../fixtures/lucid-cli/preflight_cases.json"
);

/// The cases where this program is stricter than the TypeScript: it refuses, or leaves out, what the
/// TypeScript lets through. A case that joins or leaves this list is a change to look at.
const STRICTER: [&str; 9] = [
    "check: SCANNER_PYTHON a relative path that names nothing, a bundled Python",
    "check: SCANNER_PYTHON the bare name python3, which PATH holds",
    "environment: SCANNER_PYTHON is a bare name that PATH holds",
    "omp: LUCID_OMP_BIN a relative path to a file that is there",
    "omp: LUCID_OMP_ONLY a relative path to a file that is there",
    "reply: a good answer over 1 MiB long",
    "reply: a lone surrogate escape",
    "reply: a number beyond a double",
    "reply: nesting 200 deep",
];

fn strings(v: &Value) -> Vec<String> {
    let items = v.as_array().expect("array").iter();
    items
        .map(|s| s.as_str().expect("string").to_owned())
        .collect()
}

fn flag(case: &Value, key: &str) -> bool {
    case[key].as_bool().expect(key)
}

/// The cases the two sides decide differently.
#[derive(Default)]
struct Differences {
    /// This program lets through what the TypeScript refuses.
    looser: Vec<String>,
    /// This program refuses what the TypeScript lets through.
    stricter: Vec<String>,
}

impl Differences {
    /// Sorts one case by `(what the TypeScript decided, what this program decides)`, true for let through.
    fn sort(&mut self, name: String, decided: (bool, bool)) {
        match decided {
            (false, true) => self.looser.push(name),
            (true, false) => self.stricter.push(name),
            _ => {}
        }
    }
}

/// Each reply is the one thing a started sidecar writes. They run side by side: a refused one takes as long
/// as the fake stays.
fn sort_replies(all: &Value, repo: &str, found: &mut Differences) {
    let replies = all["replies"].as_array().expect("replies");
    assert!(
        replies.len() >= 50,
        "the case list shrank to {}",
        replies.len()
    );
    let ours: Vec<bool> = std::thread::scope(|scope| {
        let runs: Vec<_> = replies
            .iter()
            .map(|case| {
                let mut env = fake_env(case["mode"].as_str().expect("mode"));
                let line = case["line"].as_str().expect("line");
                env.insert("SCANNER_FAKE_LINE".to_owned(), line.to_owned());
                scope.spawn(move || probe_scanner(&env, repo, PROBE_TIMEOUT).is_ok())
            })
            .collect();
        runs.into_iter()
            .map(|run| run.join().expect("probe"))
            .collect()
    });
    for (case, ours) in replies.iter().zip(ours) {
        let name = format!("reply: {}", case["name"].as_str().expect("name"));
        found.sort(name, (flag(case, "pass"), ours));
    }
}

/// One probe per environment: what `SCANNER_PYTHON`, PATH and `LUCID_SCANNER_DIR` hold. The fake answers
/// well whenever it is started.
fn sort_probes(all: &Value, repo: &str, found: &mut Differences) {
    let dir = scratch("environments");
    let sidecar = dir.join("sidecar");
    for folder in ["sidecar", "empty", "pybin"] {
        std::fs::create_dir_all(dir.join(folder)).expect("folder");
    }
    std::fs::write(sidecar.join("server.py"), "").expect("server.py");
    std::os::unix::fs::symlink(FAKE, dir.join("pybin/python3")).expect("link");
    let text = |p: &Path| p.to_string_lossy().into_owned();
    for case in all["environments"].as_array().expect("environments") {
        let path = match case["path"].as_str().expect("path") {
            "none" => "/nonexistent".to_owned(),
            "python3" => text(&dir.join("pybin")),
            "fake" => text(Path::new(FAKE).parent().expect("parent")),
            other => panic!("PATH kind {other}"),
        };
        let folder = match case["dir"].as_str().expect("dir") {
            "<sidecar>" => text(&sidecar),
            "<empty>" => text(&dir.join("empty")),
            other => other.to_owned(),
        };
        let mut env = Env::from([
            ("SCANNER_FAKE".to_owned(), "ok".to_owned()),
            ("PATH".to_owned(), path),
            ("LUCID_SCANNER_DIR".to_owned(), folder),
        ]);
        if let Some(python) = case["python"].as_str() {
            env.insert("SCANNER_PYTHON".to_owned(), python.replace("<fake>", FAKE));
        }
        let name = format!("environment: {}", case["name"].as_str().expect("name"));
        let ours = probe_scanner(&env, repo, PROBE_TIMEOUT).is_ok();
        found.sort(name, (flag(case, "pass"), ours));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A made-up install for the cases that look for a Python or for omp: a repo with the gate file and a
/// server.py, a home folder beside it, and programs that are links to the fake, there for one case at a time.
struct Install {
    dir: PathBuf,
}

impl Install {
    fn new() -> Self {
        Self {
            dir: scratch("install"),
        }
    }

    fn at(&self, path: &str) -> String {
        self.dir.join(path).to_string_lossy().into_owned()
    }

    fn repo(&self) -> String {
        for file in [
            "repo/harness/omp/security_extension.ts",
            "repo/scanner-sidecar/server.py",
        ] {
            let file = self.dir.join(file);
            std::fs::create_dir_all(file.parent().expect("parent")).expect("folders");
            std::fs::write(file, "").expect("file");
        }
        self.at("repo")
    }
}

/// Runs `run` with a link to the fake at each of `paths`.
fn with_links<T>(paths: &[String], run: impl FnOnce() -> T) -> T {
    for path in paths {
        std::fs::create_dir_all(Path::new(path).parent().expect("parent")).expect("folders");
        std::os::unix::fs::symlink(FAKE, path).expect("link");
    }
    let out = run();
    for path in paths {
        std::fs::remove_file(path).expect("unlink");
    }
    out
}

impl Drop for Install {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The path a `path` kind of a case stands for.
fn path_of(kind: &str, python3: String) -> String {
    match kind {
        "none" => "/nonexistent".to_owned(),
        "python3" => python3,
        "fake" => Path::new(FAKE)
            .parent()
            .expect("parent")
            .to_string_lossy()
            .into_owned(),
        other => panic!("PATH kind {other}"),
    }
}

/// The whole `check` in a made-up install and home folder: which Python is looked for, and whether a start
/// would pass. The exporter's relative file that is there is `export.ts`; here it is `Cargo.toml`, in the
/// folder the tests run in.
fn sort_checks(all: &Value, found: &mut Differences) {
    let install = Install::new();
    let repo = install.repo();
    let home = install.at("home");
    let venv = "LucidAgentIDE/runtimes/scanner-venv/bin/python";
    let mac = cfg!(target_os = "macos");
    let (platform, app_data) = if mac {
        ("darwin", "Library/Application Support")
    } else {
        ("linux", ".config")
    };
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        other => other,
    };
    for case in all["checks"].as_array().expect("checks") {
        let files: Vec<String> = strings(&case["files"])
            .iter()
            .map(|file| match file.as_str() {
                "bundled" => install.at(&format!("runtimes/python-{platform}-{arch}/bin/python3")),
                "sidecar venv" => install.at("repo/scanner-sidecar/.venv/bin/python"),
                "home venv" => install.at(&format!("home/{app_data}/{venv}")),
                "xdg venv" => install.at(&format!("xdg/{venv}")),
                other => panic!("file kind {other}"),
            })
            .collect();
        let path = path_of(case["path"].as_str().expect("path"), install.at("pybin"));
        let mut env = Env::from([
            ("SCANNER_FAKE".to_owned(), "ok".to_owned()),
            ("PATH".to_owned(), path),
        ]);
        if let Some(python) = case["python"].as_str() {
            let python = python.replace("<fake>", FAKE);
            let python = python.replace("export.ts", "Cargo.toml");
            env.insert("SCANNER_PYTHON".to_owned(), python);
        }
        if let Some(xdg) = case["xdg"].as_str() {
            let xdg = xdg.replace("<xdg>", &install.at("xdg"));
            env.insert("XDG_CONFIG_HOME".to_owned(), xdg);
        }
        let mut programs = files;
        programs.push(install.at("pybin/python3"));
        let code = with_links(&programs, || check(&mut env, &repo, &home, &mut Vec::new()));
        let name = format!("check: {}", case["name"].as_str().expect("name"));
        let theirs = MACOS_CHECKS
            .iter()
            .find(|(of, _)| mac && case["name"] == *of)
            .map_or_else(|| flag(case, "pass"), |(_, pass)| *pass);
        found.sort(name, (theirs, code == 0));
    }
}

/// The `checks` of the case file are what the TypeScript decides on Linux. On macOS its `userDataDir` does
/// not read `XDG_CONFIG_HOME`, so these, which set it, are decided the other way.
const MACOS_CHECKS: [(&str, bool); 3] = [
    ("the app's venv under XDG_CONFIG_HOME", false),
    (
        "XDG_CONFIG_HOME set, the app's venv only under the home folder",
        true,
    ),
    (
        "XDG_CONFIG_HOME relative, the app's venv only under the home folder",
        true,
    ),
];

/// Which omp is found in the same made-up install.
fn sort_omps(all: &Value, found: &mut Differences) {
    let install = Install::new();
    let repo = install.repo();
    let home = install.at("home");
    let named = install.at("named/omp");
    for case in all["omps"].as_array().expect("omps") {
        let mut programs = vec![named.clone()];
        programs.extend(
            strings(&case["files"])
                .iter()
                .map(|file| match file.as_str() {
                    "bundled" => install.at("repo/node_modules/.bin/omp"),
                    "home" => install.at("home/.bun/bin/omp"),
                    "path" => install.at("ompbin/omp"),
                    other => panic!("file kind {other}"),
                }),
        );
        let mut env = Env::from([("PATH".to_owned(), install.at("ompbin"))]);
        for (key, variable) in [("only", "LUCID_OMP_ONLY"), ("bin", "LUCID_OMP_BIN")] {
            if let Some(value) = case[key].as_str() {
                let value = value.replace("<omp>", &named);
                let value = value.replace("export.ts", "Cargo.toml");
                env.insert(variable.to_owned(), value);
            }
        }
        let ours = with_links(&programs, || resolve_omp(&env, &repo, &home).is_some());
        let name = format!("omp: {}", case["name"].as_str().expect("name"));
        found.sort(name, (flag(case, "found"), ours));
    }
}

/// Which variables the sidecar's Python gets, and which folder the sidecar is started from.
fn sort_environments(all: &Value, found: &mut Differences) {
    for case in all["env"].as_array().expect("env") {
        let platform = case["platform"].as_str().expect("platform");
        let names = strings(&case["names"]);
        let kept = strings(&case["kept"]);
        let env: Env = names.iter().map(|n| (n.clone(), "v".to_owned())).collect();
        let spec = scanner_spawn_spec("/py", "/dir", &env, platform);
        for name in &names {
            let label = format!("env {platform}: {name:?}");
            found.sort(label, (kept.contains(name), spec.env.contains_key(name)));
        }
    }
    for case in all["dirs"].as_array().expect("dirs") {
        let holds = strings(&case["holds"]);
        let chosen = choose_sidecar_dir(case["override"].as_str(), "/repo/scanner-sidecar", |d| {
            holds.iter().any(|h| h == d)
        });
        let label = format!("folder: {} with {holds:?}", case["override"]);
        let theirs = flag(case, "usable");
        // Both start a sidecar: it has to be the same one.
        if theirs && chosen.usable && chosen.dir != case["dir"].as_str().expect("dir") {
            found
                .looser
                .push(format!("{label}: another folder, {}", chosen.dir));
        }
        found.sort(label, (theirs, chosen.usable));
    }
}

/// Every case of `preflight_cases.json`, decided by the TypeScript when the exporter ran, decided again here:
/// what a sidecar's line means for the scan, which variables the sidecar's Python gets, which folder the
/// sidecar is started from, whether the check passes for a gate file and a probe, the whole check in made-up
/// installs, and which omp is found.
#[test]
fn this_program_lets_nothing_through_that_the_typescript_refuses() {
    let cases = std::fs::read_to_string(CASES).expect("preflight_cases.json");
    let all: Value = serde_json::from_str(&cases).expect("JSON");
    let repo = repo();
    let mut found = Differences::default();
    sort_replies(&all, &repo, &mut found);
    sort_probes(&all, &repo, &mut found);
    sort_environments(&all, &mut found);
    sort_checks(&all, &mut found);
    sort_omps(&all, &mut found);
    for case in all["gates"].as_array().expect("gates") {
        let (there, scanner) = (flag(case, "gate"), flag(case, "scanner"));
        let gate = if there {
            assets(&repo).gate
        } else {
            "/gone/security_extension.ts".to_owned()
        };
        let probe = || {
            if scanner {
                Ok(())
            } else {
                Err("down".to_owned())
            }
        };
        let label = format!("check: gate file {there}, scanner {scanner}");
        found.sort(label, (flag(case, "pass"), preflight(&gate, probe).is_ok()));
    }
    found.stricter.sort();
    println!(
        "looser={} stricter={}",
        found.looser.len(),
        found.stricter.len()
    );
    assert_eq!(
        found.looser.len(),
        0,
        "this program lets through what the TypeScript refuses: {:#?}",
        found.looser
    );
    assert_eq!(found.stricter, STRICTER, "the stricter cases changed");
}
