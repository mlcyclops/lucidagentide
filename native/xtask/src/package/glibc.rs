// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! No program or library of a Linux release may ask for a newer glibc than the oldest system it has to run on: an
//! update onto one that asks for more leaves the user without an app.

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::Result;

/// Ubuntu 22.04's and, with 2.36, Debian 12's.
const NEWEST: Version = (2, 35);

type Version = (u32, u32);

/// Fails with every program or library under `folder` that needs more than [`NEWEST`].
pub(super) fn check(folder: &Path) -> Result<()> {
    let mut too_new = Vec::new();
    for file in elf_files(folder)? {
        let out = Command::new("readelf")
            .args(["--wide", "--version-info"])
            .arg(&file)
            .output()
            .map_err(|e| format!("readelf (binutils): {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "readelf {}: {}",
                file.display(),
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        if let Some(needs) = newest_needed(&String::from_utf8_lossy(&out.stdout))
            && needs > NEWEST
        {
            too_new.push(format!(
                "{} needs glibc {}.{}",
                file.display(),
                needs.0,
                needs.1
            ));
        }
    }
    if too_new.is_empty() {
        return Ok(());
    }
    Err(format!(
        "built for a newer system than glibc {}.{}:\n{}",
        NEWEST.0,
        NEWEST.1,
        too_new.join("\n")
    ))
}

/// The newest `GLIBC_x.y` among the version needs `readelf --version-info` lists. A library's own definitions, which
/// only glibc has, are not needs.
fn newest_needed(listed: &str) -> Option<Version> {
    let mut in_needs = false;
    let mut newest = None;
    for line in listed.lines() {
        if line.starts_with("Version ") {
            in_needs = line.starts_with("Version needs");
        }
        let Some((_, name)) = line.split_once("Name: GLIBC_").filter(|_| in_needs) else {
            continue;
        };
        let mut parts = name.split_whitespace().next().unwrap_or("").split('.');
        let number = |p: Option<&str>| p.and_then(|p| p.parse().ok());
        if let (Some(major), Some(minor)) = (number(parts.next()), number(parts.next())) {
            newest = newest.max(Some((major, minor)));
        }
    }
    newest
}

/// The ELF files under `folder`; links are not followed.
fn elf_files(folder: &Path) -> Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    let mut folders = vec![folder.to_owned()];
    while let Some(dir) = folders.pop() {
        let failed = |e: std::io::Error| format!("{}: {e}", dir.display());
        for entry in std::fs::read_dir(&dir).map_err(failed)? {
            let entry = entry.map_err(failed)?;
            let kind = entry.file_type().map_err(failed)?;
            if kind.is_dir() {
                folders.push(entry.path());
            } else if kind.is_file() {
                let mut start = [0; 4];
                let elf = std::fs::File::open(entry.path())
                    .and_then(|mut f| f.read_exact(&mut start))
                    .is_ok()
                    && start == *b"\x7fELF";
                if elf {
                    found.push(entry.path());
                }
            }
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_newest_needed_glibc_counts_and_definitions_do_not() {
        let listed = "\
Version symbols section '.gnu.version' contains 4 entries:
  000:   0 (*local*)       2 (GLIBC_2.2.5)

Version definition section '.gnu.version_d' contains 1 entry:
  0x001c: Rev: 1  Flags: none  Index: 2  Cnt: 1  Name: GLIBC_2.99

Version needs section '.gnu.version_r' contains 2 entries:
  0x0000: Version: 1  File: libm.so.6  Cnt: 1
  0x0010:   Name: GLIBC_2.38  Flags: none  Version: 4
  0x0020: Version: 1  File: libc.so.6  Cnt: 3
  0x0030:   Name: GLIBC_2.4  Flags: none  Version: 3
  0x0040:   Name: GLIBC_2.2.5  Flags: none  Version: 2
  0x0050:   Name: GLIBC_PRIVATE  Flags: none  Version: 5
";
        assert_eq!(newest_needed(listed), Some((2, 38)));
        assert_eq!(
            newest_needed("No version information found in this file."),
            None
        );
    }
}
