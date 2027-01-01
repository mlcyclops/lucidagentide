// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! How a terminal client finds a running engine (port of `desktop/engine_discovery.ts`, ADR-0419,
//! ADR-0503): the engine publishes one file per launch, and a client PROVES the engine behind it
//! with the nonce handshake. The files of every engine lie in `~/.lucid-engine/<key>/`, one folder
//! per data folder (ADR-R014). Fail-closed: any parse, read, ownership or health problem is "no
//! engine". The one exception points the other way: a process check that cannot answer says ALIVE,
//! so a running engine's file is never pruned.
//!
//! `lucid-shell/src/engine/discovery.rs` holds an earlier port of the reading half.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io::{self, Read as _, Write as _};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use lucid_base::json;
use lucid_base::port_guard::{HealthVerdict, health_verdict};
use serde_json::Value;
use serde_json::value::RawValue;
use sha2::{Digest as _, Sha256};

#[cfg(unix)]
use crate::proc::run_bounded;
use crate::{fsio, js};

/// A discovery file is under 1 KiB.
const FILE_CAP: u64 = 64 * 1024;
/// The most of a longer file that is looked through for [`unread_discoveries`].
const LOOSE_CAP: u64 = 4 * 1024 * 1024;
const GROUP_FILE_CAP: u64 = 4 * 1024 * 1024;
/// The largest `/api/health` response read.
const HEALTH_CAP: usize = 64 * 1024;
const HEALTH_TIMEOUT: Duration = Duration::from_secs(2);
#[cfg(unix)]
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

/// The engine's data folder (`engineDataDir`): `LUCID_DATA_ROOT` when set, else `<home>/.omp`. It
/// tells one of the user's engines from another. Its token files lie in its folder of
/// [`engine_files_dir`].
pub fn data_dir(data_root: Option<&str>, home: &Path) -> PathBuf {
    data_root
        .filter(|s| !s.is_empty())
        .map_or_else(|| home.join(".omp"), PathBuf::from)
}

/// The folder of every engine's token files (ADR-R014). Directly in the home folder: a sandbox
/// mounts that one, so no folder on the way can be renamed from inside.
pub fn engine_files_dir(home: &Path) -> PathBuf {
    home.join(".lucid-engine")
}

/// `error` with the folder it is about.
fn cannot_make(dir: &Path, error: &io::Error) -> io::Error {
    io::Error::new(
        error.kind(),
        format!("cannot make {}: {error}", dir.display()),
    )
}

/// Make the folder `dir` with mode 0700 on Unix, and what is missing above it.
fn make_private_dir(dir: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)
}

/// Make [`engine_files_dir`] (0700) when it is not there, for the engine that writes in it and for a
/// sandbox that covers it: an absent folder cannot be covered. `Ok(None)` when there is no home
/// folder to hold it.
///
/// # Errors
/// Naming the folder: it cannot be made, or a link or a file has its name.
pub fn make_engine_files_dir(home: &Path) -> io::Result<Option<PathBuf>> {
    if !home.exists() {
        return Ok(None);
    }
    let dir = engine_files_dir(home);
    #[cfg_attr(not(unix), expect(unused_mut, reason = "only Unix sets a mode"))]
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    match builder.create(&dir) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(cannot_make(&dir, &e)),
        _ => {}
    }
    if !fs::symlink_metadata(&dir)
        .map_err(|e| cannot_make(&dir, &e))?
        .is_dir()
    {
        return Err(io::Error::new(
            io::ErrorKind::NotADirectory,
            format!("{} is not a folder; remove it", dir.display()),
        ));
    }
    Ok(Some(dir))
}

/// The name of a data folder in [`engine_files_dir`] (`dataDirKey`): 16 hex digits of the SHA-256
/// of its real path, in lower case where the file system ignores case. `platform` is `linux`,
/// `darwin` or `win32`.
pub fn data_dir_key(real_dir: &str, platform: &str) -> String {
    let path = if platform == "win32" {
        Cow::from(real_dir.replace('\\', "/"))
    } else {
        Cow::from(real_dir)
    };
    let path = path.trim_end_matches('/');
    let digest = if matches!(platform, "win32" | "darwin") {
        Sha256::digest(path.to_lowercase())
    } else {
        Sha256::digest(path)
    };
    let mut head = [0; 8];
    head.copy_from_slice(&digest[..8]);
    format!("{:016x}", u64::from_be_bytes(head))
}

/// Windows' canonical form without its `\\?\` prefix, as Node's `realpathSync.native` gives it.
fn without_verbatim(real: &str) -> Cow<'_, str> {
    match real.strip_prefix(r"\\?\UNC\") {
        Some(share) => format!(r"\\{share}").into(),
        None => real.strip_prefix(r"\\?\").unwrap_or(real).into(),
    }
}

/// Where the token files of the engines on this data folder lie (`discoveryDir`): the folder in
/// [`engine_files_dir`] named by the real path of [`data_dir`], or by the path as given when the
/// data folder is not there.
pub fn discovery_dir(data_root: Option<&str>, home: &Path) -> PathBuf {
    let data = data_dir(data_root, home);
    let real = fs::canonicalize(&data);
    let real = real.as_deref().unwrap_or(&data).to_string_lossy();
    let platform = if cfg!(windows) {
        "win32"
    } else if cfg!(target_os = "macos") {
        "darwin"
    } else {
        "linux"
    };
    engine_files_dir(home).join(data_dir_key(&without_verbatim(&real), platform))
}

/// `write` once more when a folder it made is gone under it: an engine that ends removes its empty
/// key folder.
fn again_if_gone<T>(mut write: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    match write() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => write(),
        done => done,
    }
}

/// Make a file of a new name in `dir` and remove it.
fn prove_writable(dir: &Path) -> io::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    loop {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let probe = dir.join(format!(".probe-{}-{n}", std::process::id()));
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&probe)
        {
            Ok(_) => return fs::remove_file(probe),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
}

/// [`discovery_dir`] for the one who is about to start an engine or is one: makes the data folder
/// and the home folder when they are missing, [`make_engine_files_dir`] and the key folder (0700),
/// and proves that a file can be made in it. A data folder that cannot be made is no error here, as
/// in `dev.ts`: the engine is started and ends by its own error.
///
/// # Errors
/// Naming the folder: the home folder, [`engine_files_dir`] or the key folder cannot be made or
/// written in. An empty `home` names none.
pub fn prepare_discovery_dir(data_root: Option<&str>, home: &Path) -> io::Result<PathBuf> {
    let _ = fs::create_dir_all(data_dir(data_root, home));
    fs::create_dir_all(home).map_err(|e| cannot_make(home, &e))?;
    if make_engine_files_dir(home)?.is_none() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "there is no home folder",
        ));
    }
    let dir = discovery_dir(data_root, home);
    again_if_gone(|| make_private_dir(&dir).and_then(|()| prove_writable(&dir)))
        .map_err(|e| io::Error::new(e.kind(), format!("cannot write in {}: {e}", dir.display())))?;
    Ok(dir)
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

/// Write the token file, mode 0600, through a temp file and a rename. A missing folder is made,
/// 0700 on Unix (ADR-R014).
///
/// # Errors
/// Any I/O error creating the folder, writing or renaming; no temp file is left.
pub fn write_discovery(path: &Path, d: &EngineDiscovery) -> io::Result<()> {
    let body = to_json(&d.record, Some(&d.token));
    again_if_gone(|| {
        match path.parent() {
            Some(dir) if !dir.as_os_str().is_empty() => make_private_dir(dir)?,
            _ => {}
        }
        fsio::replace_file(path, body.as_bytes(), |_| Ok(()))
    })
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

/// The entries of `dir` named `<prefix><digits>.json` that `trust` accepts, by name, each open.
fn open_named(dir: &Path, prefix: &str, trust: Trust) -> Vec<(PathBuf, fs::File)> {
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
    names
        .iter()
        .filter_map(|name| {
            let path = dir.join(name);
            // Judge the handle that is read, not the path: a swap in between cannot pass.
            let (file, meta) = fsio::open_regular(&path).ok()?;
            if trust == Trust::OwnerOnly && !trusted(&meta, 0o022) {
                return None;
            }
            Some((path, file))
        })
        .collect()
}

/// The entries of `dir` named `<prefix><digits>.json` that `parse` accepts, newest launch first.
fn list_newest_first<T>(
    dir: &Path,
    prefix: &str,
    trust: Trust,
    parse: impl Fn(&str) -> Option<T>,
    started_at: impl Fn(&T) -> &str,
) -> Vec<(PathBuf, T)> {
    let mut out: Vec<(PathBuf, T)> = open_named(dir, prefix, trust)
        .into_iter()
        .filter_map(|(path, file)| {
            let record = parse(&fsio::read_capped(file, FILE_CAP).ok()?)?;
            Some((path, record))
        })
        .collect();
    out.sort_by(|a, b| started_at(&b.1).cmp(started_at(&a.1)));
    out
}

/// The token files of `dir` this reader does not judge and the TypeScript may read, each with the port
/// it names: longer than 64 KiB, a process number past 32 bits, a `startedAt` that is no ISO time (so it
/// has no place in the order), or JSON this reader cannot hold that names a `port` and a `token`. A file
/// with no port to be found is not among them. One over 4 MiB is not looked through: its port is `None`.
pub fn unread_discoveries(dir: &Path) -> Vec<(PathBuf, Option<u16>)> {
    open_named(dir, "engine-discovery-", Trust::OwnerOnly)
        .into_iter()
        .filter_map(|(path, file)| {
            if file.metadata().ok()?.len() > LOOSE_CAP {
                return Some((path, None));
            }
            let text = fsio::read_capped(file, LOOSE_CAP).ok()?;
            Some((path, Some(port_refused_here(&text)?)))
        })
        .collect()
}

/// The port `raw`, which is a whole file, names, when the file is refused here and may be a token file to
/// the TypeScript.
fn port_refused_here(raw: &str) -> Option<u16> {
    if let Some(d) = parse_discovery(raw) {
        let long = u64::try_from(raw.len()).map_or(true, |n| n > FILE_CAP);
        return (long || !is_iso_time(&d.record.started_at)).then_some(d.record.port);
    }
    match json::parse(raw) {
        Ok(Value::Object(mut d)) => {
            let wide = d
                .get("pid")
                .and_then(Value::as_f64)
                .is_some_and(|p| p > f64::from(u32::MAX) && p.fract() == 0.0);
            if !wide {
                return None;
            }
            d.insert("pid".to_owned(), Value::from(1));
            parse_discovery(&Value::Object(d).to_string()).map(|d| d.record.port)
        }
        // A number past a double, or nesting past 128: whole objects to `JSON.parse`.
        Err(json::Error::Unheld(_)) => {
            let d = json::from_slice::<BTreeMap<String, Box<RawValue>>>(raw.as_bytes()).ok()?;
            d.get("token")?;
            let port = serde_json::from_str::<Value>(d.get("port")?.get()).ok()?;
            u16::try_from(positive_int(Some(&port))?).ok()
        }
        // Not an object, or `JSON.parse` throws too.
        Ok(_) | Err(_) => None,
    }
}

/// Whether `text` has the shape of `Date.toISOString()`, as the engine writes `startedAt`. Only between
/// two of these is the order by bytes the TypeScript's order.
fn is_iso_time(text: &str) -> bool {
    let shape = b"0000-00-00T00:00:00.000Z";
    text.len() == shape.len()
        && text.bytes().zip(shape).all(|(b, &s)| match s {
            b'0' => b.is_ascii_digit(),
            _ => b == s,
        })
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
    let health = |reply: HttpReply| match reply.encoding {
        Some(_) => Err(invalid("an encoded reply")),
        None => Ok(HealthResponse {
            ok: (200..300).contains(&reply.status),
            body: reply.body,
        }),
    };
    loop {
        if let Some(done) = parse_http_reply(&raw, Peer::Sending)? {
            return health(done);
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
    parse_http_reply(&raw, Peer::Closed)?
        .ok_or_else(|| invalid("truncated health reply"))
        .and_then(health)
}

/// The most bytes of the status line and headers of a reply, and the most header lines. An engine sends
/// a handful of short ones; Bun refuses more than 255.
const HEAD_CAP: usize = 16 * 1024;
const HEADER_LINES: usize = 100;

/// One HTTP reply of an engine on loopback.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct HttpReply {
    /// The status, 200 to 999.
    pub status: u16,
    /// The body, which may hold a key or a nonce.
    pub body: Vec<u8>,
    /// The `Location` header, for a redirect.
    pub location: Option<String>,
    /// The `Content-Encoding` headers other than `identity`, joined; `body` is then as sent.
    pub encoding: Option<String>,
}

impl fmt::Debug for HttpReply {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpReply")
            .field("status", &self.status)
            .field("body", &"<redacted>")
            .field("location", &self.location.as_ref().map(|_| "<redacted>"))
            .field("encoding", &self.encoding)
            .finish()
    }
}

/// Whether more bytes of a reply can still arrive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "a peer is still sending or has closed"
)]
pub enum Peer {
    /// The connection is open.
    Sending,
    /// The engine has closed it.
    Closed,
}

/// Read the reply to an HTTP/1.0 request from the bytes `raw` so far. `None` while more are needed. The one reader of both engine clients, and a narrow one: it takes
/// nothing that Bun's `fetch`, which the TypeScript asks with, refuses.
///
/// - The status line is `HTTP/1.0` or `HTTP/1.1`, one space and three digits from 200, then the end of
///   the line or a space and a reason.
/// - Each line ends in CR LF. A header is a token, a colon and a value; neither the value nor the reason
///   holds a control byte other than a tab.
/// - `Content-Length` comes at most once and holds digits only. Without it the body ends at close.
/// - `Transfer-Encoding` is refused. A `Content-Encoding` other than `identity` is named in
///   [`HttpReply::encoding`], for the caller to refuse or decode.
/// - 204, 205 and 304 have no body.
///
/// # Errors
/// What is wrong with the reply.
pub fn parse_http_reply(raw: &[u8], peer: Peer) -> io::Result<Option<HttpReply>> {
    let Some(end) = raw.windows(4).position(|w| w == b"\r\n\r\n") else {
        return if raw.len() > HEAD_CAP {
            Err(invalid("the reply's head is too large"))
        } else {
            Ok(None)
        };
    };
    if end > HEAD_CAP {
        return Err(invalid("the reply's head is too large"));
    }
    // Every line of the head, without its CR LF.
    let mut lines = raw[..end + 2]
        .split_inclusive(|&b| b == b'\n')
        .map(|line| line.strip_suffix(b"\r\n"));
    let status = lines
        .next()
        .flatten()
        .and_then(status_of)
        .ok_or_else(|| invalid("bad status line"))?;
    let mut length = None;
    let mut location = None;
    let mut encoding: Option<String> = None;
    for (at, line) in lines.enumerate() {
        let (name, value) = line
            .and_then(header_of)
            .filter(|_| at < HEADER_LINES)
            .ok_or_else(|| invalid("bad header"))?;
        if name.eq_ignore_ascii_case(b"location") {
            location = Some(String::from_utf8_lossy(value).into_owned());
        }
        if name.eq_ignore_ascii_case(b"transfer-encoding") {
            return Err(invalid("chunked reply to an HTTP/1.0 request"));
        }
        if name.eq_ignore_ascii_case(b"content-encoding")
            && !value.eq_ignore_ascii_case(b"identity")
        {
            let value = String::from_utf8_lossy(value).to_ascii_lowercase();
            encoding = Some(encoding.map_or(value.clone(), |was| format!("{was}, {value}")));
        }
        if name.eq_ignore_ascii_case(b"content-length") {
            let n = std::str::from_utf8(value)
                .ok()
                .filter(|v| v.bytes().all(|b| b.is_ascii_digit()))
                .and_then(|v| v.parse::<usize>().ok())
                .filter(|_| length.is_none())
                .ok_or_else(|| invalid("bad content length"))?;
            length = Some(n);
        }
    }
    let body = &raw[end + 4..];
    let body = if matches!(status, 204 | 205 | 304) {
        Some(&body[..0])
    } else {
        match length {
            Some(n) => body.get(..n),
            None => (peer == Peer::Closed).then_some(body),
        }
    };
    Ok(body.map(|b| HttpReply {
        status,
        body: b.to_vec(),
        location,
        encoding,
    }))
}

/// No control byte other than a tab.
fn is_text(bytes: &[u8]) -> bool {
    bytes
        .iter()
        .all(|&b| b == b'\t' || (b >= b' ' && b != 0x7f))
}

fn status_of(line: &[u8]) -> Option<u16> {
    let rest = line
        .strip_prefix(b"HTTP/1.1 ")
        .or_else(|| line.strip_prefix(b"HTTP/1.0 "))?;
    let (code, reason) = rest.split_at_checked(3)?;
    let digits = code.iter().all(u8::is_ascii_digit);
    let spaced = reason.first().is_none_or(|&b| b == b' ');
    let status = std::str::from_utf8(code).ok()?.parse().ok()?;
    (digits && spaced && is_text(reason) && status >= 200).then_some(status)
}

/// The name of a header line and its value without the spaces and tabs around it.
fn header_of(line: &[u8]) -> Option<(&[u8], &[u8])> {
    let colon = line.iter().position(|&b| b == b':')?;
    let (name, value) = (&line[..colon], &line[colon + 1..]);
    let token = |b: &u8| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(b);
    let blank = |b: &u8| matches!(b, b' ' | b'\t');
    let from = value.iter().position(|b| !blank(b)).unwrap_or(value.len());
    let to = value
        .iter()
        .rposition(|b| !blank(b))
        .map_or(from, |i| i + 1);
    (!name.is_empty() && name.iter().all(token) && is_text(value)).then(|| (name, &value[from..to]))
}

/// Remove the engine's own file on exit. Best-effort: a leftover fails verification anyway.
pub fn remove_discovery(path: &Path) {
    let _ = fs::remove_file(path);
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
