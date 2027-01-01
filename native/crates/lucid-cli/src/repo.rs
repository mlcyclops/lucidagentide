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
use std::io;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use lucid_base::exe_path::{is_executable, is_fully_qualified, program_path};
use lucid_base::repo_root::{RepoCandidateInput, RepoResolution, join_path, resolve_repo};

use crate::data_root::{engine_root_on_disk, is_old_app_folder, root_on_disk};
use crate::preflight::arch;
use crate::start_folder::plain;

/// The environment as text, as the TypeScript sees it: what is not Unicode in a value shows as U+FFFD, so
/// that a variable which names nothing is refused rather than taken for not set. A variable whose name is not
/// Unicode is left out, as Bun 1.4.4 leaves it out; no name this program reads is one.
pub type Env = HashMap<String, String>;

/// This process's environment, on Windows with every name in capitals (a name counts in any case there, and
/// this map is looked up by its exact spelling), and in a package of the Rust app what `package_env` adds.
pub fn process_env() -> Env {
    let mut env: Env = std::env::vars_os()
        .filter_map(|(name, value)| {
            let value = value.to_string_lossy().into_owned();
            let mut name = name.into_string().ok()?;
            if cfg!(windows) {
                name.make_ascii_uppercase();
            }
            Some((name, value))
        })
        .collect();
    if let (Ok(repo), Some(home)) = (repo_root(), std::env::home_dir()) {
        package_env(&mut env, repo, &home.to_string_lossy());
    }
    env
}

/// Whether `repo` is the one of a package of the Rust app: `cargo xtask package` writes `parts.json` beside it.
pub(crate) fn is_rust_package(repo: &str) -> bool {
    Path::new(&join_path(&[repo, "..", "parts.json"])).is_file()
}

/// Whether the package `repo` is in is a release, which takes the old app's place (`channel` in `parts.json`).
fn is_release(repo: &str) -> bool {
    std::fs::read(join_path(&[repo, "..", "parts.json"]))
        .ok()
        .and_then(|text| serde_json::from_slice::<serde_json::Value>(&text).ok())
        .is_some_and(|list| list["channel"] == "release")
}

/// Why a package of the Rust app starts no omp and no engine now: the data folder it would use is the old app's,
/// which the Rust app only ever reads. `None` in a checkout and in the old app's package.
pub(crate) fn old_app_refusal() -> Option<&'static str> {
    let repo = repo_root().ok()?;
    let home = std::env::home_dir()?;
    let root = root_on_disk(&process_env(), &home.to_string_lossy())?;
    (is_rust_package(repo) && is_old_app_folder(&root)).then_some(if is_release(repo) {
        "open the Lucid Agent app once first. It copies your data from the version you had before; until then this lucid would write into that version's folder"
    } else {
        "open the Lucid Agent (Rust) app once first. It copies your data from the installed Lucid Agent; until then this lucid would write into that app's folder"
    })
}

/// The programs of the package `repo` is in: the variable that names each, what it is, and where it lies.
fn own_programs(repo: &str) -> [(&'static str, &'static str, String); 4] {
    let omp = join_path(&[repo, "node_modules", ".bin", &exe("omp")]);
    let python = format!("python-{}-{}", platform(), arch());
    let leaf = if cfg!(windows) {
        "python.exe"
    } else {
        "bin/python3"
    };
    [
        (
            "LUCID_BUN_BIN",
            "Bun",
            join_path(&[repo, "..", "runtimes", &exe("bun")]),
        ),
        ("LUCID_OMP_BIN", "omp", omp.clone()),
        ("LUCID_OMP_ONLY", "omp", omp),
        (
            "SCANNER_PYTHON",
            "the scanner's Python",
            join_path(&[repo, "..", "runtimes", &python, leaf]),
        ),
    ]
}

/// The line for the first program the package `repo` is in does not hold.
fn missing_program(repo: &str) -> Option<String> {
    own_programs(repo)
        .into_iter()
        .find(|(_, _, path)| !Path::new(path).is_file())
        .map(|(_, what, path)| {
            format!(
                "this installation of LUCID is damaged: {what} is not there ({path}). Install LUCID again"
            )
        })
}

/// Why a package of the Rust app starts nothing: a program it brings is gone, and no other stands in for it.
/// `None` in a checkout and in the old app's package.
pub(crate) fn damaged_package() -> Option<String> {
    let repo = repo_root().ok()?;
    is_rust_package(repo)
        .then(|| missing_program(repo))
        .flatten()
}

/// What the packaged Rust app names for its engine (`lucid-app/src/packaged.rs`, `env` and `beside_env`), for the
/// engine and the omp this program starts from the same package:
/// - `LUCID_BUN_BIN`, `LUCID_OMP_BIN`, `LUCID_OMP_ONLY`, `SCANNER_PYTHON`: the package's own, whatever was set;
/// - `PATH`: the package's `runtimes` first;
/// - `LUCID_RESOURCES`: the engine and the gate then keep their database in a data folder, never in the package;
/// - `LUCID_JOB_TASK_OWNER`, unless the package is a release: no system task and no browser relay host of an installed
///   LUCID is changed;
/// - `LUCID_DATA_ROOT`, unless given: the data folder that database then lies in.
fn package_env(env: &mut Env, repo: &str, home: &str) {
    if !is_rust_package(repo) {
        return;
    }
    for (name, _, path) in own_programs(repo) {
        env.insert(name.to_owned(), path);
    }
    // As the app does: what runs `bun` by its name gets the package's too.
    let runtimes = join_path(&[repo, "..", "runtimes"]);
    let path = match env.get("PATH").filter(|p| !p.is_empty()) {
        Some(old) => format!("{runtimes}{}{old}", if cfg!(windows) { ';' } else { ':' }),
        None => runtimes,
    };
    env.insert("PATH".to_owned(), path);
    env.insert("LUCID_RESOURCES".to_owned(), join_path(&[repo, ".."]));
    if !is_release(repo) {
        env.insert("LUCID_JOB_TASK_OWNER".to_owned(), format!("rust:{repo}"));
    }
    if env.get("LUCID_DATA_ROOT").is_none_or(String::is_empty)
        && let Some(root) = engine_root_on_disk(env, home)
    {
        env.insert("LUCID_DATA_ROOT".to_owned(), root);
    }
}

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

/// JavaScript's `String.prototype.trim`: its white space is not Rust's (U+FEFF counts, U+0085 does not).
pub(crate) fn js_trim(s: &str) -> &str {
    s.trim_matches(|c| {
        matches!(
            c,
            '\t'..='\r'
                | ' '
                | '\u{a0}'
                | '\u{1680}'
                | '\u{2000}'..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
        )
    })
}

/// The executable's own path as text, with every link on the way resolved: a program started through a
/// link (`/opt/homebrew/bin/lucid`) lies where the link points. Empty when it cannot be told.
fn real_exe(exe: io::Result<PathBuf>) -> String {
    exe.and_then(|p| p.canonicalize())
        // Windows adds `\\?\`, which omp and Bun are not given.
        .map(|p| plain(p.to_string_lossy().into_owned()))
        .unwrap_or_default()
}

fn parent(path: &str) -> String {
    join_path(&[path, ".."])
}

/// The repo for the executable at `exec_path`, which lies at `<repo>/bin/lucid`. `checkout` is the
/// folder under the repo root that a dev build was made in, asked first. Only a root whose gate file is
/// there under an absolute path is proven, so an unknown executable path never turns into a lookup in
/// the working folder.
fn resolve_at(exec_path: String, checkout: Option<&str>) -> RepoResolution {
    let input = RepoCandidateInput {
        source_dir: checkout.map_or_else(|| parent(&exec_path), str::to_owned),
        exec_path,
        join: join_path,
        dirname: parent,
    };
    resolve_repo(&input, |p| {
        let p = Path::new(p);
        Ok(p.is_absolute() && p.try_exists()?)
    })
}

/// The repo root: the folder that holds `harness/`. A release build takes it from the executable, which
/// lies at `<repo>/bin/lucid`; a dev build asks its checkout first.
///
/// # Errors
/// The reason, for the user, when no folder with the security gate file was found: nothing of LUCID's
/// may then be started.
pub fn repo_root() -> Result<&'static str, String> {
    static FOUND: LazyLock<RepoResolution> = LazyLock::new(|| {
        // Not `cfg!`: a release build holds no path of the machine that built it.
        #[cfg(debug_assertions)]
        let checkout = Some(join_path(&[env!("CARGO_MANIFEST_DIR"), "../.."]));
        #[cfg(not(debug_assertions))]
        let checkout: Option<String> = None;
        resolve_at(real_exe(std::env::current_exe()), checkout.as_deref())
    });
    proven_root(&FOUND)
}

/// The value of `name` in `env` when it is an absolute path. Any other value counts as not set: the working
/// folder, which is the user's project, would decide what it names.
pub(crate) fn absolute<'a>(env: &'a Env, name: &str) -> Option<&'a str> {
    env.get(name)
        .map(String::as_str)
        .filter(|v| is_fully_qualified(v, platform()))
}

/// The root of `found` when its gate file was found and it is an absolute path.
fn proven_root(found: &RepoResolution) -> Result<&str, String> {
    if found.proven && Path::new(&found.root).is_absolute() {
        return Ok(&found.root);
    }
    Err(format!(
        "LUCID's files were not found beside this program (looked for {}). Install LUCID again: your settings and sessions stay",
        found.rejected.join(", ")
    ))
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
        terminal_config: omp("lucid_cli.config.yml"),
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
        .map(|s| js_trim(s))
        .filter(|s| !s.is_empty())
    {
        // That one or none: a value that is not an absolute path names none.
        return (is_fully_qualified(only, platform()) && exists(only)).then(|| only.to_owned());
    }
    let named = absolute(env, "LUCID_OMP_BIN").map(str::to_owned);
    let bundled = join_path(&[repo, "node_modules", ".bin", &exe("omp")]);
    let users = join_path(&[home, ".bun", "bin", &exe("omp")]);
    named
        .into_iter()
        .chain([bundled, users])
        // With a relative repo or home folder the working folder would supply the program.
        .find(|c| is_fully_qualified(c, platform()) && exists(c))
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
    bun_and_origin(env, repo).map(|(bun, _)| bun)
}

/// [`launcher_bun`], and whether it is the copy the install brings.
pub(crate) fn bun_and_origin(env: &Env, repo: &str) -> Result<(String, bool), NoBun> {
    if let Some(given) = env.get("LUCID_BUN_BIN").filter(|s| !s.is_empty()) {
        return if Path::new(given).is_absolute() {
            Ok((given.clone(), false))
        } else {
            Err(NoBun::NotAbsolute(given.clone()))
        };
    }
    let bundled = join_path(&[repo, "..", "runtimes", &exe("bun")]);
    if Path::new(&bundled).is_file() {
        return Ok((bundled, true));
    }
    program_path("bun", env, platform(), is_executable)
        .map(|bun| (bun, false))
        .ok_or(NoBun::NotFound)
}

// The paths and the PATH separator of these tests are those of Linux and macOS.
#[cfg(test)]
#[cfg(unix)]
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
    fn only_a_package_of_the_rust_app_gets_its_variables() {
        let dir = Scratch::new();
        let (repo, home) = (dir.path("resources/repo"), dir.path("home"));
        std::fs::create_dir_all(&repo).expect("repo");
        let given = env(&[("LUCID_DATA_ROOT", "/d")]);
        let mut checkout = given.clone();
        package_env(&mut checkout, &repo, &home);
        assert_eq!(checkout, given);
        dir.program("resources/parts.json");
        let mut packaged = given;
        package_env(&mut packaged, &repo, &home);
        assert_eq!(packaged["LUCID_DATA_ROOT"], "/d", "a given root stays");
        assert_eq!(packaged["LUCID_RESOURCES"], dir.path("resources"));
        assert_eq!(packaged["LUCID_JOB_TASK_OWNER"], format!("rust:{repo}"));
        std::fs::write(dir.path("resources/parts.json"), r#"{"channel":"release"}"#).expect("list");
        let mut released = env(&[]);
        package_env(&mut released, &repo, &home);
        assert_eq!(released.get("LUCID_JOB_TASK_OWNER"), None);
        assert_eq!(released["LUCID_RESOURCES"], dir.path("resources"));
        let mut other = env(&[("LUCID_OMP_BIN", "/other/omp"), ("PATH", "/usr/bin")]);
        package_env(&mut other, &repo, &home);
        assert_eq!(
            other["LUCID_OMP_BIN"],
            dir.path("resources/repo/node_modules/.bin/omp")
        );
        assert_eq!(other["LUCID_OMP_ONLY"], other["LUCID_OMP_BIN"]);
        let first = std::env::split_paths(&other["PATH"])
            .next()
            .expect("a folder");
        assert_eq!(first, Path::new(&dir.path("resources/runtimes")));
        for (_, _, path) in own_programs(&repo) {
            let why = missing_program(&repo).expect("one is not there");
            assert!(why.contains("Install LUCID again"), "{why}");
            std::fs::create_dir_all(Path::new(&path).parent().expect("parent")).expect("folder");
            std::fs::write(path, "").expect("program");
        }
        assert_eq!(missing_program(&repo), None);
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
        let root = repo_root().expect("repo root");
        assert!(exists(&assets(root).gate), "no gate under {root}");
    }

    /// A folder that passes for an installed repo, with a program at `repo/bin/lucid`, and a link to that
    /// program at `bin/lucid`.
    fn installed(dir: &Scratch) -> (String, PathBuf) {
        let program = dir.program("repo/bin/lucid");
        dir.program("repo/harness/omp/security_extension.ts");
        let link = PathBuf::from(dir.path("bin/lucid"));
        std::fs::create_dir_all(link.parent().expect("parent")).expect("folder");
        std::os::unix::fs::symlink(&program, &link).expect("link");
        let repo = PathBuf::from(dir.path("repo"))
            .canonicalize()
            .expect("repo");
        (repo.to_string_lossy().into_owned(), link)
    }

    #[test]
    fn a_program_started_through_a_link_finds_the_repo_where_the_link_points() {
        let dir = Scratch::new();
        let (repo, link) = installed(&dir);
        let found = resolve_at(real_exe(Ok(link)), None);
        assert_eq!(
            (found.root.as_str(), found.proven),
            (repo.as_str(), true),
            "{found:?}"
        );
    }

    #[test]
    fn without_a_known_executable_path_no_repo_is_proven() {
        let gone = real_exe(Err(io::Error::other("no /proc")));
        assert_eq!(gone, "");
        let found = resolve_at(gone, None);
        assert!(!found.proven, "{found:?}");
        assert!(!Path::new(&found.root).is_absolute(), "{found:?}");
        // A path that names nothing is no path either.
        assert_eq!(real_exe(Ok(PathBuf::from("/no/such/lucid"))), "");
    }

    #[test]
    fn an_omp_named_by_a_relative_path_is_not_taken() {
        // A file of that name is there, seen from the folder these tests run in.
        assert!(exists("Cargo.toml"));
        let dir = Scratch::new();
        let (repo, home) = (dir.path("repo"), dir.path("home"));
        let named = env(&[("LUCID_OMP_BIN", "Cargo.toml"), ("PATH", "/nonexistent")]);
        assert_eq!(resolve_omp(&named, &repo, &home), None);
        let only = env(&[("LUCID_OMP_ONLY", "Cargo.toml"), ("PATH", "/nonexistent")]);
        assert_eq!(resolve_omp(&only, &repo, &home), None);
        // LUCID_OMP_ONLY still means that one or none: the others are not asked.
        let fake = dir.program("omp");
        let both = env(&[("LUCID_OMP_ONLY", "Cargo.toml"), ("LUCID_OMP_BIN", &fake)]);
        assert_eq!(resolve_omp(&both, &repo, &home), None);
    }

    #[test]
    fn a_relative_or_empty_home_or_repo_gives_no_omp() {
        // A folder inside the one these tests run in, so that a relative path leads to it.
        let name = format!("tests/scratch-omp-{}", std::process::id());
        let dir = Scratch(PathBuf::from(&name));
        dir.program(".bun/bin/omp");
        dir.program("node_modules/.bin/omp");
        assert!(exists(&format!("{name}/.bun/bin/omp")));
        let none = env(&[("PATH", "/nonexistent")]);
        assert_eq!(resolve_omp(&none, "/repo", &name), None);
        assert_eq!(resolve_omp(&none, &name, "/home/nobody"), None);
        assert_eq!(resolve_omp(&none, "/repo", ""), None);
    }

    #[test]
    fn a_root_without_its_proof_or_a_relative_root_is_refused() {
        let root = |root: &str, proven| RepoResolution {
            root: root.to_owned(),
            proven,
            rejected: vec!["../harness/omp/security_extension.ts".to_owned()],
        };
        assert_eq!(
            proven_root(&root("/opt/lucid/repo", true)),
            Ok("/opt/lucid/repo")
        );
        let why = "LUCID's files were not found beside this program (looked for ../harness/omp/security_extension.ts). Install LUCID again: your settings and sessions stay";
        assert_eq!(proven_root(&root("..", false)), Err(why.to_owned()));
        assert_eq!(
            proven_root(&root("/opt/lucid/repo", false)),
            Err(why.to_owned())
        );
        assert_eq!(proven_root(&root("..", true)), Err(why.to_owned()));
    }

    #[test]
    fn lucid_omp_only_is_trimmed_as_javascript_trims() {
        let dir = Scratch::new();
        let fake = dir.program("omp");
        let (repo, home) = (dir.path("repo"), dir.path("home"));
        let padded = env(&[("LUCID_OMP_ONLY", &format!("\u{feff} {fake}\n"))]);
        assert_eq!(resolve_omp(&padded, &repo, &home), Some(fake.clone()));
        // U+0085 is not white space to JavaScript: the value names no file.
        let nel = env(&[("LUCID_OMP_ONLY", &format!("\u{85}{fake}"))]);
        assert_eq!(resolve_omp(&nel, &repo, &home), None);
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
    fn a_folder_where_the_bundled_bun_would_be_is_not_taken() {
        let dir = Scratch::new();
        let repo = dir.path("install/repo");
        let on_path = dir.program("bin/bun");
        dir.program("install/runtimes/bun/inside");
        let e = env(&[("PATH", &dir.path("bin"))]);
        assert_eq!(launcher_bun(&e, &repo), Ok(on_path));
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
