// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Ending what our agents leave with omp's helper when the app closes.
//!
//! omp starts one helper per user (`__omp_worker_daemon`, omp's `src/daemon`) and runs in it what its sessions share:
//! language servers, tool servers, named services. The helper is detached on purpose, because every omp of the user has
//! the same one: a second LUCID, a held lane, omp in a terminal. It ends by itself once nobody is connected and nothing
//! runs in it, but it keeps a language server for five minutes after its last user.
//!
//! So no process is ended here. The helper is asked, over its own protocol, to stop exactly the units that had a user
//! when the close began and have none after our agents have ended. A unit somebody still holds, one that was already
//! without a user, and one that is to stay, from its start or since then, are left alone. [`IDLE_GRACE`] makes the
//! helper leave a second after its last user, whoever that is.
//!
//! The helper tells how many users a unit has and not who they are. So a unit whose last other user leaves during the
//! close is stopped too, and so is one that somebody takes between the last look and the stop: omp starts it again for
//! its next user.
//!
//! Everything here is best effort: without an answer the helper ends on its own terms.

use std::collections::HashSet;
use std::ffi::OsString;
use std::io::{self, BufRead as _, BufReader, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{Value, json};

/// The variable that tells a helper how many ms to stay without a connection and without a unit, and its value. Our
/// agents hand it to the helper they start. Shorter, and the helper would be gone between two commands at the begin of
/// a session, where the next one then waits about a second for a new helper.
pub const IDLE_GRACE: (&str, &str) = ("OMP_DAEMON_IDLE_GRACE_MS", "1000");

/// The control protocol's version (`DAEMON_PROTOCOL_VERSION`). A helper that speaks another one refuses the hello.
const PROTOCOL: u32 = 1;
/// The longest line omp itself accepts.
const LONGEST_LINE: u64 = 16 * 1024 * 1024;
/// How long the first look may take. A helper that is there answers in milliseconds, on a busy machine in some hundred.
const LOOK: Duration = Duration::from_secs(1);
/// Between two looks while the last users leave.
const AGAIN: Duration = Duration::from_millis(25);
/// How long a unit may take to end when asked, before the helper kills it.
const STOP_MS: u32 = 1_000;

#[cfg(unix)]
type Stream = std::os::unix::net::UnixStream;
#[cfg(windows)]
type Stream = std::fs::File;

/// The folders of the helpers our agents use, by omp's own rule. `get` reads an environment variable. None on Windows:
/// our agents have no orderly end there yet, and only after one is it known what they have left.
pub fn folders(get: impl Fn(&str) -> Option<OsString>, home: &Path) -> Vec<PathBuf> {
    if cfg!(windows) {
        return Vec::new();
    }
    let set = |name| get(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(dir) = set("OMP_DAEMON_DIR") {
        return vec![dir];
    }
    let base = home.join(set("PI_CONFIG_DIR").unwrap_or_else(|| ".omp".into()));
    let state = set("XDG_STATE_HOME").map(|d| d.join("omp"));
    let state = state.filter(|d| d.exists()).unwrap_or(base);
    vec![state.join("run").join("daemon")]
}

/// How long to wait for the users of the units to leave.
#[derive(Debug, Clone, Copy)]
#[expect(clippy::exhaustive_structs, reason = "two limits")]
pub struct Patience {
    /// So many looks in a row at a unit that keeps its user mean that this is somebody else. Looks and no time: a helper on
    /// a busy machine learns late that an agent has ended, and answers late as well.
    pub looks: u32,
    /// The end in any case.
    pub limit: Duration,
}

/// The helpers as they were when the close began.
#[derive(Debug)]
pub struct OmpHelpers(Vec<Watched>);

#[derive(Debug)]
struct Watched {
    /// Takes how long to wait for the units' users to leave. Dropped without that, the thread ends.
    settle: Sender<Patience>,
    done: Receiver<()>,
}

impl OmpHelpers {
    /// Looks which units have a user. To be called before our agents are ended. Takes a second at most, and nothing
    /// where no helper runs.
    pub fn look(folders: Vec<PathBuf>) -> Self {
        let until = Instant::now() + LOOK;
        let started: Vec<_> = folders
            .into_iter()
            .map(|folder| {
                let (settle, asked) = channel();
                let (tell, done) = channel();
                // A pipe on Windows has no time limits, so it is the thread that is given up.
                thread::spawn(move || {
                    // No helper, or one that does not answer as expected, has nothing to settle.
                    let _ = work(&folder, &asked, &tell);
                });
                Watched { settle, done }
            })
            .collect();
        let looked = |w: &Watched| {
            let left = until.saturating_duration_since(Instant::now());
            w.done.recv_timeout(left).is_ok()
        };
        Self(started.into_iter().filter(looked).collect())
    }

    /// Has the units stopped that lose their last user. To be called when our agents have been told to end.
    pub fn settle(self, patience: Patience) {
        let until = Instant::now() + patience.limit;
        for w in &self.0 {
            // A helper that has gone meanwhile needs nothing.
            let _ = w.settle.send(patience);
        }
        for w in &self.0 {
            let left = until.saturating_duration_since(Instant::now());
            // Late is as good as done: what was asked goes on without us.
            let _: Result<(), RecvTimeoutError> = w.done.recv_timeout(left);
        }
    }
}

/// One helper, from the first look to the last.
fn work(folder: &Path, settle: &Receiver<Patience>, tell: &Sender<()>) -> io::Result<()> {
    let mut link = Link::open(folder)?;
    // The units with a user that nobody was asked to stop yet.
    let mut used = HashSet::new();
    note(&mut used, &link.units()?);
    // Nobody listens any more when the look took too long; then nobody asks to settle either.
    let _ = tell.send(());
    let Ok(Patience { looks, limit }) = settle.recv() else {
        return Ok(());
    };
    let until = Instant::now() + limit;
    // Those without a user at the look before. Two such looks in a row count: a user between two connections is not gone.
    let mut left = HashSet::new();
    let mut in_vain = 0;
    while Instant::now() < until {
        let units = link.units()?;
        // One that an agent took in its last moment counts as well.
        note(&mut used, &units);
        used.retain(|id| units.iter().any(|u| u.id == *id && u.goes_with_its_users()));
        in_vain += 1;
        let mut free = HashSet::new();
        for unit in units.iter().filter(|u| u.leases == 0) {
            if !used.contains(&unit.id) {
                continue;
            }
            if left.contains(&unit.id) {
                // It goes on when we are gone.
                link.stop(unit)?;
                used.remove(&unit.id);
                in_vain = 0;
            } else {
                free.insert(unit.id.clone());
            }
        }
        // Not right after a stop: the answer to one more look says that it has arrived.
        let nobody_left = used.is_empty() && in_vain > 0;
        if nobody_left || (in_vain >= looks && free.is_empty()) {
            break;
        }
        left = free;
        thread::sleep(AGAIN);
    }
    let _ = tell.send(());
    Ok(())
}

/// Adds the units that live as long as somebody holds them and are held now.
fn note(used: &mut HashSet<String>, units: &[Unit]) {
    let held = |u: &&Unit| u.leases > 0 && u.goes_with_its_users();
    used.extend(units.iter().filter(held).map(|u| u.id.clone()));
}

/// What is read of a unit (`UnitSnapshot`, omp's `src/daemon/daemon-types.ts`).
#[derive(Debug, Deserialize)]
struct Unit {
    id: String,
    generation: String,
    state: String,
    leases: u32,
    policy: Policy,
}

#[derive(Debug, Deserialize)]
struct Policy {
    hold: String,
}

impl Unit {
    /// It runs, and only as long as somebody holds it. omp can change the second at any time.
    fn goes_with_its_users(&self) -> bool {
        self.policy.hold == "leases" && self.state != "exited" && self.state != "failed"
    }
}

/// A connection to a helper.
struct Link {
    stream: BufReader<Stream>,
    asked: u32,
}

impl Link {
    fn open(folder: &Path) -> io::Result<Self> {
        let token = token(folder)?;
        let at = endpoint(folder)?;
        #[cfg(unix)]
        let stream = connect(&at, user())?;
        #[cfg(windows)]
        let stream = connect(&at)?;
        let mut link = Self {
            stream: BufReader::new(stream),
            asked: 0,
        };
        let client = json!({ "pid": std::process::id(), "build": "lucid", "exe": [] });
        link.write(&json!({ "v": PROTOCOL, "token": token, "client": client }))?;
        let welcome = link.read()?;
        if welcome.get("daemon").is_some() && welcome["v"] == PROTOCOL {
            Ok(link)
        } else {
            Err(io::ErrorKind::InvalidData.into())
        }
    }

    fn write(&mut self, line: &Value) -> io::Result<()> {
        self.stream
            .get_mut()
            .write_all(format!("{line}\n").as_bytes())
    }

    fn read(&mut self) -> io::Result<Value> {
        let mut line = Vec::new();
        (&mut self.stream)
            .take(LONGEST_LINE)
            .read_until(b'\n', &mut line)?;
        if line.last() != Some(&b'\n') {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        Ok(serde_json::from_slice(&line)?)
    }

    /// Sends a request and gives its number.
    fn ask(&mut self, mut request: Value) -> io::Result<String> {
        self.asked += 1;
        let id = self.asked.to_string();
        request["id"] = json!(id);
        self.write(&request)?;
        Ok(id)
    }

    fn units(&mut self) -> io::Result<Vec<Unit>> {
        let id = self.ask(json!({ "op": "list" }))?;
        loop {
            // Answers to a stop come in between, when the unit has ended.
            let mut answer = self.read()?;
            if answer["id"] == id {
                return Ok(serde_json::from_value(answer["result"]["units"].take())?);
            }
        }
    }

    /// Asks for the end of this run of `unit`. It goes on when nobody waits for the answer.
    fn stop(&mut self, unit: &Unit) -> io::Result<()> {
        let Unit { id, generation, .. } = unit;
        self.ask(
            json!({ "op": "stop", "unit": id, "generation": generation, "timeoutMs": STOP_MS }),
        )?;
        Ok(())
    }
}

/// What the helper of `folder` knows its clients by: a regular file with 64 hexadecimal characters.
fn token(folder: &Path) -> io::Result<String> {
    let mut how = std::fs::OpenOptions::new();
    how.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        // A pipe is opened without waiting for its other end.
        how.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = how.open(folder.join("token"))?;
    if !file.metadata()?.is_file() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut text = String::new();
    file.take(4096).read_to_string(&mut text)?;
    let token = text.trim();
    if token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(token.to_owned())
    } else {
        Err(io::ErrorKind::InvalidData.into())
    }
}

/// The user this program runs as.
#[cfg(unix)]
fn user() -> u32 {
    // SAFETY: the call takes nothing and cannot fail.
    unsafe { libc::geteuid() }
}

/// Connects to a helper that runs as `user`.
#[cfg(unix)]
fn connect(endpoint: &str, user: u32) -> io::Result<Stream> {
    let stream = Stream::connect(endpoint)?;
    if peer(&stream)? == user {
        Ok(stream)
    } else {
        Err(io::ErrorKind::PermissionDenied.into())
    }
}

/// The user at the other end.
#[cfg(target_os = "linux")]
fn peer(stream: &Stream) -> io::Result<u32> {
    let peer = rustix::net::sockopt::socket_peercred(stream)?;
    Ok(peer.uid.as_raw())
}

/// The user at the other end.
#[cfg(all(unix, not(target_os = "linux")))]
fn peer(stream: &Stream) -> io::Result<u32> {
    use std::os::fd::AsRawFd as _;
    let (mut user, mut group) = (0, 0);
    // SAFETY: the socket is open, and both numbers may be written to.
    if unsafe { libc::getpeereid(stream.as_raw_fd(), &raw mut user, &raw mut group) } == 0 {
        Ok(user)
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(windows)]
fn connect(endpoint: &str) -> io::Result<Stream> {
    use std::os::windows::fs::OpenOptionsExt as _;
    use windows_sys::Win32::Storage::FileSystem::SECURITY_IDENTIFICATION;
    let mut pipe = std::fs::OpenOptions::new();
    // Whoever is at the other end may learn who we are and not act as us.
    pipe.read(true)
        .write(true)
        .security_qos_flags(SECURITY_IDENTIFICATION);
    pipe.open(endpoint)
}

/// Where the helper of `folder` listens (`ipcEndpoint`, omp's `crates/natives/src/ipc/endpoint.rs`).
fn endpoint(folder: &Path) -> io::Result<String> {
    let folder = std::path::absolute(folder)?;
    let folder = folder.to_str().ok_or(io::ErrorKind::InvalidFilename)?;
    #[cfg(unix)]
    {
        Ok(socket_file(folder, user()))
    }
    #[cfg(windows)]
    {
        Ok(pipe_name(folder))
    }
}

/// The room for a socket's path, its closing NUL included.
#[cfg(unix)]
const SUN_PATH_MAX: usize = if cfg!(target_os = "linux") { 108 } else { 104 };

#[cfg(unix)]
fn socket_file(folder: &str, user: u32) -> String {
    let direct = format!("{}/daemon.sock", folder.trim_end_matches('/'));
    if direct.len() < SUN_PATH_MAX {
        return direct;
    }
    let key = xxh64(format!("{folder}\0daemon").as_bytes());
    format!("/tmp/omp-{user}/{key:016x}.sock")
}

#[cfg(any(windows, test))]
fn pipe_name(folder: &str) -> String {
    let key = xxh64(folder.trim_end_matches('\\').to_lowercase().as_bytes());
    format!(r"\\.\pipe\omp-daemon-{key:016x}")
}

/// XXH64 with seed 0 (<https://github.com/Cyan4973/xxHash/blob/dev/doc/xxhash_spec.md>), which omp names its endpoints with.
fn xxh64(bytes: &[u8]) -> u64 {
    const P: [u64; 5] = [
        0x9E37_79B1_85EB_CA87,
        0xC2B2_AE3D_27D4_EB4F,
        0x1656_67B1_9E37_79F9,
        0x85EB_CA77_C2B2_AE63,
        0x27D4_EB2F_1656_67C5,
    ];
    let round = |acc: u64, lane: u64| {
        let acc = acc.wrapping_add(lane.wrapping_mul(P[1]));
        acc.rotate_left(31).wrapping_mul(P[0])
    };
    let (stripes, tail) = bytes.as_chunks::<32>();
    let mut hash = if stripes.is_empty() {
        P[4]
    } else {
        let mut acc = [P[0].wrapping_add(P[1]), P[1], 0, P[0].wrapping_neg()];
        for stripe in stripes {
            for (acc, lane) in acc.iter_mut().zip(stripe.as_chunks::<8>().0) {
                *acc = round(*acc, u64::from_le_bytes(*lane));
            }
        }
        let turned = acc.iter().zip([1, 7, 12, 18]);
        let sum = turned.fold(0, |sum: u64, (a, n)| sum.wrapping_add(a.rotate_left(n)));
        acc.iter().fold(sum, |hash, acc| {
            let hash = hash ^ round(0, *acc);
            hash.wrapping_mul(P[0]).wrapping_add(P[3])
        })
    };
    hash = hash.wrapping_add(bytes.len().try_into().unwrap_or(u64::MAX));
    let (lanes, tail) = tail.as_chunks::<8>();
    for lane in lanes {
        hash ^= round(0, u64::from_le_bytes(*lane));
        hash = hash.rotate_left(27).wrapping_mul(P[0]).wrapping_add(P[3]);
    }
    let (halves, tail) = tail.as_chunks::<4>();
    for half in halves {
        hash ^= u64::from(u32::from_le_bytes(*half)).wrapping_mul(P[0]);
        hash = hash.rotate_left(23).wrapping_mul(P[1]).wrapping_add(P[2]);
    }
    for byte in tail {
        hash ^= u64::from(*byte).wrapping_mul(P[4]);
        hash = hash.rotate_left(11).wrapping_mul(P[0]);
    }
    hash = (hash ^ (hash >> 33)).wrapping_mul(P[1]);
    hash = (hash ^ (hash >> 29)).wrapping_mul(P[2]);
    hash ^ (hash >> 32)
}

#[cfg(test)]
mod tests;
