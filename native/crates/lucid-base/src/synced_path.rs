// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Is a path inside a cloud-sync folder (port of `desktop/synced_path.ts`)? Used to keep a lane's worktree
//! and secrets out of `OneDrive`, Dropbox, iCloud and friends.
//!
//! TS optional fields with defaults (process.env, `os.homedir()`, process.platform) are explicit fields.
//! Path rules are the host's `node:path`; `platform` only switches the roots and the case folding.

use std::collections::HashMap;

use crate::jsnode::host;

/// The TS optional inputs made explicit: environment, home directory and platform.
#[derive(Debug, Clone, Copy)]
pub struct SyncedPathEnv<'a> {
    /// The process environment (TS default `process.env`).
    pub env: &'a HashMap<String, String>,
    /// The home directory (TS default `os.homedir()`).
    pub home: &'a str,
    /// The platform name (TS default `process.platform`).
    pub platform: &'a str,
}

/// The sync roots this machine announces (absolute, deduplicated, first seen first).
pub fn synced_roots(opts: &SyncedPathEnv<'_>) -> Vec<String> {
    let mut roots: Vec<String> = Vec::new();
    let mut add = |p: Option<&str>| {
        if let Some(p) = p.filter(|p| !p.is_empty() && host::is_absolute(p)) {
            let r = host::resolve(&[p]);
            if !roots.contains(&r) {
                roots.push(r);
            }
        }
    };
    let var = |k: &str| opts.env.get(k).map(String::as_str);
    add(var("OneDrive"));
    add(var("OneDriveCommercial"));
    add(var("OneDriveConsumer"));
    if opts.platform == "win32" {
        add(var("APPDATA")); // the roaming profile (AppData\Roaming)
    }
    for name in [
        "OneDrive",
        "Dropbox",
        "iCloudDrive",
        "iCloud Drive",
        "Google Drive",
        "Box",
        "Box Sync",
    ] {
        add(Some(&host::join(&[opts.home, name])));
    }
    if opts.platform == "darwin" {
        add(Some(&host::join(&[
            opts.home,
            "Library",
            "Mobile Documents",
        ])));
        add(Some(&host::join(&[opts.home, "Library", "CloudStorage"])));
    }
    roots
}

fn norm(p: &str, platform: &str) -> String {
    let r = host::resolve(&[p]);
    if platform == "win32" || platform == "darwin" {
        r.to_lowercase()
    } else {
        r
    }
}

/// `.+` / `.*` in JS: no line terminators.
fn dot_ok(s: &str) -> bool {
    !s.contains(['\n', '\r', '\u{2028}', '\u{2029}'])
}

/// A path segment sync clients create, matched case-insensitively (the TS `SYNCED_SEGMENTS` regexes).
fn is_synced_segment(seg: &str) -> bool {
    let s = seg.to_ascii_lowercase();
    let with_suffix = |base: &str, open: &str, close: &str| {
        s == base
            || s.strip_prefix(base)
                .and_then(|r| r.strip_prefix(open))
                .is_some_and(|r| {
                    let inner = if close.is_empty() {
                        Some(r)
                    } else {
                        r.strip_suffix(close)
                    };
                    inner.is_some_and(|i| !i.is_empty() && dot_ok(i))
                })
    };
    with_suffix("onedrive", " - ", "")
        || with_suffix("dropbox", " (", ")")
        || matches!(
            s.as_str(),
            "icloud drive"
                | "iclouddrive"
                | "mobile documents"
                | "cloudstorage"
                | "google drive"
                | "googledrive"
                | "my drive"
                | "box"
                | "box sync"
                | "pcloud drive"
                | "pclouddrive"
                | "sync.com"
                | "nextcloud"
                | "owncloud"
                | "mega"
        )
}

/// True when `p` is inside a synced folder by either signal. A relative path is judged as resolved.
pub fn is_synced_path(p: &str, opts: &SyncedPathEnv<'_>) -> bool {
    let target = norm(p, opts.platform);
    for root in synced_roots(opts) {
        let r = norm(&root, opts.platform);
        let prefix = if r.ends_with(host::SEP) {
            r.clone()
        } else {
            format!("{r}{}", host::SEP)
        };
        if target == r || target.starts_with(&prefix) {
            return true;
        }
    }
    host::resolve(&[p])
        .split(['/', '\\'])
        .filter(|s| !s.is_empty())
        .any(is_synced_segment)
}
