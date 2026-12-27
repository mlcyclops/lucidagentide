// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The check before a session starts, against sidecars that are really started: `tests/fake_sidecar.sh` for
//! each way a sidecar answers or fails, and `scanner-sidecar/server.py` of this checkout on a real Python.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use lucid_cli::preflight::{check, preflight, resolve_scanner_env};
use lucid_cli::repo::{Env, assets};
use lucid_cli::scanner_probe::{PROBE_TIMEOUT, probe_scanner};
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

#[test]
fn check_refuses_when_scanner_python_names_no_file() {
    let mut env = fake_env("ok");
    env.insert("SCANNER_PYTHON".to_owned(), "/no/such/python".to_owned());
    // No Python on PATH either, whatever this machine has.
    env.insert("PATH".to_owned(), "/nonexistent".to_owned());
    let repo = repo();
    resolve_scanner_env(&mut env, &repo, "/home/nobody");
    if env["SCANNER_PYTHON"] != "/no/such/python" {
        println!(
            "skipped: this checkout has a Python of its own at {}",
            env["SCANNER_PYTHON"]
        );
        return;
    }
    assert_eq!(check_with(env), golden("no_python_file"));
}

#[test]
fn no_answer_in_time_refuses() {
    for mode in ["hang", "garbage_hang", "wrong_id_hang", "flood"] {
        let start = Instant::now();
        assert_eq!(
            probe(mode, SHORT),
            Err("scan timeout after 400ms".to_owned()),
            "{mode}"
        );
        assert!(
            start.elapsed() < SHORT + Duration::from_secs(3),
            "{mode}: the sidecar was not killed"
        );
    }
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
    resolve_scanner_env(&mut env, &repo(), &home);
    env
}

#[test]
fn the_real_sidecar_answers_the_probe() {
    let repo = repo();
    let env = real_env();
    let on_path = std::env::split_paths(env.get("PATH").map_or("", String::as_str))
        .any(|d| d.is_absolute() && d.join("python3").exists());
    if !env.contains_key("SCANNER_PYTHON") && !on_path {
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
