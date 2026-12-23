// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Filesystem path containment (port of `desktop/path_guard.ts`).

use std::path::{Component, Path, PathBuf};

/// Lexical `path.resolve`: join onto `base` when relative, collapse `.` and `..` without touching disk.
pub(crate) fn resolve(base: &Path, p: &Path) -> PathBuf {
    let joined = if p.is_absolute() {
        p.to_path_buf()
    } else {
        base.join(p)
    };
    let mut out = PathBuf::new();
    for c in joined.components() {
        match c {
            Component::ParentDir => {
                if !matches!(
                    out.components().next_back(),
                    Some(Component::RootDir | Component::Prefix(_)) | None
                ) {
                    out.pop();
                }
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// `candidate` canonicalized, only if it is `root` or a descendant of it.
pub fn path_within(root: &str, candidate: &str) -> Option<String> {
    let root = Path::new(root);
    let base = if root.is_absolute() {
        PathBuf::new()
    } else {
        std::env::current_dir().ok()?
    };
    let r = resolve(&base, root);
    let c = resolve(&r, Path::new(candidate));
    let (r, c) = (r.to_string_lossy(), c.to_string_lossy());
    // Kept quirk: string prefix on `r + sep`, so root `/` ("//") rejects every descendant.
    if c == r || c.starts_with(&format!("{r}{}", std::path::MAIN_SEPARATOR)) {
        Some(c.into_owned())
    } else {
        None
    }
}
