// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of the client side of `desktop/engine_discovery.ts` (P-TUI.0, ADR-0419; ADR-0503): find a running
//! engine from the files it publishes and PROVE it with the nonce handshake. Fail-closed: any parse,
//! read, ownership or health problem is "no engine". Writing the files is the engine's job (`dev.ts`).

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Map, Value};

use super::js;
use super::launch_keys::{Nonce, Token};
use super::port_guard::{HealthVerdict, health_verdict};
use super::supervisor::http_health;

/// The nonce-only record `engine-nonce-<port>.json` (`engine_discovery.ts:34`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineNonceRecord {
    /// Engine pid.
    pub pid: u32,
    /// Bound port.
    pub port: u16,
    /// The per-launch health nonce.
    pub nonce: Nonce,
    /// Engine version.
    pub version: String,
    /// Build flavor.
    pub flavor: String,
    /// Launch time (ISO), the newest-first sort key.
    pub started_at: String,
}

/// The token-bearing `engine-discovery-<port>.json` (`engine_discovery.ts:48`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineDiscovery {
    /// The nonce record fields.
    pub record: EngineNonceRecord,
    /// The per-launch UI token (`x-lucid-token`).
    pub token: Token,
}

const NONCE_KEYS: [&str; 7] = [
    "v",
    "pid",
    "port",
    "nonce",
    "version",
    "flavor",
    "startedAt",
];

/// `discoveryDir` (`engine_discovery.ts:59`): `LUCID_DATA_ROOT` when non-empty, else `<home>/.omp`.
pub fn discovery_dir(data_root: Option<&str>, home: &Path) -> PathBuf {
    data_root
        .filter(|s| !s.is_empty())
        .map_or_else(|| home.join(".omp"), PathBuf::from)
}

/// `discoveryPath` (`engine_discovery.ts:64`).
pub fn discovery_path(dir: &Path, port: u16) -> PathBuf {
    dir.join(format!("engine-discovery-{port}.json"))
}

/// `nonceDir` (`engine_discovery.ts:70`): `LUCID_DISCOVERY_NONCE_DIR` when non-empty, else [`discovery_dir`].
pub fn nonce_dir(nonce_dir_env: Option<&str>, data_root: Option<&str>, home: &Path) -> PathBuf {
    nonce_dir_env
        .filter(|s| !s.is_empty())
        .map_or_else(|| discovery_dir(data_root, home), PathBuf::from)
}

/// `noncePath` (`engine_discovery.ts:75`).
pub fn nonce_path(dir: &Path, port: u16) -> PathBuf {
    dir.join(format!("engine-nonce-{port}.json"))
}

fn non_blank(d: &Map<String, Value>, k: &str) -> Option<String> {
    d.get(k)
        .and_then(Value::as_str)
        .filter(|s| !js::trim(s).is_empty())
        .map(str::to_owned)
}

fn parse_fields(d: &Map<String, Value>) -> Option<EngineNonceRecord> {
    if d.get("v").and_then(Value::as_f64) != Some(1.0) {
        return None;
    }
    let pid = js::to_u32(d.get("pid").and_then(Value::as_f64)?).filter(|&p| p > 0)?;
    let port = js::to_u32(d.get("port").and_then(Value::as_f64)?)
        .and_then(|p| u16::try_from(p).ok())
        .filter(|&p| p > 0)?;
    Some(EngineNonceRecord {
        pid,
        port,
        nonce: Nonce::new(non_blank(d, "nonce")?),
        version: non_blank(d, "version")?,
        flavor: non_blank(d, "flavor")?,
        started_at: non_blank(d, "startedAt")?,
    })
}

fn parse_object(raw: &str) -> Option<Map<String, Value>> {
    match serde_json::from_str(raw).ok()? {
        Value::Object(m) => Some(m),
        _ => None,
    }
}

/// `parseDiscovery` (`engine_discovery.ts:97`): None for anything off-shape.
pub fn parse_discovery(raw: &str) -> Option<EngineDiscovery> {
    let d = parse_object(raw)?;
    let record = parse_fields(&d)?;
    let token = non_blank(&d, "token")?;
    Some(EngineDiscovery {
        record,
        token: Token::new(token),
    })
}

/// `parseNonceRecord` (`engine_discovery.ts:107`): exactly the seven keys, so a token never rides along.
pub fn parse_nonce_record(raw: &str) -> Option<EngineNonceRecord> {
    let d = parse_object(raw)?;
    if d.len() != NONCE_KEYS.len() || !NONCE_KEYS.iter().all(|k| d.contains_key(*k)) {
        return None;
    }
    parse_fields(&d)
}

/// Why a `LUCID_DISCOVERY_NONCE_GROUP` could not be resolved.
#[derive(Debug)]
#[non_exhaustive]
pub enum NonceGroupError {
    /// The group database could not be read.
    Unreadable {
        /// The group file.
        file: PathBuf,
        /// The group name asked for.
        group: String,
    },
    /// No such group name.
    NotFound {
        /// The group file.
        file: PathBuf,
        /// The group name asked for.
        group: String,
    },
    /// A numeric gid beyond `u32` (TS would pass the number on to `chown`, which fails there).
    OutOfRange(String),
}

impl fmt::Display for NonceGroupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unreadable { file, group } => write!(
                f,
                "cannot read {} to resolve group \"{group}\"",
                file.display()
            ),
            Self::NotFound { file, group } => {
                write!(f, "group \"{group}\" is not in {}", file.display())
            }
            Self::OutOfRange(s) => write!(f, "gid {s} is out of range"),
        }
    }
}

impl std::error::Error for NonceGroupError {}

/// `resolveNonceGroup` (`engine_discovery.ts:139`): None when unset or blank; digits as a gid; else the
/// name's gid from `group_file` (`/etc/group`).
///
/// # Errors
/// The file is unreadable, the name is not in it, or a numeric gid does not fit `u32`.
pub fn resolve_nonce_group(
    spec: Option<&str>,
    group_file: &Path,
) -> Result<Option<u32>, NonceGroupError> {
    let s = spec.map(js::trim).unwrap_or_default();
    if s.is_empty() {
        return Ok(None);
    }
    let digits = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    if digits(s) {
        return s
            .parse()
            .map(Some)
            .map_err(|_| NonceGroupError::OutOfRange(s.to_owned()));
    }
    let text = fs::read_to_string(group_file).map_err(|_| NonceGroupError::Unreadable {
        file: group_file.into(),
        group: s.to_owned(),
    })?;
    for line in text.split('\n') {
        let mut f = line.split(':');
        let (name, gid) = (f.next(), f.nth(1));
        if name == Some(s)
            && let Some(gid) = gid.filter(|g| digits(g))
        {
            return gid
                .parse()
                .map(Some)
                .map_err(|_| NonceGroupError::OutOfRange(gid.to_owned()));
        }
    }
    Err(NonceGroupError::NotFound {
        file: group_file.into(),
        group: s.to_owned(),
    })
}

/// `readDiscovery` (`engine_discovery.ts:153`): unreadable or off-shape is None.
pub fn read_discovery(path: &Path) -> Option<EngineDiscovery> {
    parse_discovery(&fs::read_to_string(path).ok()?)
}

/// `readNonceRecord` (`engine_discovery.ts:158`).
pub fn read_nonce_record(path: &Path) -> Option<EngineNonceRecord> {
    parse_nonce_record(&fs::read_to_string(path).ok()?)
}

/// This process's uid (`process.getuid()`): the owner of `/proc/self` on Linux, `id -ru` elsewhere.
#[cfg(unix)]
fn my_uid() -> Option<u32> {
    use std::os::unix::fs::MetadataExt as _;
    static UID: std::sync::LazyLock<Option<u32>> = std::sync::LazyLock::new(|| {
        fs::metadata("/proc/self")
            .map(|m| m.uid())
            .ok()
            .or_else(|| {
                let out = std::process::Command::new("id").arg("-ru").output().ok()?;
                String::from_utf8_lossy(&out.stdout).trim().parse().ok()
            })
    });
    *UID
}

/// `trustedOnPosix` (`engine_discovery.ts:166`): owned by this uid and no `mask` permission bits set.
/// Always true on Windows.
fn trusted_on_posix(path: &Path, mask: u32) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        fs::metadata(path).is_ok_and(|m| Some(m.uid()) == my_uid() && m.mode() & mask == 0)
    }
    #[cfg(not(unix))]
    {
        let _ = (path, mask);
        true
    }
}

/// Whose files a listing accepts.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Trust {
    /// Dir and files must pass `trustedOnPosix`.
    OwnerOnly,
    /// No ownership check.
    Any,
}

fn list_newest_first<T>(
    dir: &Path,
    prefix: &str,
    read: impl Fn(&Path) -> Option<T>,
    started_at: impl Fn(&T) -> &str,
    trust: Trust,
) -> Vec<(PathBuf, T)> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let owner_only = trust == Trust::OwnerOnly;
    if owner_only && !trusted_on_posix(dir, 0o002) {
        return Vec::new();
    }
    let mut out: Vec<(PathBuf, T)> = entries
        .filter_map(Result::ok)
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let port = name.strip_prefix(prefix)?.strip_suffix(".json")?;
            if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let path = dir.join(&name);
            if owner_only && !trusted_on_posix(&path, 0o022) {
                return None;
            }
            let rec = read(&path)?;
            Some((path, rec))
        })
        .collect();
    out.sort_by(|a, b| started_at(&b.1).cmp(started_at(&a.1)));
    out
}

/// `listDiscoveries` (`engine_discovery.ts:190`): parseable, owner-held discovery files, newest first.
pub fn list_discoveries(dir: &Path) -> Vec<(PathBuf, EngineDiscovery)> {
    list_newest_first(
        dir,
        "engine-discovery-",
        read_discovery,
        |d| &d.record.started_at,
        Trust::OwnerOnly,
    )
}

/// `listNonceRecords` (`engine_discovery.ts:197`): parseable nonce records, newest first, no owner check.
pub fn list_nonce_records(dir: &Path) -> Vec<(PathBuf, EngineNonceRecord)> {
    list_newest_first(
        dir,
        "engine-nonce-",
        read_nonce_record,
        |r| &r.started_at,
        Trust::Any,
    )
}

/// `verifyDiscovery` (`engine_discovery.ts:204`): GET `/api/health` with a 2s timeout and demand the
/// record's own nonce back. Any error is false.
pub fn verify_discovery(port: u16, nonce: &Nonce) -> bool {
    http_health(port, Duration::from_secs(2)).is_ok_and(|(ok, body)| {
        // `res.json()` throws on a non-JSON body, which is false.
        serde_json::from_str::<Value>(&body)
            .is_ok_and(|b| health_verdict(nonce.expose(), ok.then_some(&b)) == HealthVerdict::Ours)
    })
}

/// `removeDiscovery` (`engine_discovery.ts:219`): best-effort, idempotent.
pub fn remove_discovery(path: &Path) {
    let _ = fs::remove_file(path);
}

/// `pidAlive` (`engine_discovery.ts:224`): does a process with this pid exist (someone else's counts)?
///
/// Linux: `/proc/<pid>` exists. Other unix: `ps -p` exit status (another user's process counts).
/// Windows: `tasklist` lists it, with no console window and a 5s limit; a `tasklist` that cannot run or fails counts
/// as alive, so a wrong answer leaves the engine running. (TS `process.kill(0, 0)` is true for pid 0; callers never
/// pass 0.)
pub fn pid_alive(pid: u32) -> bool {
    if cfg!(target_os = "linux") {
        return Path::new("/proc").join(pid.to_string()).exists();
    }
    if cfg!(windows) {
        let spec = super::CommandSpec::new(
            "tasklist",
            ["/NH", "/FO", "CSV", "/FI", &format!("PID eq {pid}")]
                .map(str::to_owned)
                .into(),
        );
        let out = super::run_with_timeout(&spec, Duration::from_secs(5));
        let stdout = out
            .as_ref()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| o.stdout.as_slice());
        return tasklist_alive(pid, stdout);
    }
    std::process::Command::new("ps")
        .args(["-p", &pid.to_string()])
        .output()
        .is_ok_and(|o| o.status.success())
}

/// `tasklist` CSV output (`None`: it did not run or failed) lists `pid`, or cannot tell.
fn tasklist_alive(pid: u32, stdout: Option<&[u8]>) -> bool {
    stdout.is_none_or(|s| String::from_utf8_lossy(s).contains(&format!("\"{pid}\"")))
}

/// `pruneStaleDiscovery` (`engine_discovery.ts:233`): call after verification failed; removes the file
/// only when its pid is gone. Returns whether it was removed.
pub fn prune_stale_discovery(
    path: &Path,
    d: &EngineDiscovery,
    alive: impl Fn(u32) -> bool,
) -> bool {
    if alive(d.record.pid) {
        return false;
    }
    remove_discovery(path);
    true
}

/// A unique temp dir for tests.
#[cfg(test)]
pub(crate) fn temp_dir(tag: &str) -> std::io::Result<PathBuf> {
    use std::sync::atomic::{AtomicU32, Ordering};
    static N: AtomicU32 = AtomicU32::new(0);
    let d = std::env::temp_dir().join(format!(
        "lucid-shell-{tag}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&d)?;
    Ok(d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tasklist_failure_counts_as_alive() {
        assert!(
            tasklist_alive(42, None),
            "tasklist did not run: keep the engine"
        );
        assert!(tasklist_alive(42, Some(b"\"bun.exe\",\"42\",\"Console\"")));
        assert!(!tasklist_alive(42, Some(b"INFO: No tasks are running")));
        assert!(!tasklist_alive(
            42,
            Some(b"\"bun.exe\",\"420\",\"Console\"")
        ));
    }

    fn fixture() -> Value {
        serde_json::from_str(include_str!(
            "../../../../fixtures/lucid-shell/engine/discovery.json"
        ))
        .expect("fixture")
    }

    fn record(v: &Value) -> Option<EngineNonceRecord> {
        let o = v.as_object()?;
        let s = |k: &str| o[k].as_str().expect("str").to_owned();
        Some(EngineNonceRecord {
            pid: u32::try_from(o["pid"].as_u64().expect("pid")).expect("pid"),
            port: u16::try_from(o["port"].as_u64().expect("port")).expect("port"),
            nonce: Nonce::new(s("nonce")),
            version: s("version"),
            flavor: s("flavor"),
            started_at: s("startedAt"),
        })
    }

    #[test]
    fn golden_dirs_and_parse() {
        let f = fixture();
        let home = Path::new(f["home"].as_str().expect("home"));
        for c in f["dirs"].as_array().expect("dirs") {
            let env = |k: &str| c["env"].get(k).and_then(Value::as_str);
            assert_eq!(
                discovery_dir(env("LUCID_DATA_ROOT"), home),
                Path::new(c["discoveryDir"].as_str().expect("d"))
            );
            assert_eq!(
                nonce_dir(
                    env("LUCID_DISCOVERY_NONCE_DIR"),
                    env("LUCID_DATA_ROOT"),
                    home
                ),
                Path::new(c["nonceDir"].as_str().expect("n"))
            );
            assert_eq!(
                discovery_path(Path::new("/d"), 5319),
                Path::new(c["discoveryPath"].as_str().expect("p"))
            );
            assert_eq!(
                nonce_path(Path::new("/d"), 5320),
                Path::new(c["noncePath"].as_str().expect("p"))
            );
        }
        for c in f["parse"].as_array().expect("parse") {
            let raw = c["raw"].as_str().expect("raw");
            let want = record(&c["discovery"]).map(|r| EngineDiscovery {
                record: r,
                token: Token::new(c["discovery"]["token"].as_str().expect("t").into()),
            });
            assert_eq!(parse_discovery(raw), want, "{raw}");
            assert_eq!(parse_nonce_record(raw), record(&c["nonceRecord"]), "{raw}");
        }
    }

    #[test]
    fn golden_nonce_group() {
        let f = fixture();
        let dir = temp_dir("group").expect("tmp");
        let file = dir.join("group");
        fs::write(&file, f["groupFile"].as_str().expect("g")).expect("write");
        for c in f["groups"].as_array().expect("groups") {
            let got = resolve_nonce_group(c["spec"].as_str(), &file);
            match (&got, c["result"].get("gid")) {
                (Ok(g), Some(w)) => assert_eq!(g.map(u64::from), w.as_u64()),
                (Err(e), None) => assert_eq!(
                    e.to_string()
                        .replace(&file.display().to_string(), "<groupFile>"),
                    c["result"]["error"].as_str().expect("e")
                ),
                _ => panic!("{c}: {got:?}"),
            }
        }
        fs::remove_dir_all(dir).expect("cleanup");
    }

    #[cfg(unix)]
    #[test]
    fn lists_owner_held_newest_first_and_prunes() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = temp_dir("disc").expect("tmp");
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).expect("chmod");
        let body = |port: u16, at: &str| {
            format!(
                r#"{{"v":1,"pid":4000000000,"port":{port},"nonce":"n","version":"1","flavor":"agent","startedAt":"{at}","token":"secret-tok"}}"#
            )
        };
        fs::write(discovery_path(&dir, 1), body(1, "2026-01-01")).expect("w");
        fs::write(discovery_path(&dir, 2), body(2, "2026-02-01")).expect("w");
        fs::write(discovery_path(&dir, 3), body(3, "2026-03-01")).expect("w");
        fs::set_permissions(discovery_path(&dir, 3), fs::Permissions::from_mode(0o666))
            .expect("chmod");
        fs::write(dir.join("engine-discovery-x.json"), body(4, "2027")).expect("w");
        for p in [1, 2] {
            fs::set_permissions(discovery_path(&dir, p), fs::Permissions::from_mode(0o600))
                .expect("chmod");
        }
        let found = list_discoveries(&dir);
        assert_eq!(
            found.iter().map(|(_, d)| d.record.port).collect::<Vec<_>>(),
            [2, 1]
        );
        assert!(!format!("{found:?}").contains("secret-tok"));
        let (path, d) = &found[0];
        assert!(!prune_stale_discovery(path, d, |_| true));
        assert!(path.exists());
        assert!(prune_stale_discovery(path, d, |_| false));
        assert!(!path.exists());
        assert!(pid_alive(std::process::id()));
        fs::remove_dir_all(dir).expect("cleanup");
    }
}
