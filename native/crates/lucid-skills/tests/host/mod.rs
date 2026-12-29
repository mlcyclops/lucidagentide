// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! An engine around the routes that records what it is asked. Text holding `FLAG` is flagged, `HOLD` is
//! suspicious, and a `dead` host has no scanner.

#![allow(dead_code, reason = "each test binary uses a part")]

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use lucid_skills::gov::TrustLabel;
use lucid_skills::host::{Block, DiscoveredSkill, GateDecision, SkillsHost};
use sha2::{Digest as _, Sha256};

/// Lowercase hex SHA-256.
pub(crate) fn sha(bytes: impl AsRef<[u8]>) -> String {
    let mut hex = String::new();
    for b in Sha256::digest(bytes) {
        let _ = write!(hex, "{b:02x}");
    }
    hex
}

/// A directory that is removed when dropped.
pub(crate) struct TempDir(pub(crate) PathBuf);

impl TempDir {
    pub(crate) fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("lucid-skl-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a temp dir");
        Self(plain(std::fs::canonicalize(&dir).expect("canonical")))
    }
}

/// Windows' `\\?\` form, in which `/` does not separate, made the usual one.
pub(crate) fn plain(path: PathBuf) -> PathBuf {
    match path.to_str().and_then(|p| p.strip_prefix(r"\\?\")) {
        Some(rest) => PathBuf::from(rest),
        None => path,
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Default)]
pub(crate) struct Host {
    pub(crate) dead: bool,
    pub(crate) running: AtomicBool,
    pub(crate) skills: Mutex<Vec<DiscoveredSkill>>,
    /// Names omp has beside those of `skills`, as of hidden skills.
    pub(crate) hidden: Mutex<Vec<String>>,
    /// omp cannot be asked for the names.
    pub(crate) blind: bool,
    pub(crate) blocks: Mutex<Vec<Block>>,
    pub(crate) events: Mutex<Vec<String>>,
    pub(crate) scanned: Mutex<Vec<String>>,
    pub(crate) restarts: AtomicU64,
    /// Once set, each discovery finds the write lock below this `.omp` free.
    pub(crate) free_at_discovery: Mutex<Option<PathBuf>>,
}

pub(crate) fn locked<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the gate says about `text`, as the differential generator's stand-in does.
pub(crate) fn decide(text: &str) -> GateDecision {
    let (block, trust, findings, reason) = if text.contains("FLAG") {
        (true, TrustLabel::Quarantined, 2, "quarantined: flagged")
    } else if text.contains("HOLD") {
        (false, TrustLabel::Suspicious, 1, "suspicious: held")
    } else {
        (false, TrustLabel::Trusted, 0, "clean")
    };
    GateDecision {
        block,
        reason: reason.into(),
        trust,
        findings,
    }
}

impl SkillsHost for Host {
    fn scan(&self, text: &str) -> Result<GateDecision, String> {
        locked(&self.scanned).push(text.to_owned());
        if self.dead {
            return Err("scanner not running".into());
        }
        Ok(decide(text))
    }
    fn record_block(&self, block: &Block) {
        locked(&self.blocks).push(block.clone());
    }
    fn emit(&self, event: &'static str, fields: &[(&'static str, &str)]) {
        let fields: Vec<String> = fields.iter().map(|(k, v)| format!("{k}={v}")).collect();
        locked(&self.events).push(format!("{event} {}", fields.join(" ")));
    }
    fn discover(&self, _: &Path) -> Vec<DiscoveredSkill> {
        if let Some(omp) = &*locked(&self.free_at_discovery) {
            let free = lucid_base::common_lock::group_lock(omp, "skills-write", Duration::ZERO);
            assert!(free.expect("a lock file").is_some(), "held over discovery");
        }
        locked(&self.skills).clone()
    }
    fn skill_names(&self, _: &Path) -> Result<Vec<String>, String> {
        if self.blind {
            return Err("discovery failed".into());
        }
        let listed = locked(&self.skills);
        let listed = listed.iter().map(|s| s.name.clone());
        Ok(listed.chain(locked(&self.hidden).iter().cloned()).collect())
    }
    fn turn_running(&self) -> bool {
        self.running.load(Ordering::Relaxed)
    }
    fn restart_backend(&self) {
        self.restarts.fetch_add(1, Ordering::Relaxed);
    }
}
