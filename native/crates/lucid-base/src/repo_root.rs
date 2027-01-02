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

/// The source-relative anchor of a dev build: `<repo>/native/crates/<crate>` plays the part of the TS
/// `import.meta.dir`, and `../..` reaches `<repo>/native`, a directory directly under the repo root like
/// `desktop/`.
#[cfg(debug_assertions)]
fn source_dir(_exec_path: &str) -> String {
    host::join(&[env!("CARGO_MANIFEST_DIR"), "../.."])
}

/// A release build never probes the build machine's path: whoever can create that folder on an installed
/// machine would supply the gate. It anchors next to the executable only.
#[cfg(not(debug_assertions))]
fn source_dir(exec_path: &str) -> String {
    host::dirname(exec_path)
}

static FIRST: OnceLock<String> = OnceLock::new();

/// Names a folder that is looked at before the others, for a program that lies apart from the repo it works for. Counts
/// before the first use of this module, once.
pub fn look_first_in(folder: &str) {
    let _ = FIRST.set(folder.to_owned());
}

/// The resolved repo, memoized. Only an absolute keystone path counts, so an unknown executable path
/// never turns into a lookup relative to the working directory.
pub fn resolved_repo() -> &'static RepoResolution {
    static CACHED: OnceLock<RepoResolution> = OnceLock::new();
    CACHED.get_or_init(|| {
        let exec_path = std::env::current_exe()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let input = RepoCandidateInput {
            source_dir: source_dir(&exec_path),
            exec_path,
            join: host::join,
            dirname: host::dirname,
        };
        let there = |p: &str| {
            let p = std::path::Path::new(p);
            Ok::<_, io::Error>(p.is_absolute() && p.try_exists()?)
        };
        if let Some(root) = FIRST.get() {
            let parts: Vec<&str> = std::iter::once(root.as_str()).chain(KEYSTONE).collect();
            if there(&host::join(&parts)).unwrap_or(false) {
                return RepoResolution {
                    root: root.clone(),
                    proven: true,
                    rejected: Vec::new(),
                };
            }
        }
        resolve_repo(&input, there)
    })
}

/// Node's `path.join` of this platform, for a path that is shown or sent as text.
pub fn join_path(parts: &[&str]) -> String {
    host::join(parts)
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
