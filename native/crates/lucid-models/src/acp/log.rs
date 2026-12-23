// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The one rolling log of every omp child's stderr, so a fresh-install failure leaves evidence a
//! person can send in. Writing is best-effort and the file is bounded.

use std::fs::OpenOptions;
use std::io::{self, Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

#[cfg(unix)]
use crate::fsio;
use crate::js;

/// Past this the file is rewritten ...
const LOG_MAX: u64 = 512 * 1024;
/// ... keeping this many of the newest bytes.
const LOG_KEEP: u32 = 256 * 1024;

/// `LUCID_ACP_LOG` when set and not blank, else `<home>/.omp/lucid-acp.log`.
///
/// TS also sends the log to a private temp folder under `bun test`; here a test passes its own path
/// to [`AcpClient`](super::AcpClient), which writes no log unless given one.
pub fn acp_log_path(named: Option<&str>, home: &Path) -> PathBuf {
    named
        .map(js::trim)
        .filter(|p| !p.is_empty())
        .map_or_else(|| home.join(".omp").join("lucid-acp.log"), PathBuf::from)
}

/// Append, then keep only the newest bytes past the bound. Never fails the caller.
pub(crate) fn append(path: &Path, text: &[u8]) {
    // Two clients appending at once would write over each other.
    static ONE_WRITER: Mutex<()> = Mutex::new(());
    let _one = ONE_WRITER.lock().unwrap_or_else(PoisonError::into_inner);
    // ponytail: a failed log line is dropped, as in TS; diagnostics must never break the client.
    let _ = try_append(path, text);
}

/// Every step goes through ONE handle, so the size checked is the size of the file rewritten.
fn try_append(path: &Path, text: &[u8]) -> io::Result<()> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600).custom_flags(fsio::NONBLOCK);
    }
    let mut file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Ok(());
    }
    let at = file.seek(SeekFrom::End(0))?;
    file.write_all(text)?;
    let size = at + u64::try_from(text.len()).unwrap_or(u64::MAX);
    if size > LOG_MAX {
        file.seek(SeekFrom::Start(size - u64::from(LOG_KEEP)))?;
        let mut tail = Vec::new();
        (&mut file)
            .take(u64::from(LOG_KEEP))
            .read_to_end(&mut tail)?;
        file.set_len(0)?;
        file.seek(SeekFrom::Start(0))?;
        file.write_all(&tail)?;
    }
    Ok(())
}
