// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Who owns the run of a workspace.
//!
//! The engine process owns it, through an operating system lock on a file in the engine's data
//! folder ([`lucid_base::common_lock::FileLock`]). The lock ends with the process however that
//! ends, so there is no stale lock, no process id to compare and nothing to clean up. Beside it
//! lies a record of the run. A record that says "running" under a lock nobody holds is a run
//! whose engine ended: the next claim of that workspace finds it and gets it as [`Interrupted`].
//!
//! Both files are in the data folder, not in the workspace: the agent can write to the workspace.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use lucid_base::atomic_file::write_atomic;
use lucid_base::common_lock::FileLock;
use serde_json::{Value, json};

/// The folder of the locks and records in the data folder.
const RUNS: &str = "runs";
/// A record larger than this is not one.
const RECORD_MAX: u64 = 64 * 1024;

/// A run whose engine ended before the run did.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Interrupted {
    /// The run.
    pub id: String,
    /// The iteration it was in; 0 before the first.
    pub iteration: u32,
    /// What it had spent when its last turn ended.
    pub spent_usd: f64,
    /// Its budget.
    pub budget_usd: f64,
    /// Its memory file, relative to the workspace.
    pub memory: Option<String>,
    /// The scheduled job it ran for.
    pub job: Option<String>,
}

/// Why a workspace was not claimed.
#[derive(Debug)]
#[non_exhaustive]
pub enum ClaimError {
    /// A run owns it: of this engine, or of another on the same data folder.
    Held,
    /// The lock or the record cannot be used.
    Io(io::Error),
}

impl fmt::Display for ClaimError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Held => f.write_str("a goal loop is already running in this folder"),
            Self::Io(e) => write!(f, "the run cannot be recorded: {e}"),
        }
    }
}

impl std::error::Error for ClaimError {}

/// The ownership of one workspace's run. Dropping it gives the workspace up.
#[derive(Debug)]
pub struct Claim {
    _lock: FileLock,
    record: PathBuf,
    workspace: PathBuf,
    run: Value,
}

/// FNV-1a, 64 bit: the same name for a workspace in every engine.
pub(super) fn key(workspace: &Path) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in workspace.as_os_str().as_encoded_bytes() {
        hash = (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

fn read_record(path: &Path) -> Option<Value> {
    if fs::metadata(path).ok()?.len() > RECORD_MAX {
        return None;
    }
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

/// Take the run of `workspace`, for as long as the claim lives.
///
/// # Errors
/// [`ClaimError::Held`] while another claim of it lives, in any process on this data folder.
pub fn claim(
    data_root: &Path,
    workspace: &Path,
) -> Result<(Claim, Option<Interrupted>), ClaimError> {
    let workspace = fs::canonicalize(workspace).map_err(ClaimError::Io)?;
    let folder = data_root.join(RUNS);
    fs::create_dir_all(&folder).map_err(ClaimError::Io)?;
    let name = key(&workspace);
    let lock = FileLock::try_acquire(&folder.join(format!("{name}.lock")))
        .map_err(ClaimError::Io)?
        .ok_or(ClaimError::Held)?;
    let record = folder.join(format!("{name}.json"));
    let left = read_record(&record).filter(|r| r["state"] == "running");
    let interrupted = left.map(|r| Interrupted {
        id: r["id"].as_str().unwrap_or_default().to_owned(),
        iteration: r["iteration"]
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or(0),
        spent_usd: r["spentUsd"].as_f64().unwrap_or(0.0),
        budget_usd: r["budgetUsd"].as_f64().unwrap_or(0.0),
        memory: r["memory"].as_str().map(str::to_owned),
        job: r["job"].as_str().map(str::to_owned),
    });
    let mut claim = Claim {
        _lock: lock,
        record,
        workspace,
        run: Value::Null,
    };
    if interrupted.is_some() {
        claim.write("ended").map_err(ClaimError::Io)?;
    }
    Ok((claim, interrupted))
}

impl Claim {
    /// The workspace, as the lock names it.
    pub fn workspace(&self) -> &Path {
        &self.workspace
    }

    fn write(&mut self, state: &str) -> io::Result<()> {
        if let Value::Object(run) = &mut self.run {
            run.insert("state".into(), state.into());
        } else {
            self.run = json!({ "v": 1, "state": state });
        }
        write_atomic(&self.record, self.run.to_string().as_bytes()).map(|_| ())
    }

    /// A run begins. Without the record it must not: nobody could tell later that it was cut off.
    ///
    /// # Errors
    /// The record cannot be written.
    pub fn begin(
        &mut self,
        id: &str,
        budget_usd: f64,
        memory: Option<&str>,
        job: Option<&str>,
    ) -> io::Result<()> {
        self.run = json!({
            "v": 1, "id": id, "pid": std::process::id(), "workspace": self.workspace.to_string_lossy(),
            "budgetUsd": budget_usd, "spentUsd": 0.0, "iteration": 0, "memory": memory, "job": job,
        });
        self.write("running")
    }

    /// Where the run is. Best effort: the lock, not this, is what owns.
    pub fn progress(&mut self, iteration: u32, spent_usd: f64) {
        if let Value::Object(run) = &mut self.run {
            run.insert("iteration".into(), iteration.into());
            run.insert("spentUsd".into(), spent_usd.into());
            let _ = self.write("running");
        }
    }

    /// The run is over, by itself.
    pub fn end(&mut self) {
        if self.run.is_object() {
            let _ = self.write("ended");
        }
    }
}
