// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! How a terminal client finds a running engine (port of `desktop/engine_discovery.ts`, ADR-0419,
//! ADR-0503): the engine publishes one file per launch, and a client PROVES the engine behind it
//! with the nonce handshake. Fail-closed: any parse, read, ownership or health problem is "no
//! engine". The one exception points the other way: a process check that cannot answer says ALIVE,
//! so a running engine's file is never pruned.
//!
//! `lucid-shell/src/engine/discovery.rs` holds an earlier port of the reading half.

use std::fmt;
use std::fs;
use std::io::{self, Read as _, Write as _};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use lucid_base::json;
use lucid_base::port_guard::{HealthVerdict, health_verdict};
use serde_json::Value;

use crate::proc::{Captured, run_bounded};
use crate::{fsio, js};

/// A discovery file is under 1 KiB.
const FILE_CAP: u64 = 64 * 1024;
const GROUP_FILE_CAP: u64 = 4 * 1024 * 1024;
/// The largest `/api/health` response read.
const HEALTH_CAP: usize = 64 * 1024;
const HEALTH_TIMEOUT: Duration = Duration::from_secs(2);
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);
/// Exactly the keys a nonce record may carry, so a token never rides along.
const NONCE_KEYS: [&str; 7] = [
    "v",
    "pid",
    "port",
    "nonce",
    "version",
    "flavor",
    "startedAt",
];

/// The nonce-only record `engine-nonce-<port>.json`: enough to find and prove the engine, nothing
/// that opens a route. `Debug` redacts the nonce.
#[derive(Clone, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "the engine and tests build it field by field, as the TS object"
)]
pub struct EngineNonceRecord {
    /// Engine pid.
    pub pid: u32,
    /// Bound port.
    pub port: u16,
    /// The per-launch health nonce.
    pub nonce: String,
    /// Engine version.
    pub version: String,
    /// Build flavor.
    pub flavor: String,
    /// Launch time (ISO 8601), the newest-first sort key.
    pub started_at: String,
}

impl fmt::Debug for EngineNonceRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EngineNonceRecord")
            .field("pid", &self.pid)
            .field("port", &self.port)
            .field("nonce", &"<redacted>")
            .field("version", &self.version)
            .field("flavor", &self.flavor)
            .field("started_at", &self.started_at)
            .finish()
    }
}

/// The token-bearing `engine-discovery-<port>.json`. `Debug` redacts the token.
#[derive(Clone, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "the engine and tests build it field by field, as the TS object"
)]
pub struct EngineDiscovery {
    /// The nonce record fields.
    pub record: EngineNonceRecord,
    /// The per-launch UI token (`x-lucid-token`), which opens every route.
    pub token: String,
}

impl fmt::Debug for EngineDiscovery {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EngineDiscovery")
            .field("record", &self.record)
            .field("token", &"<redacted>")
            .finish()
    }
}

/// The install's data folder (`LUCID_DATA_ROOT`) when set, else `<home>/.omp`.
pub fn discovery_dir(data_root: Option<&str>, home: &Path) -> PathBuf {
    data_root
        .filter(|s| !s.is_empty())
        .map_or_else(|| home.join(".omp"), PathBuf::from)
}

/// One token file per bound port.
pub fn discovery_path(dir: &Path, port: u16) -> PathBuf {
    dir.join(format!("engine-discovery-{port}.json"))
}

/// `LUCID_DISCOVERY_NONCE_DIR` when set, else [`discovery_dir`].
pub fn nonce_dir(named: Option<&str>, data_root: Option<&str>, home: &Path) -> PathBuf {
    named
        .filter(|s| !s.is_empty())
        .map_or_else(|| discovery_dir(data_root, home), PathBuf::from)
}

/// One nonce record per bound port.
pub fn nonce_path(dir: &Path, port: u16) -> PathBuf {
    dir.join(format!("engine-nonce-{port}.json"))
}

/// A JSON number that is an integer in `1..=u32::MAX` (`5319.0` counts, as in JS).
fn positive_int(v: Option<&Value>) -> Option<u32> {
    let n = v?.as_f64()?;
    if n < 1.0 || n.fract() != 0.0 || n > f64::from(u32::MAX) {
        return None;
    }
    format!("{n:.0}").parse().ok()
}

fn parse_fields(d: &serde_json::Map<String, Value>) -> Option<EngineNonceRecord> {
    if d.get("v").and_then(Value::as_f64) != Some(1.0) {
        return None;
    }
    let text = |k: &str| {
        d.get(k)
            .and_then(Value::as_str)
            .filter(|s| !js::trim(s).is_empty())
            .map(str::to_owned)
    };
    Some(EngineNonceRecord {
        pid: positive_int(d.get("pid"))?,
        port: u16::try_from(positive_int(d.get("port"))?).ok()?,
        nonce: text("nonce")?,
        version: text("version")?,
        flavor: text("flavor")?,
        started_at: text("startedAt")?,
    })
}

fn parse_object(raw: &str) -> Option<serde_json::Map<String, Value>> {
    match json::parse(raw).ok()? {
        Value::Object(m) => Some(m),
        _ => None,
    }
}

/// Parse a token file. Anything off-shape is None: a client never acts on a guess.
pub fn parse_discovery(raw: &str) -> Option<EngineDiscovery> {
    let d = parse_object(raw)?;
    let record = parse_fields(&d)?;
    let token = d.get("token")?.as_str()?;
    (!js::trim(token).is_empty()).then(|| EngineDiscovery {
        record,
        token: token.to_owned(),
    })
}

/// Parse a nonce record. A record carrying a token or any other key is None.
pub fn parse_nonce_record(raw: &str) -> Option<EngineNonceRecord> {
    let d = parse_object(raw)?;
    if d.len() != NONCE_KEYS.len() || !NONCE_KEYS.iter().all(|k| d.contains_key(*k)) {
        return None;
    }
    parse_fields(&d)
}

/// `JSON.stringify(record, null, 2)` in the interface's key order.
fn to_json(r: &EngineNonceRecord, token: Option<&str>) -> String {
    let text = |s: &str| Value::from(s).to_string();
    let mut fields = vec![
        ("v", "1".to_owned()),
        ("pid", r.pid.to_string()),
        ("port", r.port.to_string()),
        ("nonce", text(&r.nonce)),
        ("version", text(&r.version)),
        ("flavor", text(&r.flavor)),
        ("startedAt", text(&r.started_at)),
    ];
    if let Some(token) = token {
        fields.push(("token", text(token)));
    }
    let lines: Vec<String> = fields
        .iter()
        .map(|(k, v)| format!("  \"{k}\": {v}"))
        .collect();
    format!("{{\n{}\n}}\n", lines.join(",\n"))
}

fn make_parent(path: &Path) -> io::Result<()> {
    match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => fs::create_dir_all(dir),
        _ => Ok(()),
    }
}

/// Write the token file, mode 0600, through a temp file and a rename.
///
/// # Errors
/// Any I/O error creating the folder, writing or renaming; no temp file is left.
pub fn write_discovery(path: &Path, d: &EngineDiscovery) -> io::Result<()> {
    make_parent(path)?;
    let body = to_json(&d.record, Some(&d.token));
    fsio::replace_file(path, body.as_bytes(), |_| Ok(()))
}

/// Write the nonce-only record. `gid` None: 0600, owner only. A gid: the temp file is given to that
/// group and made 0640 BEFORE the rename, so the record never appears with the wrong group. On
/// Windows `gid` does nothing, as Node's `chownSync` does there.
///
/// # Errors
/// Any I/O error, including a group the OS refuses; then no record and no temp file is left.
pub fn write_nonce_record(path: &Path, r: &EngineNonceRecord, gid: Option<u32>) -> io::Result<()> {
    make_parent(path)?;
    fsio::replace_file(path, to_json(r, None).as_bytes(), |file| {
        share_with_group(file, gid)
    })
}

#[cfg(unix)]
fn share_with_group(file: &fs::File, gid: Option<u32>) -> io::Result<()> {
    use std::os::unix::fs::{PermissionsExt as _, fchown};
    let Some(gid) = gid else { return Ok(()) };
    fchown(file, None, Some(gid))?;
    file.set_permissions(fs::Permissions::from_mode(0o640))
}

#[cfg(not(unix))]
#[expect(clippy::unnecessary_wraps, reason = "same signature as the unix half")]
fn share_with_group(_: &fs::File, _: Option<u32>) -> io::Result<()> {
    Ok(())
}

/// Why `LUCID_DISCOVERY_NONCE_GROUP` could not be resolved. The engine then publishes no record.
#[derive(Debug)]
#[non_exhaustive]
pub enum NonceGroupError {
    /// The group database could not be read.
    Unreadable {
        /// The group file.
        file: PathBuf,
        /// The group asked for.
        group: String,
        /// The read failure.
        source: io::Error,
    },
    /// No such group name.
    NotFound {
        /// The group file.
        file: PathBuf,
        /// The group asked for.
        group: String,
    },
    /// A gid that does not fit 32 bits (TS would hand it to `chown`, which fails there).
    OutOfRange(String),
}

impl fmt::Display for NonceGroupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unreadable { file, group, .. } => write!(
                f,
                "cannot read {} to resolve group \"{group}\"",
                file.display()
            ),
            Self::NotFound { file, group } => {
                write!(f, "group \"{group}\" is not in {}", file.display())
            }
            Self::OutOfRange(gid) => write!(f, "gid {gid} is out of range"),
        }
    }
}

impl std::error::Error for NonceGroupError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Unreadable { source, .. } => Some(source),
            Self::NotFound { .. } | Self::OutOfRange(_) => None,
        }
    }
}

/// The group the nonce record is shared with: None when unset or blank, digits as a gid, else the
/// name looked up in `group_file` (`/etc/group`).
///
/// # Errors
/// The file is unreadable, the name is not in it, or the gid does not fit 32 bits.
pub fn resolve_nonce_group(
    spec: Option<&str>,
    group_file: &Path,
) -> Result<Option<u32>, NonceGroupError> {
    let name = spec.map(js::trim).unwrap_or_default();
    if name.is_empty() {
        return Ok(None);
    }
    let digits = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    let gid = |t: &str| {
        t.parse()
            .map(Some)
            .map_err(|_| NonceGroupError::OutOfRange(t.to_owned()))
    };
    if digits(name) {
        return gid(name);
    }
    let text = fsio::read_text(group_file, GROUP_FILE_CAP).map_err(|source| {
        NonceGroupError::Unreadable {
            file: group_file.to_owned(),
            group: name.to_owned(),
            source,
        }
    })?;
    for line in text.split('\n') {
        let mut fields = line.split(':');
        let (entry, number) = (fields.next(), fields.nth(1));
        if entry == Some(name)
            && let Some(number) = number.filter(|g| digits(g))
        {
            return gid(number);
        }
    }
    Err(NonceGroupError::NotFound {
        file: group_file.to_owned(),
        group: name.to_owned(),
    })
}

/// Read one token file; unreadable or off-shape is None.
pub fn read_discovery(path: &Path) -> Option<EngineDiscovery> {
    parse_discovery(&fsio::read_text(path, FILE_CAP).ok()?)
}

/// Read one nonce record; unreadable or off-shape (a token in it included) is None.
pub fn read_nonce_record(path: &Path) -> Option<EngineNonceRecord> {
    parse_nonce_record(&fsio::read_text(path, FILE_CAP).ok()?)
}

/// This process's real uid (`process.getuid()`), or None when it cannot be learned.
#[cfg(unix)]
fn my_uid() -> Option<u32> {
    static UID: std::sync::LazyLock<Option<u32>> = std::sync::LazyLock::new(|| {
        if cfg!(target_os = "linux") {
            let status = fsio::read_text(Path::new("/proc/self/status"), FILE_CAP).ok()?;
            let line = status.lines().find_map(|l| l.strip_prefix("Uid:"))?;
            line.split_whitespace().next()?.parse().ok()
        } else {
            let out = run_bounded(Command::new("/usr/bin/id").arg("-ru"), PROBE_TIMEOUT)?;
            out.success
                .then(|| String::from_utf8_lossy(&out.stdout).trim().parse().ok())?
        }
    });
    *UID
}

/// Owned by this user and no `mask` permission bit set. Windows has no such check. An unknown uid
/// trusts nothing.
fn trusted(meta: &fs::Metadata, mask: u32) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        my_uid() == Some(meta.uid()) && meta.mode() & mask == 0
    }
    #[cfg(not(unix))]
    {
        let _ = (meta, mask);
        true
    }
}

/// Whose files a listing accepts.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Trust {
    /// The folder and every file must be this user's (token files).
    OwnerOnly,
    /// No ownership check (nonce records may be another user's, shared by group).
    Any,
}

/// The entries of `dir` named `<prefix><digits>.json` that `parse` accepts, newest launch first.
fn list_newest_first<T>(
    dir: &Path,
    prefix: &str,
    trust: Trust,
    parse: impl Fn(&str) -> Option<T>,
    started_at: impl Fn(&T) -> &str,
) -> Vec<(PathBuf, T)> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    // A group member can add files to a 0775 folder but never one this user owns.
    if trust == Trust::OwnerOnly && !fs::metadata(dir).is_ok_and(|m| trusted(&m, 0o002)) {
        return Vec::new();
    }
    let mut names: Vec<String> = entries
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| {
            n.strip_prefix(prefix)
                .and_then(|rest| rest.strip_suffix(".json"))
                .is_some_and(|port| !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()))
        })
        .collect();
    names.sort_unstable();
    let mut out: Vec<(PathBuf, T)> = names
        .iter()
        .filter_map(|name| {
            let path = dir.join(name);
            // Judge the handle that is read, not the path: a swap in between cannot pass.
            let (file, meta) = fsio::open_regular(&path).ok()?;
            if trust == Trust::OwnerOnly && !trusted(&meta, 0o022) {
                return None;
            }
            let record = parse(&fsio::read_capped(file, FILE_CAP).ok()?)?;
            Some((path, record))
        })
        .collect();
    out.sort_by(|a, b| started_at(&b.1).cmp(started_at(&a.1)));
    out
}

/// Every parseable token file in `dir`, newest launch first. Only files this user holds count, since
/// a client hands the token to the port the file names.
pub fn list_discoveries(dir: &Path) -> Vec<(PathBuf, EngineDiscovery)> {
    list_newest_first(
        dir,
        "engine-discovery-",
        Trust::OwnerOnly,
        parse_discovery,
        |d| &d.record.started_at,
    )
}

/// Every parseable nonce record in `dir`, newest launch first. A record carries no secret a route
/// accepts, and the client still proves the engine with [`verify_discovery`].
pub fn list_nonce_records(dir: &Path) -> Vec<(PathBuf, EngineNonceRecord)> {
    list_newest_first(dir, "engine-nonce-", Trust::Any, parse_nonce_record, |r| {
        &r.started_at
    })
}

/// One `/api/health` answer.
#[derive(Clone, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "injected fetchers build it, as a TS Response"
)]
pub struct HealthResponse {
    /// Status 200 to 299.
    pub ok: bool,
    /// The body, which carries the nonce.
    pub body: Vec<u8>,
}

impl fmt::Debug for HealthResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HealthResponse")
            .field("ok", &self.ok)
            .field("body", &"<redacted>")
            .finish()
    }
}

/// Prove the engine on `d.port` is alive AND ours: `/api/health` must echo this record's nonce
/// within 2 seconds. Any error, timeout, non-2xx or foreign answer is false.
pub fn verify_discovery(d: &EngineNonceRecord) -> bool {
    verify_discovery_with(&d.nonce, || fetch_health(d.port, HEALTH_TIMEOUT))
}

/// [`verify_discovery`] with an injected fetch.
pub fn verify_discovery_with(
    nonce: &str,
    fetch: impl FnOnce() -> io::Result<HealthResponse>,
) -> bool {
    let Ok(response) = fetch() else { return false };
    let text = String::from_utf8_lossy(&response.body);
    // `res.json()` drops a BOM and throws on anything that is not JSON.
    let Ok(body) = json::parse(text.strip_prefix('\u{feff}').unwrap_or(&text)) else {
        return false;
    };
    health_verdict(nonce, response.ok, Some(&body)) == HealthVerdict::Ours
}

fn invalid(what: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what)
}

/// GET `http://127.0.0.1:<port>/api/health` with one deadline and a size cap. HTTP/1.0 forbids a
/// chunked reply, so the body ends at `Content-Length` or at close. Redirects are not followed.
fn fetch_health(port: u16, timeout: Duration) -> io::Result<HealthResponse> {
    let deadline = Instant::now() + timeout;
    let left = || {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            Err(io::Error::from(io::ErrorKind::TimedOut))
        } else {
            Ok(left)
        }
    };
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut stream = TcpStream::connect_timeout(&address, left()?)?;
    stream.set_write_timeout(Some(left()?))?;
    let request = format!(
        "GET /api/health HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\nAccept: */*\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(request.as_bytes())?;
    let mut raw = Vec::new();
    let mut chunk = [0_u8; 4096];
    loop {
        if let Some(done) = parse_response(&raw, Peer::Sending)? {
            return Ok(done);
        }
        stream.set_read_timeout(Some(left()?))?;
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) if raw.len() + n > HEALTH_CAP => return Err(invalid("health reply too large")),
            Ok(n) => raw.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    parse_response(&raw, Peer::Closed)?.ok_or_else(|| invalid("truncated health reply"))
}

/// Whether more bytes can still arrive.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Peer {
    Sending,
    Closed,
}

/// None while more bytes are needed.
fn parse_response(raw: &[u8], peer: Peer) -> io::Result<Option<HealthResponse>> {
    let Some(end) = raw.windows(4).position(|w| w == b"\r\n\r\n") else {
        return Ok(None);
    };
    let head = String::from_utf8_lossy(&raw[..end]);
    let mut lines = head.split("\r\n");
    let code: u16 = lines
        .next()
        .and_then(|l| l.strip_prefix("HTTP/1."))
        .and_then(|l| l.split(' ').nth(1))
        .and_then(|c| c.parse().ok())
        .ok_or_else(|| invalid("bad status line"))?;
    let mut length = None;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        if name.eq_ignore_ascii_case("transfer-encoding") {
            return Err(invalid("chunked reply to an HTTP/1.0 request"));
        }
        if name.eq_ignore_ascii_case("content-length") {
            length = Some(
                value
                    .trim()
                    .parse::<usize>()
                    .map_err(|_| invalid("bad content length"))?,
            );
        }
    }
    let body = &raw[end + 4..];
    let body = match length {
        Some(n) => body.get(..n),
        None => (peer == Peer::Closed).then_some(body),
    };
    Ok(body.map(|b| HealthResponse {
        ok: (200..300).contains(&code),
        body: b.to_vec(),
    }))
}

/// Remove the engine's own file on exit. Best-effort: a leftover fails verification anyway.
pub fn remove_discovery(path: &Path) {
    let _ = fs::remove_file(path);
}

/// Does a process with this pid exist (someone else's counts)? False only when the OS positively
/// says there is none; a check that cannot run, times out or is refused says true.
pub fn pid_alive(pid: u32) -> bool {
    if cfg!(windows) {
        return windows_pid_alive(pid);
    }
    if cfg!(target_os = "linux") && Path::new(&format!("/proc/{pid}")).exists() {
        return true;
    }
    // Not finding /proc/<pid> proves nothing (hidepid, no procfs): ask the kernel through kill -0.
    let mut command = Command::new("/bin/sh");
    command
        .args(["-c", "kill -0 \"$1\"", "sh", &pid.to_string()])
        .env("LC_ALL", "C");
    !kill_says_gone(run_bounded(&mut command, PROBE_TIMEOUT).as_ref())
}

fn kill_says_gone(answer: Option<&Captured>) -> bool {
    answer.is_some_and(|a| {
        !a.success && String::from_utf8_lossy(&a.stderr).contains("No such process")
    })
}

fn windows_pid_alive(pid: u32) -> bool {
    let env: std::collections::HashMap<String, String> = std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .collect();
    let mut command = Command::new(lucid_base::exe_path::system32_exe("tasklist.exe", &env));
    command.args(["/NH", "/FO", "CSV", "/FI", &format!("PID eq {pid}")]);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000); // CREATE_NO_WINDOW
    !tasklist_says_gone(pid, run_bounded(&mut command, PROBE_TIMEOUT).as_ref())
}

fn tasklist_says_gone(pid: u32, answer: Option<&Captured>) -> bool {
    answer.is_some_and(|a| {
        a.success && !String::from_utf8_lossy(&a.stdout).contains(&format!("\"{pid}\""))
    })
}

/// Call only after verification failed: removes a killed engine's leftover file (it holds a token)
/// when its process is gone. A live or unknown pid keeps it. Returns whether it was pruned.
pub fn prune_stale_discovery(
    path: &Path,
    d: &EngineDiscovery,
    alive: impl FnOnce(u32) -> bool,
) -> bool {
    if alive(d.record.pid) {
        return false;
    }
    remove_discovery(path);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "the exit status of a case"
    )]
    fn answer(success: bool, stdout: &str, stderr: &str) -> Captured {
        Captured {
            success,
            stdout: stdout.into(),
            stderr: stderr.into(),
        }
    }

    #[test]
    fn a_process_check_that_fails_means_alive() {
        assert!(!kill_says_gone(None), "kill did not answer");
        assert!(!kill_says_gone(Some(&answer(true, "", ""))));
        assert!(!kill_says_gone(Some(&answer(
            false,
            "",
            "kill: (1) - Operation not permitted"
        ))));
        assert!(!kill_says_gone(Some(&answer(false, "", "sh: not found"))));
        assert!(kill_says_gone(Some(&answer(
            false,
            "",
            "sh: 1: kill: No such process"
        ))));
        assert!(!tasklist_says_gone(42, None), "tasklist did not answer");
        assert!(!tasklist_says_gone(42, Some(&answer(false, "", "denied"))));
        assert!(!tasklist_says_gone(
            42,
            Some(&answer(true, "\"bun.exe\",\"42\",\"Console\"", ""))
        ));
        assert!(tasklist_says_gone(
            42,
            Some(&answer(true, "\"bun.exe\",\"420\",\"Console\"", ""))
        ));
    }
}
