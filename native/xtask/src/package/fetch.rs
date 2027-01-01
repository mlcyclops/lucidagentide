// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The tools installers are made with, each downloaded once and only in the version whose hash is pinned here.

use std::path::{Path, PathBuf};
use std::process::Command;

use sha2::{Digest as _, Sha256};

use super::Result;

/// The file at `url`, saved as `dir/name`, when its SHA-256 is `sha256`. One that is there and has the hash is kept.
pub(super) fn pinned(url: &str, sha256: &str, dir: &Path, name: &str) -> Result<PathBuf> {
    let to = dir.join(name);
    if hash_of(&to).is_ok_and(|h| h == sha256) {
        return Ok(to);
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let part = dir.join(format!("{name}.part"));
    super::run(
        Command::new("curl")
            .args(["--fail", "--silent", "--show-error", "--location"])
            .args(["--retry", "3", "--output"])
            .arg(&part)
            .arg(url),
    )?;
    let have = hash_of(&part)?;
    if have != sha256 {
        let _ = std::fs::remove_file(&part);
        return Err(format!("{url} has the SHA-256 {have}, not {sha256}"));
    }
    std::fs::rename(&part, &to).map_err(|e| format!("{}: {e}", to.display()))?;
    Ok(to)
}

fn hash_of(file: &Path) -> Result<String> {
    let mut hash = Sha256::new();
    std::fs::File::open(file)
        .and_then(|mut f| std::io::copy(&mut f, &mut hash))
        .map_err(|e| format!("{}: {e}", file.display()))?;
    Ok(format!("{:x}", hash.finalize()))
}
