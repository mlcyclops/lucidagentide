// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Links for the tests of what a store refuses to follow.

use std::path::Path;

/// A link to the folder `target`: on Windows a junction, which needs no right to make.
pub(crate) fn folder(target: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).expect("link");
    #[cfg(windows)]
    {
        // `mklink` reads `/` as the start of a switch.
        let native = |p: &Path| p.components().collect::<std::path::PathBuf>();
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .args([native(link), native(target)])
            .output()
            .expect("cmd");
        assert!(made.status.success(), "{made:?}");
    }
}
