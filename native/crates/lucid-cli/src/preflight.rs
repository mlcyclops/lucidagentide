// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The check before a session starts (`resolveScannerEnv`, `preflight` and the `check` branch of `main`
//! in `harness/launcher/lucid_acp.ts`): the security gate file is on disk and the scanner sidecar answers
//! one scan. Without both nothing is started.

use std::io::Write;
use std::path::Path;

use lucid_base::repo_root::join_path;

use crate::repo::{Env, assets};
use crate::scanner_probe::{PROBE_TIMEOUT, probe_scanner};

/// What the user reads when the security gate file is missing (`protectionRefusal` of
/// `harness/omp/protection_refusal.ts` for `security_extension.ts`).
pub const GATE_MISSING: &str = "LUCID did not start this session: a part that protects it did not load: the security gate (security_extension). Reinstall LUCID to repair it: your settings and sessions stay.";

/// Node's `process.platform` of this build.
pub(crate) fn platform() -> &'static str {
    if cfg!(windows) {
        "win32"
    } else if cfg!(target_os = "macos") {
        "darwin"
    } else {
        "linux"
    }
}

/// Node's `process.arch` of this build, for the two processors LUCID is built for.
fn arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        other => other,
    }
}

fn exists(p: &str) -> bool {
    Path::new(p).exists()
}

/// The desktop app's data folder (`userDataDir`), where its first start puts the scanner's Python.
fn user_data_dir(env: &Env, home: &str, platform: &str) -> String {
    let or = |name: &str, rest: &[&str]| {
        env.get(name)
            .filter(|s| !s.is_empty())
            .cloned()
            .unwrap_or_else(|| {
                let parts: Vec<&str> = std::iter::once(home).chain(rest.iter().copied()).collect();
                join_path(&parts)
            })
    };
    match platform {
        "win32" => join_path(&[&or("APPDATA", &["AppData", "Roaming"]), "LucidAgentIDE"]),
        "darwin" => join_path(&[home, "Library", "Application Support", "LucidAgentIDE"]),
        _ => join_path(&[&or("XDG_CONFIG_HOME", &[".config"]), "LucidAgentIDE"]),
    }
}

/// Every Python the scanner may run on, best first (`scannerPythonCandidates`): the bundled one beside
/// the repo (`<repo>/../runtimes/python-<platform>-<arch>`), the one of a checkout (`<repo>/desktop/runtimes/...`),
/// the repo's `scanner-sidecar/.venv`, the desktop app's `runtimes/scanner-venv`.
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
    let venvs: [&[&str]; 2] = [
        &[repo, "scanner-sidecar", ".venv"],
        &[&data, "runtimes", "scanner-venv"],
    ];
    bundled
        .iter()
        .flat_map(|base| programs.iter().map(move |p| under(base, p)))
        .chain(venvs.iter().map(|venv| under(venv, venv_python)))
        .collect()
}

/// Names the sidecar and its Python in `env`, which the omp child gets (`resolveScannerEnv`):
/// `LUCID_SCANNER_DIR` is `<repo>/scanner-sidecar`; `SCANNER_PYTHON` stays when it names a file that is
/// there, else it is the first Python found, else it is left as it was and the probe refuses.
pub fn resolve_scanner_env(env: &mut Env, repo: &str, home: &str) {
    env.insert(
        "LUCID_SCANNER_DIR".to_owned(),
        join_path(&[repo, "scanner-sidecar"]),
    );
    if env
        .get("SCANNER_PYTHON")
        .is_some_and(|p| !p.is_empty() && exists(p))
    {
        return;
    }
    let found = scanner_python_candidates(env, repo, home, platform(), arch())
        .into_iter()
        .find(|c| exists(c));
    if let Some(python) = found {
        env.insert("SCANNER_PYTHON".to_owned(), python);
    }
}

/// The check before a start: the gate file `gate` is there and `scanner_probe` passes. The probe is not
/// asked when the gate is missing.
///
/// # Errors
/// Why nothing may start: [`GATE_MISSING`], or `scanner sidecar unreachable: <the probe's reason>`.
pub fn preflight(
    gate: &str,
    scanner_probe: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    if !exists(gate) {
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
    resolve_scanner_env(env, repo, home);
    let outcome = preflight(&assets(repo).gate, || {
        probe_scanner(env, repo, PROBE_TIMEOUT)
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
        resolve_scanner_env(&mut env, "/repo", "/home/nobody");
        assert_eq!(
            env.get("LUCID_SCANNER_DIR").map(String::as_str),
            Some("/repo/scanner-sidecar")
        );
        assert_eq!(env.get("SCANNER_PYTHON"), None);
        // A SCANNER_PYTHON that names a file that is there stays.
        let mut with_py = Env::from([("SCANNER_PYTHON".to_owned(), THIS_FILE.to_owned())]);
        resolve_scanner_env(&mut with_py, "/repo", "/home/nobody");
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
        resolve_scanner_env(&mut env, &repo, "/home/nobody");
        assert_eq!(env.get("SCANNER_PYTHON"), Some(&bundled));
        // A SCANNER_PYTHON that names nothing gives way to it.
        let mut stale = Env::from([("SCANNER_PYTHON".to_owned(), "/gone/python".to_owned())]);
        resolve_scanner_env(&mut stale, &repo, "/home/nobody");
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
        resolve_scanner_env(&mut env, &repo, "/home/nobody");
        assert_eq!(env.get("SCANNER_PYTHON"), Some(&bundled));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn resolve_scanner_env_still_finds_a_project_venv_when_nothing_is_bundled() {
        let root = scratch("venv");
        let venv = text(&root.join("scanner-sidecar/.venv/bin/python"));
        touch(&venv);
        let mut env = Env::new();
        resolve_scanner_env(&mut env, &text(&root), "/home/nobody");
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
            user_data_dir(&Env::new(), "/home/u", "linux"),
            "/home/u/.config/LucidAgentIDE"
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
