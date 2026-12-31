// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Windows release: `LucidAgent-Setup.exe` (NSIS, `native/packaging/windows/installer.nsi`) and
//! `LucidAgent-win-x64.msi` (`WiX`, `installer.wxs`). The tools are downloaded in pinned versions.

use std::ffi::OsString;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use lucid_base::version::APP_VERSION;

use super::fetch::pinned;
use super::{Result, Staged, copy, icons, run, sign, walk};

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
/// Makes the Setup.
const NSIS: Tool = Tool {
    url: "https://downloads.sourceforge.net/project/nsis/NSIS%203/3.11/nsis-3.11.zip",
    sha256: "c7d27f780ddb6cffb4730138cd1591e841f4b7edb155856901cdf5f214394fa1",
};
/// Makes the MSI.
const WIX: Tool = Tool {
    url: "https://github.com/wixtoolset/wix3/releases/download/wix3141rtm/wix314-binaries.zip",
    sha256: "6ac824e1642d6f7277d0ed7ea09411a508f6116ba6fae0aa5f2c7daa2ff43d31",
};

/// Who Windows shows as the maker; the signing certificate's name, which the signature check compares.
const PUBLISHER: &str = "TECHLEAD 187 LLC";

/// Downloaded tools are kept beside the work folder, which each build empties.
fn tools_dir(work: &Path) -> PathBuf {
    work.with_file_name("package-tools")
}

/// The zip of `tool` unpacked into `dir/name`.
fn unpacked(tool: &Tool, dir: &Path, name: &str) -> Result<PathBuf> {
    let zip = pinned(tool.url, tool.sha256, dir, &format!("{name}.zip"))?;
    let to = dir.join(name);
    let _ = std::fs::remove_dir_all(&to);
    std::fs::create_dir_all(&to).map_err(|e| format!("{}: {e}", to.display()))?;
    let system = std::env::var_os("SystemRoot").ok_or("SystemRoot is not set")?;
    // Windows' own tar reads zip files; Git's does not.
    run(Command::new(Path::new(&system).join("System32/tar.exe"))
        .arg("-xf")
        .arg(&zip)
        .arg("-C")
        .arg(&to))?;
    Ok(to)
}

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

/// The installers of the staged app.
pub(super) fn installers(staged: &Staged<'_>) -> Result<Vec<PathBuf>> {
    let script = "windows/cleanup.ps1";
    copy(
        &staged.repo.join("native/packaging").join(script),
        &staged.resources.join(script),
    )?;
    let icon = staged.scratch.join("app.ico");
    let tools = tools_dir(staged.work);
    staged.mark("nsis")?;
    let setup = setup(staged, &tools, &icon)?;
    staged.mark("msi")?;
    let msi = msi(staged, &tools, &icon)?;
    let files = vec![setup, msi];
    sign::files(staged.repo, &files)?;
    Ok(files)
}

fn setup(staged: &Staged<'_>, tools: &Path, icon: &Path) -> Result<PathBuf> {
    let nsis = unpacked(&NSIS, tools, "nsis")?.join("nsis-3.11/makensis.exe");
    let file = staged.work.join("LucidAgent-Setup.exe");
    let mut files = Vec::new();
    walk(staged.folder, "", &|_| false, &mut files)?;
    let size: u64 = files
        .iter()
        .map(|f| super::len(&staged.folder.join(f)))
        .sum();
    let defines = defines(&[
        ("VERSION", numeric(APP_VERSION)?),
        ("OUTFILE", &file.display().to_string()),
        ("APP_SOURCE", &staged.folder.display().to_string()),
        ("ICON", &icon.display().to_string()),
        ("SIZE_KB", &(size / 1024).to_string()),
    ]);
    let sign = sign::one_file_command(staged.repo)?
        .map_or_else(String::new, |cmd| format!("!define SIGN '{cmd}'\n"));
    let generated = staged.scratch.join("defines.nsh");
    std::fs::write(
        &generated,
        format!("{defines}{sign}{}", removal(&top_entries(&files))),
    )
    .map_err(|e| format!("defines.nsh: {e}"))?;
    let mut define = OsString::from("/DDEFINES=");
    define.push(&generated);
    run(Command::new(nsis)
        .args(["/V3", "/WX"])
        .arg(define)
        .arg(staged.repo.join("native/packaging/windows/installer.nsi")))?;
    Ok(file)
}

fn defines(values: &[(&str, &str)]) -> String {
    let mut out = String::new();
    for (name, value) in values {
        // In a NSIS string `$` starts a variable.
        let value = value.replace('$', "$$");
        let _ = writeln!(out, "!define {name} \"{value}\"");
    }
    out
}

/// The files and folders at the top of the app's folder, of the `/` paths of all its files.
fn top_entries(files: &[String]) -> Vec<(String, Entry)> {
    let mut out: Vec<(String, Entry)> = Vec::new();
    for file in files {
        let (name, entry) = match file.split_once('/') {
            Some((dir, _)) => (dir, Entry::Folder),
            None => (file.as_str(), Entry::File),
        };
        if out.last().is_none_or(|(last, _)| last != name) {
            out.push((name.to_owned(), entry));
        }
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Entry {
    File,
    Folder,
}

/// The uninstaller's removal of what was installed, and nothing else: the folder may be one the user chose.
fn removal(entries: &[(String, Entry)]) -> String {
    let mut out = String::from("!macro RemoveProgramFiles\n");
    for (name, entry) in entries {
        let name = name.replace('$', "$$");
        let _ = match entry {
            Entry::File => writeln!(out, "  Delete \"$INSTDIR\\{name}\""),
            Entry::Folder => writeln!(out, "  RMDir /r \"$INSTDIR\\{name}\""),
        };
    }
    out.push_str("!macroend\n");
    out
}

fn msi(staged: &Staged<'_>, tools: &Path, icon: &Path) -> Result<PathBuf> {
    let wix = unpacked(&WIX, tools, "wix")?;
    let file = staged.work.join("LucidAgent-win-x64.msi");
    let list = staged.scratch.join("files.wxs");
    run(Command::new(wix.join("heat.exe"))
        .arg("dir")
        .arg(staged.folder)
        .args(["-nologo", "-cg", "AppFiles", "-dr", "INSTALLFOLDER"])
        .args([
            "-ag",
            "-srd",
            "-sfrag",
            "-sreg",
            "-scom",
            "-var",
            "var.Source",
        ])
        .arg("-out")
        .arg(&list))?;
    let objects = staged.scratch.join("wix");
    let variable = |name: &str, value: &Path| {
        let mut out = OsString::from(format!("-d{name}="));
        out.push(value);
        out
    };
    let mut out_dir = objects.clone().into_os_string();
    out_dir.push("\\");
    run(Command::new(wix.join("candle.exe"))
        .args(["-nologo", "-arch", "x64", "-ext", "WixUtilExtension"])
        .arg(format!("-dVersion={}", numeric(APP_VERSION)?))
        .arg(variable("Source", staged.folder))
        .arg(variable("Icon", icon))
        .arg("-out")
        .arg(out_dir)
        .arg(staged.repo.join("native/packaging/windows/installer.wxs"))
        .arg(&list))?;
    // ICE61: an upgrade over the same version is wanted. ICE43, ICE57, ICE69: the shortcuts are for every user.
    run(Command::new(wix.join("light.exe"))
        .args(["-nologo", "-ext", "WixUtilExtension", "-sice:ICE61"])
        .args(["-sice:ICE43", "-sice:ICE57", "-sice:ICE69"])
        .arg("-out")
        .arg(&file)
        .arg(objects.join("installer.wixobj"))
        .arg(objects.join("files.wixobj")))?;
    Ok(file)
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
    fn the_uninstaller_removes_what_was_installed_and_only_that() {
        let files = ["README.txt", "resources/a", "resources/b/c", "x$y.dll"].map(str::to_owned);
        let text = removal(&top_entries(&files));
        assert_eq!(
            text,
            "!macro RemoveProgramFiles\n  Delete \"$INSTDIR\\README.txt\"\n  RMDir /r \"$INSTDIR\\resources\"\n  Delete \"$INSTDIR\\x$$y.dll\"\n!macroend\n"
        );
    }
}
