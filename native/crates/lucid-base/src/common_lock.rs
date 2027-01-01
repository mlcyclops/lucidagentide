// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! One lock protocol for the Electron app, the Bun engine and the Rust app (`docs/parity/common-lock.md`; the
//! TypeScript side is `desktop/common_lock.ts`). The front door (`lucid-engine`) takes a group lock; nothing takes the app
//! lock yet.
//!
//! The lock is an operating system lock on a file, so it ends with the process, however that ends: there is no stale
//! lock to clean up, and so no moment in which two launches both clean up and both win. TypeScript takes it through
//! `SQLite`, which locks fixed bytes of the file (`fcntl` on Linux and macOS, `LockFileEx` on Windows). This side uses the
//! same call: on all bytes with `fcntl`, on those fixed bytes on Windows, where a lock also stops others from reading.
//! A group that several processes write safely together is also held shared ([`group_lock_shared`]), by a read lock on
//! the same bytes; only this side takes such a lock. It also tells its holder whether another one of its kind was there
//! ([`FileLock::joined`]), which a try of `SQLite` for the file never counts as.
//!
//! - Never delete a lock file: a second file under the same name is a second lock.
//! - Never open a held lock file elsewhere in the holding process.

use std::fmt;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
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
/// Largest address file worth reading; ours has about 170 bytes.
const ENDPOINT_MAX: u64 = 4096;
/// Connections that may be open without having shown the key. One more closes the oldest of them. A launch that has shown
/// the key does not count and is never closed for this: it would send its arguments again.
const CALLERS_MAX: usize = 32;

/// A held lock on a file; dropping it, or the end of the process, releases it.
#[derive(Debug)]
pub struct FileLock {
    file: Option<File>,
    joined: bool,
    #[cfg(unix)]
    id: (u64, u64),
}

/// Who may hold the lock at the same time.
#[derive(Debug, Clone, Copy)]
enum Holders {
    /// Nobody else.
    One,
    /// Others that take it in this way.
    Many,
}

/// The files this process has locked. `fcntl` locks belong to the process: a second one on the same file would succeed,
/// and closing that second file would drop the first.
#[cfg(unix)]
static HELD: Mutex<Vec<(u64, u64)>> = Mutex::new(Vec::new());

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
        Self::acquire(path, Holders::One, open)
    }

    #[cfg(unix)]
    fn acquire(
        path: &Path,
        holders: Holders,
        open: impl FnOnce(&Path) -> io::Result<File>,
    ) -> io::Result<Option<Self>> {
        use rustix::fs::{FlockOperation, fcntl_lock};
        use rustix::io::Errno;
        use std::os::unix::fs::MetadataExt;

        let mut held = HELD.lock().expect("lock poisoned");
        // Asked before opening: closing a second handle would drop the lock.
        if std::fs::metadata(path).is_ok_and(|m| held.contains(&(m.dev(), m.ino()))) {
            return Ok(None);
        }
        let file = open(path)?;
        let m = file.metadata()?;
        if !m.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the lock file is not a regular file",
            ));
        }
        let lock = match holders {
            Holders::One => FlockOperation::NonBlockingLockExclusive,
            Holders::Many => FlockOperation::NonBlockingLockShared,
        };
        match fcntl_lock(&file, lock) {
            Ok(()) => {}
            Err(Errno::AGAIN | Errno::ACCESS) => return Ok(None),
            Err(e) => return Err(e.into()),
        }
        // Asked with the lock held: a holder that is there now has had it since before this one took it.
        let joined = matches!(holders, Holders::Many) && another_has_the_first_byte(&file)?;
        let id = (m.dev(), m.ino());
        held.push(id);
        Ok(Some(Self {
            file: Some(file),
            joined,
            id,
        }))
    }

    /// One attempt. `None` when it is held, or when another process is just trying: callers retry, see [`group_lock`].
    ///
    /// # Errors
    /// The file cannot be created, opened or locked.
    #[cfg(windows)]
    pub fn try_acquire(path: &Path) -> io::Result<Option<Self>> {
        Self::acquire(path, Holders::One)
    }

    #[cfg(windows)]
    fn acquire(path: &Path, holders: Holders) -> io::Result<Option<Self>> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        if !lock_bytes(&file, SQLITE_BYTES, holders)? {
            return Ok(None);
        }
        // From here on, dropping it unlocks.
        let mut lock = Self {
            file: Some(file),
            joined: false,
        };
        if let (Holders::Many, Some(file)) = (holders, &lock.file) {
            let Some(joined) = join(file)? else {
                return Ok(None);
            };
            lock.joined = joined;
        }
        Ok(Some(lock))
    }

    /// For a lock of [`group_lock_shared`]: whether another one held the group shared when this one took it, and so has
    /// held it since before. False for every other lock.
    #[must_use]
    pub fn joined(&self) -> bool {
        self.joined
    }
}

/// Whether another process has a lock on the first byte of the file. `SQLite` never locks that one, so such a holder is
/// no try of `desktop/common_lock.ts`: it has locked all bytes, as this side does.
#[cfg(unix)]
fn another_has_the_first_byte(file: &File) -> io::Result<bool> {
    use rustix::process::{Flock, FlockType, fcntl_getlk};

    let alone = Flock {
        start: 0,
        length: 1,
        ..Flock::from(FlockType::WriteLock)
    };
    Ok(fcntl_getlk(file, &alone)?.is_some())
}

#[cfg(unix)]
fn open(path: &Path) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(path)
}

/// Bytes of a file, from an offset on, that are locked together.
#[cfg(windows)]
#[derive(Debug, Clone, Copy)]
struct Bytes {
    from: u32,
    count: u32,
}

/// The bytes `SQLite` uses for its own locks: `PENDING_BYTE` and the 511 after it. Not the whole file: Windows would then
/// refuse `SQLite` the read of the header with which it opens the file.
#[cfg(windows)]
const SQLITE_BYTES: Bytes = Bytes {
    from: 0x4000_0000,
    count: 512,
};

/// The byte after them, which `SQLite` never locks. Every holder of a shared lock locks it as well, so it shows the next
/// one that somebody is there.
#[cfg(windows)]
const HOLDERS_BYTE: Bytes = Bytes {
    from: 0x4000_0200,
    count: 1,
};

#[cfg(windows)]
impl Bytes {
    fn at(self) -> windows_sys::Win32::System::IO::OVERLAPPED {
        use windows_sys::Win32::System::IO::{OVERLAPPED, OVERLAPPED_0, OVERLAPPED_0_0};
        OVERLAPPED {
            Anonymous: OVERLAPPED_0 {
                Anonymous: OVERLAPPED_0_0 {
                    Offset: self.from,
                    OffsetHigh: 0,
                },
            },
            ..OVERLAPPED::default()
        }
    }
}

#[cfg(windows)]
impl Drop for FileLock {
    /// Windows frees the locks of a file that is closed when it finds the time; said explicitly, it is now.
    fn drop(&mut self) {
        if let Some(file) = &self.file {
            // The holder's byte first: who finds it locked knows that the group is too. An exclusive lock has none.
            unlock_bytes(file, HOLDERS_BYTE);
            unlock_bytes(file, SQLITE_BYTES);
        }
    }
}

#[cfg(windows)]
fn unlock_bytes(file: &File, bytes: Bytes) {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::UnlockFileEx;
    let mut at = bytes.at();
    // SAFETY: as in `lock_bytes`.
    let _ = unsafe { UnlockFileEx(file.as_raw_handle(), 0, bytes.count, 0, &raw mut at) };
}

/// For a shared lock: locks the holder's byte, and says whether another holder had it. `None` when one is just asking.
#[cfg(windows)]
fn join(file: &File) -> io::Result<Option<bool>> {
    // Only a lock somebody else has on it stands in the way of a try to have it alone.
    let alone = lock_bytes(file, HOLDERS_BYTE, Holders::One)?;
    if alone {
        unlock_bytes(file, HOLDERS_BYTE);
    }
    Ok(lock_bytes(file, HOLDERS_BYTE, Holders::Many)?.then_some(!alone))
}

/// Locks `bytes` of the file; false when they are taken.
#[cfg(windows)]
fn lock_bytes(file: &File, bytes: Bytes, holders: Holders) -> io::Result<bool> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{ERROR_IO_PENDING, ERROR_LOCK_VIOLATION};
    use windows_sys::Win32::Storage::FileSystem::{
        LOCKFILE_EXCLUSIVE_LOCK, LOCKFILE_FAIL_IMMEDIATELY, LockFileEx,
    };

    let mut at = bytes.at();
    let flags = match holders {
        Holders::One => LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY,
        Holders::Many => LOCKFILE_FAIL_IMMEDIATELY,
    };
    // SAFETY: the handle is open for as long as `file` is borrowed, and was opened without FILE_FLAG_OVERLAPPED, so the
    // call is over when it returns and nothing keeps the pointer to `at`.
    let ok = unsafe { LockFileEx(file.as_raw_handle(), flags, 0, bytes.count, 0, &raw mut at) };
    if ok != 0 {
        return Ok(true);
    }
    let e = io::Error::last_os_error();
    match e.raw_os_error().map(i32::cast_unsigned) {
        Some(ERROR_LOCK_VIOLATION | ERROR_IO_PENDING) => Ok(false),
        _ => Err(e),
    }
}

#[cfg(unix)]
impl Drop for FileLock {
    /// A `fcntl` lock belongs to this process alone: a program that is being started has a copy of the file,
    /// not of the lock, so closing is enough.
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

#[cfg(unix)]
fn shut(path: &Path) {
    use std::fs::{Permissions, metadata, set_permissions};
    use std::os::unix::fs::PermissionsExt as _;
    if metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o777 != 0) {
        // A file system that refuses does not stop the start.
        let _ = set_permissions(path, Permissions::from_mode(0o000));
    }
}

/// Takes the lock file of `group` its access rights again, for the holder. Opens nothing, so the lock stays. Nothing to
/// do on Windows.
pub fn shut_group_file(folder: &Path, group: &str) {
    #[cfg(unix)]
    shut(&group_file(folder, group));
    #[cfg(windows)]
    let _ = (folder, group);
}

fn group_file(folder: &Path, group: &str) -> PathBuf {
    folder.join("locks").join(format!("{group}.lock"))
}

/// Why one attempt on a group's lock file brought no answer.
struct Refused {
    error: io::Error,
    /// Shown to be another try's doing: somebody shut the file between our giving it its rights and the open.
    crossed: bool,
}

/// One attempt on a group's lock file. The file has no access rights except while somebody opens it for its lock: the
/// holder must not open it a second time, and like this it cannot.
#[cfg(unix)]
fn try_group(path: &Path, holders: Holders) -> Result<Option<FileLock>, Refused> {
    use std::fs::{Permissions, metadata, set_permissions};
    use std::os::unix::fs::PermissionsExt as _;

    let rights = |path: &Path| metadata(path).map(|m| m.permissions().mode() & 0o777);
    let mut crossed = false;
    // Nothing waits in here, which keeps the moment short.
    FileLock::acquire(path, holders, |path| {
        let had_rights = match rights(path) {
            // The open says why it does not work.
            Ok(0) => set_permissions(path, Permissions::from_mode(0o600)).is_ok(),
            looked => looked.is_ok(),
        };
        #[cfg(test)]
        tests::another_try(path);
        let file = open(path);
        // Asked before our own shut.
        crossed = had_rights
            && matches!(&file, Err(e) if e.kind() == io::ErrorKind::PermissionDenied)
            && matches!(rights(path), Ok(0));
        shut(path);
        file
    })
    .map_err(|error| Refused { error, crossed })
}

/// One attempt on a group's lock file. Windows ties a lock to its handle and has no such rights to cross.
#[cfg(windows)]
fn try_group(path: &Path, holders: Holders) -> Result<Option<FileLock>, Refused> {
    FileLock::acquire(path, holders).map_err(|error| Refused {
        error,
        crossed: false,
    })
}

/// A refusal that comes back for this long, with no answer and no crossed try in between, is real. After the deadline,
/// crossed tries go on for at most as long.
const ERRORS: Duration = Duration::from_millis(250);

/// The writer lock of one group of files, or `None` when another process still holds it, or still tries for it, after
/// `wait`: then do not write. `folder` is where the files lie, so everybody who shares them meets at the same lock.
///
/// # Errors
/// `group` is not 1 to 64 of `a-z`, `0-9` and `-`, or the lock file cannot be created, opened or locked.
pub fn group_lock(folder: &Path, group: &str, wait: Duration) -> io::Result<Option<FileLock>> {
    wait_for_group(folder, group, Holders::One, wait)
}

/// [`group_lock`] for a folder that somebody else may write too, such as one an agent writes: a `locks` folder or lock
/// file that is a link is refused before it is opened.
///
/// # Errors
/// `locks` or the lock file is a link, or as [`group_lock`].
pub fn group_lock_no_link(
    folder: &Path,
    group: &str,
    wait: Duration,
) -> io::Result<Option<FileLock>> {
    let linked = |p: &Path| p.symlink_metadata().is_ok_and(|m| m.is_symlink());
    if linked(&folder.join("locks")) || linked(&group_file(folder, group)) {
        return Err(io::Error::other("the lock path is a link"));
    }
    group_lock(folder, group, wait)
}

/// [`group_lock`] for a group that several processes write safely together: any number of them hold it at once, and
/// while one does, every [`group_lock`] is refused, that of `desktop/common_lock.ts` included. `None` when somebody
/// still holds it alone after `wait`. On Linux and macOS a process holds each file once: a second try of the holder
/// gets `None`.
///
/// # Errors
/// As [`group_lock`].
pub fn group_lock_shared(
    folder: &Path,
    group: &str,
    wait: Duration,
) -> io::Result<Option<FileLock>> {
    wait_for_group(folder, group, Holders::Many, wait)
}

fn wait_for_group(
    folder: &Path,
    group: &str,
    holders: Holders,
    wait: Duration,
) -> io::Result<Option<FileLock>> {
    let ok = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-';
    if !(1..=64).contains(&group.len()) || !group.bytes().all(ok) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("bad lock group name {group:?}"),
        ));
    }
    std::fs::create_dir_all(folder.join("locks"))?;
    let path = group_file(folder, group);
    let deadline = Instant::now() + wait;
    let mut errors_since = None;
    loop {
        match try_group(&path, holders) {
            Ok(lock) if lock.is_some() || Instant::now() >= deadline => return Ok(lock),
            // Somebody else is at the lock, and may not have it yet.
            Err(Refused { crossed: true, .. }) if Instant::now() >= deadline + ERRORS => {
                return Ok(None);
            }
            Ok(_) | Err(Refused { crossed: true, .. }) => errors_since = None,
            Err(Refused { error, .. })
                if errors_since.get_or_insert_with(Instant::now).elapsed() >= ERRORS =>
            {
                return Err(error);
            }
            Err(_) => {}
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

/// The held app lock; dropping it stops listening and releases the lock. An `on_second` that is running at that moment
/// is not waited for, and its caller gets no answer.
#[derive(Debug)]
pub struct AppGuard {
    // Before the lock: until that goes, nobody else can publish an address in this folder.
    serving: io::Result<Serving>,
    _lock: FileLock,
}

impl AppGuard {
    /// Why later launches cannot hand over: the address could not be published, on a full disk say. This process is the
    /// app all the same, and a later launch gets [`AppLock::Held`].
    #[must_use]
    pub fn unreachable(&self) -> Option<&io::Error> {
        self.serving.as_ref().err()
    }
}

struct Caller {
    id: u64,
    stream: Arc<TcpStream>,
    /// It has shown the key.
    known: bool,
}

/// The open connections, and whether the holder has let go.
#[derive(Default)]
struct Callers {
    stopped: bool,
    next_id: u64,
    open: Vec<Caller>,
}

struct Serving {
    endpoint: PathBuf,
    /// What we wrote there.
    text: String,
    addr: SocketAddr,
    callers: Arc<Mutex<Callers>>,
}

/// Without the tokens: they must not get into a log.
impl fmt::Debug for Serving {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Serving")
            .field("endpoint", &self.endpoint)
            .finish_non_exhaustive()
    }
}

impl Drop for Serving {
    fn drop(&mut self) {
        // Only our own: in a folder that was replaced it belongs to the next holder.
        if read_endpoint(&self.endpoint).is_ok_and(|t| t == self.text.as_bytes()) {
            let _ = std::fs::remove_file(&self.endpoint);
        }
        let mut callers = lock(&self.callers);
        callers.stopped = true;
        for c in callers.open.drain(..) {
            let _ = c.stream.shutdown(Shutdown::Both);
        }
        drop(callers);
        // Wakes the listening thread, which then ends.
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_millis(100));
    }
}

/// No code panics while it holds one of our locks, so a poisoned one is still sound.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Become the one app of `data_dir`, or hand `argv` to the one that is running.
///
/// `on_second` gets the arguments of later launches, one at a time on a background thread, and returns whether it took
/// them. It only puts them in a queue and returns at once: a launch whose time runs out while it waits gets
/// [`AppLock::Held`] although its arguments are still used. On false (still starting, already quitting) or a panic the
/// later launch gets no answer and tries again until its time is up, so it takes over if this process ends meanwhile.
///
/// # Errors
/// The folder or the lock file cannot be used, or another app holds the lock and `argv` is too long to hand over.
pub fn app_lock<F: Fn(Vec<String>) -> bool + Send + 'static>(
    data_dir: &Path,
    argv: &[String],
    wait: Duration,
    on_second: F,
) -> io::Result<AppLock> {
    let message = json!({ "argv": argv }).to_string();
    std::fs::create_dir_all(data_dir)?;
    let path = data_dir.join(APP_LOCK);
    let endpoint = data_dir.join(APP_ENDPOINT);
    let deadline = Instant::now() + wait;
    loop {
        if let Some(lock) = FileLock::try_acquire(&path)? {
            return Ok(AppLock::Primary(AppGuard {
                serving: serve(endpoint, on_second),
                _lock: lock,
            }));
        }
        let fits = message.len() <= MESSAGE_MAX;
        // Any failure here means "no answer yet": the holder may be starting, ending or hanging.
        if fits && hand_over(&endpoint, &message, deadline).is_ok() {
            return Ok(AppLock::HandedOver);
        }
        if Instant::now() >= deadline {
            return if fits {
                Ok(AppLock::Held)
            } else {
                Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "arguments too long to hand over",
                ))
            };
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

/// Listens for later launches and publishes the address.
fn serve<F: Fn(Vec<String>) -> bool + Send + 'static>(
    endpoint: PathBuf,
    on_second: F,
) -> io::Result<Serving> {
    // What a crashed holder left. If it cannot go, publishing fails too or replaces it.
    let _ = std::fs::remove_file(&endpoint);
    remove_old_temp_files(&endpoint);
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let addr = listener.local_addr()?;
    let (hello, key) = (token()?, token()?);
    let text = json!({ "v": 1, "port": addr.port(), "hello": &hello, "key": &key }).to_string();
    let callers = Arc::new(Mutex::new(Callers::default()));
    let to = Arc::new(Holder {
        hello,
        key,
        callers: Arc::clone(&callers),
        on_second: Mutex::new(on_second),
    });
    std::thread::Builder::new().spawn(move || listen(&listener, &to))?;
    // Dropped on failure, which ends the thread.
    let serving = Serving {
        endpoint,
        text,
        addr,
        callers,
    };
    crate::atomic_file::write_atomic(&serving.endpoint, serving.text.as_bytes())?;
    Ok(serving)
}

/// Deletes what holders that were killed while they wrote their address left behind. Only the holder of the lock writes
/// such files, so none of them is in use.
fn remove_old_temp_files(endpoint: &Path) {
    let Some(files) = endpoint.parent().and_then(|d| std::fs::read_dir(d).ok()) else {
        return;
    };
    for file in files.flatten() {
        let name = file.file_name();
        let name = name.as_encoded_bytes();
        if name
            .strip_prefix(APP_ENDPOINT.as_bytes())
            .is_some_and(|rest| rest.starts_with(b".") && rest.ends_with(b".tmp"))
        {
            let _ = std::fs::remove_file(file.path());
        }
    }
}

/// What the threads that answer share.
struct Holder<F> {
    hello: String,
    key: String,
    callers: Arc<Mutex<Callers>>,
    on_second: Mutex<F>,
}

/// Answers each connection on its own thread until the holder lets go.
fn listen<F: Fn(Vec<String>) -> bool + Send + 'static>(
    listener: &TcpListener,
    holder: &Arc<Holder<F>>,
) {
    for stream in listener.incoming() {
        let mut callers = lock(&holder.callers);
        if callers.stopped {
            return;
        }
        let Ok(s) = stream.map(Arc::new) else {
            drop(callers);
            // Out of file handles, say: do not spin.
            std::thread::sleep(Duration::from_millis(50));
            continue;
        };
        if callers.open.iter().filter(|c| !c.known).count() >= CALLERS_MAX
            && let Some(oldest) = callers.open.iter().position(|c| !c.known)
        {
            let _ = callers.open.remove(oldest).stream.shutdown(Shutdown::Both);
        }
        let id = callers.next_id;
        callers.next_id += 1;
        callers.open.push(Caller {
            id,
            stream: Arc::clone(&s),
            known: false,
        });
        drop(callers);
        let on_thread = Arc::clone(holder);
        let started = std::thread::Builder::new().spawn(move || {
            answer(&s, id, &on_thread);
            lock(&on_thread.callers).open.retain(|c| c.id != id);
        });
        if started.is_err() {
            lock(&holder.callers).open.retain(|c| c.id != id);
        }
    }
}

/// Takes one launch's arguments and says `ok`, unless they were refused or the holder has let go.
fn answer<F: Fn(Vec<String>) -> bool>(mut s: &TcpStream, id: u64, holder: &Holder<F>) {
    // False once the limit or the release has closed it: then nothing it sent counts, and it tries again.
    let admit = || {
        let mut callers = lock(&holder.callers);
        let caller = callers.open.iter_mut().find(|c| c.id == id);
        caller.map(|c| c.known = true).is_some()
    };
    let Ok(argv) = receive(s, &holder.hello, &holder.key, admit) else {
        return;
    };
    let on_second = lock(&holder.on_second);
    // Not held during the call, which may drop the guard.
    if lock(&holder.callers).stopped {
        return;
    }
    let taken = catch_unwind(AssertUnwindSafe(|| on_second(argv))).unwrap_or(false);
    drop(on_second);
    let callers = lock(&holder.callers);
    if taken && !callers.stopped {
        let _ = s.write_all(b"ok\n");
    }
}

/// The holder's half of a handover. `admit` is asked once the caller has shown the key.
fn receive(
    mut s: &TcpStream,
    hello: &str,
    key: &str,
    admit: impl FnOnce() -> bool,
) -> io::Result<Vec<String>> {
    let deadline = Instant::now() + ANSWER;
    s.set_write_timeout(Some(ANSWER))?;
    s.write_all(format!("{hello}\n").as_bytes())?;
    let mut buf = Vec::new();
    let sent_key = read_line(s, &mut buf, key.len(), deadline)?;
    if !same(&sent_key, key.as_bytes()) || !admit() {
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
    mut s: &TcpStream,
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

/// The address file: a small regular file, or an error. Never waits, whatever lies there.
fn read_endpoint(path: &Path) -> io::Result<Vec<u8>> {
    let mut open = OpenOptions::new();
    open.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(
        &mut open,
        // A pipe without a writer would block the open.
        rustix::fs::OFlags::NONBLOCK.bits().cast_signed(),
    );
    let file = open.open(path)?;
    let mut text = Vec::new();
    if file.metadata()?.is_file() {
        file.take(ENDPOINT_MAX + 1).read_to_end(&mut text)?;
    }
    if text.is_empty() || u64::try_from(text.len()).is_ok_and(|n| n > ENDPOINT_MAX) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(text)
}

/// The caller's half: `Ok` once the holder has confirmed it took `message`.
fn hand_over(endpoint: &Path, message: &str, deadline: Instant) -> io::Result<()> {
    let to: Value = serde_json::from_slice(&read_endpoint(endpoint)?)?;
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
    let mut s = &TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), left)?;
    s.set_write_timeout(Some(ANSWER))?;
    let mut buf = Vec::new();
    // The port may belong to a stranger by now: it learns nothing unless it shows the greeting from the file.
    if !same(
        &read_line(s, &mut buf, hello.len(), greet_by)?,
        hello.as_bytes(),
    ) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    s.write_all(format!("{key}\n{message}\n").as_bytes())?;
    // Sent once, so wait for the answer to the end: a second try could deliver the arguments twice.
    if read_line(s, &mut buf, 2, deadline)? == b"ok" {
        Ok(())
    } else {
        Err(io::ErrorKind::InvalidData.into())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::cell::Cell;

    use super::*;

    thread_local! {
        /// Until when the tries of this thread are crossed.
        static CROSSED_UNTIL: Cell<Option<Instant>> = const { Cell::new(None) };
    }

    /// Where another try can come in, between our giving a group's file its rights and our open: it shuts the file.
    pub(super) fn another_try(path: &Path) {
        if CROSSED_UNTIL.get().is_some_and(|end| Instant::now() < end) {
            shut(path);
        }
    }

    /// A crossed try is no error: the lock comes once the others stop (700 ms here), and a caller that does not wait
    /// hears "held" although they never do.
    #[test]
    fn a_try_that_others_cross_is_no_error() {
        let folder = std::env::temp_dir().join(format!("lcr-{}", std::process::id()));
        let tried = |wait, crossed| {
            let began = Instant::now();
            CROSSED_UNTIL.set(Some(began + crossed));
            let got = group_lock(&folder, "x", wait);
            (got, began.elapsed())
        };
        let made = group_lock(&folder, "x", Duration::ZERO).expect("the file is made");
        assert!(made.is_some());
        drop(made);
        if File::open(group_file(&folder, "x")).is_ok() {
            // This user opens a file without access rights, so no try can be crossed.
            std::fs::remove_dir_all(&folder).expect("it is ours");
            return;
        }
        let (got, took) = tried(Duration::from_secs(5), Duration::from_millis(700));
        assert!(got.expect("no error").is_some(), "free after {took:?}");
        assert!(took >= Duration::from_millis(700), "{took:?}");
        let (got, took) = tried(Duration::ZERO, Duration::from_secs(60));
        assert!(matches!(got, Ok(None)), "{got:?}");
        assert!(took >= ERRORS && took < Duration::from_secs(10), "{took:?}");
        std::fs::remove_dir_all(&folder).expect("it is ours");
    }
}
