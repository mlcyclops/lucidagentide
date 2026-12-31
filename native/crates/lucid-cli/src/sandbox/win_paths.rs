// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Paths of Windows as text, by Node's `path.win32`, so the rules of the Windows sandbox are compared with the
//! TypeScript's on every system.

use crate::start_folder::{resolve_for, split_win32};

const SEPS: [char; 2] = ['\\', '/'];

/// `path.win32.join`, for parts of which the first is absolute.
pub(super) fn join(parts: &[&str]) -> String {
    resolve_for("win32", "", &[&parts.join("\\")])
}

/// `path.win32.dirname`.
pub(super) fn dirname(path: &str) -> &str {
    let (device, rooted, rest) = split_win32(path);
    let root = device.len() + usize::from(rooted && !rest.is_empty());
    let end = path.trim_end_matches(SEPS).rfind(SEPS).unwrap_or(0);
    path.get(..end.max(root))
        .filter(|p| !p.is_empty())
        .unwrap_or(".")
}

/// `path.win32.basename`.
pub(super) fn basename(path: &str) -> &str {
    let name = split_win32(path).2.trim_end_matches(SEPS);
    name.rsplit(SEPS).next().unwrap_or(name)
}

/// The spelling two names of one folder share: one separator, no `.` or `..`, no separator at the end, no case.
pub(super) fn key(path: &str) -> String {
    let full = resolve_for("win32", "", &[path]);
    full.trim_end_matches('\\').to_lowercase()
}

/// Whether `path` lies below the folder `folder`.
pub(super) fn below(path: &str, folder: &str) -> bool {
    key(path)
        .strip_prefix(&key(folder))
        .is_some_and(|rest| rest.starts_with('\\'))
}

/// Whether one of the two is, holds or lies in the other (`windowsOverlap`).
pub(super) fn overlap(a: &str, b: &str) -> bool {
    key(a) == key(b) || below(a, b) || below(b, a)
}
