// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Windows release: `LucidAgent-Setup.exe` (NSIS, `native/packaging/windows/installer.nsi`) and
//! `LucidAgent-<version>-x64.msi` (`WiX`, `installer.wxs`), made by `pack.ps1`.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use lucid_base::version::APP_VERSION;

use super::fetch::pinned;
use super::{Result, Staged, copy, icons, run, walk};

/// A tool: where it is downloaded from and its SHA-256.
struct Tool {
    url: &'static str,
    sha256: &'static str,
}

/// Sets the icon and version details of a built program.
const RCEDIT: Tool = Tool {
    url: "https://github.com/electron/rcedit/releases/download/v2.0.0/rcedit-x64.exe",
    sha256: "3e7801db1a5edbec91b49a24a094aad776cb4515488ea5a4ca2289c400eade2a",
};
/// Who Windows shows as the maker; the signing certificate's name, which the signature check compares.
const PUBLISHER: &str = "TECHLEAD 187 LLC";

/// `x.y.z` of a version, without any `-pre` part: what Windows version fields take.
fn numeric(version: &str) -> Result<&str> {
    let end = version
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(version.len());
    let core = &version[..end];
    if core.split('.').count() == 3 && core.split('.').all(|n| n.parse::<u16>().is_ok()) {
        Ok(core)
    } else {
        Err(format!("{version} is not a version like 1.2.3"))
    }
}

/// Gives the built program the icon and the version details Windows shows, before it is signed.
pub(super) fn brand(repo: &Path, scratch: &Path, program: &Path) -> Result<()> {
    let rcedit = pinned(RCEDIT.url, RCEDIT.sha256, scratch, "rcedit.exe")?;
    let icon = scratch.join("app.ico");
    std::fs::write(&icon, icons::ico(repo)?).map_err(|e| format!("app.ico: {e}"))?;
    let version = numeric(APP_VERSION)?;
    let mut cmd = Command::new(rcedit);
    cmd.arg(program)
        .arg("--set-icon")
        .arg(&icon)
        .args(["--set-file-version", version])
        .args(["--set-product-version", version]);
    for (name, value) in [
        ("CompanyName", PUBLISHER),
        ("ProductName", "LucidAgentIDE"),
        ("FileDescription", "Lucid Agent"),
        ("OriginalFilename", "LucidAgentIDE.exe"),
        ("LegalCopyright", "Copyright (c) 2026 TechLead 187 LLC"),
    ] {
        cmd.args(["--set-version-string", name, value]);
    }
    run(&mut cmd)
}

/// The installers of the staged app, unsigned: the signing job signs the programs and calls pack.ps1 again. Beside
/// them the icon it needs for that.
pub(super) fn installers(staged: &Staged<'_>) -> Result<Vec<PathBuf>> {
    let script = "windows/cleanup.ps1";
    copy(
        &staged.repo.join("native/packaging").join(script),
        &staged.resources.join(script),
    )?;
    let mut files = Vec::new();
    walk(staged.folder, "", &|_| false, &mut files)?;
    let programs = staged.resources.join("windows/programs.txt");
    std::fs::write(&programs, program_names(&files))
        .map_err(|e| format!("{}: {e}", programs.display()))?;
    let icon = staged.work.join("app.ico");
    std::fs::write(&icon, icons::ico(staged.repo)?).map_err(|e| format!("app.ico: {e}"))?;
    staged.mark("installers")?;
    // Downloaded tools are kept beside the work folder, which each build empties.
    run(Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive"])
        .args(["-ExecutionPolicy", "Bypass", "-File"])
        .arg(staged.repo.join("native/packaging/windows/pack.ps1"))
        .arg("-App")
        .arg(staged.folder)
        .arg("-Out")
        .arg(staged.work)
        .arg("-Icon")
        .arg(&icon)
        .arg("-Tools")
        .arg(staged.work.with_file_name("package-tools")))?;
    let msi = format!("LucidAgent-{}-x64.msi", numeric(APP_VERSION)?);
    Ok(["LucidAgent-Setup.exe", &msi]
        .map(|name| staged.work.join(name))
        .into())
}

/// The names of the programs among `files`, `/` paths, one a line: cleanup.ps1 ends what runs from the install folder
/// only when it is one of these.
fn program_names(files: &[String]) -> String {
    let names: BTreeSet<&str> = files
        .iter()
        .filter_map(|f| f.rsplit('/').next())
        .filter(|name| name.to_ascii_lowercase().ends_with(".exe"))
        .collect();
    names.iter().fold(String::new(), |mut out, name| {
        let _ = writeln!(out, "{name}");
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_windows_version_has_no_pre_release_part() {
        assert_eq!(numeric("2.8.4"), Ok("2.8.4"));
        assert_eq!(numeric("2.9.0-beta.1"), Ok("2.9.0"));
        assert!(numeric("2.9").is_err());
        assert!(numeric("v2.9.0").is_err());
    }

    #[test]
    fn the_programs_a_cleanup_may_end_are_the_package_s() {
        let files = [
            "LucidAgentIDE.exe",
            "resources/runtimes/bun.exe",
            "resources/runtimes/python-win32-x64/python.exe",
            "resources/repo/bin/Bun.EXE.txt",
        ]
        .map(str::to_owned);
        assert_eq!(
            program_names(&files),
            "LucidAgentIDE.exe\nbun.exe\npython.exe\n"
        );
    }
}
