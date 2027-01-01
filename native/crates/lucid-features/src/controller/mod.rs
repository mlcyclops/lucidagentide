// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The external controller (`desktop/controller/`): the pairings of the programs that may hand work to this one,
//! and what each of their lanes needs to come back after an engine restart. Both files are shared with the
//! TypeScript engine and with another LUCID on the same data folder: they are read again for every question, and
//! changed only under a lock.

pub mod lane_store;
pub mod pairings;

use std::fmt;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use lucid_base::common_lock::FileLock;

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
