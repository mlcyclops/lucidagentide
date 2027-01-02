// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What to run for an omp: Bun with omp's script, and the flags that keep Bun and what omp starts of
//! itself to LUCID's settings.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::SystemTime;

use serde_json::Value;

use super::environment::Environment;
use super::folder::{StartFolder, real};
use super::{LaunchError, on_disk, quiet};
use crate::fsio;
use crate::omp_bin::OMP_PROBE_TIMEOUT;
use crate::proc::Tool;

/// The versions of omp LUCID starts. One joins the list when the real one passes the tests of this
/// module.
pub const TESTED_OMP: [&str; 3] = ["19.6.0", "19.8.7", "19.8.12"];
/// The versions of Bun LUCID runs omp with, by the same rule: the one it ships
/// (`native/packaging/scripts/fetch-runtimes.ts`).
pub const TESTED_BUN: [&str; 1] = ["1.4.4"];

/// omp's script, seen from the folder its Windows shim is in: a project's `node_modules/.bin`, and
/// the global `~/.bun/bin`.
const SCRIPTS: [&str; 2] = [
    "../@oh-my-pi/pi-coding-agent/dist/cli.js",
    "../install/global/node_modules/@oh-my-pi/pi-coding-agent/dist/cli.js",
];

/// What `start_preload.ts` uses, seen from `harness/omp`.
#[cfg(not(windows))]
const BESIDE_PRELOAD: [&str; 6] = [
    "dotenv_read.ts",
    "env_names.json",
    "stderr_notice.ts",
    "omp_bun",
    "empty_bunfig.toml",
    "empty_tsconfig.json",
];
/// What `start_preload.ts` uses, seen from `harness/omp`.
#[cfg(windows)]
const BESIDE_PRELOAD: [&str; 7] = [
    "dotenv_read.ts",
    "env_names.json",
    "stderr_notice.ts",
    "../../desktop/omp_bin.ts",
    "../../desktop/start_folder.ts",
    "../../desktop/exe_path.ts",
    "../../desktop/repo_root.ts",
];

/// Bun's flags against the settings of the folder it runs in.
pub(super) fn bun_flags(folder: &StartFolder) -> [String; 3] {
    [
        format!("--config={}", folder.bunfig().display()),
        "--no-env-file".into(),
        format!("--tsconfig-override={}", folder.tsconfig().display()),
    ]
}

/// What there is to run: Bun, `start_preload.ts` and omp's script. `parts` is `harness/omp`. Bun is
/// run by name of its file, never through a `#!` line or a shim, so that it gets the flags. omp
/// itself is not run to find out: its package says which version it is.
pub(super) struct Program<'a> {
    bun: &'a str,
    preload: PathBuf,
    script: PathBuf,
}

impl<'a> Program<'a> {
    pub(super) fn find(
        omp: &str,
        bun: &'a str,
        parts: &Path,
        env: &Environment,
    ) -> Result<Self, LaunchError> {
        let refused = |why: String| LaunchError::Program(format!("{omp}: {why}"));
        if !Path::new(omp).is_absolute() {
            return Err(refused("not an absolute path".into()));
        }
        if !Path::new(bun).is_absolute() {
            return Err(refused(
                "Bun runs it, and where Bun is was not said by an absolute path".into(),
            ));
        }
        let script = script(Path::new(omp)).map_err(refused)?;
        tested(&script).map_err(refused)?;
        tested_bun(Path::new(bun), env)?;
        let preload = on_disk(parts.join("start_preload.ts"))?;
        for file in BESIDE_PRELOAD {
            let path = on_disk(parts.join(file))?;
            #[cfg(unix)]
            if file == "omp_bun"
                && !lucid_base::exe_path::is_executable(&path.to_string_lossy(), "")
            {
                return Err(LaunchError::Program(format!(
                    "{} may not be executed",
                    path.display()
                )));
            }
            #[cfg(not(unix))]
            drop(path);
        }
        Ok(Self {
            bun,
            preload,
            script,
        })
    }

    /// The program and the arguments up to omp's script.
    pub(super) fn command(&self, folder: &StartFolder) -> (String, Vec<String>) {
        let mut args = bun_flags(folder).to_vec();
        args.extend([
            "--preload".into(),
            self.preload.to_string_lossy().into_owned(),
            self.script.to_string_lossy().into_owned(),
        ]);
        (self.bun.to_owned(), args)
    }
}

/// Whether `bun` is a Bun LUCID was tested with. Asked once per file, in a few milliseconds.
fn tested_bun(bun: &Path, env: &Environment) -> Result<(), LaunchError> {
    type Known = HashMap<(PathBuf, u64, Option<SystemTime>), String>;
    static KNOWN: LazyLock<Mutex<Known>> = LazyLock::new(Mutex::default);
    let refused = |why: String| LaunchError::Program(format!("{}: {why}", bun.display()));
    let file = fs::metadata(bun).map_err(|e| refused(e.to_string()))?;
    let id = (bun.to_owned(), file.len(), file.modified().ok());
    // Whole between two statements, so a panic elsewhere does not matter.
    let known = || KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    let there = known().get(&id).cloned();
    let version = if let Some(version) = there {
        version
    } else {
        let mut command = Command::new(bun);
        command.arg("--version");
        quiet(&mut command, bun.parent().unwrap_or(bun), env.basics());
        let said = Tool::start(&mut command, OMP_PROBE_TIMEOUT)
            .and_then(Tool::finish)
            .filter(|done| done.success)
            .ok_or_else(|| refused("it does not say which version of Bun it is".into()))?;
        let version = String::from_utf8_lossy(&said.stdout).trim().to_owned();
        known().insert(id, version.clone());
        version
    };
    if TESTED_BUN.contains(&version.as_str()) {
        Ok(())
    } else {
        Err(refused(format!(
            "Bun {version:?}, and LUCID was tested with {}",
            TESTED_BUN.join(" and ")
        )))
    }
}

/// The script behind a link to it, or behind a Windows shim.
fn script(omp: &Path) -> Result<PathBuf, String> {
    if omp.with_extension("bunx").is_file() {
        let beside = omp.parent().unwrap_or(omp);
        return SCRIPTS
            .iter()
            .find_map(|s| real(&beside.join(s)).ok().filter(|p| p.is_file()))
            .ok_or_else(|| "a Bun shim without omp's script".into());
    }
    real(omp)
        .map_err(|e| e.to_string())
        .and_then(|p| p.is_file().then_some(p).ok_or("not a file".into()))
}

/// Whether `script` is the `dist/cli.js` of an omp LUCID was tested with.
fn tested(script: &Path) -> Result<(), String> {
    let package = script.parent().and_then(Path::parent);
    let package = package
        .and_then(|dir| fsio::read_text(&dir.join("package.json"), 1024 * 1024).ok())
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .filter(|package| package["name"] == "@oh-my-pi/pi-coding-agent")
        .ok_or("not the script of omp's package, the only omp LUCID starts")?;
    let version = package["version"].as_str().unwrap_or("without a version");
    if TESTED_OMP.contains(&version) {
        Ok(())
    } else {
        Err(format!(
            "omp {version}, and LUCID was tested with {}",
            TESTED_OMP.join(", ")
        ))
    }
}
