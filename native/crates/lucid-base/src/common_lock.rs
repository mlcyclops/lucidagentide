// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! One lock protocol for the Electron app, the Bun engine and the Rust app (`docs/parity/common-lock.md`; the
//! TypeScript side is `desktop/common_lock.ts`). Nothing calls this yet.
//!
//! The lock is an operating system lock on a file, so it ends with the process, however that ends: there is no stale
//! lock to clean up, and so no moment in which two launches both clean up and both win. TypeScript takes it through
//! `SQLite`, which locks fixed bytes of the file (`fcntl` on Linux and macOS, `LockFileEx` on Windows). This side locks
//! all bytes with the same call.
//!
//! - Never delete a lock file: a second file under the same name is a second lock.
//! - Never open a held lock file elsewhere in the holding process: on Linux and macOS closing it drops the lock.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// The app lock's file in the data folder.
pub const APP_LOCK: &str = "lucid-app.lock";
/// Where the holder of the app lock listens: `{"v":1,"port":..,"hello":..,"key":..}`. Only means something while the
/// lock is held.
pub const APP_ENDPOINT: &str = "lucid-app.endpoint";
/// How long the holder may take to greet, and a caller to send its arguments.
const ANSWER: Duration = Duration::from_secs(1);
/// Largest message with arguments.
const MESSAGE_MAX: usize = 64 * 1024;

/// A held lock on a file; dropping it, or the end of the process, releases it.
#[derive(Debug)]
pub struct FileLock {
    #[cfg_attr(windows, expect(dead_code, reason = "held for its lock only"))]
    file: Option<File>,
    #[cfg(unix)]
    id: (u64, u64),
}

/// The files this process has locked. `fcntl` locks belong to the process: a second one on the same file would succeed,
/// and closing that second file would drop the first.
#[cfg(unix)]
static HELD: std::sync::Mutex<Vec<(u64, u64)>> = std::sync::Mutex::new(Vec::new());

impl FileLock {
    /// One attempt. `None` when it is held, or when another process is just trying: callers retry, see [`group_lock`].
    ///
    /// # Errors
    /// The file cannot be created, opened or locked.
    ///
    /// # Panics
    /// Another thread panicked in here before.
    #[cfg(unix)]
    pub fn try_acquire(path: &Path) -> io::Result<Option<Self>> {
        use rustix::fs::{FlockOperation, fcntl_lock};
        use rustix::io::Errno;
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

        let mut held = HELD.lock().expect("lock poisoned");
        // Asked before opening: closing a second handle would drop the lock.
        if std::fs::metadata(path).is_ok_and(|m| held.contains(&(m.dev(), m.ino()))) {
            return Ok(None);
        }
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(path)?;
        match fcntl_lock(&file, FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => {}
            Err(Errno::AGAIN | Errno::ACCESS) => return Ok(None),
            Err(e) => return Err(e.into()),
        }
        let m = file.metadata()?;
        let id = (m.dev(), m.ino());
        held.push(id);
        Ok(Some(Self {
            file: Some(file),
            id,
        }))
    }

    /// One attempt. `None` when it is held, or when another process is just trying: callers retry, see [`group_lock`].
    ///
    /// # Errors
    /// The file cannot be created, opened or locked.
    #[cfg(windows)]
    pub fn try_acquire(path: &Path) -> io::Result<Option<Self>> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(Self { file: Some(file) })),
            Err(std::fs::TryLockError::WouldBlock) => Ok(None),
            Err(std::fs::TryLockError::Error(e)) => Err(e),
        }
    }
}

#[cfg(unix)]
impl Drop for FileLock {
    fn drop(&mut self) {
        // Closed while the list is locked, so nobody locks the file again between the two steps.
        if let Ok(mut held) = HELD.lock() {
            drop(self.file.take());
            held.retain(|id| *id != self.id);
        }
    }
}

/// A random pause, so that two processes trying at once do not keep refusing each other.
fn pause() {
    let mut b = [0_u8];
    let _ = getrandom::fill(&mut b);
    std::thread::sleep(Duration::from_millis(5 + u64::from(b[0] % 20)));
}

/// The writer lock of one group of files, or `None` when another process still holds it after `wait`: then do not
/// write. `folder` is where the files lie, so everybody who shares them meets at the same lock.
///
/// # Errors
/// `group` is not 1 to 64 of `a-z`, `0-9` and `-`, or the lock file cannot be created, opened or locked.
pub fn group_lock(folder: &Path, group: &str, wait: Duration) -> io::Result<Option<FileLock>> {
    let ok = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-';
    if !(1..=64).contains(&group.len()) || !group.bytes().all(ok) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("bad lock group name {group:?}"),
        ));
    }
    let dir = folder.join("locks");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{group}.lock"));
    let deadline = Instant::now() + wait;
    loop {
        let lock = FileLock::try_acquire(&path)?;
        if lock.is_some() || Instant::now() >= deadline {
            return Ok(lock);
        }
        pause();
    }
}

/// The outcome of asking for the app lock.
#[derive(Debug)]
#[expect(
    clippy::exhaustive_enums,
    reason = "a caller must decide about Held, not catch it with a wildcard"
)]
pub enum AppLock {
    /// This process is the app; keep the guard for the run.
    Primary(AppGuard),
    /// Another app holds the lock and has taken our arguments: quit.
    HandedOver,
    /// Another app holds the lock and did not answer in time: do not start, tell the user.
    Held,
}

/// The held app lock; dropping it stops listening and releases the lock.
#[derive(Debug)]
pub struct AppGuard {
    endpoint: PathBuf,
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    _lock: FileLock,
}

impl Drop for AppGuard {
    fn drop(&mut self) {
        // The lock goes last (a field): until then no other holder can have published an endpoint for us to delete.
        let _ = std::fs::remove_file(&self.endpoint);
        self.stop.store(true, Ordering::Release);
        // Wakes the listening thread, which then ends.
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_millis(100));
    }
}

/// Become the one app of `data_dir`, or hand `argv` to the one that is running. `on_second` gets the arguments of later
/// launches, on a background thread.
///
/// # Errors
/// `argv` is too long to hand over, or the folder, the lock file or the listener cannot be used.
pub fn app_lock<F: Fn(Vec<String>) + Send + 'static>(
    data_dir: &Path,
    argv: &[String],
    wait: Duration,
    on_second: F,
) -> io::Result<AppLock> {
    let message = json!({ "argv": argv }).to_string();
    if message.len() > MESSAGE_MAX {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "arguments too long to hand over",
        ));
    }
    std::fs::create_dir_all(data_dir)?;
    let path = data_dir.join(APP_LOCK);
    let endpoint = data_dir.join(APP_ENDPOINT);
    let deadline = Instant::now() + wait;
    loop {
        if let Some(lock) = FileLock::try_acquire(&path)? {
            return serve(lock, endpoint, on_second).map(AppLock::Primary);
        }
        // Any failure here means "no answer yet": the holder may be starting, ending or hanging.
        if hand_over(&endpoint, &message, deadline).is_ok() {
            return Ok(AppLock::HandedOver);
        }
        if Instant::now() >= deadline {
            return Ok(AppLock::Held);
        }
        pause();
    }
}

fn token() -> io::Result<String> {
    use std::fmt::Write as _;
    let mut raw = [0_u8; 32];
    getrandom::fill(&mut raw).map_err(io::Error::other)?;
    Ok(raw.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    }))
}

/// Compares without stopping at the first difference.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn serve<F: Fn(Vec<String>) + Send + 'static>(
    lock: FileLock,
    endpoint: PathBuf,
    on_second: F,
) -> io::Result<AppGuard> {
    // What a crashed holder left.
    match std::fs::remove_file(&endpoint) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let addr = listener.local_addr()?;
    let (hello, key) = (token()?, token()?);
    let text = json!({ "v": 1, "port": addr.port(), "hello": &hello, "key": &key }).to_string();
    crate::atomic_file::write_atomic(&endpoint, text.as_bytes())?;
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = Arc::clone(&stop);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            if stopped.load(Ordering::Acquire) {
                return;
            }
            let Ok(mut s) = stream else {
                // Out of file handles, say: do not spin.
                std::thread::sleep(Duration::from_millis(50));
                continue;
            };
            if let Ok(argv) = receive(&mut s, &hello, &key) {
                on_second(argv);
                let _ = s.write_all(b"ok\n");
            }
        }
    });
    Ok(AppGuard {
        endpoint,
        addr,
        stop,
        _lock: lock,
    })
}

/// The holder's half of a handover.
fn receive(s: &mut TcpStream, hello: &str, key: &str) -> io::Result<Vec<String>> {
    let deadline = Instant::now() + ANSWER;
    s.set_write_timeout(Some(ANSWER))?;
    s.write_all(format!("{hello}\n").as_bytes())?;
    let mut buf = Vec::new();
    let sent_key = read_line(s, &mut buf, key.len(), deadline)?;
    if !same(&sent_key, key.as_bytes()) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let message = read_line(s, &mut buf, MESSAGE_MAX, deadline)?;
    let message: Value = serde_json::from_slice(&message)?;
    message["argv"]
        .as_array()
        .and_then(|a| a.iter().map(|v| v.as_str().map(str::to_owned)).collect())
        .ok_or_else(|| io::ErrorKind::InvalidData.into())
}

/// The next line without its end, at most `max` bytes long; `buf` keeps what came after it.
fn read_line(
    s: &mut TcpStream,
    buf: &mut Vec<u8>,
    max: usize,
    deadline: Instant,
) -> io::Result<Vec<u8>> {
    let mut chunk = [0_u8; 4096];
    let mut seen = 0;
    loop {
        if let Some(n) = buf[seen..].iter().position(|&b| b == b'\n') {
            let rest = buf.split_off(seen + n + 1);
            let mut line = std::mem::replace(buf, rest);
            line.pop();
            return if line.len() > max {
                Err(io::ErrorKind::InvalidData.into())
            } else {
                Ok(line)
            };
        }
        seen = buf.len();
        if seen > max {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        // macOS refuses to set a timeout once the peer has closed; reads then return at once, so carry on.
        let _ = s.set_read_timeout(Some(left));
        match s.read(&mut chunk) {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
}

/// The caller's half: `Ok` once the holder has confirmed it took `message`.
fn hand_over(endpoint: &Path, message: &str, deadline: Instant) -> io::Result<()> {
    let to: Value = serde_json::from_slice(&std::fs::read(endpoint)?)?;
    let port = to["port"].as_u64().and_then(|p| u16::try_from(p).ok());
    let (Some(1), Some(port), Some(hello), Some(key)) = (
        to["v"].as_u64(),
        port,
        to["hello"].as_str(),
        to["key"].as_str(),
    ) else {
        return Err(io::ErrorKind::InvalidData.into());
    };
    let greet_by = deadline.min(Instant::now() + ANSWER);
    let left = greet_by.saturating_duration_since(Instant::now());
    // connect_timeout refuses zero.
    let left = left.max(Duration::from_millis(1));
    let mut s = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), left)?;
    s.set_write_timeout(Some(ANSWER))?;
    let mut buf = Vec::new();
    // The port may belong to a stranger by now: it learns nothing until it has shown the greeting from the file.
    if !same(
        &read_line(&mut s, &mut buf, hello.len(), greet_by)?,
        hello.as_bytes(),
    ) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    s.write_all(format!("{key}\n{message}\n").as_bytes())?;
    // Sent once, so wait for the answer to the end: a second try could deliver the arguments twice.
    if read_line(&mut s, &mut buf, 2, deadline)? == b"ok" {
        Ok(())
    } else {
        Err(io::ErrorKind::InvalidData.into())
    }
}
