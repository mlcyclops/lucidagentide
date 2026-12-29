// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! One scan by the Python scanner sidecar, asked before a session starts (`probeScanner` of
//! `harness/launcher/lucid_acp.ts` and the parts of `harness/security/scanner_client.ts` it runs).
//!
//! The sidecar is started as `<python> -E -s -B server.py` in its own folder with a filtered environment,
//! gets one JSON line `{id,text,policy}` and has to answer with one JSON line for that id. Everything but
//! a well-formed answer is a refusal, with the reason the TypeScript gives. It is the sidecar the gate
//! inside omp asks (ADR-R012 point 6), so a passed probe says that gate can scan.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, sync_channel};
use std::time::{Duration, Instant};

use lucid_base::exe_path::{is_executable, is_fully_qualified, program_path};
use lucid_base::repo_root::join_path;
use serde_json::Value;

use crate::repo::{Env, js_trim};

/// How long the sidecar has to answer before it is killed.
pub const PROBE_TIMEOUT: Duration = Duration::from_millis(4000);

/// The one request of a probe. The client's first scan has the id `s1`.
const REQUEST: &str = "{\"id\":\"s1\",\"text\":\"lucid-acp-preflight\",\"policy\":{}}\n";
const REQUEST_ID: &str = "s1";

/// A line of the sidecar longer than this is passed over like one that is not JSON.
const MAX_LINE: u64 = 1 << 20;

/// How many lines wait to be looked at before the reading waits as well.
const LINES_WAITING: usize = 16;

/// Where a sidecar folder came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum DirSource {
    /// `LUCID_SCANNER_DIR`.
    Env,
    /// The repo's `scanner-sidecar`.
    Probe,
}

/// The folder the sidecar is started from, and whether it can run at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidecarDir {
    /// The folder.
    pub dir: String,
    /// Where it came from.
    pub source: DirSource,
    /// False when `dir` holds no `server.py`: nothing is started.
    pub usable: bool,
    /// Why the other folder lost or why none is usable; empty when the plain choice won.
    pub note: String,
}

/// The sidecar folder (`chooseSidecarDir`): `override_dir` when it holds `server.py`, else `probed` when
/// that does, else none, with a note that names every folder tried.
pub fn choose_sidecar_dir(
    override_dir: Option<&str>,
    probed: &str,
    has_server: impl Fn(&str) -> bool,
) -> SidecarDir {
    let explicit = js_trim(override_dir.unwrap_or(""));
    let found = |dir: &str, source, usable, note: String| SidecarDir {
        dir: dir.to_owned(),
        source,
        usable,
        note,
    };
    if !explicit.is_empty() && has_server(explicit) {
        return found(explicit, DirSource::Env, true, String::new());
    }
    let probe_ok = has_server(probed);
    if explicit.is_empty() {
        let note = if probe_ok {
            String::new()
        } else {
            format!("no server.py in the probed {probed} (LUCID_SCANNER_DIR is not set)")
        };
        return found(probed, DirSource::Probe, probe_ok, note);
    }
    if probe_ok {
        let note = format!(
            "LUCID_SCANNER_DIR {explicit} has no server.py, ignored; using the probed {probed}"
        );
        return found(probed, DirSource::Probe, true, note);
    }
    let note = format!("no server.py in LUCID_SCANNER_DIR {explicit} nor in the probed {probed}");
    found(explicit, DirSource::Env, false, note)
}

fn exists(p: &str) -> bool {
    Path::new(p).exists()
}

/// The sidecar folder for `env` and the repo at `repo` (`resolveSidecarDir`). Only a folder named by an
/// absolute path holds a `server.py`: any other would be looked up in the working folder.
pub fn resolve_sidecar_dir(env: &Env, repo: &str) -> SidecarDir {
    choose_sidecar_dir(
        env.get("LUCID_SCANNER_DIR").map(String::as_str),
        &join_path(&[repo, "scanner-sidecar"]),
        |d| Path::new(d).is_absolute() && exists(&join_path(&[d, "server.py"])),
    )
}

/// The Python `SCANNER_PYTHON` names; an empty value names none.
///
/// # Errors
/// The reason, for the user, when the value is not an absolute path: the working folder, which is the
/// user's project, or PATH would decide what it names.
pub(crate) fn named_python(env: &Env) -> Result<Option<&str>, String> {
    let Some(given) = env.get("SCANNER_PYTHON").filter(|p| !p.is_empty()) else {
        return Ok(None);
    };
    if is_fully_qualified(given, crate::repo::platform()) {
        Ok(Some(given))
    } else {
        Err(format!(
            "SCANNER_PYTHON must be the absolute path of Python, and it is {given}"
        ))
    }
}

/// The Python that runs the sidecar in `dir` when `SCANNER_PYTHON` names none (`resolvePython`): the
/// folder's `.venv`, else the `python3` (`python` on Windows) in an absolute folder of PATH.
fn found_python(env: &Env, dir: &str, platform: &str) -> Option<String> {
    let win = join_path(&[dir, ".venv", "Scripts", "python.exe"]);
    let posix = join_path(&[dir, ".venv", "bin", "python"]);
    [win, posix].into_iter().find(|p| exists(p)).or_else(|| {
        let name = if platform == "win32" {
            "python"
        } else {
            "python3"
        };
        program_path(name, env, platform, is_executable)
    })
}

/// Names Windows needs and POSIX does not get.
const WINDOWS_ONLY: [&str; 7] = [
    "USERPROFILE",
    "HOMEDRIVE",
    "HOMEPATH",
    "SYSTEMROOT",
    "WINDIR",
    "TEMP",
    "TMP",
];
const BOTH: [&str; 4] = ["PATH", "HOME", "TMPDIR", "LANG"];

/// True when the sidecar's Python gets the variable `name`: the search path, the home and temp folders,
/// the locale and `SCANNER_*` settings; on Windows also the system root and profile. Case does not count.
fn passed_on(name: &str, platform: &str) -> bool {
    let is = |list: &[&str]| list.iter().any(|n| n.eq_ignore_ascii_case(name));
    let rest_after = |prefix: &str| {
        let (head, rest) = name.as_bytes().split_at_checked(prefix.len())?;
        (head.eq_ignore_ascii_case(prefix.as_bytes()) && !rest.is_empty()).then_some(rest)
    };
    is(&BOTH)
        || (platform == "win32" && is(&WINDOWS_ONLY))
        || rest_after("LC_").is_some_and(|r| r.iter().all(u8::is_ascii_alphabetic))
        || rest_after("SCANNER_")
            .is_some_and(|r| r.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'_'))
}

/// How the sidecar's Python is started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpawnSpec {
    /// The Python.
    pub cmd: String,
    /// `-E -s`: no `PYTHON*` variables and no user site folder. `-B`: no `__pycache__` beside `server.py`.
    pub args: [&'static str; 4],
    /// The working folder: the sidecar folder, never the workspace.
    pub cwd: String,
    /// The whole environment of the child.
    pub env: Env,
}

/// The start of the sidecar in `dir` with the Python `py` (`scannerSpawnSpec`).
pub fn scanner_spawn_spec(py: &str, dir: &str, env: &Env, platform: &str) -> SpawnSpec {
    SpawnSpec {
        cmd: py.to_owned(),
        args: ["-E", "-s", "-B", "server.py"],
        cwd: dir.to_owned(),
        env: env
            .iter()
            .filter(|(k, _)| passed_on(k, platform))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    }
}

/// What a scan answers when no sidecar was started.
fn not_started(why: &str) -> String {
    format!("scanner not running (last exit: not started: {why}; restart pending)")
}

/// Asks the Python sidecar for one scan. `Ok` only for a well-formed answer to that request within
/// `timeout`. The sidecar is killed before this returns.
///
/// # Errors
/// The reason, in the TypeScript client's words: no folder with `server.py`, no Python, a Python that
/// does not start, an exit before the answer, an `error` answer, a malformed answer, or no answer in time.
pub fn probe_scanner(env: &Env, repo: &str, timeout: Duration) -> Result<(), String> {
    let platform = crate::repo::platform();
    let sidecar = resolve_sidecar_dir(env, repo);
    if !sidecar.usable {
        return Err(not_started(&sidecar.note));
    }
    let named = named_python(env).map_err(|why| not_started(&why))?;
    let found = named.map_or_else(
        || found_python(env, &sidecar.dir, platform),
        |p| Some(p.to_owned()),
    );
    let Some(py) = found else {
        return Err(not_started(
            "no Python found (set SCANNER_PYTHON, or create scanner-sidecar/.venv)",
        ));
    };
    let spec = scanner_spawn_spec(&py, &sidecar.dir, env, platform);
    let started = Command::new(&spec.cmd)
        .args(spec.args)
        .current_dir(&spec.cwd)
        .env_clear()
        .envs(&spec.env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    // What the TypeScript's scan finds when the program did not start: no pipe to write to.
    let Ok(mut child) = started else {
        return Err("scanner stdin not writable".to_owned());
    };
    let answer = ask(&mut child, timeout);
    let _ = child.kill();
    let _ = child.wait();
    answer
}

/// Sends the request and reads lines until one settles it, the sidecar ends, or the time is up.
fn ask(child: &mut Child, timeout: Duration) -> Result<(), String> {
    let deadline = Instant::now() + timeout;
    let timed_out = || format!("scan timeout after {}ms", timeout.as_millis());
    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        return Err("scanner stdin not writable".to_owned());
    };
    // A sidecar that is already gone fails this write. Its exit is the reason, read below.
    let _ = stdin.write_all(REQUEST.as_bytes());
    let _ = stdin.flush();
    let lines = read_lines(stdout);
    loop {
        // Asked before each line: `recv_timeout` hands out a line that waits even when no time is left.
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(timed_out());
        }
        match lines.recv_timeout(left) {
            Ok(line) => {
                if let Some(settled) = settle(&line) {
                    return settled;
                }
            }
            Err(RecvTimeoutError::Timeout) => return Err(timed_out()),
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    // The output ended without an answer: the reason is how the sidecar ended.
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Err(unavailable(&exited(status))),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            Ok(None) => return Err(timed_out()),
            Err(e) => return Err(unavailable(&format!("spawn error: {e}"))),
        }
    }
}

fn unavailable(reason: &str) -> String {
    format!("scanner sidecar unavailable: {reason}")
}

/// The sidecar's output, line by line, from a thread of its own so that the wait can end on time. The
/// channel closes when the output ends.
fn read_lines(stdout: ChildStdout) -> Receiver<String> {
    let (tx, rx) = sync_channel(LINES_WAITING);
    std::thread::spawn(move || {
        let mut out = BufReader::new(stdout);
        let mut line = Vec::new();
        let mut too_long = false;
        loop {
            line.clear();
            match (&mut out).take(MAX_LINE).read_until(b'\n', &mut line) {
                Ok(n) if n > 0 => {}
                _ => return,
            }
            let whole = line.ends_with(b"\n");
            // The pieces of a line over the limit are dropped, up to and with its end.
            if !too_long
                && whole
                && tx
                    .send(String::from_utf8_lossy(&line).into_owned())
                    .is_err()
            {
                return;
            }
            too_long = !whole;
        }
    });
    rx
}

/// What one line of the sidecar means for the request: `None` when it is not an answer to it (empty, not
/// JSON, not an object, no id, another id), so the wait goes on.
fn settle(line: &str) -> Option<Result<(), String>> {
    let reply: Value = serde_json::from_str(js_trim(line)).ok()?;
    let reply = reply.as_object()?;
    if reply.get("id")?.as_str()? != REQUEST_ID {
        return None;
    }
    if let Some(error) = reply.get("error") {
        return Some(Err(format!("scanner error: {}", js_string(error))));
    }
    let well_formed = reply.get("findings").is_some_and(Value::is_array)
        && reply.get("scanner_version").is_some_and(Value::is_string);
    Some(if well_formed {
        Ok(())
    } else {
        Err("malformed scan response".to_owned())
    })
}

/// JavaScript's `String(v)` of a JSON value.
fn js_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(items) => {
            let parts: Vec<String> = items
                .iter()
                .map(|i| {
                    if i.is_null() {
                        String::new()
                    } else {
                        js_string(i)
                    }
                })
                .collect();
            parts.join(",")
        }
        Value::Object(_) => "[object Object]".to_owned(),
        other => other.to_string(),
    }
}

/// `exited code=<code> signal=<name>`, as Node reports the end of a child.
fn exited(status: ExitStatus) -> String {
    let code = status
        .code()
        .map_or_else(|| "null".to_owned(), |c| c.to_string());
    format!("exited code={code} signal={}", signal_name(status))
}

#[cfg(unix)]
fn signal_name(status: ExitStatus) -> String {
    use std::os::unix::process::ExitStatusExt;
    // The numbers are this platform's: SIGBUS is 7 on Linux and 10 on macOS.
    const NAMES: [(libc::c_int, &str); 18] = [
        (libc::SIGHUP, "SIGHUP"),
        (libc::SIGINT, "SIGINT"),
        (libc::SIGQUIT, "SIGQUIT"),
        (libc::SIGILL, "SIGILL"),
        (libc::SIGTRAP, "SIGTRAP"),
        (libc::SIGABRT, "SIGABRT"),
        (libc::SIGBUS, "SIGBUS"),
        (libc::SIGFPE, "SIGFPE"),
        (libc::SIGKILL, "SIGKILL"),
        (libc::SIGUSR1, "SIGUSR1"),
        (libc::SIGSEGV, "SIGSEGV"),
        (libc::SIGUSR2, "SIGUSR2"),
        (libc::SIGPIPE, "SIGPIPE"),
        (libc::SIGALRM, "SIGALRM"),
        (libc::SIGTERM, "SIGTERM"),
        (libc::SIGXCPU, "SIGXCPU"),
        (libc::SIGXFSZ, "SIGXFSZ"),
        (libc::SIGSYS, "SIGSYS"),
    ];
    let Some(signal) = status.signal() else {
        return "null".to_owned();
    };
    NAMES
        .iter()
        .find(|(n, _)| *n == signal)
        .map_or_else(|| format!("SIG{signal}"), |(_, name)| (*name).to_owned())
}

#[cfg(not(unix))]
fn signal_name(_: ExitStatus) -> String {
    "null".to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROBED: &str = "/repo/scanner-sidecar";

    fn holds<'a>(dirs: &'a [&'a str]) -> impl Fn(&str) -> bool + 'a {
        move |d| dirs.contains(&d)
    }

    fn env(pairs: &[(&str, &str)]) -> Env {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    #[test]
    fn a_stale_override_loses_to_a_probed_directory_that_holds_server_py_and_the_note_names_it() {
        let r = choose_sidecar_dir(
            Some("/old-install/scanner-sidecar"),
            PROBED,
            holds(&[PROBED]),
        );
        assert_eq!(
            (r.dir.as_str(), r.source, r.usable),
            (PROBED, DirSource::Probe, true)
        );
        assert_eq!(
            r.note,
            "LUCID_SCANNER_DIR /old-install/scanner-sidecar has no server.py, ignored; using the probed /repo/scanner-sidecar"
        );
    }

    #[test]
    fn an_override_that_holds_server_py_wins_over_the_probe() {
        let r = choose_sidecar_dir(
            Some(" /lane/scanner-sidecar "),
            PROBED,
            holds(&["/lane/scanner-sidecar", PROBED]),
        );
        let want = SidecarDir {
            dir: "/lane/scanner-sidecar".to_owned(),
            source: DirSource::Env,
            usable: true,
            note: String::new(),
        };
        assert_eq!(r, want);
    }

    #[test]
    fn the_override_and_a_line_are_trimmed_as_javascript_trims() {
        let lane = choose_sidecar_dir(Some("\u{feff}/lane\n"), PROBED, holds(&["/lane", PROBED]));
        assert_eq!((lane.dir.as_str(), lane.source), ("/lane", DirSource::Env));
        let good = "{\"id\":\"s1\",\"findings\":[],\"scanner_version\":\"1\"}";
        assert_eq!(settle(&format!("\u{feff}{good}\u{2028}")), Some(Ok(())));
        // U+0085 is not white space to JavaScript, so `JSON.parse` refuses the line: no answer.
        assert_eq!(settle(&format!("\u{85}{good}")), None);
    }

    #[test]
    fn with_no_override_the_probe_is_used() {
        let want = SidecarDir {
            dir: PROBED.to_owned(),
            source: DirSource::Probe,
            usable: true,
            note: String::new(),
        };
        assert_eq!(choose_sidecar_dir(None, PROBED, holds(&[PROBED])), want);
        assert_eq!(
            choose_sidecar_dir(Some("  "), PROBED, holds(&[PROBED])),
            want
        );
    }

    #[test]
    fn with_neither_usable_the_result_is_unusable_and_the_note_names_every_directory_tried() {
        let both = choose_sidecar_dir(Some("/old-install/scanner-sidecar"), PROBED, holds(&[]));
        assert!(!both.usable);
        assert_eq!(
            both.note,
            "no server.py in LUCID_SCANNER_DIR /old-install/scanner-sidecar nor in the probed /repo/scanner-sidecar"
        );
        let probe_only = choose_sidecar_dir(None, PROBED, holds(&[]));
        assert!(!probe_only.usable);
        assert_eq!(
            probe_only.note,
            "no server.py in the probed /repo/scanner-sidecar (LUCID_SCANNER_DIR is not set)"
        );
    }

    fn spec_env() -> Env {
        env(&[
            ("PATH", "/usr/bin"),
            ("HOME", "/home/u"),
            ("LANG", "C.UTF-8"),
            ("LC_ALL", "C.UTF-8"),
            ("TMPDIR", "/tmp/u"),
            ("SCANNER_LEVEL", "x"),
            ("PYTHONPATH", "/tmp/p"),
            ("PYTHONHOME", "/tmp/h"),
            ("PYTHONSTARTUP", "/tmp/s.py"),
            ("PYTHONUSERBASE", "/tmp/b"),
            ("OPENAI_API_KEY", "k"),
            ("LUCID_TOKEN", "t"),
        ])
    }

    #[test]
    fn posix_only_what_the_scanner_needs_is_passed_on() {
        let s = scanner_spawn_spec(
            "/opt/py/bin/python3",
            "/opt/lucid/scanner-sidecar",
            &spec_env(),
            "linux",
        );
        let want = env(&[
            ("PATH", "/usr/bin"),
            ("HOME", "/home/u"),
            ("LANG", "C.UTF-8"),
            ("LC_ALL", "C.UTF-8"),
            ("TMPDIR", "/tmp/u"),
            ("SCANNER_LEVEL", "x"),
        ]);
        assert_eq!(s.env, want);
    }

    #[test]
    fn win32_the_windows_equivalents_are_passed_on_matched_without_regard_to_case() {
        let win = env(&[
            ("Path", "C:\\Windows"),
            ("SystemRoot", "C:\\Windows"),
            ("USERPROFILE", "C:\\Users\\u"),
            ("TEMP", "C:\\t"),
            ("TMP", "C:\\t"),
            ("PYTHONPATH", "C:\\p"),
            ("APPDATA", "C:\\a"),
        ]);
        let s = scanner_spawn_spec(
            "C:\\py\\python.exe",
            "C:\\lucid\\scanner-sidecar",
            &win,
            "win32",
        );
        let want = env(&[
            ("Path", "C:\\Windows"),
            ("SystemRoot", "C:\\Windows"),
            ("USERPROFILE", "C:\\Users\\u"),
            ("TEMP", "C:\\t"),
            ("TMP", "C:\\t"),
        ]);
        assert_eq!(s.env, want);
        // The same names on POSIX: only the search path stays.
        let posix = scanner_spawn_spec("/py", "/d", &win, "linux");
        assert_eq!(posix.env, env(&[("Path", "C:\\Windows")]));
    }

    #[test]
    fn python_ignores_its_environment_variables_and_the_users_site_folder_writes_no_bytecode_and_runs_in_the_sidecar_folder()
     {
        let s = scanner_spawn_spec(
            "/opt/py/bin/python3",
            "/opt/lucid/scanner-sidecar",
            &spec_env(),
            "linux",
        );
        assert_eq!(s.cmd, "/opt/py/bin/python3");
        assert_eq!(s.args, ["-E", "-s", "-B", "server.py"]);
        assert_eq!(s.cwd, "/opt/lucid/scanner-sidecar");
    }

    #[test]
    fn a_name_is_passed_on_only_when_the_whole_of_it_matches() {
        for name in [
            "LC_",
            "LC_ALL2",
            "LC_A-B",
            "SCANNER_",
            "SCANNER_A.B",
            "XPATH",
            "PATHS",
            "LANGUAGE",
            "LC_\u{e9}",
            "L",
        ] {
            assert!(!passed_on(name, "linux"), "{name}");
        }
        for name in [
            "lc_ctype",
            "scanner_level_2",
            "Scanner_X",
            "path",
            "Home",
            "LANG",
        ] {
            assert!(passed_on(name, "linux"), "{name}");
        }
    }

    #[test]
    fn a_line_settles_the_request_only_when_it_answers_it() {
        for line in [
            "",
            "not json",
            "[1]",
            "7",
            "{\"id\":7}",
            "{\"id\":\"\"}",
            "{\"id\":null,\"error\":\"x\"}",
        ] {
            assert_eq!(settle(line), None, "{line}");
        }
        assert_eq!(
            settle("{\"id\":\"s2\",\"findings\":[],\"scanner_version\":\"1\"}"),
            None
        );
        assert_eq!(
            settle("  {\"id\":\"s1\",\"findings\":[],\"scanner_version\":\"1\"}\r\n"),
            Some(Ok(()))
        );
        let malformed = Some(Err("malformed scan response".to_owned()));
        assert_eq!(settle("{\"id\":\"s1\"}"), malformed);
        assert_eq!(
            settle("{\"id\":\"s1\",\"findings\":{},\"scanner_version\":\"1\"}"),
            malformed
        );
        assert_eq!(
            settle("{\"id\":\"s1\",\"findings\":[],\"scanner_version\":1}"),
            malformed
        );
    }

    #[test]
    fn an_error_field_refuses_whatever_else_the_answer_holds() {
        let reason = |error: &str| {
            let line = format!(
                "{{\"id\":\"s1\",\"findings\":[],\"scanner_version\":\"1\",\"error\":{error}}}"
            );
            settle(&line).and_then(Result::err)
        };
        assert_eq!(reason("\"boom\"").as_deref(), Some("scanner error: boom"));
        assert_eq!(reason("null").as_deref(), Some("scanner error: null"));
        assert_eq!(reason("false").as_deref(), Some("scanner error: false"));
        assert_eq!(reason("3").as_deref(), Some("scanner error: 3"));
        assert_eq!(
            reason("{\"a\":1}").as_deref(),
            Some("scanner error: [object Object]")
        );
        assert_eq!(
            reason("[1,null,\"a\",[2,3]]").as_deref(),
            Some("scanner error: 1,,a,2,3")
        );
    }
}
