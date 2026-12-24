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
use crate::secret_fallback::create_new_private;

/// A lock body is under 100 bytes.
const MAX_LOCK_BYTES: u64 = 4096;

/// How long to wait for a lock, and when a dead owner's lock may be taken over.
#[derive(Debug, Clone, Copy)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS option object")]
pub struct LockOptions {
    /// Give up after this long. Longer than `stale`, so a writer that meets the lock of one that just died
    /// still gets its turn.
    pub wait: Duration,
    /// A lock younger than this is never taken over. Above the longest call a holder makes to the OS.
    pub stale: Duration,
}

impl Default for LockOptions {
    fn default() -> Self {
        LockOptions {
            wait: Duration::from_secs(45),
            stale: Duration::from_secs(30),
        }
    }
}

/// A held lock. Dropping it removes the file while it still carries our token.
pub(super) struct Held<'a> {
    path: &'a Path,
    token: &'a str,
}

impl Held<'_> {
    /// The lock file is there and carries our token.
    pub(super) fn still_ours(&self) -> bool {
        read_bounded(self.path, MAX_LOCK_BYTES)
            .is_ok_and(|(raw, _)| String::from_utf8_lossy(&raw).contains(self.token))
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        if self.still_ours() {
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
        let body = lucid_base::json::parse(&String::from_utf8_lossy(&raw)).unwrap_or(Value::Null);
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
        age > stale.as_secs_f64() * 1000.0
            && !self.pid.is_some_and(lucid_base::processes::pid_alive)
    }
}

fn suffixed(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// Removes the lock at `path` if it is still stale.
fn take_over(path: &Path, token: &str, stale: Duration) -> io::Result<()> {
    // One process at a time judges and removes.
    let guard = create_or_open(&suffixed(path, ".takeover"))?;
    if matches!(guard.try_lock(), Err(TryLockError::WouldBlock)) {
        return Ok(());
    }
    let owner = Owner::read(path)?;
    if !owner.is_stale(stale) {
        return Ok(());
    }
    remove_judged(path, &owner.raw, token, || {})
}

/// Removes the lock that was judged stale, whose bytes are `judged`, and no other: what is at `path` is
/// first renamed to a name only we know and compared, and anything else is put back. `moved_away` runs
/// between the two, where a test lets another writer in.
fn remove_judged(
    path: &Path,
    judged: &[u8],
    token: &str,
    moved_away: impl FnOnce(),
) -> io::Result<()> {
    let moved = suffixed(path, &format!(".stale-{token}"));
    fs::rename(path, &moved)?;
    moved_away();
    if read_bounded(&moved, MAX_LOCK_BYTES).is_ok_and(|(raw, _)| raw == judged) {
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
    with_held_lock(path, options, |_| f())
}

/// [`with_file_lock`] for an `f` that asks, before it writes, whether the lock is still its own.
pub(super) fn with_held_lock<T>(
    path: &Path,
    options: LockOptions,
    f: impl FnOnce(&Held<'_>) -> Result<T, VaultError>,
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
                let held = Held {
                    path,
                    token: &token,
                };
                return f(&held);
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A scratch directory holding a lock with `body`.
    fn lock(name: &str, body: &str) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("lucid-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("secrets.lock");
        fs::write(&path, body).expect("lock");
        (dir, path)
    }

    fn only_the_lock(dir: &Path, path: &Path, body: &str) {
        assert_eq!(fs::read_to_string(path).expect("a lock"), body);
        assert_eq!(fs::read_dir(dir).expect("dir").count(), 1);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_lock_made_after_the_stale_one_was_read_is_put_back() {
        // The one judged was `old`; `fresh` took its name before the rename.
        let (dir, path) = lock("put-back", "fresh");
        remove_judged(&path, b"old", "t", || {}).expect("put back");
        only_the_lock(&dir, &path, "fresh");
    }

    #[test]
    fn a_lock_is_not_put_back_over_a_newer_one() {
        let (dir, path) = lock("name-taken", "fresh");
        remove_judged(&path, b"old", "t", || {
            fs::write(&path, "newer").expect("newer");
        })
        .expect("left");
        only_the_lock(&dir, &path, "newer");
    }

    #[test]
    fn the_lock_that_was_judged_is_removed() {
        let (dir, path) = lock("judged", "old");
        remove_judged(&path, b"old", "t", || {}).expect("removed");
        assert_eq!(fs::read_dir(&dir).expect("dir").count(), 0);
        let _ = fs::remove_dir_all(&dir);
    }
}
