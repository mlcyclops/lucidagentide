// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Where the repo root is, and a path to the security gate (port of `desktop/repo_root.ts`).
//!
//! The root is only trusted when it provably carries the gate keystone on disk; a root that cannot
//! produce it must refuse to spawn an agent (fail-closed).

use std::io;
use std::sync::OnceLock;

use crate::jsnode::host;

/// The gate extension, relative to a repo root.
pub const KEYSTONE: [&str; 3] = ["harness", "omp", "security_extension.ts"];

/// `join` and `dirname` are injected (node `path` flavors), like the TS.
#[derive(Debug, Clone)]
pub struct RepoCandidateInput {
    /// A folder living directly under the repo root.
    pub source_dir: String,
    /// The running executable.
    pub exec_path: String,
    /// Path join (node `path.join` flavor).
    pub join: fn(&[&str]) -> String,
    /// Parent dir (node `path.dirname` flavor).
    pub dirname: fn(&str) -> String,
}

/// Where the repo root resolved to (TS `RepoResolution`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoResolution {
    /// The repo root to build asset paths from. Never empty.
    pub root: String,
    /// A probe confirmed the gate keystone is on disk under `root`.
    pub proven: bool,
    /// Every keystone path that was probed and rejected, in order.
    pub rejected: Vec<String>,
}

/// The candidate order, most trustworthy first.
pub fn repo_candidates(i: &RepoCandidateInput) -> Vec<String> {
    vec![
        (i.join)(&[&i.source_dir, ".."]),
        (i.join)(&[&(i.dirname)(&i.exec_path), ".."]),
    ]
}

/// Pick the first candidate that provably carries the gate. A failing probe is a failed probe.
pub fn resolve_repo(
    i: &RepoCandidateInput,
    mut has_keystone: impl FnMut(&str) -> io::Result<bool>,
) -> RepoResolution {
    let candidates = repo_candidates(i);
    let mut rejected = Vec::new();
    for c in &candidates {
        let parts: Vec<&str> = std::iter::once(c.as_str()).chain(KEYSTONE).collect();
        let keystone = (i.join)(&parts);
        if has_keystone(&keystone).unwrap_or(false) {
            return RepoResolution {
                root: c.clone(),
                proven: true,
                rejected,
            };
        }
        rejected.push(keystone);
    }
    RepoResolution {
        root: candidates[0].clone(),
        proven: false,
        rejected,
    }
}

/// The resolved repo, memoized. The TS anchors on `import.meta.dir` (`<repo>/desktop`); the crate's
/// `<repo>/native/crates/<crate>` manifest dir plays that part, with `../..` to reach `<repo>/native`, a
/// directory directly under the repo root like `desktop/`.
pub fn resolved_repo() -> &'static RepoResolution {
    static CACHED: OnceLock<RepoResolution> = OnceLock::new();
    CACHED.get_or_init(|| {
        let input = RepoCandidateInput {
            source_dir: host::join(&[env!("CARGO_MANIFEST_DIR"), "../.."]),
            exec_path: std::env::current_exe()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default(),
            join: host::join,
            dirname: host::dirname,
        };
        resolve_repo(&input, |p| std::path::Path::new(p).try_exists())
    })
}

/// Absolute path to a first-party asset under this repo.
pub fn repo_asset(parts: &[&str]) -> String {
    let all: Vec<&str> = std::iter::once(resolved_repo().root.as_str())
        .chain(parts.iter().copied())
        .collect();
    host::join(&all)
}

/// The security gate extension path, or None when it is not on disk anywhere we know to look. None is
/// NOT a degraded mode: the caller MUST refuse to spawn an agent (invariant 3).
pub fn gate_path() -> Option<String> {
    let r = resolved_repo();
    r.proven.then(|| {
        let parts: Vec<&str> = std::iter::once(r.root.as_str()).chain(KEYSTONE).collect();
        host::join(&parts)
    })
}

/// The refusal text for a missing gate, naming every path probed.
pub fn gate_refusal(r: &RepoResolution) -> String {
    format!(
        "refusing to start the agent: the security gate extension is not on disk, so the session cannot be gated (invariant 3, fail-closed). Probed: {}",
        r.rejected.join(", ")
    )
}
