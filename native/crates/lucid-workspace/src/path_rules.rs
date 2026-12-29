// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Which platform's `node:path` rules a port follows.

use crate::git_broker::w;
use crate::js::posix_normalize;

/// Which platform's path rules apply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "node has these two path flavours")]
pub enum PathRules {
    /// `path.posix`.
    Posix,
    /// `path.win32`: drive letters and either separator; comparisons fold case (NTFS).
    Windows,
}

impl PathRules {
    /// The rules of the host this engine runs on.
    pub const HOST: PathRules = if cfg!(windows) {
        PathRules::Windows
    } else {
        PathRules::Posix
    };
}

fn process_cwd() -> String {
    // node throws when the current folder is gone; "/" keys such a path consistently instead.
    std::env::current_dir().map_or_else(|_| "/".into(), |p| p.to_string_lossy().into_owned())
}

/// `isAbsolute(p)` under `rules`.
pub(crate) fn is_absolute(p: &str, rules: PathRules) -> bool {
    match rules {
        PathRules::Windows => w::is_absolute(p),
        PathRules::Posix => p.starts_with('/'),
    }
}

/// `isAbsolute(p) ? resolve(p) : resolve(cwd, p)` under `rules`.
pub(crate) fn resolve(cwd: &str, p: &str, rules: PathRules) -> String {
    match rules {
        PathRules::Windows if w::is_absolute(p) => w::resolve(&[p]),
        PathRules::Windows => w::resolve(&[cwd, p]),
        PathRules::Posix => {
            let joined = if p.starts_with('/') {
                p.to_owned()
            } else if cwd.starts_with('/') {
                format!("{cwd}/{p}")
            } else {
                format!("{}/{cwd}/{p}", process_cwd())
            };
            let mut out = posix_normalize(&joined);
            if out.len() > 1 && out.ends_with('/') {
                out.pop();
            }
            out
        }
    }
}
