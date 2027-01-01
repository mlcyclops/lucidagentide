// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The external controller (`desktop/controller/`): the pairings of the programs that may hand work to this one,
//! and what each of their lanes needs to come back after an engine restart. Both files are shared with the
//! TypeScript engine and with another LUCID on the same data folder: they are read again for every question, and
//! changed only under a lock.

pub mod audit;
pub mod lane_store;
mod lifecycle;
pub mod pairings;
pub mod routes;

use std::collections::HashSet;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant, UNIX_EPOCH};

use lucid_base::common_lock::FileLock;
use lucid_base::port_guard::iso_string;
use lucid_relay_client::store::RemotePolicy as Paired;
use lucid_workspace::host_git::HostGit;

use self::audit::Audit;
use self::lane_store::LaneStore;
use self::pairings::Pairings;
use crate::lanes::holder::RemotePolicy;
use crate::lanes::manager::LaneManager;

/// How long a change waits for the change of another program.
const CHANGE_WAIT: Duration = Duration::from_secs(2);
const PAUSE: Duration = Duration::from_millis(10);

/// Why a store was not changed.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "each has its own answer")]
pub enum StoreError {
    /// Another program held the change lock all along. Nothing was written; asking again may work.
    Busy(String),
    /// The file could not be locked or written.
    Failed(String),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Busy(why) | Self::Failed(why) => f.write_str(why),
        }
    }
}

/// What the security scan said of a prompt. A scan that did not happen blocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the caller fills every field")]
pub struct Scanned {
    /// The prompt is refused.
    pub block: bool,
    /// The trust label.
    pub label: &'static str,
    /// Refused because no scan happened.
    pub fail_closed: bool,
    /// How many findings.
    pub findings: usize,
}

/// What the controller needs of the engine it runs in. Every call may block.
pub trait ControllerHost: Send + Sync + 'static {
    /// Whether a lane can be brought back now: one needs the engine that takes the calls it makes.
    fn ready(&self) -> bool {
        true
    }
    /// The fleet's lanes.
    fn lanes(&self) -> LaneManager;
    /// git as the engine runs it on a repository of the user's.
    fn git(&self) -> HostGit;
    /// The fail-closed scan of a prompt.
    fn scan(&self, text: &str) -> Scanned;
    /// The models a spawn may name.
    ///
    /// # Errors
    /// The list cannot be read.
    fn models(&self) -> Result<Vec<String>, String>;
    /// Whether a holder this engine does not take back still runs the lane's agent.
    fn held_elsewhere(&self, lane_id: &str) -> bool;
    /// A line for the engine's own log.
    fn log(&self, line: &str);
}

/// The controller of one data folder.
pub struct Controller {
    host: Arc<dyn ControllerHost>,
    pairings: Pairings,
    records: LaneStore,
    audit: Audit,
    data_root: PathBuf,
    /// Whether the lanes are this program's, and whether they are on their way back.
    gate: Mutex<Gate>,
    opened: Condvar,
    /// Held by what counts or changes who may do what: spawn, unpair and a decision.
    writes: Mutex<()>,
    /// Held while a pairing is revoked, and while something a pairing may do is done: one of the two is first. Taken
    /// after `writes`, where both are.
    revokes: Mutex<()>,
    /// Lanes with a turn this program started and has not seen end.
    starting: Arc<Mutex<HashSet<String>>>,
    restore_wait: Duration,
}

impl fmt::Debug for Controller {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Controller").finish_non_exhaustive()
    }
}

#[derive(Debug)]
struct Gate {
    /// Set until the lanes an earlier run left are back: nothing answers meanwhile.
    restoring: bool,
    /// The lock that says the controller lanes are this program's.
    lock: Option<FileLock>,
    /// Lanes that a holder of a closed engine still runs.
    waiting: HashSet<String>,
    /// Whether the other program was seen to have them.
    asked: bool,
}

/// The policy a lane of this pairing runs under.
fn lane_policy(paired: &Paired) -> RemotePolicy {
    RemotePolicy {
        approval_ms: f64::from(paired.approval_hours) * 3_600_000.0,
        off_task: paired.off_task,
    }
}

/// The time as `new Date().toISOString()` writes it.
fn now_iso() -> String {
    let ms = UNIX_EPOCH.elapsed().map_or(0, |d| d.as_millis());
    iso_string(i64::try_from(ms).unwrap_or(i64::MAX)).unwrap_or_default()
}

/// Runs `change` as the only writer of `file`, with the lock the TypeScript engine takes for it
/// (`locks/<file name>.lock` beside it).
fn as_only_writer<T>(file: &Path, change: impl FnOnce() -> T) -> Result<T, StoreError> {
    let failed = |e: std::io::Error| StoreError::Failed(e.to_string());
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let folder = file.parent().unwrap_or(Path::new(".")).join("locks");
    let mut make = std::fs::DirBuilder::new();
    make.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut make, 0o700);
    make.create(&folder).map_err(failed)?;
    let path = folder.join(format!("{name}.lock"));
    let until = Instant::now() + CHANGE_WAIT;
    loop {
        if let Some(_lock) = FileLock::try_acquire(&path).map_err(failed)? {
            return Ok(change());
        }
        if Instant::now() >= until {
            let why = format!("another LUCID is changing {name}; retry shortly");
            return Err(StoreError::Busy(why));
        }
        thread::sleep(PAUSE);
    }
}
