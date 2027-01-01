// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The engine's side of `lucid-holder` (`desktop/lane_holder.ts`, ADR-0534): the link to a holder,
//! the records that bring a lane back after the engine is gone, and starting a holder.
//!
//! A lane's agent is a child of its holder, which keeps the agent's stdout in a spool. The engine
//! attaches over a local endpoint (a Unix socket, on Windows a named pipe) and asks for the bytes
//! from the offset it last handled. Handshake v2: the attach token never crosses the endpoint; each
//! side proves it holds the token over the other's nonce.
//!
//! One attached link costs one thread, its reader, which sleeps in `read` until the holder sends.
//! Sends are written by the caller.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use lucid_base::origin_guard::token_valid;
use lucid_models::acp::{HeldIo, HeldSink};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::channel::{
    self, CHANNEL_ENV, ENDPOINT_ENV, LaneChannels, hex, hmac_sha256, random_hex,
    without_agent_token,
};
use super::update::InstallGate;

const OUT: u8 = b'O';
const ERR: u8 = b'E';
const EXIT: u8 = b'X';
const STDIN: u8 = b'I';
const TRIM: u8 = b'T';
const ORPHAN: u8 = b'P';
const KILL: u8 = b'K';

/// A held lane in a turn keeps its agent this long with no engine attached.
pub const HELD_BUSY_KEEP: Duration = Duration::from_hours(24);
/// An idle held lane survives an engine restart or an update, not a night with the app closed.
pub const HELD_IDLE_KEEP: Duration = Duration::from_mins(15);
const LAUNCH: Duration = Duration::from_secs(25);
const CONNECT: Duration = Duration::from_secs(10);
const KILL_WAIT: Duration = Duration::from_secs(10);
/// A send the holder does not take within this long ends the link.
#[cfg(unix)]
const SEND_WAIT: Duration = Duration::from_secs(10);
/// The handshake version this engine speaks. A holder that speaks another is refused.
pub const HANDSHAKE: u64 = 2;
/// The holder sends at most 64 KiB per frame. A frame that claims more than this drops the link.
pub const MAX_FRAME: usize = 1024 * 1024;
/// The most a handshake line may hold.
const LINE_MAX: usize = 4096;

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Each guarded value is replaced whole; a panic elsewhere leaves nothing half written.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What one side of the handshake proves with: HMAC-SHA256 keyed with the attach token over
/// `lucid-holder/v2 <role> <nonce>`, in hex.
pub fn holder_proof(token: &str, role: &str, nonce: &str) -> String {
    hex(&hmac_sha256(
        token.as_bytes(),
        &[format!("lucid-holder/v2 {role} {nonce}").as_bytes()],
    ))
}

fn is_holder_id(id: &str) -> bool {
    (1..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

// ── Process identity ───────────────────────────────────────────────────────────────────────────

/// What tells a process apart from a later one with the same pid: its start time (Linux: field 22
/// of `/proc/<pid>/stat`; macOS: `ps -o lstart=`; Windows: its creation time). `None` when the
/// process is gone or its start cannot be read.
pub fn process_start_id(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    start_id(pid)
}

#[cfg(target_os = "linux")]
fn start_id(pid: u32) -> Option<String> {
    let stat = std::fs::read(format!("/proc/{pid}/stat")).ok()?;
    let stat = String::from_utf8_lossy(&stat);
    // The command name (field 2) may hold spaces and parentheses; field 3 follows its last ')'.
    let after = stat.get(stat.rfind(')')? + 2..)?;
    // A process that ended and was not yet reaped keeps its pid; it runs nothing.
    if after.starts_with(['Z', 'X']) {
        return None;
    }
    after.split(' ').nth(19).map(str::to_owned)
}

#[cfg(all(unix, not(target_os = "linux")))]
fn start_id(pid: u32) -> Option<String> {
    let mut command = Command::new("ps");
    command.args(["-o", "lstart=", "-p", &pid.to_string()]);
    let out = lucid_base::child::run_bounded(command, Duration::from_secs(2), 4096).ok()?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (out.code == Some(0) && !text.is_empty()).then_some(text)
}

#[cfg(windows)]
fn start_id(pid: u32) -> Option<String> {
    use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    const STILL_ACTIVE: u32 = 259;
    // SAFETY: takes no pointers.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return None;
    }
    // SAFETY: the system just gave us this open handle.
    let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
    let mut code = 0_u32;
    // SAFETY: an open handle and a writable u32.
    let read = unsafe { GetExitCodeProcess(handle.as_raw_handle(), &raw mut code) };
    // An exited process whose handle someone still holds keeps its pid and its times.
    if read == 0 || code != STILL_ACTIVE {
        return None;
    }
    let [mut created, mut exited, mut kernel, mut user] = [FILETIME::default(); 4];
    // SAFETY: four writable FILETIMEs and an open handle.
    let read = unsafe {
        GetProcessTimes(
            handle.as_raw_handle(),
            &raw mut created,
            &raw mut exited,
            &raw mut kernel,
            &raw mut user,
        )
    };
    (read != 0).then(|| {
        (u64::from(created.dwHighDateTime) << 32 | u64::from(created.dwLowDateTime)).to_string()
    })
}

/// The pids a holder's handshake reported, with the start times sampled while that connection was
/// open.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the TS record")]
pub struct HolderIdentity {
    /// The holder.
    pub pid: u32,
    /// The agent it runs.
    pub child_pid: u32,
    /// The holder's start.
    pub start: Option<String>,
    /// The agent's start; not sampled on Windows, where the holder's job object ends the tree.
    pub child_start: Option<String>,
}

/// The identity of the holder an authenticated connection just reported.
pub fn holder_identity(pid: u32, child_pid: u32) -> HolderIdentity {
    HolderIdentity {
        pid,
        child_pid,
        start: process_start_id(pid),
        child_start: if cfg!(windows) {
            None
        } else {
            process_start_id(child_pid)
        },
    }
}

/// The OS, as ending a holder needs it.
pub trait ProcessProbe {
    /// [`process_start_id`].
    fn start_of(&self, pid: u32) -> Option<String>;
    /// End exactly this process.
    fn kill(&self, pid: u32);
    /// End the process group this pid leads (never called on Windows).
    fn kill_group(&self, leader: u32);
    /// Whether any process has this pid (one owned by another account counts).
    fn exists(&self, pid: u32) -> bool;
}

/// This machine's processes.
#[derive(Debug, Clone, Copy, Default)]
#[expect(clippy::exhaustive_structs, reason = "a unit struct")]
pub struct SystemProbe;

#[cfg(unix)]
fn signal(pid: i32, signal: i32) -> bool {
    // SAFETY: kill takes no pointers.
    let sent = unsafe { libc::kill(pid, signal) };
    sent == 0 || io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

impl ProcessProbe for SystemProbe {
    fn start_of(&self, pid: u32) -> Option<String> {
        process_start_id(pid)
    }

    #[cfg(unix)]
    fn kill(&self, pid: u32) {
        if let Some(pid) = i32::try_from(pid).ok().filter(|pid| *pid > 1) {
            signal(pid, libc::SIGKILL);
        }
    }

    #[cfg(unix)]
    fn kill_group(&self, leader: u32) {
        if let Some(leader) = i32::try_from(leader).ok().filter(|pid| *pid > 1) {
            signal(-leader, libc::SIGKILL);
        }
    }

    #[cfg(unix)]
    fn exists(&self, pid: u32) -> bool {
        // On Linux a process that ended and was not yet reaped still takes a signal.
        let ended = cfg!(target_os = "linux")
            && std::fs::read(format!("/proc/{pid}/stat")).is_ok_and(|stat| {
                let state = stat
                    .iter()
                    .rposition(|b| *b == b')')
                    .and_then(|at| stat.get(at + 2));
                matches!(state, Some(b'Z' | b'X'))
            });
        !ended && i32::try_from(pid).is_ok_and(|pid| pid > 0 && signal(pid, 0))
    }

    #[cfg(windows)]
    fn kill(&self, pid: u32) {
        use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
        use windows_sys::Win32::System::Threading::{
            OpenProcess, PROCESS_TERMINATE, TerminateProcess,
        };
        // SAFETY: takes no pointers.
        let handle = unsafe { OpenProcess(PROCESS_TERMINATE, 0, pid) };
        if handle.is_null() {
            return;
        }
        // SAFETY: the system just gave us this open handle.
        let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
        // SAFETY: the handle is open and allows this.
        unsafe { TerminateProcess(handle.as_raw_handle(), 1) };
    }

    #[cfg(windows)]
    fn kill_group(&self, _leader: u32) {}

    #[cfg(windows)]
    fn exists(&self, pid: u32) -> bool {
        use std::os::windows::io::{FromRawHandle as _, OwnedHandle};
        use windows_sys::Win32::System::Threading::{
            OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        // SAFETY: takes no pointers.
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if handle.is_null() {
            // Access denied means a process of another account has the pid.
            return io::Error::last_os_error().raw_os_error() == Some(5);
        }
        // SAFETY: the system just gave us this open handle.
        drop(unsafe { OwnedHandle::from_raw_handle(handle) });
        true
    }
}

/// Whether the holder a record names still runs. With a recorded start the pid must still name that
/// process; without one, or while the start cannot be read, any process with the pid counts (the
/// cautious answer: its record is kept).
pub fn holder_process_alive(pid: u32, start: Option<&str>, probe: &impl ProcessProbe) -> bool {
    if pid == 0 {
        return false;
    }
    match start.and_then(|_| probe.start_of(pid)) {
        Some(now) => Some(now.as_str()) == start,
        None => probe.exists(pid),
    }
}

/// The last resort when a holder did not confirm a KILL. The agent's process group is signaled
/// first (not on Windows, where ending the holder ends its job), then the holder, each only while
/// its pid still names the process the handshake reported.
///
/// True when nothing of the holder runs as far as can be told; false when it may still run (its
/// identity could not be read and its pid is alive): the caller keeps its record then.
pub fn end_holder_process(h: &HolderIdentity, probe: &impl ProcessProbe) -> bool {
    let same = |pid: u32, start: Option<&str>| {
        pid > 1 && start.is_some() && probe.start_of(pid).as_deref() == start
    };
    if !cfg!(windows) && same(h.child_pid, h.child_start.as_deref()) {
        probe.kill_group(h.child_pid);
    }
    if same(h.pid, h.start.as_deref()) {
        probe.kill(h.pid);
        return true;
    }
    !holder_process_alive(h.pid, h.start.as_deref(), probe)
}

/// A socket is connected to only in a folder that is a real folder (not a link) of this account
/// with mode 0700, and only when the socket is this account's. `None` when it is fine (always on
/// Windows, whose pipes are answered through the handshake proof alone).
pub fn socket_folder_problem(endpoint: &str) -> Option<String> {
    socket_problem(endpoint)
}

#[cfg(unix)]
fn socket_problem(endpoint: &str) -> Option<String> {
    use std::os::unix::fs::{FileTypeExt as _, MetadataExt as _};
    let folder = Path::new(endpoint)
        .parent()
        .unwrap_or_else(|| Path::new("/"));
    // SAFETY: getuid takes no arguments and cannot fail.
    let uid = unsafe { libc::getuid() };
    let check = || -> io::Result<Option<String>> {
        let dir = std::fs::symlink_metadata(folder)?;
        if !dir.is_dir() || dir.uid() != uid || dir.mode() & 0o777 != 0o700 {
            return Ok(Some(format!(
                "{} is not a 0700 folder of this account; the holder endpoint in it is not trusted",
                folder.display()
            )));
        }
        let sock = std::fs::symlink_metadata(endpoint)?;
        if !sock.file_type().is_socket() || sock.uid() != uid {
            return Ok(Some(format!("{endpoint} is not a socket of this account")));
        }
        Ok(None)
    };
    check().unwrap_or_else(|e| {
        Some(format!(
            "holder endpoint {endpoint} cannot be checked ({e})"
        ))
    })
}

#[cfg(windows)]
fn socket_problem(_endpoint: &str) -> Option<String> {
    None
}

// ── The wire ───────────────────────────────────────────────────────────────────────────────────

type Reader = Box<dyn Read + Send>;
type Writer = Box<dyn Write + Send>;

/// Ends a connection from any thread, so its blocked reader returns.
struct Closer {
    #[cfg(unix)]
    stream: std::os::unix::net::UnixStream,
}

impl Closer {
    #[cfg_attr(
        windows,
        expect(
            clippy::unused_self,
            reason = "a pipe ends when its peer or this process does"
        )
    )]
    fn close(&self) {
        #[cfg(unix)]
        let _ = self.stream.shutdown(std::net::Shutdown::Both); // already closed
    }

    /// Bound the next reads; `None` waits for ever.
    #[cfg_attr(
        windows,
        expect(clippy::unused_self, reason = "a pipe has no read timeout")
    )]
    fn read_timeout(&self, limit: Option<Duration>) {
        #[cfg(unix)]
        let _ = self.stream.set_read_timeout(limit); // a zero limit is never passed
        #[cfg(windows)]
        let _ = limit;
    }
}

#[cfg(unix)]
fn open_wire(endpoint: &str) -> io::Result<(Reader, Writer, Closer)> {
    let stream = std::os::unix::net::UnixStream::connect(endpoint)?;
    stream.set_write_timeout(Some(SEND_WAIT))?;
    let (reader, writer) = (stream.try_clone()?, stream.try_clone()?);
    Ok((Box::new(reader), Box::new(writer), Closer { stream }))
}

/// One half of a pipe that is read and written at once.
#[cfg(windows)]
struct PipeHalf(Arc<interprocess::local_socket::Stream>);

#[cfg(windows)]
impl Read for PipeHalf {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        (&*self.0).read(buf)
    }
}

#[cfg(windows)]
impl Write for PipeHalf {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        (&*self.0).write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        (&*self.0).flush()
    }
}

#[cfg(windows)]
fn open_wire(endpoint: &str) -> io::Result<(Reader, Writer, Closer)> {
    use interprocess::local_socket::traits::Stream as _;
    use interprocess::local_socket::{GenericFilePath, Stream, ToFsName as _};
    let stream = Arc::new(Stream::connect(endpoint.to_fs_name::<GenericFilePath>()?)?);
    let (reader, writer) = (PipeHalf(Arc::clone(&stream)), PipeHalf(stream));
    Ok((Box::new(reader), Box::new(writer), Closer {}))
}

/// What the holder said when it accepted the attach.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct HolderHello {
    /// The first offset the spool still holds.
    pub base: u64,
    /// One past the last byte the spool holds.
    pub end: u64,
    /// The holder.
    pub pid: u32,
    /// The agent.
    pub child_pid: u32,
    /// The agent's exit code when it has ended.
    pub exited: Option<i32>,
    /// Bytes between the offset asked for and where the replay starts, because the spool reached its
    /// cap during the turn.
    pub dropped: u64,
}

/// Why a holder refused, in words.
fn refusal(msg: &Value) -> String {
    if msg.get("v").and_then(Value::as_u64) != Some(HANDSHAKE) {
        let theirs = match msg.get("v") {
            None => "undefined".to_owned(),
            Some(Value::String(s)) => s.clone(),
            Some(v) => v.to_string(),
        };
        return format!(
            "it speaks handshake v{theirs} and this engine v{HANDSHAKE} (a lucid-holder from another build; it ends by its own keep-for)"
        );
    }
    match msg.get("error") {
        None | Some(Value::Null) => "no reason".to_owned(),
        Some(Value::String(s)) => s.clone(),
        Some(v) => v.to_string(),
    }
}

/// The handshake's reader: lines first, then whatever followed the last line.
struct Lines {
    reader: Reader,
    head: Vec<u8>,
}

impl Lines {
    fn next(&mut self, endpoint: &str) -> Result<Value, String> {
        loop {
            if let Some(end) = self.head.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = self.head.drain(..=end).collect();
                let text = String::from_utf8_lossy(&line[..end]);
                return lucid_base::json::parse(&text)
                    .map_err(|_| "holder handshake is not JSON".to_owned());
            }
            if self.head.len() > LINE_MAX {
                return Err("holder sent no handshake line".to_owned());
            }
            let mut chunk = [0_u8; 1024];
            match self.reader.read(&mut chunk) {
                Ok(0) => return Err(format!("holder {endpoint} closed the connection")),
                Ok(n) => self.head.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) =>
                {
                    return Err(format!(
                        "holder {endpoint} did not answer in {} ms",
                        CONNECT.as_millis()
                    ));
                }
                Err(e) => return Err(e.to_string()),
            }
        }
    }
}

fn shake(
    endpoint: &str,
    token: &str,
    from: u64,
    lines: &mut Lines,
    writer: &mut Writer,
) -> Result<(HolderHello, u64), String> {
    let ours = random_hex(16).map_err(|e| e.to_string())?;
    let send = |writer: &mut Writer, line: String| {
        writer
            .write_all(line.as_bytes())
            .and_then(|()| writer.flush())
            .map_err(|e| e.to_string())
    };
    send(
        writer,
        format!("{{\"v\":{HANDSHAKE},\"nonce\":\"{ours}\"}}\n"),
    )?;
    let first = lines.next(endpoint)?;
    if first.get("ok") == Some(&Value::Bool(false)) {
        return Err(format!("holder refused the attach: {}", refusal(&first)));
    }
    let theirs = first.get("nonce").and_then(Value::as_str).unwrap_or("");
    let proved = first.get("v").and_then(Value::as_u64) == Some(HANDSHAKE)
        && channel::is_channel_nonce(theirs)
        && token_valid(
            first.get("proof").and_then(Value::as_str),
            &holder_proof(token, "holder", &ours),
        );
    if !proved {
        return Err(format!("{endpoint} did not prove it is this lane's holder"));
    }
    let proof = holder_proof(token, "engine", theirs);
    send(
        writer,
        format!("{{\"v\":{HANDSHAKE},\"proof\":\"{proof}\",\"from\":{from}}}\n"),
    )?;
    let hello = lines.next(endpoint)?;
    match hello.get("ok") {
        Some(Value::Bool(true)) => {}
        Some(Value::Bool(false)) => {
            return Err(format!("holder refused the attach: {}", refusal(&hello)));
        }
        _ => return Err("holder refused the attach: no reason".to_owned()),
    }
    let num = |key: &str| hello.get(key).and_then(Value::as_u64).unwrap_or(0);
    let pid = |key: &str| u32::try_from(num(key)).unwrap_or(0);
    // A holder whose spool cap dropped the bytes at `from` replays from its own `from`.
    let start = hello
        .get("from")
        .and_then(Value::as_u64)
        .filter(|theirs| *theirs >= from)
        .unwrap_or(from);
    let exited = hello
        .get("exited")
        .and_then(Value::as_i64)
        .and_then(|code| i32::try_from(code).ok());
    Ok((
        HolderHello {
            base: num("base"),
            end: num("end"),
            pid: pid("pid"),
            child_pid: pid("childPid"),
            exited,
            dropped: start - from,
        },
        start,
    ))
}

struct Shared {
    endpoint: String,
    token: String,
    hello: HolderHello,
    offset: AtomicU64,
    closed: AtomicBool,
    detaching: AtomicBool,
    /// A KILL went out on this connection.
    kill_sent: AtomicBool,
    closer: Closer,
    writer: Mutex<Option<Writer>>,
    /// What `resume` starts reading from; taken once.
    reader: Mutex<Option<(Reader, Vec<u8>)>>,
    /// Set, and told, when the connection ended.
    ended: (Mutex<bool>, Condvar),
}

impl Shared {
    fn send(&self, kind: u8, payload: &[u8]) -> bool {
        if self.closed.load(Ordering::SeqCst) || self.detaching.load(Ordering::SeqCst) {
            return false;
        }
        let Ok(len) = u32::try_from(payload.len()) else {
            return false;
        };
        let mut frame = Vec::with_capacity(5 + payload.len());
        frame.push(kind);
        frame.extend_from_slice(&len.to_le_bytes());
        frame.extend_from_slice(payload);
        let mut writer = locked(&self.writer);
        let sent = writer
            .as_mut()
            .is_some_and(|w| w.write_all(&frame).and_then(|()| w.flush()).is_ok());
        if !sent {
            // Half a frame may be out: this connection says nothing more.
            *writer = None;
            self.closer.close();
        }
        sent
    }

    /// Read frames until the connection ends. `sink` is `None` for a link that only waits for its
    /// end.
    fn read(&self, mut reader: Reader, mut buf: Vec<u8>, sink: Option<&HeldSink>) {
        let mut chunk = vec![0_u8; 64 * 1024];
        'read: loop {
            let mut at = 0;
            while let Some(head) = buf.get(at..at + 5) {
                let len = usize::try_from(u32::from_le_bytes([head[1], head[2], head[3], head[4]]))
                    .unwrap_or(usize::MAX);
                if len > MAX_FRAME {
                    break 'read;
                }
                let Some(payload) = buf.get(at + 5..at + 5 + len) else {
                    break;
                };
                match (head[0], sink) {
                    (OUT, Some(sink)) => {
                        let end =
                            self.offset.fetch_add(len_u64(len), Ordering::SeqCst) + len_u64(len);
                        sink.stdout(payload, end);
                    }
                    (OUT, None) => {
                        self.offset.fetch_add(len_u64(len), Ordering::SeqCst);
                    }
                    (ERR, Some(sink)) => sink.stderr(payload),
                    (EXIT, Some(sink)) => sink.exit(
                        payload
                            .first_chunk::<4>()
                            .map_or(-1, |code| i32::from_le_bytes(*code)),
                    ),
                    _ => {}
                }
                at += 5 + len;
            }
            buf.drain(..at);
            match reader.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
        self.closed.store(true, Ordering::SeqCst);
        self.closer.close();
        *locked(&self.writer) = None;
        *locked(&self.ended.0) = true;
        self.ended.1.notify_all();
        if !self.detaching.load(Ordering::SeqCst)
            && let Some(sink) = sink
        {
            sink.closed();
        }
    }

    fn mark_ended(&self) {
        self.closed.store(true, Ordering::SeqCst);
        *locked(&self.ended.0) = true;
        self.ended.1.notify_all();
    }
}

fn len_u64(len: usize) -> u64 {
    u64::try_from(len).unwrap_or(u64::MAX)
}

/// One connection to a holder. Frames received before [`HeldIo::resume`] wait in the socket, so the
/// client is wired first and loses nothing of the replay. `Debug` prints no token.
#[derive(Clone)]
pub struct HolderLink {
    shared: Arc<Shared>,
}

impl fmt::Debug for HolderLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HolderLink")
            .field("endpoint", &self.shared.endpoint)
            .field("hello", &self.shared.hello)
            .finish_non_exhaustive()
    }
}

impl HolderLink {
    /// Connect and shake hands: this engine's nonce; the holder's proof over it and a nonce of its
    /// own; this engine's proof over that and the offset to replay from; the holder's hello. The
    /// token is never sent.
    ///
    /// # Errors
    /// The holder's reason (`holder refused the attach: ...`), or whoever answered could not prove
    /// it holds the token, or nobody answered in time.
    pub fn connect(endpoint: &str, token: &str, from: u64) -> Result<Self, String> {
        if let Some(problem) = socket_folder_problem(endpoint) {
            return Err(problem);
        }
        let Dialed {
            lines,
            writer,
            closer,
            hello,
            start,
        } = dial(endpoint, token, from)?;
        Ok(Self {
            shared: Arc::new(Shared {
                endpoint: endpoint.to_owned(),
                token: token.to_owned(),
                hello,
                offset: AtomicU64::new(start),
                closed: AtomicBool::new(false),
                detaching: AtomicBool::new(false),
                kill_sent: AtomicBool::new(false),
                closer,
                writer: Mutex::new(Some(writer)),
                reader: Mutex::new(Some((lines.reader, lines.head))),
                ended: (Mutex::new(false), Condvar::new()),
            }),
        })
    }

    /// What the holder said when it accepted the attach.
    pub fn hello(&self) -> HolderHello {
        self.shared.hello
    }

    /// End the agent's whole tree and the holder. True once the holder closed the connection the
    /// KILL went on.
    pub fn kill(&self) -> bool {
        self.send_kill();
        self.confirm_kill()
    }

    /// Start the reader. False when it already runs or the link has ended.
    fn start_reader(&self, sink: Option<HeldSink>) -> bool {
        let Some((reader, rest)) = locked(&self.shared.reader).take() else {
            return false;
        };
        let shared = Arc::clone(&self.shared);
        let started = thread::Builder::new()
            .name("lane-link".to_owned())
            .spawn(move || shared.read(reader, rest, sink.as_ref()));
        if started.is_err() {
            // No thread to be had: the link is of no use, and says so.
            self.shared.closer.close();
            self.shared.mark_ended();
        }
        started.is_ok()
    }
}

/// A connection whose handshake succeeded.
struct Dialed {
    lines: Lines,
    writer: Writer,
    closer: Closer,
    hello: HolderHello,
    start: u64,
}

fn dial_now(endpoint: &str, token: &str, from: u64) -> Result<Dialed, String> {
    let (reader, mut writer, closer) = open_wire(endpoint).map_err(|e| e.to_string())?;
    let mut lines = Lines {
        reader,
        head: Vec::new(),
    };
    closer.read_timeout(Some(CONNECT));
    let (hello, start) =
        shake(endpoint, token, from, &mut lines, &mut writer).inspect_err(|_| closer.close())?;
    closer.read_timeout(None);
    Ok(Dialed {
        lines,
        writer,
        closer,
        hello,
        start,
    })
}

/// Connect and shake hands within [`CONNECT`]. A Unix socket reads with that timeout.
#[cfg(unix)]
fn dial(endpoint: &str, token: &str, from: u64) -> Result<Dialed, String> {
    dial_now(endpoint, token, from)
}

/// Connect and shake hands within [`CONNECT`]. A pipe has no read timeout, so the handshake runs on
/// a thread of its own; one that a silent peer keeps waiting ends when that peer closes.
#[cfg(windows)]
fn dial(endpoint: &str, token: &str, from: u64) -> Result<Dialed, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    let (to, with) = (endpoint.to_owned(), token.to_owned());
    thread::Builder::new()
        .name("lane-link-dial".to_owned())
        .spawn(move || {
            let _ = tx.send(dial_now(&to, &with, from)); // nobody waits any more
        })
        .map_err(|e| e.to_string())?;
    rx.recv_timeout(CONNECT).unwrap_or_else(|_| {
        Err(format!(
            "holder {endpoint} did not answer in {} ms",
            CONNECT.as_millis()
        ))
    })
}

impl HeldIo for HolderLink {
    fn child_pid(&self) -> u32 {
        self.shared.hello.child_pid
    }

    fn offset(&self) -> u64 {
        self.shared.offset.load(Ordering::SeqCst)
    }

    fn resume(&self, sink: HeldSink) {
        self.start_reader(Some(sink));
    }

    fn write(&self, data: &str) -> bool {
        self.shared.send(STDIN, data.as_bytes())
    }

    fn trim(&self, offset: u64) -> bool {
        self.shared.send(TRIM, &offset.to_le_bytes())
    }

    fn keep_for(&self, keep: Duration) -> bool {
        let ms = u64::try_from(keep.as_millis()).unwrap_or(u64::MAX);
        self.shared.send(ORPHAN, &ms.to_le_bytes())
    }

    fn send_kill(&self) {
        // A link that never delivered still has to see its own end.
        self.start_reader(None);
        if self.shared.send(KILL, &[]) {
            self.shared.kill_sent.store(true, Ordering::SeqCst);
        }
    }

    fn confirm_kill(&self) -> bool {
        if !self.shared.kill_sent.load(Ordering::SeqCst) {
            // Closed or let go of before the KILL could go out: ask on a new connection.
            let Ok(again) = Self::connect(&self.shared.endpoint, &self.shared.token, self.offset())
            else {
                return false;
            };
            again.send_kill();
            return again.shared.kill_sent.load(Ordering::SeqCst) && again.confirm_kill();
        }
        let deadline = Instant::now() + KILL_WAIT;
        let mut ended = locked(&self.shared.ended.0);
        while !*ended {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                drop(ended);
                self.shared.closer.close();
                return false;
            }
            ended = self
                .shared
                .ended
                .1
                .wait_timeout(ended, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        true
    }

    fn detach(&self) {
        self.shared.detaching.store(true, Ordering::SeqCst);
        *locked(&self.shared.writer) = None;
        self.shared.closer.close();
    }

    fn reconnect(&self, from: u64) -> Result<Arc<dyn HeldIo>, String> {
        let link = Self::connect(&self.shared.endpoint, &self.shared.token, from)?;
        Ok(Arc::new(link))
    }
}

// ── Records ────────────────────────────────────────────────────────────────────────────────────

/// One remembered turn of a lane (`LaneTurnRecord`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[expect(clippy::exhaustive_structs, reason = "the TS record")]
pub struct LaneTurnRecord {
    /// `user` or `assistant`.
    pub role: String,
    /// What was said; an assistant turn keeps its `[ran: ...]` lines.
    pub text: String,
    /// The turn's reasoning.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<String>,
    /// The turn's tool calls, as replayable records.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<Value>>,
    /// Why the turn ended in an error.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// A remote lane's policy, fixed at spawn from its pairing.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[expect(clippy::exhaustive_structs, reason = "the TS record")]
pub struct RemotePolicy {
    /// How long an ask waits for a remote decision.
    #[serde(serialize_with = "crate::js::number")]
    pub approval_ms: f64,
    /// Whether the off-task check runs.
    pub off_task: bool,
}

/// The turn in flight when a record was written.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[expect(clippy::exhaustive_structs, reason = "the TS record")]
pub struct InFlight {
    /// The JSON-RPC id of its `session/prompt`.
    pub request_id: u64,
    /// The stdout offset at which it was sent.
    pub offset: u64,
    /// What the user said.
    pub text: String,
    /// When, epoch ms.
    pub at: i64,
    /// The agent's requests already answered in it.
    pub answered: Vec<Value>,
}

/// What a held lane needs to come back after the engine that started it is gone. Serializes to the
/// exact text the TypeScript engine writes. `Debug` prints no token and no channel key.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[expect(clippy::exhaustive_structs, reason = "the TS record")]
pub struct HeldLaneRecord {
    /// Always 1.
    pub v: u8,
    /// The lane.
    pub lane_id: String,
    /// The holder's own id, `<lane id>-<4 hex>`, new per agent process.
    pub holder_id: String,
    /// Where the holder listens.
    pub endpoint: String,
    /// The attach token.
    pub token: String,
    /// The holder.
    pub pid: u32,
    /// The agent.
    pub child_pid: u32,
    /// The holder's start when an engine last held a connection to it.
    pub start: Option<String>,
    /// The agent's start then.
    pub child_start: Option<String>,
    /// The lane's channel key.
    #[serde(default)]
    pub channel: String,
    /// The lane's name.
    pub name: String,
    /// Its folder.
    pub cwd: String,
    /// Its model.
    pub model: String,
    /// Its omp session.
    pub session_id: Option<String>,
    /// A lane without `started` is started again at its next prompt. This engine reads it and
    /// writes it back for the same omp; it does not set it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started: Option<bool>,
    /// Whether the agent advertised `session/load`.
    pub can_load_session: bool,
    /// Completed turns.
    pub turns: u64,
    /// The remembered conversation.
    pub transcript: Vec<LaneTurnRecord>,
    /// A controller lane, pinned supervised.
    pub supervised: bool,
    /// The lane's own auto switch when the record was written.
    #[serde(default)]
    pub auto_approve: bool,
    /// A remote lane's policy.
    pub remote: Option<RemotePolicy>,
    /// The main session that was the hub when the lane was created.
    pub hub_session_id: Option<String>,
    /// When the lane was created, epoch ms.
    pub created_at: i64,
    /// Every stdout byte before this offset was handled while the lane was idle.
    pub consumed: u64,
    /// The highest JSON-RPC id the engine used on this agent.
    pub last_request_id: u64,
    /// The turn in flight.
    pub in_flight: Option<InFlight>,
    /// The lane runtime copy the lane's processes run from, or none for the install folder.
    #[serde(default)]
    pub runtime: Option<String>,
    /// The worktree the engine created for the lane, as it recorded it.
    #[serde(default)]
    pub worktree: Option<Value>,
    /// The folder the lane's omp was started in (`omp_start`), removed when that omp has ended.
    /// Absent in a record the TypeScript engine wrote.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_folder: Option<String>,
}

impl fmt::Debug for HeldLaneRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HeldLaneRecord")
            .field("lane_id", &self.lane_id)
            .field("holder_id", &self.holder_id)
            .field("pid", &self.pid)
            .field("turns", &self.turns)
            .field("in_flight", &self.in_flight.is_some())
            .finish_non_exhaustive()
    }
}

/// A held lane's command, arguments and whole environment. `Debug` prints env var names only.
#[derive(Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the TS record")]
pub struct HeldSpawn {
    /// The program.
    pub cmd: String,
    /// Its arguments.
    pub args: Vec<String>,
    /// Its whole environment.
    pub env: Vec<(OsString, OsString)>,
}

impl fmt::Debug for HeldSpawn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HeldSpawn")
            .field("cmd", &self.cmd)
            .field("args", &self.args.len())
            .field("env", &self.env.iter().map(|(k, _)| k).collect::<Vec<_>>())
            .finish()
    }
}

/// A holder that was just started, attached from offset 0. `Debug` prints no token and no key.
#[derive(Clone)]
#[non_exhaustive]
pub struct LaunchedHolder {
    /// The holder's own id.
    pub holder_id: String,
    /// Where it listens.
    pub endpoint: String,
    /// Its attach token.
    pub token: String,
    /// The lane's channel key.
    pub channel: String,
    /// Its processes.
    pub identity: HolderIdentity,
    /// The connection.
    pub link: HolderLink,
}

impl fmt::Debug for LaunchedHolder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LaunchedHolder")
            .field("holder_id", &self.holder_id)
            .field("identity", &self.identity)
            .finish_non_exhaustive()
    }
}

/// The records of a holders folder: the readable ones, and the file names of the ones skipped.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct Scan {
    /// Every record that could only have come from this pool.
    pub records: Vec<HeldLaneRecord>,
    /// Files that do not parse or name another pool's endpoint; `<dir>` when the folder itself could
    /// not be listed. They are left for a human: each may name a process.
    pub unreadable: Vec<String>,
}

/// The holders of this engine's data root: launching them, and the records that bring their lanes
/// back.
#[derive(Debug)]
pub struct HolderPool {
    dir: PathBuf,
    binary: PathBuf,
    channels: Arc<LaneChannels>,
    /// Closed once the person chose to install an update: every holder here runs from the install folder.
    install: InstallGate,
}

impl HolderPool {
    /// `commitInstall`: from now on no lane starts under a holder (`on`), or lanes start again. The starts still in
    /// progress.
    #[expect(clippy::fn_params_excessive_bools, reason = "the route's `on`")]
    pub fn commit_install(&self, on: bool) -> usize {
        self.install.commit(on)
    }

    /// The pool over `dir` (created owner-only), starting holders from `binary`.
    ///
    /// # Errors
    /// The folder cannot be created or made owner-only.
    pub fn new(dir: impl Into<PathBuf>, binary: impl Into<PathBuf>) -> io::Result<Self> {
        let dir = dir.into();
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(&dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
        }
        Ok(Self {
            dir,
            binary: binary.into(),
            channels: Arc::new(LaneChannels::new()),
            install: InstallGate::default(),
        })
    }

    /// The records' folder.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The channel keys of the held lanes this engine runs.
    pub fn channels(&self) -> &Arc<LaneChannels> {
        &self.channels
    }

    /// The file this pool's lanes read the engine's current port from on every call back.
    pub fn endpoint_file(&self) -> PathBuf {
        channel::endpoint_path(&self.dir)
    }

    /// Record the port this engine is bound to, once it is bound and before any held lane is taken
    /// back.
    ///
    /// # Errors
    /// As [`channel::write_engine_endpoint`].
    pub fn publish_endpoint(&self, port: u16) -> io::Result<()> {
        channel::write_engine_endpoint(&self.endpoint_file(), port, std::process::id())
    }

    /// Start a holder for `lane_id` running `spawn` (a start that is already in its sandbox) in
    /// `cwd`, with the lane's new channel key in its environment, and attach to it from offset 0.
    /// The attach token goes to the holder on its stdin, never in an environment, and the engine's
    /// agent token is taken out of the lane's environment.
    ///
    /// # Errors
    /// The lane id cannot name a holder, or the holder did not start or did not prove itself.
    pub fn launch(
        &self,
        lane_id: &str,
        spawn: HeldSpawn,
        cwd: &Path,
    ) -> Result<LaunchedHolder, String> {
        // Held until the holder runs, so that an install waits for it.
        let _starting = self.install.start().ok_or_else(|| {
            format!(
                "agent \"{lane_id}\" did not start: an update is installing, and this engine has no lane runtime copy (a source checkout, or LUCID_LANE_RUNTIME=install), so it would run from the install folder"
            )
        })?;
        let random = |n| random_hex(n).map_err(|e| e.to_string());
        let holder_id = format!("{lane_id}-{}", random(2)?);
        if !is_holder_id(&holder_id) {
            return Err(format!("lane id \"{lane_id}\" cannot name a holder"));
        }
        let token = random(32)?;
        let channel = random(32)?;
        let mut plan = HeldSpawn {
            env: env_without_agent_token(spawn.env),
            ..spawn
        };
        set_env(&mut plan.env, CHANNEL_ENV, OsStr::new(&channel));
        set_env(
            &mut plan.env,
            ENDPOINT_ENV,
            self.endpoint_file().as_os_str(),
        );
        let ready = self.start(&holder_id, &token, cwd, &plan)?;
        let link = HolderLink::connect(&ready, &token, 0)?;
        if let Err(why) = self.channels.register(lane_id, &channel) {
            // A lane whose calls would all be refused does not run.
            link.kill();
            return Err(format!("agent \"{lane_id}\" did not start: {why}"));
        }
        // Sampled now, while the connection is open, so no later kill can reach another process.
        let identity = holder_identity(link.hello().pid, link.hello().child_pid);
        Ok(LaunchedHolder {
            holder_id,
            endpoint: ready,
            token,
            channel,
            identity,
            link,
        })
    }

    /// Run `lucid-holder run` to its ready record; the endpoint it names.
    fn start(
        &self,
        holder_id: &str,
        token: &str,
        cwd: &Path,
        plan: &HeldSpawn,
    ) -> Result<String, String> {
        let mut command = Command::new(&self.binary);
        command
            .args(["run", "--dir"])
            .arg(&self.dir)
            .args(["--id", holder_id, "--cwd"])
            .arg(cwd)
            .args([
                "--orphan-ms",
                &HELD_IDLE_KEEP.as_millis().to_string(),
                "--",
                &plan.cmd,
            ])
            .args(&plan.args)
            .current_dir(cwd)
            .env_clear()
            .envs(plan.env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        #[cfg(windows)]
        // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP.
        std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0000_0208);
        let failed = |why: &str| format!("lane holder did not start: {}", clip(why.trim(), 300));
        let mut child = lucid_base::open_files::give_back(&mut command)
            .spawn()
            .map_err(|e| failed(&e.to_string()))?;
        if let Some(mut stdin) = child.stdin.take() {
            // A holder that refused to start says why on stderr.
            let _ = stdin.write_all(format!("{token}\n").as_bytes());
        }
        let pipes = (child.stdout.take(), child.stderr.take());
        let read = |pipe: Option<Box<dyn Read + Send>>| {
            thread::spawn(move || {
                let mut text = Vec::new();
                if let Some(pipe) = pipe {
                    let _ = pipe.take(64 * 1024).read_to_end(&mut text); // what there is
                }
                String::from_utf8_lossy(&text).into_owned()
            })
        };
        let stdout: Option<Box<dyn Read + Send>> = pipes.0.map(boxed);
        let out = read(stdout);
        let stderr: Option<Box<dyn Read + Send>> = pipes.1.map(boxed);
        let err = read(stderr);
        let deadline = Instant::now() + LAUNCH;
        let code = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status.code(),
                Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(5)),
                _ => {
                    let _ = child.kill(); // already gone
                    let _ = child.wait();
                    break None;
                }
            }
        };
        let (out, err) = (
            out.join().unwrap_or_default(),
            err.join().unwrap_or_default(),
        );
        if code != Some(0) {
            let why = if err.trim().is_empty() {
                code.map_or_else(|| "exit null".to_owned(), |code| format!("exit {code}"))
            } else {
                err
            };
            return Err(failed(&why));
        }
        let ready = lucid_base::json::parse(out.trim())
            .map_err(|_| "lane holder printed no ready record".to_owned())?;
        let number = |key: &str| ready.get(key).is_some_and(Value::is_number);
        match ready.get("endpoint").and_then(Value::as_str) {
            Some(endpoint) if number("pid") && number("childPid") => Ok(endpoint.to_owned()),
            _ => Err("lane holder's ready record is malformed".to_owned()),
        }
    }

    fn path(&self, lane_id: &str) -> PathBuf {
        self.dir.join(format!("{lane_id}.lane.json"))
    }

    /// Owner-only, temp then rename: a crash mid-write leaves the previous record, never half a
    /// file.
    ///
    /// # Errors
    /// The record could not be written.
    pub fn save(&self, record: &HeldLaneRecord) -> io::Result<()> {
        let path = self.path(&record.lane_id);
        let mut tmp = path.clone().into_os_string();
        tmp.push(format!(".{}.tmp", std::process::id()));
        let text = serde_json::to_vec(record)?;
        channel::write_private(&path, Path::new(&tmp), &text)
    }

    /// Forget the lane: its record, and its channel (its agent's calls are refused from now on).
    pub fn remove(&self, lane_id: &str) {
        self.channels.forget(lane_id);
        let _ = std::fs::remove_file(self.path(lane_id)); // no record is fine
    }

    /// Remove the lane's record only while it still names `holder_id` (a newer holder on the lane
    /// keeps its own).
    pub fn remove_if(&self, lane_id: &str, holder_id: &str) {
        let named = crate::state_file::read_capped(&self.path(lane_id), RECORD_MAX)
            .ok()
            .and_then(|text| lucid_base::json::parse(&text).ok())
            .is_some_and(|record| {
                record.get("holderId").and_then(Value::as_str) == Some(holder_id)
            });
        if named {
            self.remove(lane_id);
        }
    }

    /// Remove what a holder that is gone left in the folder: its socket, its spool and its ready
    /// record, all named by its id. Only for a holder whose process no longer runs.
    pub fn remove_left(&self, holder_id: &str) {
        if !is_holder_id(holder_id) {
            return;
        }
        let prefix = format!("{holder_id}.");
        for entry in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            if entry.file_name().to_string_lossy().starts_with(&prefix) {
                let _ = std::fs::remove_file(entry.path()); // gone already
            }
        }
    }

    /// Every readable record that could only have come from this pool.
    pub fn all(&self) -> Vec<HeldLaneRecord> {
        self.scan().records
    }

    /// The records, and the file names of the ones skipped. A missing folder holds no records and is
    /// not unreadable.
    pub fn scan(&self) -> Scan {
        let mut scan = Scan::default();
        let entries = match std::fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(e) => {
                if e.kind() != io::ErrorKind::NotFound {
                    scan.unreadable.push("<dir>".to_owned());
                }
                return scan;
            }
        };
        let mut names: Vec<String> = entries
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .filter(|name| name.ends_with(".lane.json"))
            .collect();
        names.sort();
        for name in names {
            let record = crate::state_file::read_capped(&self.dir.join(&name), RECORD_MAX)
                .ok()
                .and_then(|text| {
                    lucid_base::json::from_slice::<HeldLaneRecord>(text.as_bytes()).ok()
                })
                .filter(|r| {
                    r.v == 1
                        && format!("{}.lane.json", r.lane_id) == name
                        && self.owns_endpoint(&r.holder_id, &r.endpoint, &r.lane_id)
                });
            match record {
                Some(record) => scan.records.push(record),
                None => scan.unreadable.push(name),
            }
        }
        scan
    }

    /// Whether `endpoint` is one a holder of this pool, for this lane, would have listened on.
    pub fn owns_endpoint(&self, holder_id: &str, endpoint: &str, lane_id: &str) -> bool {
        if !is_holder_id(holder_id) || !holder_id.starts_with(&format!("{lane_id}-")) {
            return false;
        }
        self.endpoint_of(holder_id, endpoint)
    }

    #[cfg(windows)]
    #[expect(
        clippy::unused_self,
        reason = "the pipe's name does not depend on the folder"
    )]
    fn endpoint_of(&self, holder_id: &str, endpoint: &str) -> bool {
        endpoint
            .strip_prefix(&format!(r"\\.\pipe\lucid-holder-{holder_id}-"))
            .is_some_and(channel::is_channel_nonce)
    }

    #[cfg(unix)]
    fn endpoint_of(&self, holder_id: &str, endpoint: &str) -> bool {
        // SAFETY: getuid takes no arguments and cannot fail.
        let uid = unsafe { libc::getuid() };
        let sock = format!("{holder_id}.sock");
        Path::new(endpoint) == self.dir.join(&sock)
            || Path::new(endpoint)
                == Path::new("/tmp")
                    .join(format!("lucid-holder-{uid}"))
                    .join(&sock)
    }
}

/// The most a holder record may hold: a transcript of 40 turns of 200,000 characters and its tools.
const RECORD_MAX: usize = 64 * 1024 * 1024;

fn boxed(pipe: impl Read + Send + 'static) -> Box<dyn Read + Send> {
    Box::new(pipe)
}

/// The first `max` UTF-16 units of `text`.
fn clip(text: &str, max: usize) -> String {
    let mut units = 0;
    text.chars()
        .take_while(|c| {
            units += c.len_utf16();
            units <= max
        })
        .collect()
}

fn set_env(env: &mut Vec<(OsString, OsString)>, key: &str, value: &OsStr) {
    env.retain(|(k, _)| k != key);
    env.push((key.into(), value.to_owned()));
}

/// [`without_agent_token`] over an OS environment; a variable that is not Unicode passes through.
fn env_without_agent_token(env: Vec<(OsString, OsString)>) -> Vec<(OsString, OsString)> {
    let mut text = Vec::new();
    let mut other = Vec::new();
    for (k, v) in env {
        match (k.into_string(), v.into_string()) {
            (Ok(k), Ok(v)) => text.push((k, v)),
            (k, v) => other.push((
                k.map_or_else(|k| k, OsString::from),
                v.map_or_else(|v| v, OsString::from),
            )),
        }
    }
    without_agent_token(&text)
        .into_iter()
        .map(|(k, v)| (k.into(), v.into()))
        .chain(other)
        .collect()
}
