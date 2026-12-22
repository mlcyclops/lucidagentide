// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The crash-safe write shared by the settings store and the engine vault (port of `desktop/atomic_file.ts)`:
//! temp file + fsync + rename, so a reader sees the old bytes or the new bytes, never a torn file, and the
//! result is user-only (0600; best effort on Windows).

use std::fs::OpenOptions;
use std::hash::{BuildHasher, Hasher};
use std::io::{self, Write};
use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

/// errno name of a raw OS error, the way node sets `err.code`; None for errors without an OS code.
pub fn err_code(e: &io::Error) -> Option<&'static str> {
    let raw = e.raw_os_error()?;
    #[cfg(unix)]
    let code = match raw {
        1 => "EPERM",
        2 => "ENOENT",
        13 => "EACCES",
        16 => "EBUSY",
        17 => "EEXIST",
        18 => "EXDEV",
        _ => return None,
    };
    // Windows codes as libuv maps them.
    #[cfg(windows)]
    let code = match raw {
        5 => "EPERM",
        32 | 33 => "EBUSY",
        2 | 3 => "ENOENT",
        80 | 183 => "EEXIST",
        17 => "EXDEV",
        _ => return None,
    };
    Some(code)
}

/// Windows briefly refuses an open or a rename while another handle holds the file; retry a few times.
pub const RETRYABLE: [&str; 3] = ["EPERM", "EBUSY", "EACCES"];

/// Call `op`; on a retryable error sleep 15 ms and retry, at most 10 calls in all.
///
/// # Errors
/// The last error of `op`, or its first non-retryable one.
pub fn with_retry<T>(mut op: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let mut attempt = 0;
    loop {
        match op() {
            Ok(v) => return Ok(v),
            Err(e) => {
                if attempt >= 9 || !err_code(&e).is_some_and(|c| RETRYABLE.contains(&c)) {
                    return Err(e);
                }
                std::thread::sleep(Duration::from_millis(15));
                attempt += 1;
            }
        }
    }
}

/// Stat of a written file (TS `{ mtimeMs, size }`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WriteStat {
    /// Modification time, epoch ms.
    pub mtime_ms: f64,
    /// Size in bytes.
    pub size: u64,
}

/// Write `data` to `path` atomically; the stat is of the written file (rename keeps mtime and size).
///
/// # Errors
/// Any I/O error opening, writing, syncing, stating or renaming; the temp file is removed.
pub fn write_atomic(path: &Path, data: &[u8]) -> io::Result<WriteStat> {
    write_atomic_with(path, data, |from, to| std::fs::rename(from, to))
}

/// [`write_atomic`] with an injectable `rename`, so a test can refuse it on cue.
///
/// # Errors
/// As [`write_atomic`].
pub fn write_atomic_with(
    path: &Path,
    data: &[u8],
    mut rename: impl FnMut(&Path, &Path) -> io::Result<()>,
) -> io::Result<WriteStat> {
    // The 8-hex suffix is random per call (the TS: randomUUID().slice(0, 8)).
    // Keep the low 32 bits of the random hash (masked, so the conversion always succeeds).
    let suffix = u32::try_from(
        std::collections::hash_map::RandomState::new()
            .build_hasher()
            .finish()
            & u64::from(u32::MAX),
    )
    .unwrap_or(0);
    let mut name = path.as_os_str().to_owned();
    name.push(format!(".{}.{suffix:08x}.tmp", std::process::id()));
    let tmp = std::path::PathBuf::from(name);
    let result = (|| {
        let st = {
            let mut opts = OpenOptions::new();
            opts.write(true).create(true).truncate(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
            let mut f = opts.open(&tmp)?;
            f.write_all(data)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = f.set_permissions(std::fs::Permissions::from_mode(0o600)); // best effort
            }
            f.sync_all()?;
            let meta = f.metadata()?;
            // JS `mtimeMs` is a Number: seconds widen to f64 exactly as Node does.
            #[expect(
                clippy::as_conversions,
                clippy::cast_precision_loss,
                reason = "u64 seconds to f64 is the JS Number mtimeMs math"
            )]
            let secs_ms =
                |d: Duration| d.as_secs() as f64 * 1e3 + f64::from(d.subsec_nanos()) / 1e6;
            let mtime_ms = match meta.modified()?.duration_since(UNIX_EPOCH) {
                Ok(d) => secs_ms(d),
                Err(e) => -secs_ms(e.duration()),
            };
            WriteStat {
                mtime_ms,
                size: meta.len(),
            }
        };
        with_retry(|| rename(&tmp, path))?;
        Ok(st)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp); // already renamed or never created
    }
    result
}
