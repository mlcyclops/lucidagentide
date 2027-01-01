// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `path.join`, `path.normalize`, `path.isAbsolute` and `String#trim` as Node has them, for ports that
//! take the platform as Node names it (`win32`, `darwin`, `linux`) instead of going by the host.

use crate::jsnode::{host, js_trim, posix, win32};

/// `path.join(...parts)` of `platform`.
#[must_use]
pub fn join(platform: &str, parts: &[&str]) -> String {
    if platform == "win32" {
        win32::join(parts)
    } else {
        posix::join(parts)
    }
}

/// `path.normalize(path)` of `platform`.
#[must_use]
pub fn normalize(platform: &str, path: &str) -> String {
    if platform == "win32" {
        win32::normalize(path)
    } else {
        posix::normalize(path)
    }
}

/// `path.isAbsolute(path)` of `platform`.
#[must_use]
pub fn is_absolute(platform: &str, path: &str) -> bool {
    if platform == "win32" {
        win32::is_absolute(path)
    } else {
        posix::is_absolute(path)
    }
}

/// `path.resolve(...parts)` of this machine.
#[must_use]
pub fn resolve(parts: &[&str]) -> String {
    host::resolve(parts)
}

/// `path.dirname(path)` of this machine.
#[must_use]
pub fn dirname(path: &str) -> String {
    host::dirname(path)
}

/// `text.trim()`.
#[must_use]
pub fn trim(text: &str) -> &str {
    js_trim(text)
}
