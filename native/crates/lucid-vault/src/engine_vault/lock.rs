// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The owner-token lock file every engine sharing a vault takes, TypeScript and Rust alike
//! (`withFileLock`).
//!
//! The lock is a file created with "must not exist", holding `{"pid","token","ts"}`. A held lock is waited
//! for. It is taken over only when it is older than [`LockOptions::stale`] AND its owner is gone; a lock
//! whose body is empty (its owner died between create and write) is judged by its file time. A lock that
//! cannot be had is an error, never a reason to go on without it.

use std::fs::{self, TryLockError};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use lucid_base::atomic_file::{RETRYABLE, err_code};
use serde_json::{Value, json};

use super::VaultError;
use crate::files::read_bounded;
use crate::js;
use crate::secret_fallback::{create_new_private, pid_alive};

/// A lock body is under 100 bytes.
const MAX_LOCK_BYTES: u64 = 4096;

/// How long to wait for a lock, and when a dead owner's lock may be taken over.
#[derive(Debug, Clone, Copy)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS option object")]
pub struct LockOptions {
    /// Give up after this long.
    pub wait: Duration,
    /// A lock younger than this is never taken over. Above the longest call a holder makes to the OS.
    pub stale: Duration,
}

impl Default for LockOptions {
    fn default() -> Self {
        LockOptions {
            wait: Duration::from_secs(45),
            stale: Duration::from_secs(60),
        }
    }
}

/// A held lock. Dropping it removes the file while it still carries our token.
struct Held<'a> {
    path: &'a Path,
    token: &'a str,
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        if read_bounded(self.path, MAX_LOCK_BYTES)
            .is_ok_and(|(raw, _)| String::from_utf8_lossy(&raw).contains(self.token))
        {
            // Failing leaves a lock whose owner will be gone: it goes stale.
            let _ = fs::remove_file(self.path);
        }
    }
}

/// What a lock file says about its owner.
struct Owner {
    raw: Vec<u8>,
    pid: Option<i64>,
    since: f64,
}

impl Owner {
    fn read(path: &Path) -> io::Result<Owner> {
        let (raw, meta) = read_bounded(path, MAX_LOCK_BYTES)?;
        // Not JSON yet: the owner is between its create and its write.
        let body = js::parse_json(&String::from_utf8_lossy(&raw)).unwrap_or(Value::Null);
        let since = match body["ts"].as_f64() {
            Some(ts) => ts,
            None => js::epoch_ms(meta.modified()?),
        };
        Ok(Owner {
            raw,
            pid: body["pid"].as_i64().filter(|pid| *pid > 0),
            since,
        })
    }

    /// Old, and nobody is behind it. A time in the future counts by its distance: the clock was set back.
    fn is_stale(&self, stale: Duration) -> bool {
        let age = (js::now_ms() - self.since).abs();
        age > stale.as_secs_f64() * 1000.0 && !self.pid.is_some_and(pid_alive)
    }
}

fn suffixed(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// Removes the lock at `path` if it is still stale. Only the lock judged stale is ever deleted: it is first
/// renamed to a name only we know and compared, and anything else is put back.
fn take_over(path: &Path, token: &str, stale: Duration) -> io::Result<()> {
    // One Rust process at a time judges and removes, so none can move a lock another just made. The
    // TypeScript does not take this one; for it the comparison below stands. A file system without such
    // locks leaves only the comparison.
    let guard = create_or_open(&suffixed(path, ".takeover"))?;
    if matches!(guard.try_lock(), Err(TryLockError::WouldBlock)) {
        return Ok(());
    }
    let owner = Owner::read(path)?;
    if !owner.is_stale(stale) {
        return Ok(());
    }
    let moved = suffixed(path, &format!(".stale-{token}"));
    fs::rename(path, &moved)?;
    if read_bounded(&moved, MAX_LOCK_BYTES).is_ok_and(|(raw, _)| raw == owner.raw) {
        return fs::remove_file(&moved);
    }
    // Someone's fresh lock. A hard link never replaces a newer one that took the name meanwhile.
    match fs::hard_link(&moved, path) {
        Ok(()) => fs::remove_file(&moved),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => fs::remove_file(&moved),
        Err(_) => fs::rename(&moved, path),
    }
}

fn create_or_open(path: &Path) -> io::Result<fs::File> {
    match create_new_private(path) {
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            crate::files::open_regular(path).map(|(file, _)| file)
        }
        made => made,
    }
}

/// Creates the lock file with its body, or removes it again.
fn create(path: &Path, token: &str) -> io::Result<()> {
    let mut file = create_new_private(path)?;
    let body = json!({
        "pid": std::process::id(),
        "token": token,
        "ts": js::number_value(js::now_ms()),
    });
    let written = file.write_all(body.to_string().as_bytes());
    drop(file);
    if written.is_err() {
        let _ = fs::remove_file(path);
    }
    written
}

/// Runs `f` while holding the lock file at `path`.
///
/// # Errors
/// [`VaultError::Lock`] when the lock cannot be had, or what `f` returned.
pub fn with_file_lock<T>(
    path: &Path,
    options: LockOptions,
    f: impl FnOnce() -> Result<T, VaultError>,
) -> Result<T, VaultError> {
    let failed = |why: String| VaultError::Lock(format!("lock {}: {why}", path.display()));
    let mut random = [0u8; 12];
    getrandom::fill(&mut random).map_err(|e| failed(e.to_string()))?;
    let token = js::hex(&random);
    let deadline = Instant::now() + options.wait;
    let mut pause = Duration::from_millis(10);
    loop {
        match create(path, &token) {
            Ok(()) => {
                let _held = Held {
                    path,
                    token: &token,
                };
                return f();
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            // Windows refuses the create while a released lock is still pending delete.
            Err(e) if cfg!(windows) && err_code(&e).is_some_and(|c| RETRYABLE.contains(&c)) => {}
            Err(e) => return Err(failed(e.to_string())),
        }
        // A read that fails means the lock was released between our create and our read.
        let owner = Owner::read(path);
        if let Ok(owner) = &owner
            && owner.is_stale(options.stale)
            && take_over(path, &token, options.stale).is_ok()
            && Instant::now() < deadline
        {
            // Free now, unless another waiter was faster.
            thread::sleep(Duration::from_millis(1));
            continue;
        }
        if Instant::now() >= deadline {
            let holder = match owner {
                Err(_) => "a lock being released".to_owned(),
                Ok(Owner { pid: Some(pid), .. }) => format!("pid {pid}"),
                Ok(_) => "an unknown process".to_owned(),
            };
            return Err(VaultError::Lock(format!(
                "lock {} is held by {holder}; gave up after {} ms",
                path.display(),
                options.wait.as_millis()
            )));
        }
        thread::sleep(pause);
        pause = (pause * 2).min(Duration::from_millis(200));
    }
}
