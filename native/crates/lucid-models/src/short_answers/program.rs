// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What to run for an omp: the program itself, or Bun with omp's script.

use std::fs::{self, File};
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};

use super::LaunchError;
use super::start_folder::StartFolder;

/// omp's script, seen from the folder its Windows shim is in: a project's `node_modules/.bin`, and
/// the global `~/.bun/bin`.
const SCRIPTS: [&str; 2] = [
    "../@oh-my-pi/pi-coding-agent/dist/cli.js",
    "../install/global/node_modules/@oh-my-pi/pi-coding-agent/dist/cli.js",
];

/// The program and the arguments before omp's own. Bun is run by name of its file, never through a
/// `#!` line or a shim, so that it gets
/// `--config` with empty settings and `--no-env-file`.
pub(super) fn command(
    omp: &str,
    bun: Option<&str>,
    folder: &StartFolder,
) -> Result<(String, Vec<String>), LaunchError> {
    let refused = |why: &str| LaunchError::Program(format!("{omp}: {why}"));
    if !Path::new(omp).is_absolute() {
        return Err(refused("not an absolute path"));
    }
    let script = match kind(Path::new(omp)) {
        Ok(Kind::Program) => return Ok((omp.to_owned(), Vec::new())),
        Ok(Kind::Script(path)) => path,
        Ok(Kind::Unknown(why)) => return Err(refused(why)),
        Err(e) => return Err(refused(&e.to_string())),
    };
    let bun = bun
        .filter(|bun| Path::new(bun).is_absolute())
        .ok_or_else(|| refused("Bun runs it, and where Bun is was not said by an absolute path"))?;
    let script = script.to_string_lossy().into_owned();
    let settings = format!("--config={}", folder.bun_settings().display());
    Ok((
        bun.to_owned(),
        vec![settings, "--no-env-file".to_owned(), script],
    ))
}

enum Kind {
    Program,
    Script(PathBuf),
    Unknown(&'static str),
}

fn kind(omp: &Path) -> io::Result<Kind> {
    if omp.with_extension("bunx").is_file() {
        let beside = omp.parent().unwrap_or(omp);
        let script = SCRIPTS.iter().find_map(|s| {
            fs::canonicalize(beside.join(s))
                .ok()
                .filter(|p| p.is_file())
        });
        return Ok(script.map_or(
            Kind::Unknown("a Bun shim without omp's script"),
            Kind::Script,
        ));
    }
    let mut head = Vec::new();
    match File::open(omp) {
        Ok(file) => file.take(256).read_to_end(&mut head)?,
        // The start then fails in the words of the system.
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Kind::Program),
        Err(e) => return Err(e),
    };
    let Some(line) = head.strip_prefix(b"#!") else {
        return Ok(Kind::Program);
    };
    let line = String::from_utf8_lossy(line);
    let runs_bun = line
        .lines()
        .next()
        .unwrap_or_default()
        .split([' ', '\t', '/', '\r'])
        .any(|word| word == "bun");
    Ok(if runs_bun {
        Kind::Script(fs::canonicalize(omp)?)
    } else {
        Kind::Unknown("a script that something other than Bun runs")
    })
}
