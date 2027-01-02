// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid` from any terminal on Windows (`desktop/cli_forwarder.ts`, P-TUI.2): each start of an installed release
//! writes a one-line forwarder to its `bin\lucid.exe` into `%LOCALAPPDATA%\Microsoft\WindowsApps`, which Windows has
//! on every user's PATH, so PATH itself is never edited. The forwarder's second line is a marker: a `lucid.cmd`
//! without it is somebody else's and stays. The uninstaller removes one with the marker
//! (`native/packaging/windows/cleanup.ps1`).

use std::path::Path;

/// The start of the forwarder's second line.
const MARKER: &str = "rem LUCID-CLI-FORWARDER";

/// The forwarder's text for the installed `lucid.exe` at `target`, with the line ends `cmd` wants.
fn script(target: &Path) -> String {
    format!(
        "@echo off\r\n{MARKER}: forwards `lucid` to the installed LUCID Agent IDE. Rewritten on each app launch, removed on uninstall.\r\n\"{}\" %*\r\n",
        target.display()
    )
}

/// Whether the file that holds `existing` (`None`: there is none) is to be written with `wanted`.
fn wants_write(existing: Option<&[u8]>, wanted: &str) -> bool {
    existing.is_none_or(|text| {
        let ours = text
            .split(|&b| b == b'\n')
            .nth(1)
            .is_some_and(|line| line.starts_with(MARKER.as_bytes()));
        ours && text != wanted.as_bytes()
    })
}

/// Writes or refreshes the forwarder for the app whose files are in `resources`. A `WindowsApps` folder that cannot be
/// written costs the command only.
pub(crate) fn install(local_app_data: &Path, resources: &Path) {
    let target = resources.join("repo").join("bin").join("lucid.exe");
    if !target.is_file() {
        return;
    }
    let dir = local_app_data.join("Microsoft").join("WindowsApps");
    let file = dir.join("lucid.cmd");
    let wanted = script(&target);
    let existing = match std::fs::read(&file) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => return,
    };
    if wants_write(existing.as_deref(), &wanted) {
        let _ = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&file, wanted));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_missing_or_outdated_forwarder_of_ours_is_written() {
        let wanted = script(Path::new(r"C:\a\resources\repo\bin\lucid.exe"));
        assert!(wanted.ends_with("\"C:\\a\\resources\\repo\\bin\\lucid.exe\" %*\r\n"));
        assert!(wants_write(None, &wanted));
        assert!(!wants_write(Some(wanted.as_bytes()), &wanted), "current");
        let older = script(Path::new(r"D:\old\lucid.exe"));
        assert!(wants_write(Some(older.as_bytes()), &wanted), "outdated");
        for foreign in ["@echo off\r\nrem mine\r\n", "rem LUCID-CLI-FORWARDER", ""] {
            assert!(
                !wants_write(Some(foreign.as_bytes()), &wanted),
                "{foreign:?}"
            );
        }
    }
}
