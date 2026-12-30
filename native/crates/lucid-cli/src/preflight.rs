// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The check before a session starts (`resolveScannerEnv`, `preflight` and the `check` branch of `main`
//! in `harness/launcher/lucid_acp.ts`): the security gate file is on disk and the scanner sidecar answers
//! one scan. Without both nothing is started.

use std::io::Write;
use std::path::Path;

use lucid_base::exe_path::is_fully_qualified;
use lucid_base::repo_root::join_path;

use crate::repo::{Env, assets, platform};
use crate::scanner_probe::{PROBE_TIMEOUT, named_python, probe_scanner};

/// What the user reads when the security gate file is missing (`protectionRefusal` of
/// `harness/omp/protection_refusal.ts` for `security_extension.ts`).
pub const GATE_MISSING: &str = "LUCID did not start this session: a part that protects it did not load: the security gate (security_extension). Reinstall LUCID to repair it: your settings and sessions stay.";

/// Node's `process.arch` of this build, for the two processors LUCID is built for.
pub(crate) fn arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        other => other,
    }
}

fn exists(p: &str) -> bool {
    Path::new(p).exists()
}

/// The desktop app's data folder (`userDataDir`), where its first start puts the scanner's Python. None
/// when the variable that names its parent holds a path that is not absolute: the folder it means lies
/// in the working folder, which is not looked at, and no other folder stands in for it.
fn user_data_dir(env: &Env, home: &str, platform: &str) -> Option<String> {
    let or = |name: &str, rest: &[&str]| {
        if let Some(named) = env.get(name).filter(|v| !v.is_empty()) {
            return is_fully_qualified(named, platform).then(|| named.clone());
        }
        let parts: Vec<&str> = std::iter::once(home).chain(rest.iter().copied()).collect();
        Some(join_path(&parts))
    };
    let parent = match platform {
        "win32" => or("APPDATA", &["AppData", "Roaming"])?,
        "darwin" => join_path(&[home, "Library", "Application Support"]),
        _ => or("XDG_CONFIG_HOME", &[".config"])?,
    };
    Some(join_path(&[&parent, "LucidAgentIDE"]))
}

/// Every Python the scanner may run on, best first (`scannerPythonCandidates`): the bundled one beside
/// the repo (`<repo>/../runtimes/python-<platform>-<arch>`), the one of a checkout (`<repo>/desktop/runtimes/...`),
/// the repo's `scanner-sidecar/.venv`, the desktop app's `runtimes/scanner-venv`. Only absolute paths: with a
/// relative repo or home folder the working folder would supply the Python.
fn scanner_python_candidates(
    env: &Env,
    repo: &str,
    home: &str,
    platform: &str,
    arch: &str,
) -> Vec<String> {
    let win = platform == "win32";
    let leaf = format!("python-{platform}-{arch}");
    let programs: &[&[&str]] = if win {
        &[&["python.exe"]]
    } else {
        &[
            &["bin", "python3"],
            &["bin", "python3.12"],
            &["bin", "python"],
        ]
    };
    let venv_python: &[&str] = if win {
        &["Scripts", "python.exe"]
    } else {
        &["bin", "python"]
    };
    let under = |base: &[&str], rest: &[&str]| {
        let parts: Vec<&str> = base.iter().chain(rest).copied().collect();
        join_path(&parts)
    };
    let data = user_data_dir(env, home, platform);
    let bundled: [&[&str]; 2] = [
        &[repo, "..", "runtimes", &leaf],
        &[repo, "desktop", "runtimes", &leaf],
    ];
    let project_venv = under(&[repo, "scanner-sidecar", ".venv"], venv_python);
    let app_venv = data.map(|data| under(&[&data, "runtimes", "scanner-venv"], venv_python));
    bundled
        .iter()
        .flat_map(|base| programs.iter().map(move |p| under(base, p)))
        .chain(std::iter::once(project_venv))
        .chain(app_venv)
        .filter(|c| is_fully_qualified(c, platform))
        .collect()
}

/// Names the sidecar and its Python in `env`, which the omp child gets (`resolveScannerEnv`):
/// `LUCID_SCANNER_DIR` is `<repo>/scanner-sidecar`; `SCANNER_PYTHON` stays when it is the absolute path of
/// a file that is there, else it is the first Python found. With none found, an absolute path is left as
/// it was and the probe refuses.
///
/// # Errors
/// The reason nothing may start when `SCANNER_PYTHON` is not an absolute path. The value is then taken
/// out of `env`.
pub fn resolve_scanner_env(env: &mut Env, repo: &str, home: &str) -> Result<(), String> {
    env.insert(
        "LUCID_SCANNER_DIR".to_owned(),
        join_path(&[repo, "scanner-sidecar"]),
    );
    match named_python(env) {
        Ok(Some(python)) if exists(python) => return Ok(()),
        Ok(_) => {}
        Err(why) => {
            env.remove("SCANNER_PYTHON");
            return Err(why);
        }
    }
    let found = scanner_python_candidates(env, repo, home, platform(), arch())
        .into_iter()
        .find(|c| exists(c));
    if let Some(python) = found {
        env.insert("SCANNER_PYTHON".to_owned(), python);
    }
    Ok(())
}

/// The check before a start: the gate file `gate` is there and `scanner_probe` passes. The probe is not
/// asked when the gate is missing. A `gate` that is not an absolute path counts as missing: it would be
/// looked up in the working folder.
///
/// # Errors
/// Why nothing may start: [`GATE_MISSING`], or `scanner sidecar unreachable: <the probe's reason>`.
pub fn preflight(
    gate: &str,
    scanner_probe: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    if !Path::new(gate).is_absolute() || !exists(gate) {
        return Err(GATE_MISSING.to_owned());
    }
    scanner_probe().map_err(|reason| format!("scanner sidecar unreachable: {reason}"))
}

/// The line `lucid check` prints for the outcome of [`preflight`], and its exit code.
pub fn check_answer(outcome: &Result<(), String>) -> (String, i32) {
    match outcome {
        Ok(()) => ("[lucid check] OK: gate + scanner ready\n".to_owned(), 0),
        Err(reason) => (format!("[lucid check] FAIL-CLOSED: {reason}\n"), 1),
    }
}

/// `lucid check`: names the scanner in `env`, runs the preflight with the real sidecar, prints one line on
/// `out` and returns the exit code, 0 only when a session could start.
pub fn check(env: &mut Env, repo: &str, home: &str, out: &mut dyn Write) -> i32 {
    let outcome = resolve_scanner_env(env, repo, home).and_then(|()| {
        preflight(&assets(repo).gate, || {
            probe_scanner(env, repo, PROBE_TIMEOUT)
        })
    });
    let (line, code) = check_answer(&outcome);
    // An answer that cannot be written is not a pass.
    if out
        .write_all(line.as_bytes())
        .and_then(|()| out.flush())
        .is_err()
    {
        return 1;
    }
    code
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    /// A fresh empty folder under the temp folder.
    fn scratch(name: &str) -> PathBuf {
        static N: AtomicU32 = AtomicU32::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "lucid-cli-preflight-{name}-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch folder");
        dir
    }

    fn touch(path: &str) {
        std::fs::create_dir_all(Path::new(path).parent().expect("parent")).expect("folders");
        std::fs::write(path, "").expect("file");
    }

    fn text(p: &Path) -> String {
        p.to_string_lossy().into_owned()
    }

    const THIS_FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/preflight.rs");
    const REPO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../..");

    #[test]
    fn resolve_scanner_env_points_the_scanner_at_the_repos_on_disk_sidecar() {
        let mut env = Env::new();
        resolve_scanner_env(&mut env, "/repo", "/home/nobody").expect("scanner env");
        assert_eq!(
            env.get("LUCID_SCANNER_DIR").map(String::as_str),
            Some("/repo/scanner-sidecar")
        );
        assert_eq!(env.get("SCANNER_PYTHON"), None);
        // A SCANNER_PYTHON that names a file that is there stays.
        let mut with_py = Env::from([("SCANNER_PYTHON".to_owned(), THIS_FILE.to_owned())]);
        resolve_scanner_env(&mut with_py, "/repo", "/home/nobody").expect("scanner env");
        assert_eq!(
            with_py.get("SCANNER_PYTHON").map(String::as_str),
            Some(THIS_FILE)
        );
    }

    #[test]
    fn resolve_scanner_env_finds_the_bundled_interpreter_in_a_packaged_tree() {
        let root = scratch("bundled");
        // The packaged layout: repo and runtimes lie side by side.
        let repo = text(&root.join("repo"));
        let leaf = format!("python-{}-{}", platform(), arch());
        let bundled = text(&root.join("runtimes").join(&leaf).join("bin/python3"));
        touch(&bundled);
        std::fs::create_dir_all(root.join("repo/scanner-sidecar")).expect("sidecar folder");
        let mut env = Env::new();
        resolve_scanner_env(&mut env, &repo, "/home/nobody").expect("scanner env");
        assert_eq!(env.get("SCANNER_PYTHON"), Some(&bundled));
        // A SCANNER_PYTHON that names nothing gives way to it.
        let mut stale = Env::from([("SCANNER_PYTHON".to_owned(), "/gone/python".to_owned())]);
        resolve_scanner_env(&mut stale, &repo, "/home/nobody").expect("scanner env");
        assert_eq!(stale.get("SCANNER_PYTHON"), Some(&bundled));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn resolve_scanner_env_prefers_the_bundled_interpreter_over_a_project_venv() {
        let root = scratch("order");
        let repo = text(&root.join("repo"));
        let leaf = format!("python-{}-{}", platform(), arch());
        let bundled = text(&root.join("runtimes").join(&leaf).join("bin/python3"));
        let venv = text(&root.join("repo/scanner-sidecar/.venv/bin/python"));
        touch(&bundled);
        touch(&venv);
        let mut env = Env::new();
        resolve_scanner_env(&mut env, &repo, "/home/nobody").expect("scanner env");
        assert_eq!(env.get("SCANNER_PYTHON"), Some(&bundled));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn resolve_scanner_env_still_finds_a_project_venv_when_nothing_is_bundled() {
        let root = scratch("venv");
        let venv = text(&root.join("scanner-sidecar/.venv/bin/python"));
        touch(&venv);
        let mut env = Env::new();
        resolve_scanner_env(&mut env, &text(&root), "/home/nobody").expect("scanner env");
        assert_eq!(env.get("SCANNER_PYTHON"), Some(&venv));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_python_lookup_order_is_bundled_checkout_project_venv_then_the_apps_venv() {
        let env = Env::from([("XDG_CONFIG_HOME".to_owned(), "/cfg".to_owned())]);
        let linux = scanner_python_candidates(&env, "/opt/lucid/repo", "/home/u", "linux", "x64");
        let want = [
            "/opt/lucid/runtimes/python-linux-x64/bin/python3",
            "/opt/lucid/runtimes/python-linux-x64/bin/python3.12",
            "/opt/lucid/runtimes/python-linux-x64/bin/python",
            "/opt/lucid/repo/desktop/runtimes/python-linux-x64/bin/python3",
            "/opt/lucid/repo/desktop/runtimes/python-linux-x64/bin/python3.12",
            "/opt/lucid/repo/desktop/runtimes/python-linux-x64/bin/python",
            "/opt/lucid/repo/scanner-sidecar/.venv/bin/python",
            "/cfg/LucidAgentIDE/runtimes/scanner-venv/bin/python",
        ];
        assert_eq!(linux, want);
        let mac = scanner_python_candidates(&env, "/r", "/Users/u", "darwin", "arm64");
        assert_eq!(mac[0], "/runtimes/python-darwin-arm64/bin/python3");
        assert_eq!(
            mac.last().map(String::as_str),
            Some(
                "/Users/u/Library/Application Support/LucidAgentIDE/runtimes/scanner-venv/bin/python"
            )
        );
        assert_eq!(
            user_data_dir(&Env::new(), "/home/u", "linux").as_deref(),
            Some("/home/u/.config/LucidAgentIDE")
        );
    }

    #[test]
    fn preflight_fails_closed_when_the_gate_extension_is_missing() {
        let mut asked = false;
        let r = preflight("/does/not/exist/security_extension.ts", || {
            asked = true;
            Ok(())
        });
        assert_eq!(r, Err(GATE_MISSING.to_owned()));
        assert!(GATE_MISSING.contains("security_extension"));
        assert!(!asked, "the scanner is not asked without a gate");
    }

    #[test]
    fn a_config_folder_named_by_a_relative_path_names_no_folder_and_none_stands_in() {
        let relative = Env::from([("XDG_CONFIG_HOME".to_owned(), "cfg".to_owned())]);
        assert_eq!(user_data_dir(&relative, "/home/u", "linux"), None);
        let absolute = Env::from([("XDG_CONFIG_HOME".to_owned(), "/cfg".to_owned())]);
        assert_eq!(
            user_data_dir(&absolute, "/home/u", "linux").as_deref(),
            Some("/cfg/LucidAgentIDE")
        );
        // An empty value is no value, as in the TypeScript.
        let empty = Env::from([("XDG_CONFIG_HOME".to_owned(), String::new())]);
        assert_eq!(
            user_data_dir(&empty, "/home/u", "linux").as_deref(),
            Some("/home/u/.config/LucidAgentIDE")
        );
        // With the relative value the app's venv under the home folder is not a candidate either.
        let all = scanner_python_candidates(&relative, "/repo", "/home/u", "linux", "x64");
        assert_eq!(all.len(), 7, "{all:?}");
        assert!(all.iter().all(|c| !c.contains("scanner-venv")), "{all:?}");
    }

    #[test]
    fn a_relative_repo_or_home_folder_gives_no_python_to_look_for() {
        let all = scanner_python_candidates(&Env::new(), "repo", "home", "linux", "x64");
        assert_eq!(all, Vec::<String>::new());
        let home_only = scanner_python_candidates(&Env::new(), "/repo", "", "linux", "x64");
        assert_eq!(home_only.len(), 7, "{home_only:?}");
    }

    #[test]
    fn a_gate_named_by_a_relative_path_counts_as_missing() {
        // From the folder these tests run in, this file is there.
        let relative = "../../../harness/omp/security_extension.ts";
        assert!(Path::new(relative).is_file());
        let mut asked = false;
        let r = preflight(relative, || {
            asked = true;
            Ok(())
        });
        assert_eq!(r, Err(GATE_MISSING.to_owned()));
        assert!(!asked);
    }

    #[test]
    fn a_scanner_python_that_is_not_an_absolute_path_is_refused_and_not_kept() {
        let root = scratch("relative");
        let venv = text(&root.join("scanner-sidecar/.venv/bin/python"));
        touch(&venv);
        // `Cargo.toml` is there, seen from the folder these tests run in; `python3` is a bare name.
        assert!(Path::new("Cargo.toml").is_file());
        for relative in ["Cargo.toml", "bin/python", "python3"] {
            let mut env = Env::from([("SCANNER_PYTHON".to_owned(), relative.to_owned())]);
            assert_eq!(
                resolve_scanner_env(&mut env, &text(&root), "/home/nobody"),
                Err(format!(
                    "SCANNER_PYTHON must be the absolute path of Python, and it is {relative}"
                ))
            );
            assert_eq!(env.get("SCANNER_PYTHON"), None);
            // `lucid check` says so and starts nothing, though the repo has a Python of its own.
            let mut env = Env::from([("SCANNER_PYTHON".to_owned(), relative.to_owned())]);
            let mut out = Vec::new();
            assert_eq!(check(&mut env, REPO, "/home/nobody", &mut out), 1);
            assert_eq!(
                String::from_utf8_lossy(&out),
                format!(
                    "[lucid check] FAIL-CLOSED: SCANNER_PYTHON must be the absolute path of Python, and it is {relative}\n"
                )
            );
        }
        // An empty value names no Python: the one found is taken.
        let mut empty = Env::from([("SCANNER_PYTHON".to_owned(), String::new())]);
        assert_eq!(
            resolve_scanner_env(&mut empty, &text(&root), "/home/nobody"),
            Ok(())
        );
        assert_eq!(empty.get("SCANNER_PYTHON"), Some(&venv));
        std::fs::remove_file(&venv).expect("remove the venv's Python");
        // An absolute path that names nothing stays, and the probe refuses.
        let mut gone = Env::from([("SCANNER_PYTHON".to_owned(), "/gone/python".to_owned())]);
        assert_eq!(
            resolve_scanner_env(&mut gone, &text(&root), "/home/nobody"),
            Ok(())
        );
        assert_eq!(
            gone.get("SCANNER_PYTHON").map(String::as_str),
            Some("/gone/python")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_gate_refusal_is_the_typescript_text() {
        let ts = std::fs::read_to_string(format!("{REPO}/harness/omp/protection_refusal.ts"))
            .expect("protection_refusal.ts");
        let repair = "Reinstall LUCID to repair it: your settings and sessions stay.";
        assert!(ts.contains(&format!("export const REPAIR = \"{repair}\";")));
        assert!(ts.contains("security_extension: \"the security gate\","));
        assert!(ts.contains(
            "`LUCID did not start this session: ${names.length === 1 ? \"a part that protects\" : \"parts that protect\"} it did not load: ${list}. ${REPAIR}`"
        ));
        assert_eq!(
            GATE_MISSING,
            format!(
                "LUCID did not start this session: a part that protects it did not load: the security gate (security_extension). {repair}"
            )
        );
    }

    #[test]
    fn preflight_fails_closed_when_the_scanner_is_unreachable() {
        // The gate of this checkout is there; only the scanner is down.
        let r = preflight(&assets(REPO).gate, || {
            Err("scanner sidecar unavailable: exited code=1".to_owned())
        });
        assert_eq!(
            r,
            Err(
                "scanner sidecar unreachable: scanner sidecar unavailable: exited code=1"
                    .to_owned()
            )
        );
    }

    #[test]
    fn preflight_passes_when_gate_present_and_scanner_reachable() {
        assert_eq!(preflight(&assets(REPO).gate, || Ok(())), Ok(()));
    }

    #[test]
    fn check_answers_with_one_line_and_the_exit_code() {
        assert_eq!(
            check_answer(&Ok(())),
            ("[lucid check] OK: gate + scanner ready\n".to_owned(), 0)
        );
        assert_eq!(
            check_answer(&Err(GATE_MISSING.to_owned())),
            (format!("[lucid check] FAIL-CLOSED: {GATE_MISSING}\n"), 1)
        );
    }
}
