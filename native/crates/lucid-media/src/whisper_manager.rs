// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/whisper_manager.ts`: resolve the whisper.cpp server binary and download a model with
//! all I/O injected, plus the real (non-shell) native server spawn.

use std::collections::HashMap;
use std::io::Read;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::whisper_install::{WhisperModel, looks_like_whisper_model};
use crate::whisper_runtime::WhisperProc;

/// Injected I/O for [`resolve_whisper_bin`]. An empty string in `env`, `resources_path` or `staged_dir`
/// counts as absent (TS truthiness).
#[expect(
    missing_debug_implementations,
    reason = "holds borrowed `dyn Fn` callbacks, which have no Debug"
)]
pub struct BinResolveIo<'a> {
    /// Process environment (`LUCID_WHISPER_BIN` is read from it).
    pub env: &'a HashMap<String, String>,
    /// Whether a file exists at the given path.
    pub exists: &'a dyn Fn(&str) -> bool,
    /// Look an executable up on `PATH`; None when absent.
    pub which: &'a dyn Fn(&str) -> Option<String>,
    /// Packaged-app resources dir (process.resourcesPath), if any.
    pub resources_path: Option<&'a str>,
    /// P-STT.7: the runtime-staged dir (~/.omp/whisper/bin).
    pub staged_dir: Option<&'a str>,
    /// process.platform ("darwin", "win32", "linux", ...).
    pub platform: &'a str,
}

/// Where the resolved whisper-server binary came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum BinSource {
    /// `LUCID_WHISPER_BIN`.
    Env,
    /// Bundled in the packaged app's resources.
    Bundled,
    /// Staged at runtime under `~/.omp/whisper/bin`.
    Staged,
    /// Found on `PATH`.
    Path,
}

/// A resolved whisper-server binary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedBin {
    /// Path to the binary.
    pub path: String,
    /// How it was found.
    pub source: BinSource,
}

/// Find the whisper.cpp server binary (env -> bundled -> staged -> PATH), or None. Pure (I/O injected).
pub fn resolve_whisper_bin(io: &BinResolveIo<'_>) -> Option<ResolvedBin> {
    let exe = if io.platform == "win32" {
        "whisper-server.exe"
    } else {
        "whisper-server"
    };
    let found = |path: String, source| Some(ResolvedBin { path, source });
    if let Some(env_bin) = io.env.get("LUCID_WHISPER_BIN")
        && !env_bin.is_empty()
        && (io.exists)(env_bin)
    {
        return found(env_bin.clone(), BinSource::Env);
    }
    if let Some(res) = io.resources_path.filter(|p| !p.is_empty()) {
        let bundled = format!("{res}/whisper/{exe}");
        if (io.exists)(&bundled) {
            return found(bundled, BinSource::Bundled);
        }
    }
    if let Some(dir) = io.staged_dir.filter(|p| !p.is_empty()) {
        let staged = format!("{dir}/{exe}");
        if (io.exists)(&staged) {
            return found(staged, BinSource::Staged);
        }
    }
    // TS `which(exe) ?? which("whisper-server")`: only a missing result falls back; an empty one is falsy.
    let on_path = (io.which)(exe).or_else(|| (io.which)("whisper-server"))?;
    if on_path.is_empty() {
        return None;
    }
    found(on_path, BinSource::Path)
}

/// In the environment of a server on Linux and macOS: the process id of the engine that started it.
const STARTED_BY: &str = "LUCID_WHISPER_STARTED_BY";

/// The servers of engines that have ended without stopping them, on any port, from `/proc` on Linux and from `ps` on
/// macOS. A server holds the process id of its engine in its environment, and it gets another parent only when that
/// engine has ended. Empty on Windows, where a server ends with its engine.
pub fn left_whisper_servers() -> Vec<u32> {
    let args = crate::whisper_install::whisper_server_args("", 0);
    let args = &args[2..args.len() - 1];
    if cfg!(target_os = "macos") {
        let args = args.join(" ");
        // The user's own processes with their environments. The system shows none for its own programs.
        let listed = Command::new("/bin/ps")
            .args(["-xwwE", "-o", "pid=,ppid=,command="])
            .stdin(Stdio::null())
            .output();
        return listed.map_or_else(
            |_| Vec::new(),
            |ps| {
                let lines = String::from_utf8_lossy(&ps.stdout);
                lines.lines().filter_map(|l| left_in_ps(l, &args)).collect()
            },
        );
    }
    if !cfg!(target_os = "linux") {
        return Vec::new();
    }
    let args = args.join("\0");
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    entries
        .filter_map(|e| e.ok()?.file_name().to_str()?.parse::<u32>().ok())
        .filter(|pid| is_left(*pid, &args).unwrap_or(false))
        .collect()
}

/// The process id in a line of `ps` (process, parent, arguments and environment) when it is a server that is left.
fn left_in_ps(line: &str, args: &str) -> Option<u32> {
    let (pid, rest) = line.trim_start().split_once(' ')?;
    let (parent, command) = rest.trim_start().split_once(' ')?;
    let (_, env) = command.split_once(args)?;
    let (_, engine) = env.split_once(&format!(" {STARTED_BY}="))?;
    let engine = engine.split(' ').next()?;
    (engine != parent).then(|| pid.parse().ok())?
}

/// `None` when it has ended or is another user's.
fn is_left(pid: u32, args: &str) -> Option<bool> {
    let read = |what: &str| std::fs::read(format!("/proc/{pid}/{what}")).ok();
    if !String::from_utf8_lossy(&read("cmdline")?).contains(args) {
        return Some(false);
    }
    let environ = read("environ")?;
    let prefix = format!("{STARTED_BY}=");
    let engine = environ
        .split(|b| *b == 0)
        .find_map(|e| e.strip_prefix(prefix.as_bytes()))?;
    let stat = String::from_utf8_lossy(&read("stat")?).into_owned();
    // The parent is the second field after the name, which is in brackets and may hold anything.
    let parent = stat.get(stat.rfind(')')? + 2..)?.split(' ').nth(1)?;
    Some(engine != parent.as_bytes())
}

/// Start the native server without a shell (stdin/stdout ignored, stderr piped and bounded to its last
/// 2000 chars). On Linux `LD_LIBRARY_PATH` is prefixed with the binary's directory. A launch error is not
/// returned as `Err`: it surfaces through `WhisperProc::failure` as
/// `Could not start whisper-server: <message>`, an exit as `whisper-server exited (<code|signal>)`, each
/// followed by `: <trimmed stderr>` when stderr is non-empty. On Windows the server ends with this program, also when that
/// is killed.
pub fn spawn_whisper_server(bin: &str, args: &[String]) -> WhisperProc {
    let mut cmd = Command::new(bin);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    if cfg!(target_os = "linux") {
        // ELF needs an explicit library directory; macOS uses @loader_path and Windows the exe directory.
        let mut lib_path = std::ffi::OsString::from(posix_dirname(bin));
        if let Some(prev) = std::env::var_os("LD_LIBRARY_PATH").filter(|p| !p.is_empty()) {
            lib_path.push(":");
            lib_path.push(prev);
        }
        cmd.env("LD_LIBRARY_PATH", lib_path);
    }
    if cfg!(unix) {
        cmd.env(STARTED_BY, std::process::id().to_string());
    }
    let (mut child, job) = match spawn_held(&mut cmd) {
        Ok(started) => started,
        Err(e) => {
            let reason = format!(
                "Could not start whisper-server: {}",
                spawn_error_message(bin, &e)
            );
            return WhisperProc {
                pid: 0,
                kill: Box::new(|| {}),
                failure: Some(Box::new(move || Some(reason.clone()))),
            };
        }
    };
    let stderr = Arc::new(Mutex::new(Vec::<u8>::new()));
    let (done_tx, done_rx) = mpsc::channel::<()>();
    if let Some(mut pipe) = child.stderr.take() {
        let buf = Arc::clone(&stderr);
        std::thread::spawn(move || {
            let _done = done_tx; // dropped at EOF: disconnects the receiver
            let mut chunk = [0u8; 4096];
            loop {
                match pipe.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => {
                        let mut b = buf.lock().unwrap_or_else(PoisonError::into_inner);
                        b.extend_from_slice(&chunk[..n]);
                        if b.len() > STDERR_KEEP_BYTES {
                            let cut = b.len() - STDERR_KEEP_BYTES;
                            b.drain(..cut);
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
        });
    }
    let pid = child.id();
    let native = Arc::new(Mutex::new(Native {
        child,
        _job: job,
        exit: None,
        stderr_done: done_rx,
    }));
    let for_kill = Arc::clone(&native);
    WhisperProc {
        pid,
        kill: Box::new(move || {
            let mut n = for_kill.lock().unwrap_or_else(PoisonError::into_inner);
            if n.poll_exit().is_none() {
                terminate(&mut n.child);
                drop(n);
                // Reap off-thread so a stopped server never lingers as a zombie, without
                // blocking the caller (or `failure()`) while it shuts down.
                let reap = Arc::clone(&for_kill);
                std::thread::spawn(move || {
                    while reap
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .poll_exit()
                        .is_none()
                    {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                });
            }
        }),
        failure: Some(Box::new(move || {
            let mut n = native.lock().unwrap_or_else(PoisonError::into_inner);
            let exit = n.poll_exit()?;
            let raw = stderr.lock().unwrap_or_else(PoisonError::into_inner);
            let text = String::from_utf8_lossy(&raw);
            let tail = js_trim(last_utf16_units(&text, STDERR_KEEP_UNITS));
            Some(if tail.is_empty() {
                exit
            } else {
                format!("{exit}: {tail}")
            })
        })),
    }
}

/// Node keeps the last 2000 UTF-16 units of decoded stderr. Raw bytes are bounded well above that
/// (2000 units never span more than 8000 bytes) and decoded when a failure is read.
const STDERR_KEEP_UNITS: usize = 2000;
const STDERR_KEEP_BYTES: usize = 8192;

/// What ends the server when this program ends, in any way: its port and its model would stay taken otherwise.
#[cfg(windows)]
type Held = lucid_base::owned_child::KillJob;
/// Nothing does: `left_whisper_servers` finds it on Linux.
#[cfg(not(windows))]
type Held = ();

/// Without a console window (Node `windowsHide`).
#[cfg(windows)]
fn spawn_held(cmd: &mut Command) -> std::io::Result<(Child, Held)> {
    use lucid_base::owned_child::{SUSPENDED, hold_until_closed};
    use std::os::windows::{io::AsHandle as _, process::CommandExt as _};
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut child = cmd.creation_flags(CREATE_NO_WINDOW | SUSPENDED).spawn()?;
    match hold_until_closed(child.as_handle(), child.id()) {
        Ok(job) => Ok((child, job)),
        Err(e) => {
            let _ = child.kill();
            Err(e)
        }
    }
}

#[cfg(not(windows))]
fn spawn_held(cmd: &mut Command) -> std::io::Result<(Child, Held)> {
    cmd.spawn().map(|child| (child, ()))
}

/// A spawned native child plus its first observed exit reason.
struct Native {
    child: Child,
    /// Ends the server with this program.
    _job: Held,
    exit: Option<String>,
    stderr_done: Receiver<()>,
}

impl Native {
    /// The recorded exit reason, reaping the child the first time it is seen exited. On that first
    /// sighting, give the stderr reader a moment to drain what the child wrote before exiting.
    fn poll_exit(&mut self) -> Option<String> {
        if self.exit.is_none()
            && let Ok(Some(status)) = self.child.try_wait()
        {
            self.exit = Some(format!("whisper-server exited ({})", exit_label(status)));
            let _ = self.stderr_done.recv_timeout(Duration::from_millis(250));
        }
        self.exit.clone()
    }
}

/// Node's `signal ?? code ?? "unknown"` for an exit event.
fn exit_label(status: ExitStatus) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(sig) = status.signal() {
            return signal_name(sig);
        }
    }
    status
        .code()
        .map_or_else(|| "unknown".to_string(), |c| c.to_string())
}

/// Node's signal name for a signal number; an unnamed signal prints its number.
#[cfg(unix)]
fn signal_name(sig: i32) -> String {
    #[cfg(target_os = "linux")]
    const NAMES: [&str; 31] = [
        "SIGHUP",
        "SIGINT",
        "SIGQUIT",
        "SIGILL",
        "SIGTRAP",
        "SIGABRT",
        "SIGBUS",
        "SIGFPE",
        "SIGKILL",
        "SIGUSR1",
        "SIGSEGV",
        "SIGUSR2",
        "SIGPIPE",
        "SIGALRM",
        "SIGTERM",
        "SIGSTKFLT",
        "SIGCHLD",
        "SIGCONT",
        "SIGSTOP",
        "SIGTSTP",
        "SIGTTIN",
        "SIGTTOU",
        "SIGURG",
        "SIGXCPU",
        "SIGXFSZ",
        "SIGVTALRM",
        "SIGPROF",
        "SIGWINCH",
        "SIGPOLL",
        "SIGPWR",
        "SIGSYS",
    ];
    #[cfg(not(target_os = "linux"))]
    const NAMES: [&str; 31] = [
        "SIGHUP",
        "SIGINT",
        "SIGQUIT",
        "SIGILL",
        "SIGTRAP",
        "SIGABRT",
        "SIGEMT",
        "SIGFPE",
        "SIGKILL",
        "SIGBUS",
        "SIGSEGV",
        "SIGSYS",
        "SIGPIPE",
        "SIGALRM",
        "SIGTERM",
        "SIGURG",
        "SIGSTOP",
        "SIGTSTP",
        "SIGCONT",
        "SIGCHLD",
        "SIGTTIN",
        "SIGTTOU",
        "SIGIO",
        "SIGXCPU",
        "SIGXFSZ",
        "SIGVTALRM",
        "SIGPROF",
        "SIGWINCH",
        "SIGINFO",
        "SIGUSR1",
        "SIGUSR2",
    ];
    usize::try_from(sig - 1)
        .ok()
        .and_then(|i| NAMES.get(i))
        .map_or_else(|| sig.to_string(), |n| (*n).to_string())
}

/// Node `proc.kill()`: SIGTERM on unix. The child is not reaped yet, so its pid cannot be recycled.
#[cfg(unix)]
fn terminate(child: &mut Child) {
    unsafe extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    const SIGTERM: i32 = 15;
    if let Ok(pid) = i32::try_from(child.id()) {
        // SAFETY: kill(2) takes plain integers and touches no memory; the pid is our unreaped child.
        unsafe {
            kill(pid, SIGTERM);
        }
    }
}

#[cfg(not(unix))]
fn terminate(child: &mut Child) {
    let _ = child.kill();
}

/// Node's spawn error message: `spawn <file> <ERRNO>` for the common codes.
fn spawn_error_message(bin: &str, e: &std::io::Error) -> String {
    use std::io::ErrorKind;
    match e.kind() {
        ErrorKind::NotFound => format!("spawn {bin} ENOENT"),
        ErrorKind::PermissionDenied => format!("spawn {bin} EACCES"),
        _ => format!("spawn {bin} {e}"),
    }
}

/// Node `path.posix.dirname`.
fn posix_dirname(p: &str) -> &str {
    if p.is_empty() {
        return ".";
    }
    let has_root = p.starts_with('/');
    let trimmed = p.trim_end_matches('/');
    if trimmed.is_empty() {
        return "/";
    }
    match trimmed.rfind('/') {
        None => {
            if has_root {
                "/"
            } else {
                "."
            }
        }
        Some(i) => {
            let dir = trimmed[..i].trim_end_matches('/');
            if dir.is_empty() { "/" } else { dir }
        }
    }
}

/// JS `s.slice(-n)` over UTF-16 units; a surrogate pair cut in half is dropped whole.
fn last_utf16_units(s: &str, n: usize) -> &str {
    let mut units = 0;
    for (i, c) in s.char_indices().rev() {
        units += c.len_utf16();
        if units > n {
            return &s[i + c.len_utf8()..];
        }
    }
    s
}

/// JS whitespace (`WhiteSpace` + `LineTerminator`), used by `trim()` and `Number()`.
pub(crate) fn is_js_whitespace(c: char) -> bool {
    c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}')
}

/// JS `String.prototype.trim`.
fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_whitespace)
}

/// JS `Number(string)`: trimmed, empty is 0, `0x`/`0o`/`0b` integers, `Infinity`, decimal literals,
/// NaN for anything else.
pub(crate) fn js_number(s: &str) -> f64 {
    let t = s.trim_matches(is_js_whitespace);
    if t.is_empty() {
        return 0.0;
    }
    let radix = match t.get(..2) {
        Some("0x" | "0X") => 16,
        Some("0o" | "0O") => 8,
        Some("0b" | "0B") => 2,
        _ => 0,
    };
    if radix != 0 {
        let digits = &t[2..];
        if digits.is_empty() {
            return f64::NAN;
        }
        // ponytail: f64 accumulation, exact up to 2^53 (JS rounds huge literals exactly).
        return digits
            .chars()
            .try_fold(0.0, |acc, c| {
                c.to_digit(radix)
                    .map(|d| acc * f64::from(radix) + f64::from(d))
            })
            .unwrap_or(f64::NAN);
    }
    let unsigned = t.strip_prefix(['+', '-']).unwrap_or(t);
    if unsigned == "Infinity" {
        return if t.starts_with('-') {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        };
    }
    if is_decimal_literal(unsigned) {
        t.parse().unwrap_or(f64::NAN)
    } else {
        f64::NAN
    }
}

/// JS `StrUnsignedDecimalLiteral` without `Infinity`: `1`, `1.`, `.5`, `1.5e-3`.
fn is_decimal_literal(s: &str) -> bool {
    let b = s.as_bytes();
    let mut i = 0;
    let digits = |i: &mut usize| {
        let start = *i;
        while *i < b.len() && b[*i].is_ascii_digit() {
            *i += 1;
        }
        *i - start
    };
    let mut mantissa = digits(&mut i);
    if i < b.len() && b[i] == b'.' {
        i += 1;
        mantissa += digits(&mut i);
    }
    if mantissa == 0 {
        return false;
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        i += 1;
        if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
            i += 1;
        }
        if digits(&mut i) == 0 {
            return false;
        }
    }
    i == b.len()
}

/// The subset of a fetch `Response` the download flow reads.
#[expect(
    missing_debug_implementations,
    reason = "holds a boxed `dyn Read` body, which has no Debug"
)]
pub struct HttpResponse {
    /// TS `res.ok` (2xx status).
    pub ok: bool,
    /// HTTP status; 0 when unknown.
    pub status: u16,
    /// Raw `content-length` header value (parsed with JS `Number()` semantics), None when absent.
    pub content_length: Option<String>,
    /// The response body stream; None when the response has no body.
    pub body: Option<Box<dyn Read>>,
}

/// Injected fetch + fs for [`download_whisper_model`]. `Err(message)` models a rejected promise.
#[expect(
    clippy::type_complexity,
    reason = "boxed callback signatures mirror the TS deps one-to-one"
)]
#[expect(
    missing_debug_implementations,
    reason = "holds boxed `dyn Fn` callbacks, which have no Debug"
)]
pub struct DownloadIo<'a> {
    /// TS `fetch(url)`.
    pub fetch: Box<dyn Fn(&str) -> Result<HttpResponse, String> + 'a>,
    /// Stream the body to `path`, returning the bytes written; reports byte counts as they land.
    pub write_stream:
        Box<dyn Fn(&str, Box<dyn Read>, &mut dyn FnMut(u64)) -> Result<u64, String> + 'a>,
    /// Read the first N bytes of a file.
    pub read_head: Box<dyn Fn(&str, usize) -> Result<Vec<u8>, String> + 'a>,
    /// Rename `from` to `to`.
    pub rename: Box<dyn Fn(&str, &str) -> Result<(), String> + 'a>,
    /// Delete a file.
    pub remove: Box<dyn Fn(&str) -> Result<(), String> + 'a>,
}

/// Outcome of [`download_whisper_model`] (TS `{ ok: true, path, bytes } | { ok: false, reason }`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
#[non_exhaustive]
pub enum DownloadResult {
    /// The model was downloaded, checked and renamed into place.
    Ok {
        /// Final model path.
        path: String,
        /// Bytes written.
        bytes: u64,
    },
    /// The download failed; nothing was committed.
    Err {
        /// Human-readable failure reason.
        reason: String,
    },
}

impl DownloadResult {
    /// TS `r.ok`.
    pub fn is_ok(&self) -> bool {
        matches!(self, DownloadResult::Ok { .. })
    }
}

/// Download `model` to `dest_path` via `<dest>.part` + rename, streaming progress and running the
/// fail-closed integrity gate (`looks_like_whisper_model`) before committing. Never panics or errors:
/// every failure is a `DownloadResult::Err`.
pub fn download_whisper_model(
    model: &WhisperModel,
    dest_path: &str,
    io: &DownloadIo<'_>,
    on_progress: Option<&mut dyn FnMut(f64)>,
) -> DownloadResult {
    let tmp = format!("{dest_path}.part");
    let mut on_progress = on_progress;
    let mut attempt = || -> Result<DownloadResult, String> {
        let res = (io.fetch)(model.url)?;
        let body = match res.body {
            Some(body) if res.ok => body,
            _ => {
                return Ok(DownloadResult::Err {
                    reason: format!("download failed (HTTP {})", res.status),
                });
            }
        };
        let length = js_number(res.content_length.as_deref().unwrap_or("0"));
        // JS `Number(..) || fallback`: 0 and NaN are falsy.
        let total = if length == 0.0 || length.is_nan() {
            f64::from(model.approx_mb) * 1024.0 * 1024.0
        } else {
            length
        };
        let mut seen = 0.0;
        let bytes = (io.write_stream)(&tmp, body, &mut |n| {
            #[expect(
                clippy::as_conversions,
                clippy::cast_precision_loss,
                reason = "TS adds a JS Number; u64 to f64 rounds exactly as Number does"
            )]
            let n = n as f64;
            seen += n;
            if let Some(cb) = on_progress.as_mut() {
                let f = seen / total;
                // JS Math.min(1, f): NaN stays NaN.
                cb(if f > 1.0 { 1.0 } else { f });
            }
        })?;
        let head = (io.read_head)(&tmp, 16)?;
        let check = looks_like_whisper_model(&head, bytes, f64::from(model.approx_mb));
        if !check.ok {
            let _ = (io.remove)(&tmp);
            return Ok(DownloadResult::Err {
                reason: check.reason.unwrap_or("integrity check failed").to_string(),
            });
        }
        (io.rename)(&tmp, dest_path)?;
        Ok(DownloadResult::Ok {
            path: dest_path.to_string(),
            bytes,
        })
    };
    attempt().unwrap_or_else(|reason| {
        let _ = (io.remove)(&tmp);
        DownloadResult::Err { reason }
    })
}
