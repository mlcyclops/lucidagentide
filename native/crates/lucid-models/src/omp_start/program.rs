// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What to run for an omp: Bun with omp's script, and the flags that keep Bun and what omp starts of
//! itself to LUCID's settings.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::folder::{StartFolder, real};
use super::{LaunchError, on_disk};
use crate::fsio;

/// The versions of omp LUCID starts. One joins the list when the real one passes the tests of this
/// module.
pub const TESTED_OMP: [&str; 2] = ["19.6.0", "19.8.12"];

/// omp's script, seen from the folder its Windows shim is in: a project's `node_modules/.bin`, and
/// the global `~/.bun/bin`.
const SCRIPTS: [&str; 2] = [
    "../@oh-my-pi/pi-coding-agent/dist/cli.js",
    "../install/global/node_modules/@oh-my-pi/pi-coding-agent/dist/cli.js",
];

/// What `start_preload.ts` uses, seen from `harness/omp`.
#[cfg(not(windows))]
const BESIDE_PRELOAD: [&str; 4] = [
    "dotenv_read.ts",
    "omp_bun",
    "empty_bunfig.toml",
    "empty_tsconfig.json",
];
/// What `start_preload.ts` uses, seen from `harness/omp`.
#[cfg(windows)]
const BESIDE_PRELOAD: [&str; 5] = [
    "dotenv_read.ts",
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

/// The program and the arguments up to omp's script. Bun is run by name of its file, never through
/// a `#!` line or a shim, so that it gets the flags. `parts` is `harness/omp`.
pub(super) fn command(
    omp: &str,
    bun: &str,
    parts: &Path,
    folder: &StartFolder,
) -> Result<(String, Vec<String>), LaunchError> {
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
    let preload = on_disk(parts.join("start_preload.ts"))?;
    for file in BESIDE_PRELOAD {
        let path = on_disk(parts.join(file))?;
        #[cfg(unix)]
        if file == "omp_bun" && !lucid_base::exe_path::is_executable(&path.to_string_lossy(), "") {
            return Err(LaunchError::Program(format!(
                "{} may not be executed",
                path.display()
            )));
        }
        #[cfg(not(unix))]
        drop(path);
    }
    let mut args = bun_flags(folder).to_vec();
    args.extend([
        "--preload".into(),
        preload.to_string_lossy().into_owned(),
        script.to_string_lossy().into_owned(),
    ]);
    Ok((bun.to_owned(), args))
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
            TESTED_OMP.join(" and ")
        ))
    }
}
