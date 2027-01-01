// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The lock a network list file is changed under, shared with the TypeScript engine (`withStoreLock` on
//! `withFileLock` of `desktop/engine_vault.ts`): `<file>.lock`, created only when it is not there, holding
//! `{"pid","token","ts"}`. The work under it takes milliseconds, so a lock further than [`STALE`] from now, older or
//! dated ahead, is taken over whoever holds it; the wait is at most [`WAIT`]. A folder that refuses the lock fails at
//! once. A lock that cannot be had is an error, never a reason to write without it.

use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use lucid_base::common_lock::{FileLock, group_lock_no_link};

use crate::json::Value;

const WAIT: Duration = Duration::from_millis(1500);
/// How long a save of a standing answer waits for the save of another process.
const POLICY_WAIT: Duration = Duration::from_secs(2);
const STALE: Duration = Duration::from_secs(5);
/// A lock body is under 100 bytes.
const MAX_LOCK_BYTES: u64 = 4096;

/// A held lock. Dropping it removes the file while it still carries our token.
pub(crate) struct Held {
    path: PathBuf,
    token: String,
}

impl Held {
    /// The lock file is there and carries our token: nobody took it over.
    pub(crate) fn still_ours(&self) -> bool {
        read(&self.path).is_ok_and(|(raw, _)| raw.contains(&self.token))
    }

    /// An error when the lock was taken over: what was loaded under it may be old.
    pub(crate) fn check(&self) -> io::Result<()> {
        if self.still_ours() {
            return Ok(());
        }
        Err(io::Error::other(format!(
            "the lock {} was taken over",
            self.path.display()
        )))
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        if self.still_ours() {
            // A lock that cannot be removed goes stale.
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis())
}

/// The body and the file time of a lock, from one handle.
fn read(path: &Path) -> io::Result<(String, u128)> {
    let file = fs::File::open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    }
    let modified = meta
        .modified()?
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let mut raw = Vec::new();
    file.take(MAX_LOCK_BYTES).read_to_end(&mut raw)?;
    Ok((String::from_utf8_lossy(&raw).into_owned(), modified))
}

/// Older than [`STALE`], or dated that far ahead (the clock was set back). A body that is not there yet (the owner
/// is between its create and its write) counts by the file time.
fn is_stale(raw: &str, modified: u128) -> bool {
    let written = Value::parse(raw)
        .ok()
        .and_then(|v| v.get("ts").and_then(Value::as_f64))
        .map_or_else(|| Duration::from_millis(saturate(modified)), ts_duration);
    Duration::from_millis(saturate(now_ms())).abs_diff(written) > STALE
}

fn saturate(ms: u128) -> u64 {
    u64::try_from(ms).unwrap_or(u64::MAX)
}

fn ts_duration(ms: f64) -> Duration {
    Duration::try_from_secs_f64(ms / 1000.0).unwrap_or_default()
}

/// Removes the lock at `path` whose body is `judged`, and no other: what is there is first renamed to a name only we
/// know and compared, and anything else is put back.
fn take_over(path: &Path, judged: &str, token: &str) -> io::Result<()> {
    let mut moved = path.as_os_str().to_owned();
    moved.push(format!(".stale-{token}"));
    let moved = PathBuf::from(moved);
    fs::rename(path, &moved)?;
    if read(&moved).is_ok_and(|(raw, _)| raw == judged) {
        return fs::remove_file(&moved);
    }
    // Someone's fresh lock. A hard link never replaces a newer one that took the name meanwhile.
    match fs::hard_link(&moved, path) {
        Ok(()) => fs::remove_file(&moved),
        Err(_) if path.exists() => fs::remove_file(&moved),
        Err(_) => fs::rename(&moved, path),
    }
}

fn create(path: &Path, token: &str) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    let body = format!(
        r#"{{"pid":{},"token":"{token}","ts":{}}}"#,
        std::process::id(),
        now_ms()
    );
    let written = file.write_all(body.as_bytes());
    drop(file);
    if written.is_err() {
        let _ = fs::remove_file(path);
    }
    written
}

/// Whether a failed create means the lock is held. Windows also refuses the create while a released lock is still
/// pending delete; elsewhere a refusal is the folder's, and there is nothing to wait for.
fn held_by_someone(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::AlreadyExists
        || (cfg!(windows) && e.kind() == io::ErrorKind::PermissionDenied)
}

/// The one lock under which a standing answer is saved (`lucid-exec.json`, `lucid-egress.json`), shared with
/// `desktop/policy_lock.ts`: the group `policy-write` of `lucid_base::common_lock`, beside the file. It is taken
/// before a lock of [`lock`]. Both engines and several processes of each save there, so a load and the save after it
/// happen under it.
///
/// # Errors
/// The lock cannot be had: nothing may be written.
pub(crate) fn policy_write(file: &Path) -> io::Result<FileLock> {
    let folder = file
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    group_lock_no_link(folder, "policy-write", POLICY_WAIT)?.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::WouldBlock,
            "another LUCID is saving an answer",
        )
    })
}

/// Takes the lock of the store file `file`, creating its folder.
pub(crate) fn lock(file: &Path) -> io::Result<Held> {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    if let Some(folder) = file.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(folder)?;
    }
    let mut path = file.as_os_str().to_owned();
    path.push(".lock");
    let path = PathBuf::from(path);
    let token = format!(
        "{:08x}{:016x}{:08x}",
        std::process::id(),
        saturate(now_ms()),
        COUNT.fetch_add(1, Ordering::Relaxed)
    );
    let deadline = Instant::now() + WAIT;
    let mut pause = Duration::from_millis(10);
    loop {
        match create(&path, &token) {
            Ok(()) => return Ok(Held { path, token }),
            Err(e) if held_by_someone(&e) => {}
            Err(e) => return Err(e),
        }
        // A read that fails means the lock was released between our create and our read.
        let freed = read(&path).is_ok_and(|(raw, modified)| {
            is_stale(&raw, modified) && take_over(&path, &raw, &token).is_ok()
        });
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                format!("the lock {} is held", path.display()),
            ));
        }
        if !freed {
            thread::sleep(pause);
            pause = (pause * 2).min(Duration::from_millis(200));
        }
    }
}
