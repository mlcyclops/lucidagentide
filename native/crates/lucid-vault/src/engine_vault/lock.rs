// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The owner-token lock file every engine sharing a vault takes, TypeScript and Rust alike
//! (`withFileLock`).
//!
//! The lock is a file created with "must not exist", holding `{"pid","token","ts","start"}`. A held lock is
//! waited for. It is taken over only when it is older than [`LockOptions::stale`] AND its owner is gone; a
//! lock whose body is empty (its owner died between create and write) is judged by its file time. A lock
//! that cannot be had is an error, never a reason to go on without it.
//!
//! `start` is the holder's start mark ([`start_mark`]): a live process whose mark is another one only got
//! the pid later and owns nothing. No clock is compared for that. A lock is taken from a live pid only when
//! the two marks show two processes. Where the mark of the live process cannot be read, or is no further
//! from the lock's than its form can tell, the live pid owns the lock. A lock without a `start`, or with one
//! that is no mark of the form read now, is its live pid's until it is three times as old as
//! [`LockOptions::stale`]: long enough for the slowest write, and a pid used again does not hold it for
//! ever. A process that ended and that its parent has not waited for is gone.
//!
//! One process at a time judges and removes a dead owner's lock: it holds an operating system lock on
//! `<lock>.takeover`, a file that is never deleted.
//!
//! Something at the lock's name that no engine made (a link, a folder, a pipe, a large file) is an error at
//! once and stays where it is.

use std::fmt;
use std::fs::{self, TryLockError};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use lucid_base::atomic_file::{RETRYABLE, err_code, with_retry};
use serde_json::{Value, json};

use super::VaultError;
use super::start_mark::{Told, own_start_mark, start_mark, told};
use crate::files::{open_no_follow, read_open};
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

/// Why a lock file could not be read or removed.
#[derive(Debug)]
enum LockError {
    /// No engine made what is there.
    NotALock(String),
    Io(io::Error),
}

impl LockError {
    /// The lock was released between two of our steps (on Windows: is being released).
    fn is_release(&self) -> bool {
        matches!(self, Self::Io(e) if e.kind() == io::ErrorKind::NotFound || is_busy(e))
    }
}

impl From<io::Error> for LockError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

impl fmt::Display for LockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotALock(what) => write!(
                f,
                "it is {what}, not a lock file; move it out of the vault folder"
            ),
            Self::Io(e) => e.fmt(f),
        }
    }
}

/// Windows refuses a file for a moment while a deleted one is still open somewhere. Elsewhere the same
/// codes mean that the folder refuses us, and there is nothing to wait for.
fn is_busy(e: &io::Error) -> bool {
    cfg!(windows) && err_code(e).is_some_and(|c| RETRYABLE.contains(&c))
}

/// Opens `path`, a file of the lock, without following a link and without waiting for a pipe.
fn open_checked(path: &Path, options: &mut fs::OpenOptions) -> Result<fs::File, LockError> {
    let file = match open_no_follow(path, options) {
        Ok(file) => file,
        // The code for a link that is not followed has no name in std, and differs between systems.
        Err(_) if fs::symlink_metadata(path).is_ok_and(|m| m.is_symlink()) => {
            return Err(LockError::NotALock("a link".to_owned()));
        }
        Err(e) => return Err(e.into()),
    };
    let meta = file.metadata()?;
    if !meta.is_file() {
        let what = if meta.is_dir() {
            "a folder"
        } else {
            "not a regular file"
        };
        return Err(LockError::NotALock(what.to_owned()));
    }
    Ok(file)
}

/// The bytes of the lock file at `path` and its time.
fn read_lock(path: &Path) -> Result<(Vec<u8>, fs::Metadata), LockError> {
    let file = open_checked(path, fs::OpenOptions::new().read(true))?;
    let meta = file.metadata()?;
    match read_open(file, MAX_LOCK_BYTES) {
        Ok(raw) => Ok((raw, meta)),
        Err(e) if e.kind() == io::ErrorKind::FileTooLarge => Err(LockError::NotALock(format!(
            "{} bytes long, more than a lock holds",
            meta.len()
        ))),
        Err(e) => Err(e.into()),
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
        // A busy file (a virus scanner has it) says nothing about whose it is: it is read again.
        let read = with_retry(|| {
            read_lock(self.path).map_err(|e| match e {
                LockError::Io(e) => e,
                LockError::NotALock(_) => io::ErrorKind::InvalidData.into(),
            })
        });
        read.is_ok_and(|(raw, _)| String::from_utf8_lossy(&raw).contains(self.token))
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        if self.still_ours() {
            // Failing leaves a lock whose owner will be gone: it goes stale.
            let _ = with_retry(|| fs::remove_file(self.path));
        }
    }
}

/// What a lock file says about its owner.
struct Owner {
    raw: Vec<u8>,
    pid: Option<i64>,
    since: f64,
    start: Option<String>,
}

impl Owner {
    fn read(path: &Path) -> Result<Owner, LockError> {
        let (raw, meta) = read_lock(path)?;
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
            start: body["start"].as_str().map(str::to_owned),
        })
    }

    /// The process that wrote the lock still runs, as far as can be told for one that is `age` old, in
    /// units of the stale time. `read` gives the start mark of a pid now.
    fn is_alive(&self, age: f64, read: impl FnOnce(i64) -> Option<String>) -> bool {
        self.pid.is_some_and(|pid| {
            !lucid_base::processes::has_ended(pid)
                && self.start.as_ref().map_or(age <= 3.0, |then| {
                    read(pid).is_none_or(|now| match told(then, &now) {
                        Told::Same => true,
                        Told::Other => false,
                        Told::Nothing => age <= 3.0,
                    })
                })
        })
    }

    /// Old, and nobody is behind it. A time in the future counts by its distance: the clock was set back.
    fn is_stale(&self, stale: Duration) -> bool {
        let age = (js::now_ms() - self.since).abs() / (stale.as_secs_f64() * 1000.0);
        age > 1.0 && !self.is_alive(age, start_mark)
    }
}

fn suffixed(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// The operating system's lock on `<lock>.takeover`.
struct Guard(fs::File);

impl Guard {
    /// `None`: another process has it.
    fn take(lock: &Path) -> Result<Option<Guard>, LockError> {
        let mut options = fs::OpenOptions::new();
        // Windows locks no file that is open for appending alone.
        options.read(true).append(true).create(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let guard = Guard(open_checked(&suffixed(lock, ".takeover"), &mut options)?);
        match guard.0.try_lock() {
            Ok(()) => Ok(Some(guard)),
            Err(TryLockError::Error(e)) if has_no_locks(&e) => Ok(Some(guard)),
            Err(_) => Ok(None),
        }
    }
}

impl Drop for Guard {
    /// The lock is free at once, also while other threads start programs.
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// The file system answered that it has no such locks. Any other failure counts as "taken".
fn has_no_locks(e: &io::Error) -> bool {
    #[cfg(unix)]
    let codes = [libc::ENOSYS, libc::ENOLCK, libc::ENOTSUP, libc::EOPNOTSUPP];
    // ERROR_INVALID_FUNCTION, ERROR_NOT_SUPPORTED.
    #[cfg(not(unix))]
    let codes = [1, 50];
    e.kind() == io::ErrorKind::Unsupported || e.raw_os_error().is_some_and(|c| codes.contains(&c))
}

/// Removes the lock at `path` if it is still stale; says whether it did.
fn take_over(path: &Path, token: &str, stale: Duration) -> Result<bool, LockError> {
    // One process at a time judges and removes.
    let Some(_guard) = Guard::take(path)? else {
        return Ok(false);
    };
    let owner = Owner::read(path)?;
    if !owner.is_stale(stale) {
        return Ok(false);
    }
    Ok(remove_judged(path, &owner.raw, token, || {})?)
}

/// Removes the lock that was judged stale, whose bytes are `judged`, and no other: what is at `path` is
/// first renamed to a name only we know and compared, and anything else is put back. Says whether the
/// judged one was removed. `moved_away` runs between the two, where a test lets another writer in.
fn remove_judged(
    path: &Path,
    judged: &[u8],
    token: &str,
    moved_away: impl FnOnce(),
) -> io::Result<bool> {
    let moved = suffixed(path, &format!(".stale-{token}"));
    fs::rename(path, &moved)?;
    moved_away();
    if read_lock(&moved).is_ok_and(|(raw, _)| raw == judged) {
        return fs::remove_file(&moved).map(|()| true);
    }
    // Someone's fresh lock. A hard link never replaces a newer one that took the name meanwhile.
    match fs::hard_link(&moved, path) {
        Ok(()) => fs::remove_file(&moved),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => fs::remove_file(&moved),
        Err(_) => fs::rename(&moved, path),
    }
    .map(|()| false)
}

/// Creates the lock file with its body, or removes it again.
fn create(path: &Path, token: &str) -> io::Result<()> {
    // Read before the file is there: a lock without a body is young, but nobody's.
    let start = own_start_mark();
    let mut file = create_new_private(path)?;
    let mut body = json!({
        "pid": std::process::id(),
        "token": token,
        "ts": js::number_value(js::now_ms()),
    });
    if let Some(start) = start {
        body["start"] = start.into();
    }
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
            Err(e) if is_busy(&e) => {}
            Err(e) => return Err(failed(e.to_string())),
        }
        let in_time = Instant::now() < deadline;
        let judged = Owner::read(path).and_then(|owner| {
            let stale = in_time && owner.is_stale(options.stale);
            let removed = stale && take_over(path, &token, options.stale)?;
            Ok((owner.pid, removed))
        });
        let holder = match judged {
            // Free now, unless another waiter is faster.
            Ok((_, true)) => continue,
            Ok((Some(pid), _)) => format!("pid {pid}"),
            Ok((None, _)) => "an unknown process".to_owned(),
            Err(e) if e.is_release() => "a lock being released".to_owned(),
            Err(e) => return Err(failed(e.to_string())),
        };
        if !in_time {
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

    /// What a lock of this process says, with `start` in it.
    fn own(start: Option<&str>) -> Owner {
        Owner {
            raw: Vec::new(),
            pid: Some(i64::from(std::process::id())),
            since: 0.0,
            start: start.map(str::to_owned),
        }
    }

    const OLD: f64 = 1000.0;

    #[test]
    fn a_live_holder_whose_start_cannot_be_read_keeps_its_lock() {
        for start in ["Wed Dec 23 21:40:01 2026", "b:100", "another start"] {
            assert!(own(Some(start)).is_alive(OLD, |_| None), "{start}");
        }
        // Without a start in the lock: three times the stale time, read or not.
        for now in [None, Some("b:100")] {
            let read = |_| now.map(str::to_owned);
            assert!(own(None).is_alive(3.0, read), "{now:?}");
            assert!(!own(None).is_alive(3.1, read), "{now:?}");
        }
    }

    #[test]
    fn a_start_within_the_resolution_of_its_form_is_the_same_process() {
        for (then, now, same) in [
            // Whole seconds: one writer may cut, another round.
            ("Wed Dec 23 21:40:01 2026", "Wed Dec 23 21:40:02 2026", true),
            ("Wed Dec 23 21:40:02 2026", "Wed Dec 23 21:40:01 2026", true),
            ("Thu Dec 31 23:59:59 2026", "Fri Jan  1 00:00:00 2027", true),
            (
                "Wed Dec 23 21:40:01 2026",
                "Wed Dec 23 21:40:03 2026",
                false,
            ),
            (
                "Wed Dec 23 21:40:01 2026",
                "Thu Dec 24 21:40:01 2026",
                false,
            ),
            // 100 ns ticks: a millisecond.
            ("134000000000000000", "134000000000010000", true),
            ("134000000000010000", "134000000000000000", true),
            ("134000000000000000", "134000000000010001", false),
            // Clock ticks of one boot are exact.
            ("b:100", "b:100", true),
            ("b:100", "b:101", false),
            ("b:100", "c:100", false),
        ] {
            let read = |_| Some(now.to_owned());
            assert_eq!(own(Some(then)).is_alive(OLD, read), same, "{then} / {now}");
        }
    }

    #[test]
    fn a_start_of_another_form_than_the_one_read_goes_by_age() {
        for (then, now) in [
            ("another start", "b:100"),
            ("b:100", "Wed Dec 23 21:40:01 2026"),
            ("134000000000000000", "b:100"),
            ("Wed Dec 23 21:40:01 2026", "134000000000000000"),
        ] {
            let read = |_| Some(now.to_owned());
            assert!(own(Some(then)).is_alive(3.0, read), "{then} / {now}");
            assert!(!own(Some(then)).is_alive(3.1, read), "{then} / {now}");
        }
    }

    #[test]
    fn a_holder_that_is_gone_owns_nothing_whatever_can_be_read() {
        let mut ended = std::process::Command::new(std::env::current_exe().expect("this test"))
            .arg("--list")
            .stdout(std::process::Stdio::null())
            .spawn()
            .expect("a child");
        ended.wait().expect("ended");
        let gone = Owner {
            pid: Some(i64::from(ended.id())),
            ..own(Some("b:100"))
        };
        assert!(!gone.is_alive(0.1, |_| None));
        assert!(!gone.is_alive(0.1, |_| Some("b:100".to_owned())));
    }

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
        assert!(!remove_judged(&path, b"old", "t", || {}).expect("put back"));
        only_the_lock(&dir, &path, "fresh");
    }

    #[test]
    fn a_lock_is_not_put_back_over_a_newer_one() {
        let (dir, path) = lock("name-taken", "fresh");
        let removed = remove_judged(&path, b"old", "t", || {
            fs::write(&path, "newer").expect("newer");
        });
        assert!(!removed.expect("left"));
        only_the_lock(&dir, &path, "newer");
    }

    #[test]
    fn the_lock_that_was_judged_is_removed() {
        let (dir, path) = lock("judged", "old");
        assert!(remove_judged(&path, b"old", "t", || {}).expect("removed"));
        assert_eq!(fs::read_dir(&dir).expect("dir").count(), 0);
        let _ = fs::remove_dir_all(&dir);
    }
}
