// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Windows signing through Azure Artifact Signing (ADR-0447, ADR-0870), as the old app's build does it: only when
//! `LUCID_WIN_AZURE_SIGN` is 1, which CI sets when the secrets are there. The credential is read by the signing
//! module from the environment; nothing here reads or prints it. Without the switch the build is unsigned and says so.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::{Result, walk};

/// What Windows loads: each of these needs a signature of its own (Smart App Control).
const IMAGES: [&str; 4] = [".exe", ".dll", ".node", ".pyd"];

/// Microsoft's files, whose bytes `mxc_runtime.ts` pins (issue #735).
const KEPT: &str = "resources/mxc/";

/// The script that signs, from the repository's root.
const SCRIPT: &str = "native/packaging/windows/sign.ps1";

/// What the environment asks of this build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Signing {
    Signed,
    Unsigned,
}

/// A release run (`LUCID_RELEASE_RUN=1`) with no signer fails here: its files would reach users (ADR-0450).
fn asked(sign: Option<&str>, release_run: Option<&str>) -> Result<Signing> {
    match (sign == Some("1"), release_run == Some("1")) {
        (true, _) => Ok(Signing::Signed),
        (false, false) => Ok(Signing::Unsigned),
        (false, true) => Err(
            "this is a release run (LUCID_RELEASE_RUN=1) but signing is off (LUCID_WIN_AZURE_SIGN is not 1)"
                .to_owned(),
        ),
    }
}

fn from_env() -> Result<Signing> {
    let var = |name| std::env::var(name).ok();
    asked(
        var("LUCID_WIN_AZURE_SIGN").as_deref(),
        var("LUCID_RELEASE_RUN").as_deref(),
    )
}

/// Which of `files`, `/` paths from the app's folder, are signed.
fn images(files: &[String]) -> impl Iterator<Item = &String> {
    files.iter().filter(|f| {
        let lower = f.to_ascii_lowercase();
        !lower.starts_with(KEPT) && IMAGES.iter().any(|e| lower.ends_with(e))
    })
}

/// Signs every program and library under `folder` that has no valid signature of its own.
pub(super) fn tree(repo: &Path, folder: &Path) -> Result<()> {
    let mut all = Vec::new();
    walk(folder, "", &|_| false, &mut all)?;
    let found: Vec<PathBuf> = images(&all).map(|f| folder.join(f)).collect();
    files(repo, &found)
}

/// Signs `files`, those that have no valid signature. Without the switch it says that they stay unsigned.
#[expect(clippy::print_stdout, reason = "a CLI reports on the terminal")]
pub(super) fn files(repo: &Path, files: &[PathBuf]) -> Result<()> {
    if from_env()? == Signing::Unsigned {
        println!(
            "UNSIGNED BUILD: {} files are not signed (LUCID_WIN_AZURE_SIGN is not 1)",
            files.len()
        );
        return Ok(());
    }
    let list = std::env::temp_dir().join(format!("lucid-sign-{}.txt", std::process::id()));
    let text = files.iter().fold(String::new(), |mut text, f| {
        let _ = writeln!(text, "{}", f.display());
        text
    });
    std::fs::write(&list, text).map_err(|e| format!("{}: {e}", list.display()))?;
    let done = super::run(script(repo).arg("-List").arg(&list));
    let _ = std::fs::remove_file(&list);
    done
}

fn script(repo: &Path) -> Command {
    let mut cmd = Command::new("powershell.exe");
    cmd.args(["-NoProfile", "-NonInteractive"])
        .args(["-ExecutionPolicy", "Bypass", "-File"])
        .arg(repo.join(SCRIPT));
    cmd
}

/// The command line that signs one file, `%1`, for a tool that calls it itself (NSIS `!uninstfinalize`). `None` in
/// an unsigned build.
pub(super) fn one_file_command(repo: &Path) -> Result<Option<String>> {
    Ok((from_env()? == Signing::Signed).then(|| {
        format!(
            "powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File \"{}\" -File \"%1\"",
            repo.join(SCRIPT).display()
        )
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_release_run_without_a_signer_is_refused() {
        assert_eq!(asked(Some("1"), Some("1")), Ok(Signing::Signed));
        assert_eq!(asked(None, None), Ok(Signing::Unsigned));
        assert_eq!(asked(Some("0"), Some("")), Ok(Signing::Unsigned));
        assert!(asked(None, Some("1")).is_err());
    }

    #[test]
    fn what_windows_loads_is_signed_but_not_microsofts_pinned_files() {
        let files = [
            "LucidAgentIDE.exe",
            "resources/repo/node_modules/x/pi_natives.node",
            "resources/runtimes/python-win32-x64/DLLs/_ssl.PYD",
            "resources/software-gl/opengl32.dll",
            "resources/mxc/win32-x64/wxc-exec.exe",
            "resources/repo/desktop/dev.ts",
        ]
        .map(str::to_owned);
        assert_eq!(
            images(&files).collect::<Vec<_>>(),
            [&files[0], &files[1], &files[2], &files[3]]
        );
    }
}
