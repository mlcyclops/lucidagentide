// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Which folder the sidecar is started from, which Python runs it and how it is started.

use std::collections::HashMap;
use std::hash::BuildHasher;
use std::path::Path;

use crate::exe_path::{is_executable, is_fully_qualified, program_path};
use crate::jsnode::{host_platform, js_trim};
use crate::repo_root::join_path;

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
#[expect(clippy::exhaustive_structs, reason = "a plain result record")]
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

/// The sidecar folder for `env` and the repo at `repo` (`resolveSidecarDir`). Only a folder named by an
/// absolute path holds a `server.py`: any other would be looked up in the working folder.
pub fn resolve_sidecar_dir<S: BuildHasher>(
    env: &HashMap<String, String, S>,
    repo: &str,
) -> SidecarDir {
    choose_sidecar_dir(
        env.get("LUCID_SCANNER_DIR").map(String::as_str),
        &join_path(&[repo, "scanner-sidecar"]),
        |d| Path::new(d).is_absolute() && Path::new(&join_path(&[d, "server.py"])).exists(),
    )
}

/// The Python `SCANNER_PYTHON` names; an empty value names none.
///
/// # Errors
/// The reason, for the user, when the value is not an absolute path: the working folder, which is the
/// user's project, or PATH would decide what it names.
pub fn named_python<S: BuildHasher>(
    env: &HashMap<String, String, S>,
) -> Result<Option<&str>, String> {
    let Some(given) = env.get("SCANNER_PYTHON").filter(|p| !p.is_empty()) else {
        return Ok(None);
    };
    if is_fully_qualified(given, host_platform()) {
        Ok(Some(given))
    } else {
        Err(format!(
            "SCANNER_PYTHON must be the absolute path of Python, and it is {given}"
        ))
    }
}

/// The Python that runs the sidecar in `dir` (`resolvePython`): the one `SCANNER_PYTHON` names, else the
/// folder's `.venv`, else the `python3` (`python` on Windows) in an absolute folder of PATH.
pub(super) fn python_for<S: BuildHasher>(
    env: &HashMap<String, String, S>,
    dir: &str,
) -> Result<String, String> {
    if let Some(named) = named_python(env)? {
        return Ok(named.to_owned());
    }
    let platform = host_platform();
    let win = join_path(&[dir, ".venv", "Scripts", "python.exe"]);
    let posix = join_path(&[dir, ".venv", "bin", "python"]);
    [win, posix]
        .into_iter()
        .find(|p| Path::new(p).exists())
        .or_else(|| {
            let name = if platform == "win32" {
                "python"
            } else {
                "python3"
            };
            program_path(name, env, platform, is_executable)
        })
        .ok_or_else(|| {
            "no Python found (set SCANNER_PYTHON, or create scanner-sidecar/.venv)".to_owned()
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
#[expect(clippy::exhaustive_structs, reason = "a plain result record")]
pub struct SpawnSpec {
    /// The Python.
    pub cmd: String,
    /// `-E -s`: no `PYTHON*` variables and no user site folder. `-B`: no `__pycache__` beside `server.py`.
    pub args: [&'static str; 4],
    /// The working folder: the sidecar folder, never the workspace.
    pub cwd: String,
    /// The whole environment of the child.
    pub env: HashMap<String, String>,
}

/// The start of the sidecar in `dir` with the Python `py` (`scannerSpawnSpec`).
pub fn scanner_spawn_spec<S: BuildHasher>(
    py: &str,
    dir: &str,
    env: &HashMap<String, String, S>,
    platform: &str,
) -> SpawnSpec {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    fn spec_env() -> HashMap<String, String> {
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
    fn the_override_is_trimmed_as_javascript_trims() {
        let lane = choose_sidecar_dir(Some("\u{feff}/lane\n"), "/probed", |d| d == "/lane");
        assert_eq!((lane.dir.as_str(), lane.source), ("/lane", DirSource::Env));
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
}
