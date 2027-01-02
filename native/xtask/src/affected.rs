// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `cargo xtask affected [base]`: which test programs a pull request has to run. Without a base,
//! as on a push, all of them.
//!
//! The changed files are those between the merge base of `<base>` and `HEAD`. A file is a document
//! only if it is on the list in `is_document`; a file of a crate affects that crate and every crate
//! that depends on it; anything else runs the whole workspace.
//!
//! Everything is still built by `cargo test --workspace`, so features resolve as they do on a push
//! (`cargo test -p` would build a narrower set, `serde_json` without `float_roundtrip` for one).
//! What is narrowed is which programs run: `cargo xtask test-runner` is set as cargo's runner and
//! skips the programs of unaffected packages and notes down the others, for `queue.rs`.

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

use serde_json::Value;

use crate::queue;

/// One workspace package.
#[derive(Debug)]
pub(crate) struct Crate {
    name: String,
    /// Folder relative to the repository root, e.g. `native/crates/lucid-ui`.
    dir: String,
    /// Workspace packages it depends on, dev and build dependencies included.
    deps: Vec<String>,
    /// Its sources name `docs/parity/evidence`.
    reads_evidence: bool,
}

#[cfg(test)]
impl Crate {
    pub(crate) fn new(name: &str, dir: &str, deps: &[&str]) -> Self {
        Self {
            name: name.to_owned(),
            dir: dir.to_owned(),
            deps: deps.iter().map(|d| (*d).to_owned()).collect(),
            reads_evidence: false,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Selection {
    /// Documents only: nothing to build or test.
    Nothing,
    Some(BTreeSet<String>),
    All,
}

/// Markdown and capture notes that no Rust test reads. Allow list: a path not on it is not a document.
pub(crate) fn is_document(path: &str) -> bool {
    if path.starts_with("docs/parity/captures/") || path.starts_with("docs/parity/triage/") {
        return true;
    }
    // `lucid-settings/tests/protocol.rs` compares its lists with the table in this one.
    let is_markdown = path.strip_suffix(".md").is_some() && path != "docs/parity/settings-path.md";
    let is_test_input = || path.split('/').any(|p| p == "fixtures" || p == "snapshots");
    is_markdown
        && (!path.contains('/')
            || path.starts_with("docs/")
            || (path.starts_with("native/crates/") && !is_test_input()))
}

/// What `changed` (paths relative to the repository root) has to run, and why.
pub(crate) fn choose(changed: &[&str], crates: &[Crate]) -> (Selection, Vec<String>) {
    let mut why = Vec::new();
    if changed.is_empty() {
        why.push("no changed file found: everything".to_owned());
        return (Selection::All, why);
    }
    let mut picked = BTreeSet::new();
    let mut all = false;
    let mut documents = 0_usize;
    for &path in changed {
        if path.starts_with("docs/parity/evidence/") {
            let readers: Vec<&Crate> = crates.iter().filter(|c| c.reads_evidence).collect();
            if readers.is_empty() {
                all = true;
                why.push(format!(
                    "everything: {path} is test input with no known reader"
                ));
            }
            for c in readers {
                if picked.insert(c.name.clone()) {
                    why.push(format!("{}: reads the evidence folder ({path})", c.name));
                }
            }
            continue;
        }
        if is_document(path) {
            documents += 1;
            continue;
        }
        let owner = crates.iter().find(|c| {
            c.dir.starts_with("native/crates/")
                && path
                    .strip_prefix(&c.dir)
                    .is_some_and(|r| r.starts_with('/'))
        });
        match owner {
            // A crate's manifest picks features, and those are shared by the whole build.
            Some(c) if path.strip_prefix(&c.dir) != Some("/Cargo.toml") => {
                if picked.insert(c.name.clone()) {
                    why.push(format!("{}: changed ({path})", c.name));
                }
            }
            _ => {
                all = true;
                why.push(format!("everything: {path} is not part of one crate only"));
            }
        }
    }
    if documents > 0 {
        why.push(format!(
            "{documents} changed file(s) are documents no test reads"
        ));
    }
    if all {
        return (Selection::All, why);
    }
    // Dependents, direct or not.
    loop {
        let next: Vec<(String, String)> = crates
            .iter()
            .filter(|c| !picked.contains(&c.name))
            .filter_map(|c| {
                let dep = c.deps.iter().find(|d| picked.contains(*d))?;
                Some((c.name.clone(), dep.clone()))
            })
            .collect();
        if next.is_empty() {
            break;
        }
        for (name, dep) in next {
            why.push(format!("{name}: depends on {dep}"));
            picked.insert(name);
        }
    }
    let selection = if picked.is_empty() {
        Selection::Nothing
    } else {
        Selection::Some(picked)
    };
    (selection, why)
}

/// The workspace packages from `cargo metadata --no-deps`. `prefix` is the workspace folder
/// relative to the repository root, with its trailing slash.
fn crates_from_metadata(
    json: &str,
    prefix: &str,
    reads_evidence: impl Fn(&Path) -> bool,
) -> Result<Vec<Crate>, String> {
    let meta: Value = serde_json::from_str(json).map_err(|e| format!("cargo metadata: {e}"))?;
    let text = |v: &Value, key: &str| {
        v[key]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| format!("cargo metadata: no {key}"))
    };
    let root = text(&meta, "workspace_root")?;
    let packages = meta["packages"]
        .as_array()
        .ok_or("cargo metadata: no packages")?;
    let names: BTreeSet<&str> = packages.iter().filter_map(|p| p["name"].as_str()).collect();
    packages
        .iter()
        .map(|p| {
            let manifest = text(p, "manifest_path")?;
            let folder = Path::new(&manifest)
                .parent()
                .ok_or("cargo metadata: manifest without a folder")?;
            let rel = folder
                .strip_prefix(&root)
                .map_err(|e| format!("{manifest} is outside {root}: {e}"))?;
            let rel = rel.to_str().ok_or("cargo metadata: folder is not UTF-8")?;
            let deps = p["dependencies"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|d| !d["path"].is_null())
                .filter_map(|d| d["name"].as_str())
                .filter(|d| names.contains(d))
                .map(str::to_owned)
                .collect();
            Ok(Crate {
                name: text(p, "name")?,
                dir: format!("{prefix}{}", rel.replace('\\', "/")),
                deps,
                reads_evidence: reads_evidence(folder),
            })
        })
        .collect()
}

/// True when a `.rs` file below `dir` names the evidence folder.
fn names_evidence(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        // Unreadable: assume it does, which only runs more.
        return true;
    };
    entries.flatten().any(|e| {
        let path = e.path();
        if path.is_dir() {
            names_evidence(&path)
        } else {
            path.extension().is_some_and(|x| x == "rs")
                && std::fs::read_to_string(&path).map_or(true, |s| s.contains("parity/evidence"))
        }
    })
}

/// Runs a program and gives its standard output.
fn output(program: &OsStr, args: &[&str], dir: &Path) -> Result<String, String> {
    let shown = format!("{} {}", program.display(), args.join(" "));
    let out = Command::new(program)
        .args(args)
        .current_dir(dir)
        .stderr(Stdio::inherit())
        .output()
        .map_err(|e| format!("{shown}: {e}"))?;
    if !out.status.success() {
        return Err(format!("{shown}: {}", out.status));
    }
    String::from_utf8(out.stdout).map_err(|e| format!("{shown}: {e}"))
}

/// Writes the cargo config that makes this program the test runner for the packages in `names`
/// (`*` for all), and gives its path and the empty folder for the noted programs. The program is
/// copied, so that cargo may rebuild `xtask` while it runs.
fn write_runner(names: &str) -> Result<(PathBuf, PathBuf), String> {
    let dir = std::env::var_os("RUNNER_TEMP").map_or_else(std::env::temp_dir, PathBuf::from);
    let exe = dir.join(format!("lucid-test-runner{}", std::env::consts::EXE_SUFFIX));
    std::env::current_exe()
        .and_then(|me| std::fs::copy(me, &exe))
        .map_err(|e| format!("{}: {e}", exe.display()))?;
    // TOML literal strings: a Windows path keeps its backslashes.
    let queue = dir.join("lucid-test-queue");
    match std::fs::remove_dir_all(&queue) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => std::fs::create_dir(&queue),
    }
    .map_err(|e| format!("{}: {e}", queue.display()))?;
    let toml = |p: &Path| {
        p.to_str()
            .filter(|p| !p.contains('\''))
            .map(str::to_owned)
            .ok_or_else(|| format!("{}: cannot be written into TOML", p.display()))
    };
    let (shown, noted) = (toml(&exe)?, toml(&queue)?);
    let config = dir.join("lucid-test-runner.toml");
    let text = format!(
        "[target.'cfg(all())']\nrunner = ['{shown}', 'test-runner', '{names}', '{noted}']\n"
    );
    std::fs::write(&config, text).map_err(|e| format!("{}: {e}", config.display()))?;
    Ok((config, queue))
}

/// The workspace's packages, and the files changed between the merge base of `base` and `HEAD`.
#[expect(clippy::print_stdout, reason = "a CLI reports on the terminal")]
pub(crate) fn changes(base: &str) -> Result<(Vec<Crate>, Vec<String>), String> {
    let (root, crates) = workspace()?;
    let git = OsStr::new("git");
    let from = output(git, &["merge-base", base, "HEAD"], &root)?;
    let from = from.trim();
    // Without rename detection both names of a renamed file are listed.
    let diff = output(
        git,
        &["diff", "--name-only", "--no-renames", "-z", from, "HEAD"],
        &root,
    )?;
    let changed: Vec<String> = diff
        .split('\0')
        .filter(|p| !p.is_empty())
        .map(str::to_owned)
        .collect();
    println!("{} changed file(s) since {from}", changed.len());
    Ok((crates, changed))
}

/// The workspace folder and its packages.
fn workspace() -> Result<(PathBuf, Vec<Crate>), String> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let git = OsStr::new("git");
    let here = std::env::current_dir().map_err(|e| e.to_string())?;
    let meta = output(
        &cargo,
        &["metadata", "--no-deps", "--format-version", "1"],
        &here,
    )?;
    let root = serde_json::from_str::<Value>(&meta)
        .ok()
        .and_then(|m| m["workspace_root"].as_str().map(PathBuf::from))
        .ok_or("cargo metadata: no workspace_root")?;
    let prefix = output(git, &["rev-parse", "--show-prefix"], &root)?;
    let crates = crates_from_metadata(&meta, prefix.trim(), names_evidence)?;
    Ok((root, crates))
}

#[expect(clippy::print_stdout, reason = "a CLI reports on the terminal")]
fn report_choice(base: Option<&str>) -> Result<(), String> {
    let (selection, why) = match base {
        None => (Selection::All, vec!["no base given: everything".to_owned()]),
        Some(base) => {
            let (crates, changed) = changes(base)?;
            let changed: Vec<&str> = changed.iter().map(String::as_str).collect();
            choose(&changed, &crates)
        }
    };

    for line in &why {
        println!("  {}", line.escape_debug());
    }
    let (scope, names) = match &selection {
        Selection::Nothing => ("none", String::new()),
        Selection::Some(names) => (
            "some",
            names
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(","),
        ),
        Selection::All => ("all", String::new()),
    };
    let (config, queue) = match selection {
        Selection::Nothing => (PathBuf::new(), PathBuf::new()),
        Selection::Some(_) => write_runner(&names)?,
        Selection::All => write_runner("*")?,
    };
    let (config, queue) = (config.display(), queue.display());
    let smoke = match &selection {
        Selection::Nothing => false,
        Selection::Some(names) => names.contains("lucid-app"),
        Selection::All => true,
    };
    match &selection {
        Selection::Nothing => println!("tests to run: none, documents only"),
        Selection::Some(_) => println!("tests to run: {names}"),
        Selection::All => println!("tests to run: the whole workspace"),
    }
    if let Some(path) = std::env::var_os("GITHUB_OUTPUT") {
        // For `tools/preflight.ts`, whose quick part documents what the tests would cover.
        let packages = if scope == "all" { "*" } else { &names };
        let text = format!(
            "scope={scope}\npackages={packages}\nsmoke={smoke}\nconfig={config}\nqueue={queue}\n"
        );
        std::fs::OpenOptions::new()
            .append(true)
            .open(path)
            .and_then(|mut f| f.write_all(text.as_bytes()))
            .map_err(|e| format!("GITHUB_OUTPUT: {e}"))?;
    }
    Ok(())
}

/// `cargo xtask affected [base]`.
#[expect(clippy::print_stderr, reason = "a CLI reports on the terminal")]
pub(crate) fn affected(mut args: impl Iterator<Item = OsString>) -> ExitCode {
    let base = args.next();
    let base = match base.as_deref().map(OsStr::to_str) {
        Some(None) => {
            eprintln!("usage: cargo xtask affected [base commit or branch]");
            return ExitCode::from(2);
        }
        base => base.flatten(),
    };
    match report_choice(base) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

/// Whether the runner starts the program of `package`; `names` is comma separated, `*` is all.
fn should_run(names: &str, package: Option<&str>) -> bool {
    package.is_none_or(|p| names == "*" || names.split(',').any(|n| n == p))
}

/// `xtask test-runner <names> <folder> <program> [arguments]`: cargo's runner for the test step. It
/// takes the program only if `CARGO_PKG_NAME`, which cargo sets for it, is one of the names. A test
/// program is noted down in the folder; a doc test runs at once.
#[expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a CLI reports on the terminal"
)]
pub(crate) fn test_runner(mut args: impl Iterator<Item = OsString>) -> ExitCode {
    let (Some(names), Some(noted), Some(program)) = (args.next(), args.next(), args.next()) else {
        eprintln!("usage: xtask test-runner <names> <folder> <program> [arguments]");
        return ExitCode::from(2);
    };
    let package = std::env::var("CARGO_PKG_NAME").ok();
    let names = names.to_string_lossy();
    if !should_run(&names, package.as_deref()) {
        println!(
            "skipped: {} is not affected by this change",
            package.unwrap_or_default()
        );
        return ExitCode::SUCCESS;
    }
    if queue::is_test_program(&program) {
        return match queue::add(Path::new(&noted), program, args) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("{e}");
                ExitCode::FAILURE
            }
        };
    }
    match Command::new(&program).args(args).status() {
        Ok(status) if status.success() => ExitCode::SUCCESS,
        // Keeps the program's own exit code (on Windows it names the crash).
        Ok(status) => std::process::exit(status.code().unwrap_or(101)),
        Err(e) => {
            eprintln!("{}: {e}", program.display());
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `leaf` <- nothing; `base` <- `mid` <- `app`; `base` <- `other`; `skills` is a dev-dependency of `app`.
    fn graph() -> Vec<Crate> {
        let c = |name: &str, dir: &str, deps: &[&str], reads_evidence: bool| Crate {
            name: name.to_owned(),
            dir: dir.to_owned(),
            deps: deps.iter().map(|d| (*d).to_owned()).collect(),
            reads_evidence,
        };
        vec![
            c("base", "native/crates/base", &[], false),
            c("mid", "native/crates/mid", &["base"], false),
            c("other", "native/crates/other", &["base"], false),
            c("skills", "native/crates/skills", &[], false),
            c("app", "native/crates/app", &["mid", "skills"], true),
            c("xtask", "native/xtask", &[], false),
        ]
    }

    fn pick(changed: &[&str]) -> Selection {
        choose(changed, &graph()).0
    }

    fn some(names: &[&str]) -> Selection {
        Selection::Some(names.iter().map(|n| (*n).to_owned()).collect())
    }

    #[test]
    fn leaf_crate_runs_alone() {
        assert_eq!(pick(&["native/crates/other/src/lib.rs"]), some(&["other"]));
    }

    #[test]
    fn crate_in_the_middle_runs_its_dependents() {
        assert_eq!(pick(&["native/crates/mid/src/a.rs"]), some(&["app", "mid"]));
        assert_eq!(
            pick(&["native/crates/base/tests/t.rs"]),
            some(&["app", "base", "mid", "other"])
        );
        assert_eq!(
            pick(&["native/crates/skills/src/lib.rs"]),
            some(&["app", "skills"])
        );
    }

    #[test]
    fn two_crates_run_both() {
        assert_eq!(
            pick(&[
                "native/crates/other/src/lib.rs",
                "native/crates/skills/src/lib.rs"
            ]),
            some(&["app", "other", "skills"])
        );
    }

    #[test]
    fn unknown_file_runs_everything() {
        for path in [
            "desktop/renderer/theme.ts",
            "harness/omp/security_extension.ts",
            "tools/parity_inventory_check.ts",
            "native/lucid-relay/src/main.rs",
            "native/new-folder/x",
            "docs/schemas/a.json",
            "desktop/README.md",
        ] {
            assert_eq!(
                pick(&[path, "native/crates/other/src/lib.rs"]),
                Selection::All,
                "{path}"
            );
        }
    }

    #[test]
    fn workspace_file_runs_everything() {
        for path in [
            "native/Cargo.toml",
            "native/Cargo.lock",
            "native/clippy.toml",
            "native/kittest.toml",
            "native/.cargo/config.toml",
            "rust-toolchain.toml",
            ".github/workflows/rust-app.yml",
            "native/xtask/src/main.rs",
            "native/fixtures/lucid-ui/chat/steps.json",
            "native/fixtures/lucid-ui/skills_plugins/README.md",
            "native/crates/other/Cargo.toml",
        ] {
            assert_eq!(pick(&[path]), Selection::All, "{path}");
        }
    }

    #[test]
    fn deleted_crate_runs_everything() {
        assert_eq!(pick(&["native/crates/gone/src/lib.rs"]), Selection::All);
    }

    /// The diff is taken without rename detection, so both names of a renamed file arrive.
    #[test]
    fn renamed_file_counts_at_both_ends() {
        assert_eq!(
            pick(&[
                "native/crates/other/src/x.rs",
                "native/crates/skills/src/x.rs"
            ]),
            some(&["app", "other", "skills"])
        );
        assert_eq!(
            pick(&["native/crates/other/x.md", "docs/x.md"]),
            Selection::Nothing
        );
        assert_eq!(
            pick(&["docs/x.md", "native/crates/other/src/x.rs"]),
            some(&["other"])
        );
    }

    #[test]
    fn documents_alone_run_nothing() {
        assert_eq!(
            pick(&[
                "DECISIONS.md",
                "PROGRESS.md",
                "docs/RELEASING.md",
                "docs/parity/inventory.md",
                "docs/parity/inventory/SHELL.md",
                "docs/parity/captures/areas/x.sh",
                "docs/parity/triage/APPA.md",
                "native/crates/mid/PORTING.md",
                "native/crates/app/src/areas/chat/PORTING.md",
            ]),
            Selection::Nothing
        );
    }

    #[test]
    fn markdown_that_is_test_input_is_not_a_document() {
        assert_eq!(
            pick(&["native/crates/other/tests/fixtures/a.md"]),
            some(&["other"])
        );
        assert_eq!(
            pick(&["native/crates/other/tests/snapshots/a.md"]),
            some(&["other"])
        );
    }

    #[test]
    fn evidence_runs_the_crates_that_read_it() {
        assert_eq!(
            pick(&["docs/parity/evidence/SHELL-001-after.png"]),
            some(&["app"])
        );
        assert_eq!(pick(&["docs/parity/evidence/index.md"]), some(&["app"]));
        let mut none_read = graph();
        for c in &mut none_read {
            c.reads_evidence = false;
        }
        assert_eq!(
            choose(&["docs/parity/evidence/x.png"], &none_read).0,
            Selection::All
        );
    }

    #[test]
    fn no_changed_file_runs_everything() {
        assert_eq!(pick(&[]), Selection::All);
    }

    #[test]
    fn the_choice_says_why() {
        let (_, why) = choose(&["native/Cargo.toml"], &graph());
        assert!(
            why.iter().any(|w| w.contains("native/Cargo.toml")),
            "{why:?}"
        );
        let (_, why) = choose(&["native/crates/mid/src/a.rs"], &graph());
        assert!(
            why.iter()
                .any(|w| w.contains("mid") && w.contains("native/crates/mid/src/a.rs")),
            "{why:?}"
        );
    }

    #[test]
    fn runner_skips_only_a_named_unaffected_package() {
        assert!(should_run("app,mid", Some("mid")));
        assert!(!should_run("app,mid", Some("other")));
        assert!(!should_run("app,mid", Some("mi")));
        assert!(should_run("app,mid", None), "an unknown package runs");
        assert!(should_run("*", Some("other")), "a push runs everything");
    }

    #[test]
    fn metadata_gives_folders_and_workspace_dependencies() {
        let json = r#"{"workspace_root":"/w/native","packages":[
            {"name":"base","manifest_path":"/w/native/crates/base/Cargo.toml","dependencies":[{"name":"serde"}]},
            {"name":"mid","manifest_path":"/w/native/crates/mid/Cargo.toml",
             "dependencies":[{"name":"base","path":"/w/native/crates/base","kind":"dev"},{"name":"serde"}]}]}"#;
        let got = crates_from_metadata(json, "native/", |_| false).expect("parses");
        assert_eq!(got[1].dir, "native/crates/mid");
        assert_eq!(got[1].deps, ["base"]);
        assert_eq!(got[0].deps, Vec::<String>::new());
    }
}
