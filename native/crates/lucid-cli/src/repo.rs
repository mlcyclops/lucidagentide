// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Where LUCID's files, omp and Bun are (`repoRoot`, `assets`, `resolveOmp` and `launcherBun` of
//! `harness/launcher/lucid_acp.ts`).
//!
//! Paths are text joined as Node's `path.join` joins them, because they are passed on as arguments. A
//! program is only ever named by an absolute path: the working folder is usually the project the agent
//! writes to.

use std::collections::HashMap;
use std::fmt;
use std::path::Path;

use lucid_base::exe_path::{is_executable, program_path};
use lucid_base::repo_root::{join_path, resolved_repo};

/// The environment as text, as the TypeScript sees it: what is not Unicode in a name or a value shows as U+FFFD.
/// A variable is never left out, so that one which names nothing is refused rather than taken for not set.
pub type Env = HashMap<String, String>;

/// This process's environment. A name that had to be changed never replaces a variable that has it exactly.
pub fn process_env() -> Env {
    let mut env = Env::new();
    for (name, value) in std::env::vars_os() {
        let value = value.to_string_lossy().into_owned();
        match name.into_string() {
            Ok(name) => {
                env.insert(name, value);
            }
            Err(name) => {
                env.entry(name.to_string_lossy().into_owned())
                    .or_insert(value);
            }
        }
    }
    env
}

/// Node's `process.platform` of this build.
fn platform() -> &'static str {
    if cfg!(windows) {
        "win32"
    } else if cfg!(target_os = "macos") {
        "darwin"
    } else {
        "linux"
    }
}

/// The repo root: the folder that holds `harness/`. A release build takes it from the executable, which
/// lies at `<repo>/bin/lucid`; a dev build also knows its checkout (`lucid_base::repo_root`).
pub fn repo_root() -> &'static str {
    &resolved_repo().root
}

/// LUCID's files a session start names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchAssets {
    /// The repo root.
    pub repo: String,
    /// The security gate extension.
    pub gate: String,
    /// The settings of an ACP or RPC session.
    pub acp_config: String,
    /// The settings of a session in a terminal.
    pub terminal_config: String,
    /// The prompt cache settings.
    pub cache_config: String,
    /// The settings that make opening a browser ask first.
    pub browser_approval: String,
}

/// The files under `repo`.
pub fn assets(repo: &str) -> LaunchAssets {
    let omp = |f: &str| join_path(&[repo, "harness", "omp", f]);
    LaunchAssets {
        repo: repo.to_owned(),
        gate: omp("security_extension.ts"),
        acp_config: omp("acp_config.yml"),
        terminal_config: omp("lucid_tui.config.yml"),
        cache_config: omp("cache_config.yml"),
        browser_approval: omp("browser_approval.yml"),
    }
}

fn exists(p: &str) -> bool {
    Path::new(p).exists()
}

fn exe(name: &str) -> String {
    format!("{name}{}", std::env::consts::EXE_SUFFIX)
}

/// The omp to run, or `None` when there is none: `LUCID_OMP_ONLY` and no other when it is set, else the
/// first that exists of `LUCID_OMP_BIN`, the repo's `node_modules/.bin/omp` and `~/.bun/bin/omp`, else
/// the `omp` in an absolute folder of PATH. Never the bare name.
pub fn resolve_omp(env: &Env, repo: &str, home: &str) -> Option<String> {
    if let Some(only) = env
        .get("LUCID_OMP_ONLY")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        return exists(only).then(|| only.to_owned());
    }
    let named = env.get("LUCID_OMP_BIN").filter(|s| !s.is_empty()).cloned();
    let bundled = join_path(&[repo, "node_modules", ".bin", &exe("omp")]);
    let users = join_path(&[home, ".bun", "bin", &exe("omp")]);
    named
        .into_iter()
        .chain([bundled, users])
        .find(|c| exists(c))
        .or_else(|| program_path("omp", env, platform(), is_executable))
}

/// Why there is no Bun to run.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum NoBun {
    /// `LUCID_BUN_BIN` holds this, which is not an absolute path.
    NotAbsolute(String),
    /// None of the places holds one.
    NotFound,
}

impl fmt::Display for NoBun {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAbsolute(given) => write!(
                f,
                "LUCID_BUN_BIN must be the absolute path of Bun, and it is {given}"
            ),
            Self::NotFound => f.write_str(
                "Bun was not found (LUCID looked at LUCID_BUN_BIN, the bundled copy and the folders on PATH). Install it from https://bun.sh or set LUCID_BUN_BIN to its path",
            ),
        }
    }
}

impl std::error::Error for NoBun {}

/// The Bun that runs LUCID's TypeScript: `LUCID_BUN_BIN`, else the install's `<repo>/../runtimes/bun`,
/// else the `bun` in an absolute folder of PATH.
///
/// # Errors
/// [`NoBun`] when `LUCID_BUN_BIN` is not an absolute path, or when none of the three is there. A path
/// `LUCID_BUN_BIN` names is returned unchecked: the start says so when nothing is there.
pub fn launcher_bun(env: &Env, repo: &str) -> Result<String, NoBun> {
    if let Some(given) = env.get("LUCID_BUN_BIN").filter(|s| !s.is_empty()) {
        return if Path::new(given).is_absolute() {
            Ok(given.clone())
        } else {
            Err(NoBun::NotAbsolute(given.clone()))
        };
    }
    let bundled = join_path(&[repo, "..", "runtimes", &exe("bun")]);
    if exists(&bundled) {
        return Ok(bundled);
    }
    program_path("bun", env, platform(), is_executable).ok_or(NoBun::NotFound)
}

// The paths and the PATH separator of these tests are those of Linux and macOS.
#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    /// A fresh folder under the temp folder, removed when dropped.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            static N: AtomicU32 = AtomicU32::new(0);
            let n = N.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("lucid-cli-{}-{n}", std::process::id()));
            std::fs::create_dir_all(&dir).expect("scratch folder");
            Self(dir)
        }

        fn path(&self, rel: &str) -> String {
            self.0.join(rel).to_string_lossy().into_owned()
        }

        /// An executable file at `rel`.
        fn program(&self, rel: &str) -> String {
            let p = self.0.join(rel);
            std::fs::create_dir_all(p.parent().expect("parent")).expect("folder");
            std::fs::write(&p, "#!/bin/sh\n").expect("write");
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).expect("mode");
            p.to_string_lossy().into_owned()
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn env(pairs: &[(&str, &str)]) -> Env {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    #[test]
    fn assets_resolve_under_the_repo_root() {
        let a = assets("/repo");
        assert_eq!(
            a.gate.replace('\\', "/"),
            "/repo/harness/omp/security_extension.ts"
        );
        assert_eq!(
            a.cache_config.replace('\\', "/"),
            "/repo/harness/omp/cache_config.yml"
        );
        // The repo root of a dev build is a real repo: the gate file lies under it.
        assert!(
            exists(&assets(repo_root()).gate),
            "no gate under {}",
            repo_root()
        );
    }

    #[test]
    fn resolve_omp_prefers_an_existing_lucid_omp_bin_and_never_uses_a_bogus_one() {
        let dir = Scratch::new();
        let fake = dir.program("omp");
        let (repo, home) = (dir.path("repo"), dir.path("home"));
        // An existing explicit binary wins over every fallback.
        assert_eq!(
            resolve_omp(&env(&[("LUCID_OMP_BIN", &fake)]), &repo, &home),
            Some(fake.clone())
        );
        // The packaged Rust app names its own omp: that one or none.
        let only = env(&[("LUCID_OMP_ONLY", &fake), ("LUCID_OMP_BIN", "/other/omp")]);
        assert_eq!(resolve_omp(&only, &repo, &home), Some(fake.clone()));
        let gone = env(&[
            ("LUCID_OMP_ONLY", &dir.path("gone")),
            ("LUCID_OMP_BIN", &fake),
        ]);
        assert_eq!(resolve_omp(&gone, &repo, &home), None);
        // One that is not there is never returned, and neither is the bare name.
        let nope = env(&[("LUCID_OMP_BIN", &dir.path("nope"))]);
        assert_eq!(resolve_omp(&nope, &repo, &home), None);
    }

    #[test]
    fn resolve_omp_goes_bundled_then_the_users_bun_folder_then_path() {
        let dir = Scratch::new();
        let (repo, home) = (dir.path("repo"), dir.path("home"));
        let on_path = dir.program("bin/omp");
        // A relative PATH entry is never used: the working folder could supply it.
        let path = format!(".:{}", dir.path("bin"));
        let e = env(&[("PATH", &path)]);
        assert_eq!(resolve_omp(&e, &repo, &home), Some(on_path));
        let users = dir.program("home/.bun/bin/omp");
        assert_eq!(resolve_omp(&e, &repo, &home), Some(users));
        let bundled = dir.program("repo/node_modules/.bin/omp");
        assert_eq!(resolve_omp(&e, &repo, &home), Some(bundled));
    }

    #[test]
    fn bun_is_lucid_bun_bin_then_the_bundled_runtime_then_path() {
        let dir = Scratch::new();
        let repo = dir.path("install/repo");
        let on_path = dir.program("bin/bun");
        let path = format!(".:{}", dir.path("bin"));
        assert_eq!(launcher_bun(&env(&[("PATH", &path)]), &repo), Ok(on_path));
        let bundled = dir.program("install/runtimes/bun");
        assert_eq!(
            launcher_bun(&env(&[("PATH", &path)]), &repo),
            Ok(bundled.clone())
        );
        let named = env(&[("PATH", &path), ("LUCID_BUN_BIN", "/opt/lucid/bun")]);
        assert_eq!(launcher_bun(&named, &repo), Ok("/opt/lucid/bun".to_owned()));
        // An empty value is no value.
        let empty = env(&[("PATH", &path), ("LUCID_BUN_BIN", "")]);
        assert_eq!(launcher_bun(&empty, &repo), Ok(bundled));
    }

    #[test]
    fn without_a_bun_the_lookup_refuses() {
        let dir = Scratch::new();
        let repo = dir.path("install/repo");
        assert_eq!(launcher_bun(&Env::new(), &repo), Err(NoBun::NotFound));
        // A `bun` only the working folder or a relative PATH entry supplies is not one.
        let relative = env(&[("PATH", "."), ("LUCID_BUN_BIN", "bun")]);
        assert_eq!(
            launcher_bun(&relative, &repo),
            Err(NoBun::NotAbsolute("bun".to_owned()))
        );
        assert_eq!(
            launcher_bun(&env(&[("PATH", ".:bin")]), &repo),
            Err(NoBun::NotFound)
        );
        assert!(
            NoBun::NotFound.to_string().starts_with("Bun was not found"),
            "the refusal names what is missing"
        );
    }
}
