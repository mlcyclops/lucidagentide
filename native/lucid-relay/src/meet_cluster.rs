// MR-1 phase 1 section 2 (docs/multi-relay/contract-mr1-phase1.md): one org cluster of two Meeting Hub relays, one
// active and one warm standby. relay.json `cluster` names this node, its peer and the witness; `cluster-state.json`
// in the state folder holds the role and epoch once the node has started (the file wins over relay.json after the
// first start). The active lists its replica set (2.2) under a generation that grows at every save and serves it to
// the pinned peer certificate only (2.3); the standby pulls it into its own state folder and refuses people (2.4).
// The witness (meet_witness.rs, 2.5) decides who may be active: the active renews a blob lease and fences itself
// when it cannot; a standby with `auto_promote` takes over once the active is silent and the lease is free. A role
// change writes `cluster-state.json` and exits 0 so systemd starts the relay again in its new role; until then the
// process neither serves nor pulls.
//
//   lucid-relay meet cluster status|promote [--force] --yes|demote --yes|handover --yes --config <relay.json>
//
// The commands work on the state folder: with the relay stopped (no `cluster.lock` holder) they change the files
// themselves; with it running they leave `cluster-command.json` for the running relay, which answers in
// `cluster-command-result.json` (`status` reads `cluster-status.json`, written by the running relay every 10 s).
//
// MR-2a (docs/multi-relay/plan-mr2a.md, `cluster.mode = "mesh"`): N nodes of the signed v2 directory instead of one
// peer. The witness lease is the coordinator lease (section 6): a replica takes it when the coordinator is silent, a
// majority of the directory answers and none heard the coordinator, after a delay by its rank (freshest first, then
// directory priority); a coordinator whose batches a majority has not acknowledged within `lease_s` fences itself and
// stops renewing. The change log, the mesh routes and the probes live behind `MeshView` (meet_mesh.rs); the set files
// behind `SetStore`. Pair mode (the default) is MR-1 unchanged.
//
//   lucid-relay meet cluster handover [--to <node>] --yes|directory --in <wire.json> --config <relay.json>   (mesh)

use crate::meet::{kv, log_error, log_info, log_warn, Settings};
use crate::meet_json::{self as pj, obj, Obj};
use crate::meet_witness::Witness;
use parking_lot::{Condvar, Mutex, MutexGuard};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

pub const STATE_FILE: &str = "cluster-state.json";
pub const REPLICA_FILE: &str = "cluster-replica.json";
pub const STATUS_FILE: &str = "cluster-status.json";
pub const COMMAND_FILE: &str = "cluster-command.json";
pub const RESULT_FILE: &str = "cluster-command-result.json";
pub const LOCK_FILE: &str = "cluster.lock";
/// 2.2: the replica set, the top-level files and every file of these folders. Nothing else is copied.
/// The release manifest and its history ride along, so a promoted standby offers the same Hub update; so does the
/// organization's brand (TH-1 3), so the standby's guest and web pages look the same.
pub const TOP_FILES: [&str; 9] = ["state.json", "meet-seats.json", "push.secret", "guest.secret", "relays.json", "releases.json", "release-history.json", "brand.json", "brand-logo"];
/// TH-1 3: the top-level files the standby removes when the active no longer lists them (a reset brand, a removed
/// logo). Every other top-level file stays as it is on a standby while the active has none.
const MIRRORED_TOP: [&str; 2] = [crate::meet_brand::RELAY_FILES.doc, crate::meet_brand::RELAY_FILES.logo];
/// The largest brand file a standby takes (the logo is at most 256 KiB, the document far less).
const BRAND_MAX: u64 = crate::meet_brand::LOGO_MAX as u64;
/// The folders of the replica set: kept files, custom emoji images, profile photos (meet_photos.rs) and the state
/// journal that follows state.json (SC-1a, meet_journal.rs: the standby copies each new segment, not the whole state).
pub const SET_DIRS: [&str; 4] = ["files", "emoji", "photos", crate::meet_hub::journal::DIR];
/// MR-2a 9.2: the top-level documents only a mesh replicates (the v2 directory and the relay book), beside TOP_FILES.
pub const MESH_TOP: [&str; 2] = ["relays-v2.json", "meet-relay-book.json"];
/// MR-2a 4: the folders of the mesh set. State travels in the change log, so neither `state.json` nor the journal is
/// a set file in mesh mode.
const MESH_DIRS: [&str; 3] = ["files", "emoji", "photos"];
/// MR-2a 8: the largest document `SetStore::read` hands over inline.
const DOC_MAX: u64 = 256 << 10;
const RELAYS_FILE: &str = "relays.json";
/// 2.3: the longest replica long-poll; a quiet relay answers this often.
pub const WAIT_MAX: u64 = 25;
pub const STANDBY_WORDS: &str = "This relay is a standby. Use the active relay.";
pub const FENCED_WORDS: &str = "This relay is fenced off. Use the active relay.";
/// What the standby takes from its peer: the replica answer and the health answer in bytes, the files a replica
/// answer may list, and the largest file (the relay keeps files of at most 4 GiB, `file_max_mb`).
const MANIFEST_MAX: usize = 16 << 20;
const HEALTH_MAX: usize = 8 << 10;
const ENTRIES_MAX: usize = 100_000;
const FILE_MAX: u64 = 5 << 30;
/// A replicated relay directory is at most 64 KiB serialized (1.2); the file may carry a newline.
const RELAYS_MAX: u64 = 64 * 1024 + 16;
const HEAD_MAX: usize = 16 << 10;
/// A file changed this recently may change again keeping its size and time: Linux stamps files from a clock that
/// moves in ticks (milliseconds apart), some file systems in whole seconds. Its hash is never cached.
const RACY: Duration = Duration::from_secs(3);
const ASIDE_PREFIX: &str = "state.before-epoch-";
const ASIDE_KEEP_S: u64 = 30 * 86_400;
const HANDOVER_WAIT: Duration = Duration::from_secs(60);
/// The standby counts as copying while its last replica request is at most this old.
const HEARD_FRESH: i64 = 60;
const PEER_TIMEOUT: f64 = 5.0;
const STATUS_FRESH: i64 = 30;

// ── relay.json `cluster` (2.1) ───────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Active,
    Standby,
    Fenced,
}

impl Role {
    pub fn word(self) -> &'static str {
        match self {
            Role::Active => "active",
            Role::Standby => "standby",
            Role::Fenced => "fenced",
        }
    }

    pub fn parse(s: &str) -> Option<Role> {
        match s {
            "active" => Some(Role::Active),
            "standby" => Some(Role::Standby),
            "fenced" => Some(Role::Fenced),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PeerSettings {
    pub node: String,
    pub url: String,
    /// The TLS name and port of `url`.
    pub host: String,
    pub port: u16,
    /// The connect target when it is not `host` ("" = `host`).
    pub address: String,
    /// base64url (no padding) SHA-256 of the peer's relay-client certificate SPKI.
    pub spki_sha256: String,
}

/// MR-2a 2: relay.json `cluster.mode`. `pair` (the default) is MR-1 with its one `peer`; `mesh` takes its peers from
/// the signed v2 directory.
#[derive(Clone, Debug, PartialEq)]
pub enum Topology {
    Pair(PeerSettings),
    Mesh,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClusterSettings {
    pub id: String,
    pub node: String,
    /// Read only at the first start; `cluster-state.json` decides afterwards.
    pub role: Role,
    pub topology: Topology,
    pub client_cert: String,
    pub client_key: String,
    /// "" = no witness: no node changes role by itself.
    pub witness_file: String,
    pub lease_s: u64,
    pub promote_after_s: u64,
    pub auto_promote: bool,
}

impl ClusterSettings {
    /// The MR-1 peer; None in mesh mode.
    pub fn peer(&self) -> Option<&PeerSettings> {
        match &self.topology {
            Topology::Pair(p) => Some(p),
            Topology::Mesh => None,
        }
    }

    pub fn is_mesh(&self) -> bool {
        self.topology == Topology::Mesh
    }

    /// The MR-1 peer's node id; "" in mesh mode.
    pub fn peer_node(&self) -> &str {
        self.peer().map_or("", |p| p.node.as_str())
    }

    pub fn mode_word(&self) -> &'static str {
        if self.is_mesh() {
            "mesh"
        } else {
            "pair"
        }
    }
}

const KEYS: [&str; 11] = ["mode", "id", "node", "role", "peer", "client_cert", "client_key", "witness_file", "lease_s", "promote_after_s", "auto_promote"];
const PEER_KEYS: [&str; 4] = ["node", "url", "address", "spki_sha256"];

/// A cluster, node or region id: `^[a-z0-9][a-z0-9-]{0,31}$`.
pub fn word_ok(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty() && b.len() <= 32 && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit()) && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

fn dns_ok(h: &str) -> bool {
    !h.is_empty()
        && h.len() <= 253
        && h.split('.').all(|l| !l.is_empty() && l.len() <= 63 && !l.starts_with('-') && !l.ends_with('-') && l.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-'))
        && h.rsplit('.').next().is_some_and(|tld| tld.bytes().any(|c| c.is_ascii_lowercase()))
}

/// `https://<lower-case DNS name>[:port][/]`: its host and port (443 by default).
pub fn parse_url(url: &str) -> Option<(String, u16)> {
    let rest = url.strip_prefix("https://")?;
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    if rest.contains(['/', '?', '#', '@']) {
        return None;
    }
    let (host, port) = match rest.rsplit_once(':') {
        Some((h, p)) => (h, p.parse::<u16>().ok().filter(|p| *p > 0)?),
        None => (rest, 443),
    };
    dns_ok(host).then(|| (host.to_string(), port))
}

fn unknown(o: &Obj, allowed: &[&str], prefix: &str) -> Result<(), String> {
    let mut extra: Vec<String> = o.keys().filter(|k| !allowed.contains(&k.as_str())).map(|k| format!("{prefix}{k}")).collect();
    extra.sort();
    if extra.is_empty() {
        Ok(())
    } else {
        Err(format!("unknown relay settings: {}", extra.join(", ")))
    }
}

fn text(o: &Obj, k: &str, name: &str) -> Result<String, String> {
    match o.get(k) {
        None => Ok(String::new()),
        Some(Value::String(t)) => Ok(t.trim().to_string()),
        Some(_) => Err(format!("relay settings: {name} must be text")),
    }
}

fn whole(o: &Obj, k: &str, default: u64, lo: u64, hi: u64) -> Result<u64, String> {
    match o.get(k) {
        None => Ok(default),
        Some(v) => v.as_u64().filter(|n| (lo..=hi).contains(n)).ok_or_else(|| format!("relay settings: cluster.{k} must be a whole number of seconds from {lo} to {hi}")),
    }
}

/// relay.json `cluster`: exactly its keys (unknown ones refuse the start), each checked.
pub fn parse(v: &Value) -> Result<ClusterSettings, String> {
    let o = v.as_object().ok_or("relay settings: cluster must be an object")?;
    unknown(o, &KEYS, "cluster.")?;
    let id = text(o, "id", "cluster.id")?;
    let node = text(o, "node", "cluster.node")?;
    for (k, w) in [("id", &id), ("node", &node)] {
        if !word_ok(w) {
            return Err(format!("relay settings: cluster.{k} must be 1 to 32 lower-case letters, digits and hyphens"));
        }
    }
    let role = match o.get("role") {
        Some(Value::String(r)) if r == "active" => Role::Active,
        Some(Value::String(r)) if r == "standby" => Role::Standby,
        _ => return Err("relay settings: cluster.role must be active or standby".into()),
    };
    let mesh = match o.get("mode") {
        None => false,
        Some(Value::String(m)) if m == "pair" => false,
        Some(Value::String(m)) if m == "mesh" => true,
        Some(_) => return Err("relay settings: cluster.mode must be pair or mesh".into()),
    };
    let topology = if mesh {
        // MR-2a 2: the peers of a mesh are the signed directory's nodes
        if o.contains_key("peer") {
            return Err("relay settings: cluster.peer is not used in mesh mode (the peers are the nodes of the signed relay directory)".into());
        }
        Topology::Mesh
    } else {
        Topology::Pair(parse_peer(o, &node)?)
    };
    let client_cert = text(o, "client_cert", "cluster.client_cert")?;
    let client_key = text(o, "client_key", "cluster.client_key")?;
    if client_cert.is_empty() || client_key.is_empty() {
        return Err("relay settings: cluster.client_cert and cluster.client_key are required".into());
    }
    let witness_file = text(o, "witness_file", "cluster.witness_file")?;
    // the active fences itself `lease_s` after its last renewal, before its blob lease (2 x lease_s, at most 60 s)
    // can pass to the standby
    let lease_s = whole(o, "lease_s", 10, 10, 50)?;
    let promote_after_s = whole(o, "promote_after_s", 20, 15, 3600)?;
    let auto_promote = match o.get("auto_promote") {
        None => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err("relay settings: cluster.auto_promote must be true or false".into()),
    };
    Ok(ClusterSettings { id, node, role, topology, client_cert, client_key, witness_file, lease_s, promote_after_s, auto_promote })
}

/// The MR-1 `cluster.peer`, required in pair mode.
fn parse_peer(o: &Obj, node: &str) -> Result<PeerSettings, String> {
    let p = o.get("peer").and_then(Value::as_object).ok_or("relay settings: cluster.peer must be {node, url, address, spki_sha256}")?;
    unknown(p, &PEER_KEYS, "cluster.peer.")?;
    let peer_node = text(p, "node", "cluster.peer.node")?;
    if !word_ok(&peer_node) || peer_node == node {
        return Err("relay settings: cluster.peer.node must be the other node's id".into());
    }
    let url = text(p, "url", "cluster.peer.url")?;
    let (host, port) = parse_url(&url).ok_or("relay settings: cluster.peer.url must be https://<host name>[:port]")?;
    let address = text(p, "address", "cluster.peer.address")?;
    if address.chars().any(char::is_whitespace) {
        return Err("relay settings: cluster.peer.address must be a host name or address".into());
    }
    let spki = text(p, "spki_sha256", "cluster.peer.spki_sha256")?.trim_end_matches('=').to_string();
    if crate::codec::unb64u(&spki).map(|b| b.len()) != Some(32) {
        return Err("relay settings: cluster.peer.spki_sha256 must be the base64url SHA-256 of the peer's client certificate key".into());
    }
    Ok(PeerSettings { node: peer_node, url, host, port, address, spki_sha256: spki })
}

// ── cluster-state.json ───────────────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NodeState {
    pub role: Role,
    pub epoch: u64,
    pub since: i64,
}

pub fn read_state(dir: &Path) -> Result<Option<NodeState>, String> {
    let path = dir.join(STATE_FILE);
    let data = match std::fs::read(&path) {
        Ok(d) => d,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
    };
    let v: Value = serde_json::from_slice(&data).map_err(|e| format!("{}: {e}", path.display()))?;
    let role = v.get("role").and_then(Value::as_str).and_then(Role::parse);
    match (role, v.get("epoch").and_then(Value::as_u64)) {
        (Some(role), Some(epoch)) => Ok(Some(NodeState { role, epoch, since: v.get("since").and_then(Value::as_i64).unwrap_or(0) })),
        _ => Err(format!("{} must be {{role, epoch, since}}", path.display())),
    }
}

pub fn write_state(dir: &Path, st: &NodeState) -> Result<(), String> {
    let v = json!({"role": st.role.word(), "epoch": st.epoch, "since": st.since});
    write_synced(&dir.join(STATE_FILE), pj::dumps(&v).as_bytes()).map_err(|e| format!("cannot write {STATE_FILE}: {e}"))
}

/// The node's state: the file when there is one, else the configured role at epoch 1 (written now).
pub fn open_state(dir: &Path, cfg: &ClusterSettings) -> Result<NodeState, String> {
    if let Some(st) = read_state(dir)? {
        return Ok(st);
    }
    let st = NodeState { role: cfg.role, epoch: 1, since: pj::now() as i64 };
    write_state(dir, &st)?;
    Ok(st)
}

/// A file of the state folder written whole: a temporary file beside it (created, never followed), fsync, rename,
/// folder fsync; owner-only.
pub fn write_synced(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let (Some(parent), Some(name)) = (path.parent(), path.file_name().and_then(|n| n.to_str())) else {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "not a file path"));
    };
    crate::store::make_dir(parent)?;
    let dir = tree::Dir::open(parent, None, false)?;
    let tmp = format!(".{name}.tmp");
    let mut f = dir.create_temp(&tmp)?;
    let written = f.write_all(data).and_then(|()| f.sync_all()).and_then(|()| dir.rename(&tmp, &dir, name));
    if written.is_err() {
        let _ = dir.unlink(&tmp);
    }
    written?;
    dir.sync();
    Ok(())
}

// ── the replica tree, never through a link ───────────────────────────────────────────────────────────────────

/// One folder of the state tree. Its links are never followed: a set folder that is a link is no folder, every file
/// is opened, created, renamed and removed relative to the folder's own handle (Linux), so a link swapped in for a
/// name is refused or replaced, never written through.
mod tree {
    use std::fs::File;
    use std::io;
    use std::path::{Path, PathBuf};

    fn not_plain(path: &Path) -> io::Error {
        io::Error::new(io::ErrorKind::InvalidInput, format!("{} is a link or not a plain folder", path.display()))
    }

    #[cfg(all(target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64")))]
    mod sys {
        use std::ffi::{c_char, c_int, c_uint};
        pub const O_RDONLY: c_int = 0;
        pub const O_WRONLY: c_int = 0o1;
        pub const O_CREAT: c_int = 0o100;
        pub const O_EXCL: c_int = 0o200;
        pub const O_NONBLOCK: c_int = 0o4000;
        pub const O_CLOEXEC: c_int = 0o2000000;
        #[cfg(target_arch = "x86_64")]
        pub const O_DIRECTORY: c_int = 0o200000;
        #[cfg(target_arch = "x86_64")]
        pub const O_NOFOLLOW: c_int = 0o400000;
        #[cfg(target_arch = "aarch64")]
        pub const O_DIRECTORY: c_int = 0o40000;
        #[cfg(target_arch = "aarch64")]
        pub const O_NOFOLLOW: c_int = 0o100000;
        pub const AT_FDCWD: c_int = -100;
        extern "C" {
            pub fn openat(dirfd: c_int, path: *const c_char, flags: c_int, ...) -> c_int;
            pub fn renameat(olddirfd: c_int, oldpath: *const c_char, newdirfd: c_int, newpath: *const c_char) -> c_int;
            pub fn unlinkat(dirfd: c_int, path: *const c_char, flags: c_int) -> c_int;
            pub fn mkdirat(dirfd: c_int, path: *const c_char, mode: c_uint) -> c_int;
        }
    }

    #[cfg(all(target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64")))]
    pub struct Dir {
        path: PathBuf,
        fd: File,
    }

    #[cfg(all(target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64")))]
    impl Dir {
        fn name(name: &str) -> io::Result<std::ffi::CString> {
            if name.is_empty() || name.contains('/') {
                return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a file name"));
            }
            std::ffi::CString::new(name).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "not a file name"))
        }

        fn fd(&self) -> std::ffi::c_int {
            use std::os::unix::io::AsRawFd;
            self.fd.as_raw_fd()
        }

        /// `base` itself (as configured), or its folder `sub`, which must not be a link (created when `create`).
        pub fn open(base: &Path, sub: Option<&str>, create: bool) -> io::Result<Dir> {
            use std::os::unix::ffi::OsStrExt;
            use std::os::unix::io::FromRawFd;
            let cbase = std::ffi::CString::new(base.as_os_str().as_bytes()).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "not a folder"))?;
            // SAFETY: a NUL-terminated path the call only reads; the descriptor it returns is owned by the File below.
            let bfd = unsafe { sys::openat(sys::AT_FDCWD, cbase.as_ptr(), sys::O_RDONLY | sys::O_DIRECTORY | sys::O_CLOEXEC) };
            if bfd < 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: `bfd` is a descriptor this function just opened and nothing else owns.
            let based = Dir { path: base.to_path_buf(), fd: unsafe { File::from_raw_fd(bfd) } };
            let Some(sub) = sub else { return Ok(based) };
            let csub = Dir::name(sub)?;
            let flags = sys::O_RDONLY | sys::O_DIRECTORY | sys::O_NOFOLLOW | sys::O_CLOEXEC;
            // SAFETY: the folder's descriptor is open; the name is NUL-terminated and only read.
            let mut fd = unsafe { sys::openat(based.fd(), csub.as_ptr(), flags) };
            if fd < 0 {
                let err = io::Error::last_os_error();
                if !(create && err.kind() == io::ErrorKind::NotFound) {
                    return Err(if err.raw_os_error() == Some(40) || err.raw_os_error() == Some(20) { not_plain(&base.join(sub)) } else { err });
                }
                // SAFETY: as above; mkdirat creates the folder relative to the open descriptor.
                if unsafe { sys::mkdirat(based.fd(), csub.as_ptr(), 0o700) } < 0 {
                    let err = io::Error::last_os_error();
                    if err.kind() != io::ErrorKind::AlreadyExists {
                        return Err(err);
                    }
                }
                // SAFETY: as above.
                fd = unsafe { sys::openat(based.fd(), csub.as_ptr(), flags) };
                if fd < 0 {
                    return Err(not_plain(&base.join(sub)));
                }
            }
            // SAFETY: `fd` was just opened here and is owned by nothing else.
            Ok(Dir { path: base.join(sub), fd: unsafe { File::from_raw_fd(fd) } })
        }

        /// A regular file of this folder, opened without following a link (and without blocking on a pipe).
        pub fn open_file(&self, name: &str) -> io::Result<File> {
            use std::os::unix::io::FromRawFd;
            let c = Dir::name(name)?;
            // SAFETY: the folder's descriptor is open; the name is NUL-terminated and only read.
            let fd = unsafe { sys::openat(self.fd(), c.as_ptr(), sys::O_RDONLY | sys::O_NOFOLLOW | sys::O_NONBLOCK | sys::O_CLOEXEC) };
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: `fd` was just opened here and is owned by nothing else.
            let f = unsafe { File::from_raw_fd(fd) };
            if !f.metadata()?.is_file() {
                return Err(not_plain(&self.path.join(name)));
            }
            Ok(f)
        }

        /// A new owner-only file of this folder (whatever had the name is removed first, a link included).
        pub fn create_temp(&self, name: &str) -> io::Result<File> {
            use std::os::unix::io::FromRawFd;
            let c = Dir::name(name)?;
            // SAFETY: the folder's descriptor is open; the name is NUL-terminated and only read.
            unsafe { sys::unlinkat(self.fd(), c.as_ptr(), 0) };
            let flags = sys::O_WRONLY | sys::O_CREAT | sys::O_EXCL | sys::O_NOFOLLOW | sys::O_CLOEXEC;
            // SAFETY: as above; the mode is the variadic third argument of openat with O_CREAT.
            let fd = unsafe { sys::openat(self.fd(), c.as_ptr(), flags, 0o600 as std::ffi::c_uint) };
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: `fd` was just created here and is owned by nothing else.
            Ok(unsafe { File::from_raw_fd(fd) })
        }

        pub fn rename(&self, from: &str, to_dir: &Dir, to: &str) -> io::Result<()> {
            let (a, b) = (Dir::name(from)?, Dir::name(to)?);
            // SAFETY: both descriptors are open; both names are NUL-terminated and only read.
            if unsafe { sys::renameat(self.fd(), a.as_ptr(), to_dir.fd(), b.as_ptr()) } < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }

        /// Remove a name of this folder (a link is removed itself, never its target).
        pub fn unlink(&self, name: &str) -> io::Result<()> {
            let c = Dir::name(name)?;
            // SAFETY: the folder's descriptor is open; the name is NUL-terminated and only read.
            if unsafe { sys::unlinkat(self.fd(), c.as_ptr(), 0) } < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }

        pub fn sync(&self) {
            let _ = self.fd.sync_all();
        }

        pub fn path(&self) -> &Path {
            &self.path
        }
    }

    /// Elsewhere (tests on Windows, other Unix): the same rules by path, each name looked at without following it.
    #[cfg(not(all(target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64"))))]
    pub struct Dir {
        path: PathBuf,
    }

    #[cfg(not(all(target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64"))))]
    impl Dir {
        fn at(&self, name: &str) -> io::Result<PathBuf> {
            if name.is_empty() || name.contains(['/', '\\']) {
                return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a file name"));
            }
            Ok(self.path.join(name))
        }

        pub fn open(base: &Path, sub: Option<&str>, create: bool) -> io::Result<Dir> {
            let Some(sub) = sub else {
                return if std::fs::metadata(base)?.is_dir() { Ok(Dir { path: base.to_path_buf() }) } else { Err(not_plain(base)) };
            };
            let path = Dir { path: base.to_path_buf() }.at(sub)?;
            match std::fs::symlink_metadata(&path) {
                Ok(m) if m.file_type().is_dir() => Ok(Dir { path }),
                Ok(_) => Err(not_plain(&path)),
                Err(e) if e.kind() == io::ErrorKind::NotFound && create => {
                    crate::store::make_dir(&path)?;
                    Ok(Dir { path })
                }
                Err(e) => Err(e),
            }
        }

        pub fn open_file(&self, name: &str) -> io::Result<File> {
            let path = self.at(name)?;
            if !std::fs::symlink_metadata(&path)?.file_type().is_file() {
                return Err(not_plain(&path));
            }
            File::open(path)
        }

        pub fn create_temp(&self, name: &str) -> io::Result<File> {
            let path = self.at(name)?;
            let _ = std::fs::remove_file(&path);
            std::fs::OpenOptions::new().write(true).create_new(true).open(path)
        }

        pub fn rename(&self, from: &str, to_dir: &Dir, to: &str) -> io::Result<()> {
            std::fs::rename(self.at(from)?, to_dir.at(to)?)
        }

        pub fn unlink(&self, name: &str) -> io::Result<()> {
            std::fs::remove_file(self.at(name)?)
        }

        pub fn sync(&self) {}

        pub fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Dir {
        /// The names in this folder.
        pub fn names(&self) -> Vec<String> {
            std::fs::read_dir(self.path()).map(|rd| rd.flatten().filter_map(|e| e.file_name().to_str().map(str::to_string)).collect()).unwrap_or_default()
        }

        /// A name's own metadata (a link is a link, never its target).
        pub fn meta(&self, name: &str) -> io::Result<std::fs::Metadata> {
            std::fs::symlink_metadata(self.path().join(name))
        }
    }
}

// ── the replica set (2.2) ────────────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug)]
struct Entry {
    path: String,
    size: u64,
}

/// A file name the relay writes under `files/`, `emoji/` or `photos/` (never a temporary or partial one).
fn name_ok(name: &str) -> bool {
    !name.is_empty() && name.len() <= 128 && !name.starts_with('.') && !name.ends_with(".tmp") && !name.ends_with(".part") && name.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
}

/// A relative `/`-separated path inside the replica set.
pub fn in_set(path: &str) -> bool {
    TOP_FILES.contains(&path) || path.split_once('/').is_some_and(|(d, n)| SET_DIRS.contains(&d) && name_ok(n))
}

/// A set path as its folder (None: the state folder) and file name.
fn split(path: &str) -> (Option<&str>, &str) {
    match path.split_once('/') {
        Some((d, n)) => (Some(d), n),
        None => (None, path),
    }
}

fn mtime_of(m: &std::fs::Metadata) -> i128 {
    m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos() as i128)
}

/// What the replica set holds now (sizes and times only), by path. Links are no part of it, and neither is a set
/// folder that is a link.
fn listing(dir: &Path) -> Vec<Entry> {
    listing_of(dir, &TOP_FILES, &SET_DIRS)
}

/// MR-2a 9.2: a path of the mesh set: TOP_FILES but `state.json`, MESH_TOP, and the files of `files/`, `emoji/`,
/// `photos/` (state and its journal travel in the change log).
pub fn in_mesh_set(path: &str) -> bool {
    (TOP_FILES.contains(&path) && path != "state.json") || MESH_TOP.contains(&path) || path.split_once('/').is_some_and(|(d, n)| MESH_DIRS.contains(&d) && name_ok(n))
}

fn mesh_listing(dir: &Path) -> Vec<Entry> {
    let tops: Vec<&str> = TOP_FILES.iter().copied().filter(|n| *n != "state.json").chain(MESH_TOP).collect();
    listing_of(dir, &tops, &MESH_DIRS)
}

fn listing_of(dir: &Path, tops: &[&str], dirs: &[&str]) -> Vec<Entry> {
    let mut out = Vec::new();
    let Ok(base) = tree::Dir::open(dir, None, false) else { return out };
    let mut add = |d: &tree::Dir, prefix: &str, name: &str| {
        if let Some(m) = d.meta(name).ok().filter(|m| m.file_type().is_file()) {
            out.push(Entry { path: format!("{prefix}{name}"), size: m.len() });
        }
    };
    for &name in tops {
        add(&base, "", name);
    }
    for &sub in dirs {
        let Ok(d) = tree::Dir::open(dir, Some(sub), false) else { continue };
        for name in d.names().iter().filter(|n| name_ok(n)) {
            add(&d, &format!("{sub}/"), name);
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

/// A set file opened without following links, with its metadata.
fn open_entry(dir: &Path, path: &str) -> Option<(std::fs::File, std::fs::Metadata)> {
    let (sub, name) = split(path);
    let f = tree::Dir::open(dir, sub, false).ok()?.open_file(name).ok()?;
    let m = f.metadata().ok()?;
    Some((f, m))
}

fn hash_reader(r: &mut impl Read) -> std::io::Result<String> {
    let mut ctx = aws_lc_rs::digest::Context::new(&aws_lc_rs::digest::SHA256);
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = r.read(&mut buf)?;
        if n == 0 {
            break;
        }
        ctx.update(&buf[..n]);
    }
    Ok(crate::codec::hex(ctx.finish().as_ref()))
}

fn sha_ok(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

/// Where a pulled file goes while it arrives: at most its declared size, hashed as it is written.
struct Sink {
    file: std::fs::File,
    ctx: aws_lc_rs::digest::Context,
    n: u64,
    limit: u64,
}

impl Sink {
    fn new(file: std::fs::File, limit: u64) -> Sink {
        Sink { file, ctx: aws_lc_rs::digest::Context::new(&aws_lc_rs::digest::SHA256), n: 0, limit }
    }

    fn finish(self) -> (std::fs::File, u64, String) {
        (self.file, self.n, crate::codec::hex(self.ctx.finish().as_ref()))
    }
}

impl Write for Sink {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.n + buf.len() as u64 > self.limit {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "longer than its declared size"));
        }
        let k = self.file.write(buf)?;
        self.ctx.update(&buf[..k]);
        self.n += k as u64;
        Ok(k)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

/// The DER of every self-signed certificate in `client_ca`: the org roots a relay directory is checked against.
pub fn org_roots(client_ca: &str) -> Vec<Vec<u8>> {
    crate::meet_x509::pem_blocks(&crate::meet_tls::read_bytes(Path::new(client_ca)), "CERTIFICATE")
        .into_iter()
        .map(|(_, der)| der)
        .filter(|der| crate::meet_x509::Cert::from_der(der).is_some_and(|c| c.subject == c.issuer && c.signed.verified_by(&c.spki)))
        .collect()
}

// ── the peer and the witness, behind traits so tests use fakes ───────────────────────────────────────────────

/// The active node, as the standby reaches it.
pub trait Peer: Send + Sync {
    fn replica(&self, have: u64, wait: u64) -> Result<Value, String>;
    /// A challenge is echoed only after the advertised checkpoint was installed and verified.
    fn copied(&self, challenge: &str) -> Result<(), String>;
    /// One file at that hash, written into `out` (which refuses more than `size` bytes); false when it changed since
    /// it was listed (409).
    fn file(&self, path: &str, sha256: &str, size: u64, out: &mut dyn Write) -> Result<bool, String>;
    fn health(&self) -> Result<Value, String>;
    /// Whether this node can ask the peer at all (its client certificate loads); Err says why not.
    fn ready(&self) -> Result<(), String> {
        Ok(())
    }
}

/// The peer over mutual TLS: this node's relay-client certificate, the org root (`client_ca`) as the only trust
/// anchor, the name in `peer.url` checked, `peer.address` as the connect target when set. The pair is loaded when
/// first needed and again when its files change, so a missing pair never stops an active node (which asks nothing of
/// its peer) and a standby picks up a pair placed later.
pub struct HttpsPeer {
    client_ca: String,
    cert: String,
    key: String,
    /// The loaded config and the modification times of the files it was loaded from.
    cfg: Mutex<Option<(Arc<rustls::ClientConfig>, [Option<std::time::SystemTime>; 3])>>,
    host: String,
    port: u16,
    address: String,
}

/// One line of an answer's head, within what is left of HEAD_MAX.
fn head_line(r: &mut impl BufRead, left: &mut usize) -> Result<String, String> {
    let mut line = String::new();
    let n = r.take(*left as u64).read_line(&mut line).map_err(|e| e.to_string())?;
    *left -= n;
    if !line.ends_with('\n') {
        return Err("the answer's head is cut short or too long".into());
    }
    Ok(line.trim_end().to_string())
}

impl HttpsPeer {
    /// The MR-1 peer of `cluster.peer` (pair mode).
    pub fn new(s: &Settings, c: &ClusterSettings) -> HttpsPeer {
        let p = c.peer();
        HttpsPeer::to_node(s, c, p.map_or("", |p| p.host.as_str()), p.map_or(0, |p| p.port), p.map_or("", |p| p.address.as_str()))
    }

    /// MR-2a 4.8: one node of the mesh directory (TLS name `host`, connect target `address`, `host` when empty).
    pub fn to_node(s: &Settings, c: &ClusterSettings, host: &str, port: u16, address: &str) -> HttpsPeer {
        let address = if address.is_empty() { host } else { address };
        HttpsPeer { client_ca: s.client_ca.clone(), cert: c.client_cert.clone(), key: c.client_key.clone(), cfg: Mutex::new(None), host: host.to_string(), port, address: address.to_string() }
    }

    fn config(&self) -> Result<Arc<rustls::ClientConfig>, String> {
        let stamp = [&self.client_ca, &self.cert, &self.key].map(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
        let mut held = self.cfg.lock();
        if let Some((cfg, _)) = held.as_ref().filter(|(_, at)| *at == stamp) {
            return Ok(cfg.clone());
        }
        let unloadable = |e: String| format!("the cluster client certificate does not load: {e}");
        crate::meet_witness::read_private(Path::new(&self.key)).map_err(unloadable)?;
        let cfg = crate::meet_tls::client_config(Some(&self.client_ca), Some((&self.cert, &self.key))).map_err(unloadable)?;
        *held = Some((cfg.clone(), stamp));
        Ok(cfg)
    }

    fn get(&self, target: &str, timeout: f64, cap: usize) -> Result<(u16, Vec<u8>), String> {
        let cfg = self.config()?;
        crate::meet_tls::https_request_via(&cfg, &self.address, &self.host, self.port, timeout, "GET", target, &[], None, &|_| Ok(()), cap)
            .map(|r| (r.status, r.body))
            .map_err(|e| format!("the peer {} did not answer ({})", self.host, e.unwrap_or_else(|w| w)))
    }

    /// One GET answered 200 with JSON (meet_mesh.rs asks its nodes through this too).
    pub(crate) fn json(&self, target: &str, timeout: f64, cap: usize) -> Result<Value, String> {
        let (status, body) = self.get(target, timeout, cap)?;
        let v: Value = serde_json::from_slice(&body).map_err(|_| format!("the peer {} answered HTTP {status} without JSON", self.host))?;
        if status != 200 {
            return Err(format!("the peer {} answered HTTP {status}: {}", self.host, v.get("error").and_then(Value::as_str).unwrap_or("")));
        }
        Ok(v)
    }

    /// One GET whose 200 body (exactly `size` bytes by its Content-Length) is copied into `out` as it arrives; the
    /// status otherwise.
    pub(crate) fn stream(&self, target: &str, size: u64, out: &mut dyn Write) -> Result<u16, String> {
        use std::net::{TcpStream, ToSocketAddrs};
        let cfg = self.config()?;
        let fail = |w: String| format!("the peer {} did not answer ({w})", self.host);
        let addrs: Vec<_> = (self.address.as_str(), self.port).to_socket_addrs().map_err(|e| fail(e.to_string()))?.collect();
        let mut last = "no address".to_string();
        let mut tcp = None;
        for a in addrs {
            match TcpStream::connect_timeout(&a, Duration::from_secs_f64(PEER_TIMEOUT)) {
                Ok(s) => {
                    tcp = Some(s);
                    break;
                }
                Err(e) => last = e.to_string(),
            }
        }
        let tcp = tcp.ok_or_else(|| fail(last))?;
        let idle = Some(Duration::from_secs(60));
        let _ = tcp.set_read_timeout(idle);
        let _ = tcp.set_write_timeout(idle);
        let name = rustls::pki_types::ServerName::try_from(self.host.clone()).map_err(|_| fail("not a server name".into()))?;
        let conn = rustls::ClientConnection::new(cfg, name).map_err(|e| fail(e.to_string()))?;
        let mut tls = rustls::StreamOwned::new(conn, tcp);
        let request = format!("GET {target} HTTP/1.1\r\nHost: {}:{}\r\nAccept-Encoding: identity\r\nConnection: close\r\n\r\n", self.host, self.port);
        tls.write_all(request.as_bytes()).and_then(|()| tls.flush()).map_err(|e| fail(e.to_string()))?;
        let mut r = BufReader::new(tls);
        let mut left = HEAD_MAX;
        let status_line = head_line(&mut r, &mut left).map_err(fail)?;
        let status: u16 = status_line.split_whitespace().nth(1).and_then(|s| s.parse().ok()).ok_or_else(|| fail("no status".into()))?;
        let (mut length, mut chunked) = (None, false);
        loop {
            let h = head_line(&mut r, &mut left).map_err(fail)?;
            if h.is_empty() {
                break;
            }
            if let Some((k, v)) = h.split_once(':') {
                match k.trim().to_ascii_lowercase().as_str() {
                    "content-length" => length = v.trim().parse::<u64>().ok(),
                    "transfer-encoding" => chunked = true,
                    _ => {}
                }
            }
        }
        if status != 200 {
            return Ok(status);
        }
        if chunked || length != Some(size) {
            return Err(fail(format!("the answer is not the {size} bytes listed")));
        }
        let got = std::io::copy(&mut r.take(size), out).map_err(|e| fail(e.to_string()))?;
        if got != size {
            return Err(fail("the answer was cut short".into()));
        }
        Ok(200)
    }
}

impl Peer for HttpsPeer {
    fn copied(&self, challenge: &str) -> Result<(), String> {
        let answer = self.json(&format!("/v1/cluster/replica?copied={challenge}"), PEER_TIMEOUT, 1024)?;
        if answer.get("ok") != Some(&Value::Bool(true)) { return Err("checkpoint not acknowledged".into()); }
        Ok(())
    }

    fn replica(&self, have: u64, wait: u64) -> Result<Value, String> {
        self.json(&format!("/v1/cluster/replica?have={have}&wait={wait}"), wait as f64 + 20.0, MANIFEST_MAX)
    }

    fn file(&self, path: &str, sha256: &str, size: u64, out: &mut dyn Write) -> Result<bool, String> {
        match self.stream(&format!("/v1/cluster/file?path={path}&sha256={sha256}"), size, out)? {
            200 => Ok(true),
            409 => Ok(false),
            status => Err(format!("the peer {} answered HTTP {status} for {path}", self.host)),
        }
    }

    fn health(&self) -> Result<Value, String> {
        self.json("/healthz", PEER_TIMEOUT, HEALTH_MAX)
    }

    fn ready(&self) -> Result<(), String> {
        self.config().map(|_| ())
    }
}

// ── the mesh (MR-2a), behind traits so the change log and the tests reach it alike ──────────────────────────────

/// One file of the mesh set, as listed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetFile {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

/// MR-2a 4.8: the set files of this node (TOP_FILES but `state.json`, MESH_TOP, `files/`, `emoji/`, `photos/`): the
/// MR-1 listing, hash cache and link-safe tree writes, shared by the change log and the mesh routes.
pub trait SetStore: Send + Sync {
    fn list(&self) -> Vec<SetFile>;
    /// A document of the set, at most 256 KiB; None when absent or larger.
    fn read(&self, path: &str) -> Option<Vec<u8>>;
    fn hash(&self, path: &str) -> Option<String>;
    /// Write `path` whole: `fill` writes the bytes into a temporary file of its folder (refused past `size`, hashed as
    /// they arrive) and answers false when its source changed; the file replaces the old one only at that size and
    /// hash. Ok(false): the source changed, nothing replaced.
    fn put(&self, path: &str, size: u64, sha256: &str, fill: &mut dyn FnMut(&mut dyn Write) -> Result<bool, String>) -> Result<bool, String>;
    /// Remove `path` (absent is fine).
    fn remove(&self, path: &str) -> Result<(), String>;
    /// The open file at that hash and its length; None when absent or changed.
    fn open(&self, path: &str, sha256: &str) -> Option<(std::fs::File, u64)>;
}

/// MR-2a 6.2: a node as a candidate for the coordinator lease.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub node: String,
    /// The applied gen of the coordinator's origin.
    pub applied: u64,
    /// Its directory priority (lowest first).
    pub priority: u64,
}

/// What the coordinator lease needs of the mesh (meet_mesh.rs): the change log, the probes and the mesh routes.
pub trait MeshView: Send + Sync {
    /// `/v1/mesh/*` for the pinned nodes; None: not a mesh route.
    fn route(&self, method: &str, path: &str, query: &[(String, String)], der: Option<&[u8]>) -> Option<Answer>;
    /// 6.5: the coordinator of the last `epoch` entry applied, else the node last heard as active.
    fn coordinator(&self) -> Option<String>;
    /// Monotonic seconds (this cluster's clock) of the last answer from the coordinator.
    fn coordinator_heard(&self) -> Option<f64>;
    /// 6.2 step 1 for this node: in the v2 directory, in the v1 one when held, not refused, caught up.
    fn eligible(&self) -> bool;
    /// 6.2 step 3, a fresh probe of every eligible node: the responders (this node counted), the directory's size, the
    /// candidates among the responders (this node included), and whether any responder heard the coordinator within
    /// the last 2 x tick.
    fn probe(&self) -> (usize, usize, Vec<Candidate>, bool);
    /// 6.3: the age of the oldest own batch a majority of the directory has not acknowledged; None when all are, or
    /// the directory lists fewer than 3 nodes.
    fn unacked_age(&self) -> Option<f64>;
    /// 6.2 step 5: catch up the coordinator's origin from the freshest responder within `budget`.
    fn catch_up(&self, budget: Duration) -> Result<BTreeMap<String, u64>, String>;
    /// 6.7: whether this node's own head is at or below the `after` of term `epoch` (keep the state and tail).
    fn rejoin_keeps_state(&self, epoch: u64) -> bool;
    /// 6.7 handover: whether `to` acknowledged this node's last gen.
    fn handover_acked(&self, to: &str) -> bool;
    /// Merged into `Cluster::status()`.
    fn status(&self) -> Obj;
}

// ── the node ─────────────────────────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Handover {
    Idle,
    /// People are refused; the writers already admitted finish, then the last writes are saved.
    Draining,
    /// The next replica answer to a standby that has everything carries `handover`.
    Ready,
    Confirmed,
}

struct Repl {
    stopping: bool,
    // Process-local: (highest protected revision in a whole save, random copy challenge).
    checkpoint: Option<(u64, String)>,
    confirmed: u64,
    generation: u64,
    /// The set at the last scan, path and hash: a generation is a change of content (two writes within one clock
    /// tick leave size and time as they were).
    seen: Vec<(String, String)>,
    handover: Handover,
    /// The standby's last replica request: when (unix seconds) and the generation it had.
    heard: Option<(i64, u64)>,
    /// Client writes admitted and still running (a handover waits for them).
    writers: usize,
}

/// What the standby applied last (`cluster-replica.json`): only a complete pull writes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pulled {
    pub epoch: u64,
    pub generation: u64,
    pub at: i64,
}

struct Lease {
    holding: bool,
    last_renew: Option<f64>,
    started: f64,
    /// Mesh replica: when this node first read the blob unleased since it was last leased (6.2 step 4 counts from it).
    free_since: Option<f64>,
}

/// What the cluster asks of the running Hub: save now, and wait for a save in progress.
pub struct Hooks {
    pub flush: Box<dyn Fn() -> Result<(), String> + Send + Sync>,
    pub barrier: Box<dyn Fn() + Send + Sync>,
}

/// A step of the witness logic: stay, or exit 0 so systemd starts the relay in its new role.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Stay,
    Exit,
}

#[derive(Debug)]
pub enum Answer {
    Json(u16, Obj),
    File(std::fs::File, u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PullOutcome {
    Applied { generation: u64, fetched: usize, deleted: usize },
    /// The active handed over and this node has its last generation.
    Handover { epoch: u64 },
}

pub struct Cluster {
    pub cfg: ClusterSettings,
    pub dir: PathBuf,
    lease_id: String,
    node: Mutex<NodeState>,
    /// One role transition or one pull's apply at a time.
    transition: Mutex<()>,
    /// A role transition is under way or decided a restart: the node neither serves nor pulls.
    transit: AtomicBool,
    /// A promotion whose epoch the witness holds but `cluster-state.json` not yet (written again until it is).
    promoted: Mutex<Option<u64>>,
    repl: Mutex<Repl>,
    changed: Condvar,
    hashes: Mutex<HashMap<String, (u64, i128, String)>>,
    pulled: Mutex<Option<Pulled>>,
    /// The standby's last failed pull (cleared by the next one that works), for the status.
    pull_error: Mutex<Option<String>>,
    /// Why the active's `relays.json` was not taken (this node keeps its own), for the status.
    relays_error: Mutex<Option<String>>,
    /// When the peer last answered as active (monotonic seconds) and the highest epoch it named.
    peer_seen: Mutex<(f64, u64)>,
    lease: Mutex<Lease>,
    client_ca: Mutex<String>,
    witness: OnceLock<Arc<dyn Witness>>,
    peer: OnceLock<Arc<dyn Peer>>,
    /// MR-2a: the mesh (mesh mode only).
    mesh: OnceLock<Arc<dyn MeshView>>,
    /// MR-2a 6.5: the blob's `holder` at the last witness read.
    holder: Mutex<Option<String>>,
    /// MR-2a 6.7: the node a running handover hands the lease to.
    handover_to: Mutex<Option<String>>,
    hooks: OnceLock<Hooks>,
    clock: OnceLock<Box<dyn Fn() -> f64 + Send + Sync>>,
    _lock: Option<crate::server::FleetLock>,
}

/// A client write admitted on the active (2.4): a handover waits until every one is dropped.
pub struct Admitted(Arc<Cluster>);

impl Drop for Admitted {
    fn drop(&mut self) {
        let mut r = self.0.repl.lock();
        r.writers -= 1;
        if r.writers == 0 {
            self.0.changed.notify_all();
        }
    }
}

/// Exit 0 for systemd to start the relay again in its new role (tests only log it).
fn restart(why: &str) {
    log_warn(&format!("cluster.restart why={}", kv(why)));
    #[cfg(not(test))]
    crate::meet::request_restart();
}

fn read_pulled(dir: &Path) -> Option<Pulled> {
    let v: Value = serde_json::from_slice(&std::fs::read(dir.join(REPLICA_FILE)).ok()?).ok()?;
    Some(Pulled { epoch: v.get("epoch")?.as_u64()?, generation: v.get("generation")?.as_u64()?, at: v.get("at")?.as_i64()? })
}

/// Moved-aside state folders older than 30 days go (2.5).
/// SC-1c 10.2: the call routes whose 503 names the call's fallback.
const CALL_ROUTES: [&str; 5] = ["/v1/join", "/v1/events", "/v1/signal", "/v1/link", "/v1/stage"];

/// SC-1c 10.2: the fallback of a call owned by `owner` under the directory held in `state_dir`: the owner node's
/// `fallback` when the directory gives one, else the next node after the owner in MR-1 order (priority, then id),
/// wrapping to the first; "" without a directory, an owner it lists, or another node.
pub fn fallback_of(state_dir: &Path, owner: &str) -> String {
    // MR-2a 3.2: the v2 directory's `fallback` first, when one is held and names one
    if let Some(f) = crate::meet_relays::fallback_node(state_dir, owner) {
        return f;
    }
    let held = crate::meet_relays::get(state_dir);
    let Some(wire) = held.get("directory").filter(|w| w.is_object()) else { return String::new() };
    let nodes = wire.get("directory").and_then(|d| d.get("nodes")).and_then(Value::as_array);
    let named = nodes.into_iter().flatten().find(|n| n.get("id").and_then(Value::as_str) == Some(owner)).and_then(|n| n.get("fallback")).and_then(Value::as_str);
    if let Some(f) = named.filter(|f| !f.is_empty()) {
        return f.to_string();
    }
    let mut routes = crate::meet_relays::routes(wire);
    routes.sort_by(|a, b| (a.priority, a.id.as_bytes()).cmp(&(b.priority, b.id.as_bytes())));
    let Some(at) = routes.iter().position(|r| r.id == owner) else { return String::new() };
    if routes.len() < 2 {
        return String::new();
    }
    routes[(at + 1) % routes.len()].id.clone()
}

fn prune_aside(dir: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let old = e.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok()).is_some_and(|age| age.as_secs() > ASIDE_KEEP_S);
        if old && e.file_name().to_string_lossy().starts_with(ASIDE_PREFIX) && e.file_type().is_ok_and(|t| t.is_dir()) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

impl Cluster {
    /// The node on its state folder: `cluster.lock` held for the process's life, the role from the file (or relay.json
    /// at the first start).
    pub fn open(cfg: &ClusterSettings, dir: &Path) -> Result<Arc<Cluster>, String> {
        let lock = crate::server::file_lock(&dir.join(LOCK_FILE)).map_err(|_| "another relay process runs on this state folder".to_string())?;
        prune_aside(dir);
        Ok(Arc::new(Cluster::new(cfg.clone(), dir, Some(lock))?))
    }

    fn new(cfg: ClusterSettings, dir: &Path, lock: Option<crate::server::FleetLock>) -> Result<Cluster, String> {
        let st = open_state(dir, &cfg)?;
        let lease_id = crate::meet_witness::lease_id(&cfg.id, &cfg.node);
        // generations start at the clock, so a restarted active never repeats one the standby already has
        let repl = Repl { stopping: false, checkpoint: None, confirmed: 0, generation: crate::codec::now_ms() as u64, seen: Vec::new(), handover: Handover::Idle, heard: None, writers: 0 };
        let now = pj::mono();
        Ok(Cluster {
            cfg,
            dir: dir.to_path_buf(),
            lease_id,
            node: Mutex::new(st),
            transition: Mutex::new(()),
            transit: AtomicBool::new(false),
            promoted: Mutex::new(None),
            repl: Mutex::new(repl),
            changed: Condvar::new(),
            hashes: Mutex::new(HashMap::new()),
            pulled: Mutex::new(read_pulled(dir)),
            pull_error: Mutex::new(None),
            relays_error: Mutex::new(None),
            peer_seen: Mutex::new((now, 0)),
            lease: Mutex::new(Lease { holding: false, last_renew: None, started: now, free_since: None }),
            client_ca: Mutex::new(String::new()),
            witness: OnceLock::new(),
            peer: OnceLock::new(),
            mesh: OnceLock::new(),
            holder: Mutex::new(None),
            handover_to: Mutex::new(None),
            hooks: OnceLock::new(),
            clock: OnceLock::new(),
            _lock: lock,
        })
    }

    pub fn set_witness(&self, w: Arc<dyn Witness>) {
        let _ = self.witness.set(w);
    }

    pub fn set_peer(&self, p: Arc<dyn Peer>) {
        let _ = self.peer.set(p);
    }

    pub fn set_hooks(&self, h: Hooks) {
        let _ = self.hooks.set(h);
    }

    /// MR-2a: the mesh of a mesh-mode node (meet_mesh.rs sets it at start).
    pub fn set_mesh(&self, m: Arc<dyn MeshView>) {
        let _ = self.mesh.set(m);
    }

    pub fn is_mesh(&self) -> bool {
        self.cfg.is_mesh()
    }

    /// MR-2a 4.8: this node's set files.
    pub fn set_store(&self) -> &dyn SetStore {
        self
    }

    fn mesh(&self) -> Option<&Arc<dyn MeshView>> {
        self.mesh.get().filter(|_| self.is_mesh())
    }

    /// The org root file a replicated relay directory is checked against (relay.json `client_ca`).
    pub fn set_client_ca(&self, path: &str) {
        *self.client_ca.lock() = path.to_string();
    }

    /// The monotonic clock the witness logic reads (tests give the fake witness's); the waits start from it.
    #[cfg(test)]
    pub fn set_clock(&self, clock: Box<dyn Fn() -> f64 + Send + Sync>) {
        let t = clock();
        if self.clock.set(clock).is_ok() {
            self.lease.lock().started = t;
            self.peer_seen.lock().0 = t;
        }
    }

    /// The monotonic seconds of the witness logic (`MeshView::coordinator_heard` is on this clock).
    pub fn now(&self) -> f64 {
        self.clock.get().map_or_else(pj::mono, |c| c())
    }

    pub fn state(&self) -> NodeState {
        *self.node.lock()
    }

    pub fn role(&self) -> Role {
        self.node.lock().role
    }

    /// 2.5: the active renews the lease (and every node checks the witness and its peer) every `lease_s / 3` seconds,
    /// at least 2 s.
    fn tick_s(&self) -> f64 {
        (self.cfg.lease_s / 3).max(2) as f64
    }

    pub fn epoch(&self) -> u64 {
        self.node.lock().epoch
    }

    fn in_transit(&self) -> bool {
        self.transit.load(Ordering::SeqCst)
    }

    /// Serving people: active, no role change under way, not handing over.
    pub fn serving(&self) -> bool {
        self.role() == Role::Active && !self.in_transit() && self.repl.lock().handover == Handover::Idle
    }

    /// The Hub writes `state.json` on every role but standby (the standby's copy comes from the active).
    pub fn saves_allowed(&self) -> bool {
        self.role() != Role::Standby
    }

    /// The code and words of the refusal while this node does not serve people.
    pub fn not_serving(&self) -> (&'static str, &'static str) {
        if self.role() == Role::Fenced {
            ("fenced", FENCED_WORDS)
        } else {
            ("standby", STANDBY_WORDS)
        }
    }

    /// The role in memory and in `cluster-state.json`.
    fn persist(&self, role: Role, epoch: u64) -> Result<(), String> {
        let st = NodeState { role, epoch, since: pj::now() as i64 };
        let mut n = self.node.lock();
        *n = st;
        write_state(&self.dir, &st)
    }

    fn note_peer_active(&self, now: f64, epoch: u64) {
        let mut p = self.peer_seen.lock();
        p.0 = p.0.max(now);
        p.1 = p.1.max(epoch);
    }

    /// `/healthz` (2.4).
    pub fn health(&self) -> Obj {
        let st = self.state();
        obj([("ok", Value::Bool(true)), ("role", Value::from(st.role.word())), ("epoch", Value::from(st.epoch)), ("node", Value::from(self.cfg.node.clone()))])
    }

    /// 2.4: the routes a standby or fenced node still answers.
    pub fn exempt(method: &str, path: &str) -> bool {
        matches!((method, path), ("GET", "/healthz") | ("GET", "/v1/relays") | ("GET", "/v1/crl"))
    }

    /// SC-1c 10.2: the call's fallback node seen from this node (`fallback_of` on the held directory).
    pub fn fallback(&self) -> String {
        fallback_of(&self.dir, &self.cfg.node)
    }

    /// SC-1c 10.2: wall ms until which this node owns its calls: its last successful witness renewal plus `lease_s`
    /// (0 while it holds no renewal).
    pub fn lease_until_ms(&self) -> i64 {
        let Some(last) = self.lease.lock().last_renew else { return 0 };
        let left = last + self.cfg.lease_s as f64 - self.now();
        crate::codec::now_ms() as i64 + (left * 1000.0) as i64
    }

    /// MR-2a 6.5: who coordinates the mesh as this node knows it: this node while it is active, else the coordinator of
    /// the last `epoch` entry applied (or last heard as active), else the blob's holder; None when unknown.
    pub fn coordinator(&self) -> Option<String> {
        if self.role() == Role::Active && !self.in_transit() {
            return Some(self.cfg.node.clone());
        }
        self.mesh().and_then(|m| m.coordinator()).or_else(|| self.holder.lock().clone())
    }

    fn refused_body(&self, path: &str) -> Obj {
        let (code, words) = self.not_serving();
        // a fenced node names the peer only once it has seen it active
        let active = if self.is_mesh() {
            // MR-2a 6.5: the coordinator, never this node itself while it does not serve
            self.coordinator().filter(|c| *c != self.cfg.node).map_or(Value::Null, Value::from)
        } else {
            match self.role() {
                Role::Fenced if self.now() - self.peer_seen.lock().0 > 3.0 * self.tick_s() => Value::Null,
                _ => Value::from(self.cfg.peer_node().to_string()),
            }
        };
        let mut out = obj([("ok", Value::Bool(false)), ("code", Value::from(code)), ("error", Value::from(words)), ("active", active)]);
        // SC-1c 10.2: the call routes name the call's fallback
        if CALL_ROUTES.contains(&path) {
            out.insert("fallback".into(), Value::from(self.fallback()));
        }
        out
    }

    /// 2.4: the 503 a client route gets while this node does not serve people.
    pub fn refusal(&self, method: &str, path: &str) -> Option<(u16, Obj)> {
        if self.serving() || Cluster::exempt(method, path) {
            return None;
        }
        Some((503, self.refused_body(path)))
    }

    /// 2.4: one client request: Err the 503 while this node does not serve people; a write (POST) is counted until
    /// the returned guard drops, so a handover can wait for it. Checked and counted under one lock with the handover.
    pub fn admit(self: &Arc<Self>, method: &str, path: &str) -> Result<Option<Admitted>, (u16, Obj)> {
        if Cluster::exempt(method, path) {
            return Ok(None);
        }
        let up = self.role() == Role::Active && !self.in_transit();
        let mut r = self.repl.lock();
        if !up || r.handover != Handover::Idle {
            drop(r);
            return Err((503, self.refused_body(path)));
        }
        if method == "GET" {
            return Ok(None);
        }
        r.writers += 1;
        Ok(Some(Admitted(self.clone())))
    }

    fn peer_allowed(&self, der: Option<&[u8]>) -> bool {
        let (Some(peer), Some(cert)) = (self.cfg.peer(), der.and_then(crate::meet_x509::Cert::from_der)) else { return false };
        crate::codec::b64u(&crate::codec::sha256(&cert.spki)) == peer.spki_sha256
    }

    // ── the active: generation and the replica routes (2.3) ──

    /// List and hash the set again; a change of content since the last scan is a new generation (and wakes the
    /// long-polls).
    pub fn scan(&self) -> u64 {
        let now: Vec<(String, String)> = listing(&self.dir).into_iter().filter_map(|e| self.hash_entry(&e.path).map(|h| (e.path, h))).collect();
        let mut r = self.repl.lock();
        if now != r.seen {
            r.seen = now;
            r.generation += 1;
            self.changed.notify_all();
        }
        r.generation
    }

    /// After a save of a file of the set (the Hub's save loop, `POST /v1/relays`): only the active lists.
    pub fn note_saved(&self) {
        // a mesh has no generation: its saves are batches of the change log
        if self.role() == Role::Active && !self.is_mesh() {
            self.scan();
        }
    }

    fn hash_entry(&self, path: &str) -> Option<String> {
        let (mut f, meta) = open_entry(&self.dir, path)?;
        self.hash_of(path, &mut f, &meta)
    }

    /// An open set file's hash, from the cache while its size and time are the hashed ones. The hash of a file
    /// changed within `RACY` of the read is not kept: a later write could leave size and time as they were.
    fn hash_of(&self, path: &str, f: &mut std::fs::File, meta: &std::fs::Metadata) -> Option<String> {
        let key = (meta.len(), mtime_of(meta));
        if let Some((_, _, h)) = self.hashes.lock().get(path).filter(|(s, m, _)| (*s, *m) == key) {
            return Some(h.clone());
        }
        let settled = meta.modified().ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age > RACY);
        let h = hash_reader(f).ok()?;
        if settled {
            self.hashes.lock().insert(path.to_string(), (key.0, key.1, h.clone()));
        }
        Some(h)
    }

    /// The local write has completed. Only a fresh confirmation of a whole snapshot
    /// by this pair's pinned peer can cover it. A normal heartbeat proves nothing.
    pub(crate) fn confirm_delivery(&self, revision: u64, timeout: Duration) -> Result<(), String> {
        let until = Instant::now() + timeout;
        let mut r = self.repl.lock();
        if r.confirmed < revision && r.checkpoint.as_ref().is_none_or(|(pending, _)| *pending < revision) {
            r.checkpoint = Some((revision, pj::token_hex(32)));
            r.generation += 1;
            self.changed.notify_all();
        }
        while r.confirmed < revision {
            if r.stopping || self.changed.wait_until(&mut r, until).timed_out() && r.confirmed < revision {
                return Err("standby has not confirmed the enrollment checkpoint".into());
            }
        }
        Ok(())
    }

    pub(crate) fn stop_polls(&self) {
        self.repl.lock().stopping = true;
        self.changed.notify_all();
    }

    /// `GET /v1/cluster/replica`: wait until the generation is not `have` (at most `wait`), then list the set.
    pub fn replica(&self, have: u64, wait: Duration) -> Obj {
        self.scan();
        let deadline = Instant::now() + wait;
        let mut r = self.repl.lock();
        while !r.stopping && r.generation == have && r.handover != Handover::Ready {
            if self.changed.wait_until(&mut r, deadline).timed_out() {
                break;
            }
        }
        let generation = r.generation;
        let checkpoint = r.checkpoint.as_ref().map(|(_, tag)| tag.clone());
        let handover = r.handover == Handover::Ready && have >= generation;
        if handover {
            r.handover = Handover::Confirmed;
        }
        // 2.3: every answered request is the standby's heartbeat
        r.heard = Some((pj::now() as i64, have));
        drop(r);
        if handover {
            self.changed.notify_all();
        }
        let files: Vec<Value> = listing(&self.dir).into_iter().filter_map(|e| Some(json!({"path": e.path, "size": e.size, "sha256": self.hash_entry(&e.path)?}))).collect();
        let mut o = obj([
            ("ok", Value::Bool(true)),
            ("cluster", Value::from(self.cfg.id.clone())),
            ("node", Value::from(self.cfg.node.clone())),
            ("epoch", Value::from(self.epoch())),
            ("generation", Value::from(generation)),
            ("files", Value::Array(files)),
        ]);
        if let Some(tag) = checkpoint {
            o.insert("checkpoint".into(), Value::from(tag));
        }
        if handover {
            o.insert("handover".into(), Value::Bool(true));
        }
        o
    }

    /// `GET /v1/cluster/file`: the open file at that hash and its length; None when it changed (409).
    fn open_file(&self, path: &str, sha256: &str) -> Option<(std::fs::File, u64)> {
        let (mut f, meta) = open_entry(&self.dir, path)?;
        let h = self.hash_of(path, &mut f, &meta)?;
        f.seek(SeekFrom::Start(0)).ok()?;
        (h == sha256).then_some((f, meta.len()))
    }

    /// MR-1 2.3: the cluster routes and the peer's `/healthz`, for the pinned peer certificate only (anyone else: the
    /// routes do not exist). None: not a cluster route, dispatch goes on.
    /// MR-2a 2: in mesh mode `/v1/cluster/*` does not exist and the mesh answers its own routes.
    pub fn route(&self, method: &str, path: &str, query: &[(String, String)], der: Option<&[u8]>) -> Option<Answer> {
        if self.is_mesh() {
            if path.starts_with("/v1/cluster/") {
                return Some(Answer::Json(404, obj([("error", Value::from("unknown path"))])));
            }
            if !path.starts_with("/v1/mesh/") {
                return None;
            }
            return Some(self.mesh().and_then(|m| m.route(method, path, query, der)).unwrap_or_else(|| Answer::Json(404, obj([("error", Value::from("unknown path"))]))));
        }
        let cluster_path = path.starts_with("/v1/cluster/");
        if !cluster_path && path != "/healthz" {
            return None;
        }
        let peer = self.peer_allowed(der);
        if !cluster_path {
            // the peer's relay certificate is no person: it is let through for the health check only
            return (peer && method == "GET").then(|| Answer::Json(200, self.health()));
        }
        let not_found = || Some(Answer::Json(404, obj([("error", Value::from("unknown path"))])));
        if !peer || method != "GET" {
            return not_found();
        }
        let q = |k: &str| query.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str()).unwrap_or("");
        match path {
            "/v1/cluster/replica" => {
                if self.role() != Role::Active || self.in_transit() {
                    return Some(Answer::Json(503, self.refused_body(path)));
                }
                let copied = q("copied");
                if !copied.is_empty() {
                    let mut r = self.repl.lock();
                    if let Some((revision, tag)) = &r.checkpoint {
                        if tag == copied {
                            r.confirmed = *revision;
                            r.checkpoint = None;
                            self.changed.notify_all();
                        }
                    }
                    // A delayed answer for a superseded snapshot is harmless.
                    return Some(Answer::Json(200, obj([("ok", Value::Bool(true))])));
                }
                let have = q("have").parse::<u64>().unwrap_or(0);
                let wait = q("wait").parse::<u64>().unwrap_or(0).min(WAIT_MAX);
                Some(Answer::Json(200, self.replica(have, Duration::from_secs(wait))))
            }
            "/v1/cluster/file" => {
                let p = q("path");
                if !in_set(p) {
                    return not_found();
                }
                Some(match self.open_file(p, q("sha256")) {
                    Some((f, n)) => Answer::File(f, n),
                    None => Answer::Json(409, obj([("error", Value::from("the file changed since it was listed"))])),
                })
            }
            _ => not_found(),
        }
    }

    // ── the standby: pulling (2.3) ──

    /// One pull: ask with the generation this node has, then (under the transition lock, so no role change moves the
    /// tree away meanwhile) copy every file whose hash differs, delete what is gone under the SET_DIRS folders, and
    /// record `cluster-replica.json`, which only a complete pull writes.
    pub fn pull_once(&self, peer: &dyn Peer, wait: u64) -> Result<PullOutcome, String> {
        const BUSY: &str = "a role change is under way; nothing was copied";
        if self.in_transit() {
            return Err(BUSY.into());
        }
        let had = self.pulled.lock().map(|p| p.generation);
        let a = peer.replica(had.unwrap_or(0), wait)?;
        let bad = |w: &str| format!("the peer's replica answer {w}");
        if a.get("ok") != Some(&Value::Bool(true)) {
            return Err(bad("is not ok"));
        }
        if self.is_mesh() || a.get("cluster").and_then(Value::as_str) != Some(self.cfg.id.as_str()) || a.get("node").and_then(Value::as_str) != Some(self.cfg.peer_node()) {
            return Err(bad("names another cluster or node"));
        }
        let (Some(epoch), Some(generation), Some(files)) = (a.get("epoch").and_then(Value::as_u64), a.get("generation").and_then(Value::as_u64), a.get("files").and_then(Value::as_array)) else {
            return Err(bad("lacks epoch, generation or files"));
        };
        if files.len() > ENTRIES_MAX {
            return Err(bad(&format!("lists more than {ENTRIES_MAX} files")));
        }
        let mut list = Vec::with_capacity(files.len());
        let mut seen = HashSet::new();
        for f in files {
            let (Some(path), Some(size), Some(sha)) = (f.get("path").and_then(Value::as_str), f.get("size").and_then(Value::as_u64), f.get("sha256").and_then(Value::as_str)) else {
                return Err(bad("has a malformed file"));
            };
            if !in_set(path) || !sha_ok(sha) || !seen.insert(path) {
                return Err(bad("lists a file outside the replica set"));
            }
            if size > FILE_MAX || (path == RELAYS_FILE && size > RELAYS_MAX) || (MIRRORED_TOP.contains(&path) && size > BRAND_MAX) {
                return Err(bad(&format!("lists {path} larger than this node takes")));
            }
            list.push((path, size, sha));
        }
        let _active = crate::meet::begin_request().ok_or(BUSY)?;
        let _held = self.transition.lock();
        let own = self.epoch();
        if self.in_transit() || self.role() != Role::Standby {
            return Err(BUSY.into());
        }
        if epoch < own {
            return Err(format!("the peer is at epoch {epoch}, older than this node's {own}"));
        }
        let mut fetched = 0;
        for (path, size, sha) in &list {
            if self.hash_entry(path).as_deref() == Some(*sha) {
                continue;
            }
            if self.fetch(peer, path, *size, sha)? {
                fetched += 1;
            }
        }
        let mut deleted = 0;
        for e in listing(&self.dir) {
            let (sub, name) = split(&e.path);
            if sub.is_none() && !MIRRORED_TOP.contains(&name) {
                continue;
            }
            if !seen.contains(e.path.as_str()) && tree::Dir::open(&self.dir, sub, false).and_then(|d| d.unlink(name).map(|()| d.sync())).is_ok() {
                self.hashes.lock().remove(&e.path);
                deleted += 1;
            }
        }
        let at = pj::now() as i64;
        let mark = json!({"epoch": epoch, "generation": generation, "at": at});
        write_synced(&self.dir.join(REPLICA_FILE), pj::dumps(&mark).as_bytes()).map_err(|e| format!("cannot write {REPLICA_FILE}: {e}"))?;
        *self.pulled.lock() = Some(Pulled { epoch, generation, at });
        self.note_peer_active(self.now(), epoch);
        if epoch > own {
            self.persist(Role::Standby, epoch)?;
        }
        if let Some(challenge) = a.get("checkpoint").and_then(Value::as_str) {
            if !crate::codec::lower_hex_ok(challenge, 64) {
                return Err(bad("has an incomplete enrollment checkpoint"));
            }
            let (_, _, expected) = list.iter().find(|(path, _, _)| *path == "state.json")
                .ok_or_else(|| bad("omits the enrollment checkpoint"))?;
            let (mut file, _) = open_entry(&self.dir, "state.json").ok_or_else(|| bad("has no installed checkpoint"))?;
            if hash_reader(&mut file).ok().as_deref() != Some(*expected) {
                return Err(bad("does not match the installed checkpoint"));
            }
            #[cfg(unix)]
            std::fs::File::open(&self.dir).and_then(|dir| dir.sync_all()).map_err(|_| bad("checkpoint sync failed"))?;
            peer.copied(challenge)?;
        }
        if a.get("handover") == Some(&Value::Bool(true)) && had == Some(generation) && fetched == 0 && deleted == 0 {
            return Ok(PullOutcome::Handover { epoch });
        }
        Ok(PullOutcome::Applied { generation, fetched, deleted })
    }

    /// One file: streamed into a temporary file of its folder (its declared size at most, hashed as it arrives),
    /// synced, then renamed over the old one. Ok(false): a `relays.json` this node does not take (it keeps its own).
    fn fetch(&self, peer: &dyn Peer, path: &str, size: u64, sha: &str) -> Result<bool, String> {
        let (sub, name) = split(path);
        let dir = tree::Dir::open(&self.dir, sub, true).map_err(|e| format!("cannot write {path}: {e}"))?;
        let tmp = format!(".{name}.pull");
        let mut sink = Sink::new(dir.create_temp(&tmp).map_err(|e| format!("cannot write {path}: {e}"))?, size);
        let got = peer.file(path, sha, size, &mut sink);
        let done = (|| -> Result<bool, String> {
            if !got? {
                return Err(format!("{path} changed on the peer during the copy"));
            }
            let (file, n, hash) = sink.finish();
            if n != size || hash != sha {
                return Err(format!("{path} arrived damaged"));
            }
            file.sync_all().map_err(|e| format!("cannot write {path}: {e}"))?;
            if path == RELAYS_FILE {
                let mut data = Vec::new();
                dir.open_file(&tmp).and_then(|mut f| f.read_to_end(&mut data)).map_err(|e| format!("cannot read {path}: {e}"))?;
                if let Err(why) = self.relays_ok(&data) {
                    log_warn(&format!("cluster.relays-refused why={}", kv(&why)));
                    *self.relays_error.lock() = Some(why);
                    return Ok(false);
                }
            }
            dir.rename(&tmp, &dir, name).map_err(|e| format!("cannot write {path}: {e}"))?;
            dir.sync();
            Ok(true)
        })();
        if !matches!(done, Ok(true)) {
            let _ = dir.unlink(&tmp);
        } else if path == RELAYS_FILE {
            *self.relays_error.lock() = None;
        }
        done
    }

    /// MR-1 1.4 on the standby: a replicated relay directory replaces this node's copy only when it is signed by this
    /// node's own org root, is for this cluster, lists this node and is newer than the copy held. It is judged at its
    /// own issue time: an expired directory is still copied (clients apply the dates, 1.3).
    fn relays_ok(&self, data: &[u8]) -> Result<(), String> {
        let wire: Value = serde_json::from_slice(data).map_err(|_| "the relay directory is not JSON".to_string())?;
        let issued = wire.get("directory").and_then(|d| d.get("issued")).and_then(Value::as_str).and_then(pj::from_iso).ok_or("the relay directory has no issue time")?;
        let held: Option<(String, u64)> = std::fs::read(self.dir.join(RELAYS_FILE)).ok().and_then(|d| serde_json::from_slice::<Value>(&d).ok()).and_then(|w| {
            let d = w.get("directory")?;
            Some((d.get("cluster")?.as_str()?.to_string(), d.get("version")?.as_u64()?))
        });
        for root in org_roots(&self.client_ca.lock()) {
            match crate::meet_relays::verify(&wire, &root, held.as_ref().map(|(c, v)| (c.as_str(), *v)), issued as i64) {
                Ok(d) if d.cluster != self.cfg.id => return Err(format!("the relay directory is for the cluster {}", d.cluster)),
                Ok(d) if !d.nodes.contains(&self.cfg.node) => return Err(format!("the relay directory does not list this node {}", self.cfg.node)),
                Ok(_) => return Ok(()),
                Err("sig") => continue,
                Err(code) => return Err(format!("the relay directory was refused ({code})")),
            }
        }
        Err("the relay directory is not signed by this relay's organization root".into())
    }

    /// The standby's side of a handover: take the lease the old active releases (retrying for 30 s), then the epoch.
    pub fn handover_take(&self, epoch: u64) -> Result<u64, String> {
        self.note_peer_active(self.now(), epoch);
        let w = self.witness.get().cloned();
        if let Some(w) = &w {
            let deadline = Instant::now() + Duration::from_secs(30);
            while !matches!(self.acquire(&**w), Ok(true)) {
                if Instant::now() >= deadline {
                    return Err("the old active did not release the witness lease".into());
                }
                std::thread::sleep(Duration::from_millis(500));
            }
        }
        self.take_over(w.as_deref(), "the active relay handed over")
    }

    // ── roles: the witness (2.5) and the operator ──

    /// Ask for the lease; on success it is held from the moment the request went out.
    fn acquire(&self, w: &dyn Witness) -> Result<bool, String> {
        let sent = self.now();
        let got = w.acquire(&self.lease_id);
        if got == Ok(true) {
            let mut l = self.lease.lock();
            l.holding = true;
            l.last_renew = Some(sent);
        }
        got
    }

    fn release_lease(&self, w: &dyn Witness) {
        let mut l = self.lease.lock();
        if l.holding {
            if let Err(e) = w.release(&self.lease_id) {
                log_warn(&format!("cluster.witness-failed why={}", kv(&e)));
            }
            l.holding = false;
        }
    }

    /// Become active at a new epoch: one above the witness's, this node's and any the peer named. Called with the lease
    /// held when there is a witness. Before the epoch advances a failure releases the lease and changes nothing; after,
    /// the lease is kept (and renewed) while `cluster-state.json` is written again until it holds the promotion. The
    /// live role does not change: the process serves nothing until it restarts as active.
    fn take_over(&self, w: Option<&dyn Witness>, why: &str) -> Result<u64, String> {
        let _held = self.transition.lock();
        if self.in_transit() {
            return Err("a role change is already under way".into());
        }
        self.transit.store(true, Ordering::SeqCst);
        let abort = |e: String| {
            if let Some(w) = w {
                self.release_lease(w);
            }
            self.transit.store(false, Ordering::SeqCst);
            e
        };
        let blob = match w.map(|w| w.read()) {
            None => 0,
            Some(Ok(b)) => b.epoch,
            Some(Err(e)) => return Err(abort(e)),
        };
        let epoch = blob.max(self.epoch()).max(self.peer_seen.lock().1) + 1;
        if let Some(w) = w {
            let sent = self.now();
            if let Err(e) = w.set_term(&self.lease_id, epoch, &self.cfg.node) {
                return Err(abort(e));
            }
            *self.holder.lock() = Some(self.cfg.node.clone());
            let mut l = self.lease.lock();
            l.holding = true;
            l.last_renew = Some(sent);
        }
        *self.promoted.lock() = Some(epoch);
        log_info(&format!("cluster.promoting node={} epoch={epoch} why={}", self.cfg.node, kv(why)));
        self.persist_promotion()
    }

    /// Write the pending promotion into `cluster-state.json` (the role in memory stays as it is).
    fn persist_promotion(&self) -> Result<u64, String> {
        let Some(epoch) = *self.promoted.lock() else { return Err("no promotion is pending".into()) };
        write_state(&self.dir, &NodeState { role: Role::Active, epoch, since: pj::now() as i64 })?;
        log_info(&format!("cluster.promoted node={} epoch={epoch}", self.cfg.node));
        Ok(epoch)
    }

    /// Stop serving and saving, optionally move the replica set aside, and record standby at `epoch`. The caller holds
    /// the transition lock; the node stays in transit (it restarts as standby).
    fn become_standby(&self, _held: &MutexGuard<'_, ()>, epoch: u64, aside: bool) -> Result<(), String> {
        self.transit.store(true, Ordering::SeqCst);
        self.node.lock().role = Role::Standby;
        if let Some(h) = self.hooks.get() {
            (h.barrier)();
        }
        if aside {
            let folder = self.move_aside(epoch)?;
            let _ = std::fs::remove_file(self.dir.join(REPLICA_FILE));
            *self.pulled.lock() = None;
            log_warn(&format!("cluster.moved-aside folder={} epoch={epoch}", kv(&folder.display().to_string())));
        }
        self.persist(Role::Standby, epoch)
    }

    /// 2.5: the replica set into `state.before-epoch-<n>/` (the writes this node took after its last replicated
    /// generation are there only).
    fn move_aside(&self, epoch: u64) -> Result<PathBuf, String> {
        let mut name = format!("{ASIDE_PREFIX}{epoch}");
        let mut i = 2;
        while std::fs::symlink_metadata(self.dir.join(&name)).is_ok() {
            name = format!("{ASIDE_PREFIX}{epoch}-{i}");
            i += 1;
        }
        let failed = |e: std::io::Error| format!("cannot move the replica set aside: {e}");
        let target = tree::Dir::open(&self.dir, Some(&name), true).map_err(failed)?;
        for e in listing(&self.dir) {
            let (sub, file) = split(&e.path);
            let from = tree::Dir::open(&self.dir, sub, false).map_err(failed)?;
            let moved = match sub {
                None => from.rename(file, &target, file),
                Some(s) => tree::Dir::open(target.path(), Some(s), true).and_then(|to| from.rename(file, &to, file)),
            };
            moved.map_err(failed)?;
        }
        // The seat file stays in place as a copy: the license gate refuses to start without it next to the other Admin
        // Console state, and a standby that cannot start never pulls the active's copy over it.
        let seats = crate::meet_seats::SEATS_FILE;
        if target.path().join(seats).is_file() {
            std::fs::copy(target.path().join(seats), self.dir.join(seats)).map_err(failed)?;
        }
        self.hashes.lock().clear();
        Ok(target.path().to_path_buf())
    }

    fn step_down(&self, w: &dyn Witness, epoch: u64) -> Step {
        log_warn(&format!("cluster.replaced node={} epoch={epoch} own={}", self.cfg.node, self.epoch()));
        // MR-2a 6.7: a mesh node keeps its state when the new term adopted everything it wrote, else moves it aside
        let aside = self.mesh().is_none_or(|m| !m.rejoin_keeps_state(epoch));
        let held = self.transition.lock();
        if let Err(e) = self.become_standby(&held, epoch, aside) {
            log_error(&format!("cluster.step-down-failed why={}", kv(&e)));
            return Step::Stay;
        }
        self.release_lease(w);
        Step::Exit
    }

    fn fence(&self, own: u64) {
        self.fence_for(own, &format!("the witness lease was not renewed for {} s", self.cfg.lease_s));
    }

    fn fence_for(&self, own: u64, why: &str) {
        let _held = self.transition.lock();
        if self.role() == Role::Active && !self.in_transit() {
            if let Err(e) = self.persist(Role::Fenced, own) {
                log_error(&e);
            }
            log_warn(&format!("cluster.fenced node={} epoch={own} why={}", self.cfg.node, kv(why)));
        }
    }

    /// MR-2a 6.3: a mesh coordinator whose oldest batch a majority of the directory has not acknowledged within
    /// `lease_s` (directories of 3 or more nodes; the mesh answers None otherwise).
    fn majority_lost(&self) -> bool {
        self.mesh().and_then(|m| m.unacked_age()).is_some_and(|age| age > self.cfg.lease_s as f64)
    }

    fn fence_unacked(&self, own: u64) {
        self.fence_for(own, &format!("a majority of the mesh has not acknowledged a batch for {} s", self.cfg.lease_s));
    }

    /// The fence deadline on its own thread, every second: a witness call stuck on the `relay-cluster` thread (its
    /// HTTP timeout is longer than a tick) never delays the fence past the blob lease.
    fn spawn_fence_timer(self: &Arc<Self>) -> Result<(), String> {
        let c = self.clone();
        std::thread::Builder::new()
            .name("relay-cluster-fence".into())
            .spawn(move || loop {
                std::thread::sleep(Duration::from_secs(1));
                let Some(_active) = crate::meet::begin_request() else { return };
                c.fence_if_lapsed();
            })
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// An active node whose last renewal is `lease_s` old fences itself at once, so it stops serving well before its
    /// blob lease (`2 x lease_s`) can expire and pass to the standby.
    fn fence_if_lapsed(&self) {
        if self.witness.get().is_none() || self.role() != Role::Active {
            return;
        }
        let last = {
            let l = self.lease.lock();
            l.last_renew.unwrap_or(l.started)
        };
        if self.now() - last >= self.cfg.lease_s as f64 {
            self.fence(self.epoch());
        } else if self.majority_lost() {
            self.fence_unacked(self.epoch());
        }
    }

    fn unfence(&self, own: u64) {
        let _held = self.transition.lock();
        if self.role() == Role::Fenced && !self.in_transit() && self.epoch() == own {
            if let Err(e) = self.persist(Role::Active, own) {
                log_error(&e);
                return;
            }
            log_info(&format!("cluster.unfenced node={} epoch={own}", self.cfg.node));
        }
    }

    /// 2.5 at start: an active node with a witness serves nobody until it renews its lease and the witness's epoch is
    /// its own (it may have been replaced while it was down).
    pub fn hold_until_renewed(&self) {
        let mut n = self.node.lock();
        if n.role == Role::Active && self.witness.get().is_some() {
            n.role = Role::Fenced;
        }
    }

    /// One witness round (every 10 s; `peer` the peer's `/healthz` when it answered).
    pub fn witness_tick(&self, peer: Option<&Value>) -> Step {
        let peer_active = peer.filter(|h| h.get("role").and_then(Value::as_str) == Some("active"));
        if let Some(h) = peer_active {
            self.note_peer_active(self.now(), h.get("epoch").and_then(Value::as_u64).unwrap_or(0));
        }
        // a promotion the witness holds but the disk not yet: keep the lease, write again, then restart
        if self.promoted.lock().is_some() {
            if let Some(w) = self.witness.get() {
                let sent = self.now();
                if w.renew(&self.lease_id) == Ok(true) {
                    self.lease.lock().last_renew = Some(sent);
                }
            }
            return match self.persist_promotion() {
                Ok(_) => Step::Exit,
                Err(e) => {
                    log_error(&format!("cluster.promote-unsaved why={}", kv(&e)));
                    Step::Stay
                }
            };
        }
        if self.in_transit() {
            return Step::Stay;
        }
        let Some(w) = self.witness.get().cloned() else { return Step::Stay };
        if self.role() == Role::Standby {
            return if self.is_mesh() { self.replica_tick(&*w) } else { self.standby_tick(&*w) };
        }
        self.holder_tick(&*w, peer_active)
    }

    /// The active (or fenced) node's round. The fence deadline counts from the last renewal that went out and is read
    /// again after every call that may block; past it the node fences itself and does no more than look for a higher
    /// epoch.
    fn holder_tick(&self, w: &dyn Witness, peer_active: Option<&Value>) -> Step {
        let own = self.epoch();
        let lease_s = self.cfg.lease_s as f64;
        let (holding, mut last) = {
            let l = self.lease.lock();
            (l.holding, l.last_renew.unwrap_or(l.started))
        };
        // MR-2a 6.3: without a majority's acknowledgment the coordinator fences and stops renewing, so the majority side
        // can take the lease once it expires; it renews (and unfences) again when the acknowledgments return in time
        let unacked = self.majority_lost();
        if unacked {
            self.fence_unacked(own);
        }
        let sent = self.now();
        let got = if unacked {
            Ok(false)
        } else if holding {
            w.renew(&self.lease_id)
        } else {
            w.acquire(&self.lease_id)
        };
        let renewed = match got {
            Ok(false) if unacked => false,
            Ok(true) => {
                let mut l = self.lease.lock();
                l.holding = true;
                l.last_renew = Some(sent);
                last = sent;
                true
            }
            Ok(false) => {
                self.lease.lock().holding = false;
                false
            }
            Err(e) => {
                log_warn(&format!("cluster.witness-failed why={}", kv(&e)));
                false
            }
        };
        let lapsed = |c: &Cluster| c.now() - last >= lease_s;
        if lapsed(self) {
            self.fence(own);
        }
        // a higher epoch in the blob or from the peer: this node was replaced while it could not renew
        let blob = w.read();
        if let Ok(b) = &blob {
            *self.holder.lock() = b.holder.clone();
        }
        let higher = blob.as_ref().ok().map(|b| b.epoch).filter(|e| *e > own).or_else(|| peer_active.and_then(|h| h.get("epoch").and_then(Value::as_u64)).filter(|e| *e > own));
        if let Some(epoch) = higher {
            return self.step_down(w, epoch);
        }
        if !renewed || lapsed(self) {
            if lapsed(self) {
                self.fence(own);
            }
            return Step::Stay;
        }
        let Ok(b) = blob else { return Step::Stay };
        // the witness holds this node's epoch: as found, or written now under the lease just renewed (with this node as
        // the holder, MR-2a 6.6, also where an MR-1 blob has no holder yet)
        let found = b.epoch == own && b.holder.as_deref() == Some(self.cfg.node.as_str());
        let own_epoch = found
            || (b.epoch <= own
                && w.set_term(&self.lease_id, own, &self.cfg.node).inspect(|_| *self.holder.lock() = Some(self.cfg.node.clone())).inspect_err(|e| log_warn(&format!("cluster.witness-failed why={}", kv(e)))).is_ok())
            || b.epoch == own;
        if own_epoch && !lapsed(self) && self.role() == Role::Fenced {
            self.unfence(own);
        }
        Step::Stay
    }

    /// 2.5: a standby with `auto_promote` takes over once the active has not answered for `promote_after_s`, it holds a
    /// complete copy (`cluster-replica.json`), and the lease is free (only after the active's lease expired, so the
    /// active fenced itself first).
    fn standby_tick(&self, w: &dyn Witness) -> Step {
        if !self.cfg.auto_promote || self.now() - self.peer_seen.lock().0 < self.cfg.promote_after_s as f64 || self.pulled.lock().is_none() {
            return Step::Stay;
        }
        match self.acquire(w) {
            Ok(true) => match self.take_over(Some(w), "the active relay stopped answering") {
                Ok(_) => Step::Exit,
                Err(e) => {
                    log_error(&format!("cluster.promote-failed why={}", kv(&e)));
                    Step::Stay
                }
            },
            Ok(false) => Step::Stay,
            Err(e) => {
                log_warn(&format!("cluster.witness-failed why={}", kv(&e)));
                Step::Stay
            }
        }
    }

    /// MR-2a 6.2: a mesh replica's round. It follows the blob's epoch and holder; it takes the lease only when it is
    /// eligible, the coordinator has been silent for `promote_after_s`, a fresh probe reaches a majority of the directory
    /// (3 or more nodes) of which none heard the coordinator, and its rank (applied gen of the coordinator's origin
    /// highest first, then priority, then id) times the tick has passed since the silence began and since it first saw the
    /// old lease expired. It catches up before the acquire and once more after it.
    fn replica_tick(&self, w: &dyn Witness) -> Step {
        let own = self.epoch();
        let now = self.now();
        if let Ok(b) = w.read() {
            *self.holder.lock() = b.holder.clone();
            if b.epoch > own {
                if let Err(e) = self.persist(Role::Standby, b.epoch) {
                    log_error(&e);
                }
            }
            let mut l = self.lease.lock();
            if b.leased {
                l.free_since = None;
            } else if l.free_since.is_none() {
                l.free_since = Some(now);
            }
        }
        let Some(m) = self.mesh().cloned() else { return Step::Stay };
        if !self.cfg.auto_promote || !m.eligible() {
            return Step::Stay;
        }
        let heard = m.coordinator_heard().unwrap_or(self.lease.lock().started);
        let began = heard + self.cfg.promote_after_s as f64;
        if now < began {
            return Step::Stay;
        }
        // The acquire succeeds only once the old lease expired, usually well after `began`; counting the rank delay from
        // then as well keeps the freshest candidate first in line when the lease, not the silence, is the limit.
        let Some(free) = self.lease.lock().free_since else { return Step::Stay };
        let began = began.max(free);
        let (rank, why) = match self.rank(&*m) {
            Ok(r) => r,
            Err(why) => {
                log_info(&format!("cluster.mesh-wait node={} why={}", self.cfg.node, kv(&why)));
                return Step::Stay;
            }
        };
        if now < began + rank as f64 * self.tick_s() {
            return Step::Stay;
        }
        self.mesh_take(w, &*m, &why)
    }

    /// 6.2 step 3 and 4: this node's rank among the responders of a fresh probe, or why it may not try.
    fn rank(&self, m: &dyn MeshView) -> Result<(usize, String), String> {
        let (responders, size, mut candidates, heard) = m.probe();
        if heard {
            return Err("a node of the mesh still hears the coordinator".into());
        }
        if size >= 3 && responders * 2 <= size {
            return Err(format!("only {responders} of {size} relays answer, no majority"));
        }
        candidates.sort_by(|a, b| b.applied.cmp(&a.applied).then(a.priority.cmp(&b.priority)).then_with(|| a.node.cmp(&b.node)));
        let rank = candidates.iter().position(|c| c.node == self.cfg.node).ok_or("this relay is not among the candidates")?;
        Ok((rank, format!("the coordinator stopped answering; {responders} of {size} relays answer, this relay ranks {rank}")))
    }

    /// 6.2 step 5: catch up within `lease_s / 2`, acquire, catch up once more (2 s), take over.
    fn mesh_take(&self, w: &dyn Witness, m: &dyn MeshView, why: &str) -> Step {
        if let Err(e) = m.catch_up(Duration::from_secs_f64(self.cfg.lease_s as f64 / 2.0)) {
            log_warn(&format!("cluster.catch-up-failed why={}", kv(&e)));
            return Step::Stay;
        }
        match self.acquire(w) {
            Ok(true) => {
                if let Err(e) = m.catch_up(Duration::from_secs(2)) {
                    log_warn(&format!("cluster.catch-up-failed why={}", kv(&e)));
                }
                match self.take_over(Some(w), why) {
                    Ok(_) => Step::Exit,
                    Err(e) => {
                        log_error(&format!("cluster.promote-failed why={}", kv(&e)));
                        Step::Stay
                    }
                }
            }
            Ok(false) => Step::Stay,
            Err(e) => {
                log_warn(&format!("cluster.witness-failed why={}", kv(&e)));
                Step::Stay
            }
        }
    }

    /// `cluster promote`: standby (or fenced) to active; refused while the peer answers as active, and before this
    /// node holds a complete copy, unless `force`.
    pub fn op_promote(&self, force: bool) -> Result<Obj, String> {
        if self.role() == Role::Active {
            return Err("This relay is already the active relay.".into());
        }
        if self.is_mesh() {
            self.mesh_promote_checks(force)?;
        } else if !force {
            if self.pulled.lock().is_none() {
                return Err("This relay holds no complete copy of the active relay yet; force the promotion to go on without one.".into());
            }
            // without its client certificate this node cannot tell a silent peer from one it may not ask
            if let Some(Err(e)) = self.peer.get().map(|p| p.ready()) {
                return Err(format!("{e}; the peer cannot be asked whether it is active."));
            }
            if let Some(h) = self.peer.get().and_then(|p| p.health().ok()) {
                if h.get("role").and_then(Value::as_str) == Some("active") {
                    return Err(format!("The peer {} answers as the active relay. Make it standby first, or force the promotion if you are sure it is down.", self.cfg.peer_node()));
                }
            }
        }
        let w = self.witness.get().cloned();
        let leased = match &w {
            None => false,
            Some(w) => match self.acquire(&**w) {
                Ok(true) => true,
                Ok(false) => return Err("The witness lease is still held by the active relay; it expires 60 s after its last renewal.".into()),
                Err(e) if force => {
                    log_warn(&format!("cluster.witness-failed why={}", kv(&e)));
                    false
                }
                Err(e) => return Err(format!("The witness cannot be reached ({e}); force the promotion to go on without it.")),
            },
        };
        let epoch = self.take_over(if leased { w.as_deref() } else { None }, if force { "an operator forced the promotion" } else { "an operator promoted it" })?;
        Ok(obj([("ok", Value::Bool(true)), ("role", Value::from("active")), ("epoch", Value::from(epoch)), ("restart", Value::Bool(true))]))
    }

    /// MR-2a 6.7: `cluster promote` on a mesh replica runs 6.2 from step 3: refused while the coordinator answers, without
    /// a majority, or for a node that may not coordinate, unless `force`; it catches up first (best effort when forced).
    fn mesh_promote_checks(&self, force: bool) -> Result<(), String> {
        let Some(m) = self.mesh().cloned() else {
            return if force { Ok(()) } else { Err("This relay has not joined the mesh yet; force the promotion to go on without it.".into()) };
        };
        let budget = Duration::from_secs_f64(self.cfg.lease_s as f64 / 2.0);
        if force {
            if let Err(e) = m.catch_up(budget) {
                log_warn(&format!("cluster.catch-up-failed why={}", kv(&e)));
            }
            return Ok(());
        }
        if !m.eligible() {
            return Err("This relay may not coordinate the mesh: it is not listed in the relay directories, is refused by the license, or has not caught up. Force the promotion to go on anyway.".into());
        }
        if m.coordinator_heard().is_some_and(|h| self.now() - h < 2.0 * self.tick_s()) {
            let who = self.coordinator().unwrap_or_else(|| "the coordinator".into());
            return Err(format!("The coordinator {who} still answers. Hand over from it, or force the promotion if you are sure it is down."));
        }
        self.rank(&*m).map_err(|why| format!("{why}; force the promotion if you are sure the coordinator is down."))?;
        m.catch_up(budget).map_err(|e| format!("This relay could not catch up ({e}); force the promotion to go on without it."))?;
        Ok(())
    }

    // Never advertise a final generation until the last admitted write reached storage.
    fn flush_before_transition(&self) -> Result<(), String> {
        if let Some(h) = self.hooks.get() {
            if let Err(e) = (h.flush)() {
                self.repl.lock().handover = Handover::Idle;
                self.changed.notify_all();
                log_warn(&format!("cluster: cannot save the final generation: {e}"));
                return Err("Could not save the final generation. Check relay storage before retrying; role unchanged.".into());
            }
        }
        Ok(())
    }

    /// No new filings can arrive after the writer drain. A failed check must reopen admission
    /// before returning, without signaling a final generation or releasing the lease.
    fn check_support_before_transition(&self) -> Result<(), String> {
        if self.role() == Role::Active {
            if let Err(e) = crate::meet_support::check_handover(&self.dir) {
                self.repl.lock().handover = Handover::Idle;
                self.changed.notify_all();
                return Err(e);
            }
        }
        Ok(())
    }

    /// `cluster demote`: active (or fenced) to standby; what it holds is saved first, its lease released.
    pub fn op_demote(&self) -> Result<Obj, String> {
        let held = self.transition.lock();
        if self.role() == Role::Standby || self.in_transit() {
            return Err("This relay is already a standby.".into());
        }
        if self.role() == Role::Active {
            let deadline = Instant::now() + HANDOVER_WAIT;
            let mut r = self.repl.lock();
            r.handover = Handover::Draining;
            while r.writers > 0 {
                if self.changed.wait_until(&mut r, deadline).timed_out() {
                    r.handover = Handover::Idle;
                    return Err("Requests are still writing. This relay stays active.".into());
                }
            }
        }
        self.check_support_before_transition()?;
        self.flush_before_transition()?;
        let epoch = self.epoch();
        self.become_standby(&held, epoch, false)?;
        if let Some(w) = self.witness.get() {
            self.release_lease(&**w);
        }
        log_info(&format!("cluster.demoted node={} epoch={epoch}", self.cfg.node));
        Ok(obj([("ok", Value::Bool(true)), ("role", Value::from("standby")), ("epoch", Value::from(epoch)), ("restart", Value::Bool(true))]))
    }

    /// `cluster handover` on the active: stop admitting writes, wait for the admitted ones, save, wait until the standby
    /// has the last generation, then let it promote and become standby. Nothing changes when the writers or the standby
    /// do not finish within `wait`.
    pub fn op_handover(&self, wait: Duration) -> Result<Obj, String> {
        if self.is_mesh() {
            return self.mesh_handover(wait, None);
        }
        let held = self.transition.lock();
        if self.role() != Role::Active || self.in_transit() {
            return Err("Only the active relay can hand over.".into());
        }
        let deadline = Instant::now() + wait;
        {
            let mut r = self.repl.lock();
            if r.handover != Handover::Idle {
                return Err("A handover is already running.".into());
            }
            if !r.heard.is_some_and(|(at, _)| pj::now() as i64 - at <= HEARD_FRESH) {
                return Err(format!("The standby is not copying from this relay (no request in the last {HEARD_FRESH} s); nothing was changed."));
            }
            r.handover = Handover::Draining;
            log_info(&format!("cluster.handover-started node={} writers={}", self.cfg.node, r.writers));
            while r.writers > 0 {
                if self.changed.wait_until(&mut r, deadline).timed_out() {
                    r.handover = Handover::Idle;
                    return Err(format!("Requests still writing after {} s; this relay stays active.", wait.as_secs()));
                }
            }
        }
        self.check_support_before_transition()?;
        self.flush_before_transition()?;
        self.scan();
        let mut r = self.repl.lock();
        r.handover = Handover::Ready;
        self.changed.notify_all();
        while r.handover != Handover::Confirmed {
            if self.changed.wait_until(&mut r, deadline).timed_out() {
                break;
            }
        }
        if r.handover != Handover::Confirmed {
            r.handover = Handover::Idle;
            return Err(format!("The standby did not take the last generation within {} s; this relay stays active.", wait.as_secs()));
        }
        let generation = r.generation;
        drop(r);
        let epoch = self.epoch();
        self.become_standby(&held, epoch, false)?;
        if let Some(w) = self.witness.get() {
            self.release_lease(&**w);
        }
        log_info(&format!("cluster.handed-over node={} generation={generation} epoch={epoch}", self.cfg.node));
        Ok(obj([("ok", Value::Bool(true)), ("role", Value::from("standby")), ("epoch", Value::from(epoch)), ("generation", Value::from(generation)), ("restart", Value::Bool(true))]))
    }

    /// MR-2a 6.7 `cluster handover [--to <node>]` on the coordinator: stop admitting writes, wait for the admitted ones,
    /// save, wait until the target (default: the replica ranked first) acknowledged the last gen, then release the lease
    /// for it (it acquires at once, seeing `handoverTo` in this node's status) and become a replica. Nothing changes when
    /// the writers or the target do not finish within `wait`.
    pub fn mesh_handover(&self, wait: Duration, to: Option<&str>) -> Result<Obj, String> {
        let held = self.transition.lock();
        if self.role() != Role::Active || self.in_transit() {
            return Err("Only the coordinator can hand over.".into());
        }
        let m = self.mesh().cloned().ok_or("This relay has not joined the mesh yet; nothing was changed.")?;
        let target = match to {
            Some(t) => t.to_string(),
            None => {
                let (_, _, mut c, _) = m.probe();
                c.sort_by(|a, b| b.applied.cmp(&a.applied).then(a.priority.cmp(&b.priority)).then_with(|| a.node.cmp(&b.node)));
                c.into_iter().map(|c| c.node).find(|n| *n != self.cfg.node).ok_or("No replica answers; nothing was changed.")?
            }
        };
        if target == self.cfg.node {
            return Err("This relay is the coordinator; name a replica to hand over to.".into());
        }
        let deadline = Instant::now() + wait;
        {
            let mut r = self.repl.lock();
            if r.handover != Handover::Idle {
                return Err("A handover is already running.".into());
            }
            r.handover = Handover::Draining;
            log_info(&format!("cluster.handover-started node={} to={} writers={}", self.cfg.node, kv(&target), r.writers));
            while r.writers > 0 {
                if self.changed.wait_until(&mut r, deadline).timed_out() {
                    r.handover = Handover::Idle;
                    return Err(format!("Requests still writing after {} s; this relay stays the coordinator.", wait.as_secs()));
                }
            }
        }
        self.check_support_before_transition()?;
        self.flush_before_transition()?;
        // named in the status from now on: the target tries the lease (`handover_take`, 30 s) once it sees itself here
        *self.handover_to.lock() = Some(target.clone());
        while !m.handover_acked(&target) {
            if Instant::now() >= deadline {
                *self.handover_to.lock() = None;
                self.repl.lock().handover = Handover::Idle;
                return Err(format!("The relay {target} did not take the last change within {} s; this relay stays the coordinator.", wait.as_secs()));
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        let epoch = self.epoch();
        self.become_standby(&held, epoch, false)?;
        if let Some(w) = self.witness.get() {
            self.release_lease(&**w);
        }
        log_info(&format!("cluster.handed-over node={} to={} epoch={epoch}", self.cfg.node, kv(&target)));
        Ok(obj([("ok", Value::Bool(true)), ("role", Value::from("standby")), ("epoch", Value::from(epoch)), ("to", Value::from(target)), ("restart", Value::Bool(true))]))
    }

    /// MR-2a 6.7: the replica a finished handover released the lease for (it takes the lease at once, `handover_take`).
    pub fn handover_target(&self) -> Option<String> {
        self.handover_to.lock().clone()
    }

    pub fn command(&self, cmd: &str, force: bool) -> Result<Obj, String> {
        self.command_to(cmd, force, None)
    }

    /// A command with the handover target of `cluster handover --to <node>` (mesh mode).
    pub fn command_to(&self, cmd: &str, force: bool, to: Option<&str>) -> Result<Obj, String> {
        match cmd {
            "promote" => self.op_promote(force),
            "demote" => self.op_demote(),
            "handover" if self.is_mesh() => self.mesh_handover(HANDOVER_WAIT, to),
            "handover" if to.is_some() => Err("A handover target is named in mesh mode only.".into()),
            "handover" => self.op_handover(HANDOVER_WAIT),
            _ => Err(format!("unknown cluster command {}", kv(cmd))),
        }
    }

    /// A command of the console or the CLI: answered, then the relay restarts in its new role.
    pub fn command_and_restart(&self, cmd: &str, force: bool) -> Result<Obj, String> {
        self.command_to_and_restart(cmd, force, None)
    }

    fn command_to_and_restart(&self, cmd: &str, force: bool, to: Option<&str>) -> Result<Obj, String> {
        let r = self.command_to(cmd, force, to);
        if r.is_ok() {
            let why = format!("cluster {cmd}");
            // The request guard keeps the reply alive through the restart.
            restart(&why);
        }
        r
    }

    /// The console's `meet/cluster/status` and the fleet report's `cluster` (shared interface).
    pub fn status(&self) -> Value {
        if self.is_mesh() {
            return self.mesh_status();
        }
        let st = self.state();
        let now = pj::now() as i64;
        let (generation, lag) = match st.role {
            Role::Standby => {
                let p = *self.pulled.lock();
                (p.map(|p| p.generation), p.map(|p| (now - p.at).max(0)))
            }
            _ => {
                let r = self.repl.lock();
                (Some(r.generation), r.heard.map(|(at, _)| (now - at).max(0)))
            }
        };
        json!({
            "ok": true, "cluster": self.cfg.id, "node": self.cfg.node, "mode": "pair", "role": st.role.word(), "epoch": st.epoch,
            "generation": generation, "lagS": lag, "peer": self.cfg.peer_node(), "witness": !self.cfg.witness_file.is_empty(),
            "autoPromote": self.cfg.auto_promote, "directoryVersion": crate::meet_relays::version(&self.dir),
            "directoryExpires": crate::meet_relays::expires(&self.dir), "pullError": self.pull_error.lock().clone(),
            "relaysError": self.relays_error.lock().clone(),
        })
    }

    /// MR-2a 9.2: the mesh status, the MR-1 keys kept; the mesh fills `generation`, `lagS`, `meshDirectoryVersion`,
    /// `applied`, `peers` and `filesMissing` (null before it joined).
    fn mesh_status(&self) -> Value {
        let st = self.state();
        let mut o = obj([
            ("ok", Value::Bool(true)),
            ("cluster", Value::from(self.cfg.id.clone())),
            ("node", Value::from(self.cfg.node.clone())),
            ("mode", Value::from("mesh")),
            ("role", Value::from(st.role.word())),
            ("epoch", Value::from(st.epoch)),
            ("coordinator", self.coordinator().map_or(Value::Null, Value::from)),
            ("generation", Value::Null),
            ("lagS", Value::Null),
            ("witness", Value::Bool(!self.cfg.witness_file.is_empty())),
            ("autoPromote", Value::Bool(self.cfg.auto_promote)),
            ("directoryVersion", json!(crate::meet_relays::version(&self.dir))),
            ("directoryExpires", json!(crate::meet_relays::expires(&self.dir))),
            ("meshDirectoryVersion", Value::Null),
            ("applied", Value::Null),
            ("peers", Value::Array(Vec::new())),
            ("filesMissing", Value::Null),
            ("pullError", json!(self.pull_error.lock().clone())),
            ("relaysError", json!(self.relays_error.lock().clone())),
            ("handoverTo", self.handover_target().map_or(Value::Null, Value::from)),
        ]);
        if let Some(m) = self.mesh() {
            for (k, v) in m.status() {
                // the lease's own keys stay this node's
                if !matches!(k.as_str(), "ok" | "cluster" | "node" | "mode" | "role" | "epoch" | "coordinator" | "handoverTo") {
                    o.insert(k, v);
                }
            }
        }
        Value::Object(o)
    }

    // ── the running relay ──

    /// A command the CLI left in the state folder: run on its own thread (a handover waits), answer in the result file.
    fn take_command(self: &Arc<Self>) {
        let path = self.dir.join(COMMAND_FILE);
        let Ok(data) = std::fs::read(&path) else { return };
        // The poller's guard ends when this tick returns. Keep the detached command
        // admitted until its CLI reply is durable, including on a concurrent stop.
        let Some(active) = crate::meet::begin_request() else { return };
        if std::fs::remove_file(&path).is_err() { return; }
        let Ok(v) = serde_json::from_slice::<Value>(&data) else { return };
        let c = self.clone();
        let id = v.get("id").cloned().unwrap_or(Value::Null);
        if let Err(e) = std::thread::Builder::new().name("relay-cluster-command".into()).spawn(move || {
            let _active = active;
            let r = c.command_to_and_restart(v.get("cmd").and_then(Value::as_str).unwrap_or(""), v.get("force").and_then(Value::as_bool).unwrap_or(false), v.get("to").and_then(Value::as_str));
            c.answer_command(v.get("id").cloned().unwrap_or(Value::Null), r);
        }) {
            self.answer_command(id, Err(format!("Cannot start the cluster command: {e}")));
        }
    }

    fn answer_command(&self, id: Value, result: Result<Obj, String>) {
        let mut out = result.unwrap_or_else(|e| obj([("ok", Value::Bool(false)), ("error", Value::from(e))]));
        out.insert("id".into(), id);
        if let Err(e) = write_synced(&self.dir.join(RESULT_FILE), pj::dumps(&Value::Object(out)).as_bytes()) {
            log_warn(&format!("cluster.command-result-failed error={}", kv(&e.to_string())));
        }
    }

    fn write_status(&self) {
        let mut v = self.status();
        v["at"] = Value::from(pj::now() as i64);
        let _ = write_synced(&self.dir.join(STATUS_FILE), pj::dumps(&v).as_bytes());
    }

    /// Commands every second; the witness and the peer's health every 10 s (the active reaches nothing on its peer).
    fn run(self: Arc<Self>) {
        let mut last = f64::MIN;
        loop {
            std::thread::sleep(Duration::from_secs(1));
            let Some(_active) = crate::meet::begin_request() else { return };
            self.take_command();
            let now = self.now();
            if now - last < self.tick_s() {
                continue;
            }
            last = now;
            // a mesh hears its coordinator through the mesh probes (MeshView), not a peer's /healthz
            let health = if self.role() == Role::Active || self.is_mesh() { None } else { self.peer.get().and_then(|p| p.health().ok()) };
            if self.witness_tick(health.as_ref()) == Step::Exit {
                restart("the witness changed this node's role");
            }
            self.write_status();
        }
    }

    /// The standby asks again at once after applying; after a failure, 5 s later. Nothing is pulled once a role change
    /// is under way.
    fn pull_loop(self: Arc<Self>) {
        loop {
            let Some(peer) = self.peer.get().cloned() else { return };
            if self.role() != Role::Standby || self.in_transit() {
                std::thread::sleep(Duration::from_secs(2));
                continue;
            }
            match self.pull_reported(&*peer, WAIT_MAX) {
                Ok(PullOutcome::Handover { epoch }) => {
                    let Some(_active) = crate::meet::begin_request() else { return };
                    match self.handover_take(epoch) {
                        Ok(_) => restart("the active relay handed over"),
                        Err(e) => log_error(&format!("cluster.promote-failed why={}", kv(&e))),
                    }
                }
                Ok(PullOutcome::Applied { generation, fetched, deleted }) => {
                    if fetched + deleted > 0 {
                        log_info(&format!("cluster.pulled generation={generation} copied={fetched} deleted={deleted}"));
                    }
                }
                Err(_) => std::thread::sleep(Duration::from_secs(5)),
            }
        }
    }

    /// One pull whose failure is logged once (until it changes) and shown in the status (`pullError`) until a pull
    /// works again: a client certificate that does not load, an unreachable peer, a refused answer.
    pub fn pull_reported(&self, peer: &dyn Peer, wait: u64) -> Result<PullOutcome, String> {
        let r = peer.ready().and_then(|()| self.pull_once(peer, wait));
        let mut last = self.pull_error.lock();
        match &r {
            Ok(_) => *last = None,
            Err(e) => {
                if last.as_deref() != Some(e.as_str()) {
                    log_warn(&format!("cluster.pull-failed why={}", kv(e)));
                }
                *last = Some(e.clone());
            }
        }
        r
    }
}

impl SetStore for Cluster {
    fn list(&self) -> Vec<SetFile> {
        mesh_listing(&self.dir).into_iter().filter_map(|e| Some(SetFile { sha256: self.hash_entry(&e.path)?, path: e.path, size: e.size })).collect()
    }

    fn read(&self, path: &str) -> Option<Vec<u8>> {
        if !in_mesh_set(path) {
            return None;
        }
        let (f, meta) = open_entry(&self.dir, path)?;
        if meta.len() > DOC_MAX {
            return None;
        }
        let mut data = Vec::with_capacity(meta.len() as usize);
        f.take(DOC_MAX + 1).read_to_end(&mut data).ok()?;
        (data.len() as u64 <= DOC_MAX).then_some(data)
    }

    fn hash(&self, path: &str) -> Option<String> {
        in_mesh_set(path).then(|| self.hash_entry(path)).flatten()
    }

    fn put(&self, path: &str, size: u64, sha256: &str, fill: &mut dyn FnMut(&mut dyn Write) -> Result<bool, String>) -> Result<bool, String> {
        if !in_mesh_set(path) || !sha_ok(sha256) {
            return Err(format!("{path} is not a file of the mesh set"));
        }
        let (sub, name) = split(path);
        let dir = tree::Dir::open(&self.dir, sub, true).map_err(|e| format!("cannot write {path}: {e}"))?;
        let tmp = format!(".{name}.pull");
        let mut sink = Sink::new(dir.create_temp(&tmp).map_err(|e| format!("cannot write {path}: {e}"))?, size);
        let got = fill(&mut sink);
        let done = (|| -> Result<bool, String> {
            if !got? {
                return Ok(false);
            }
            let (file, n, hash) = sink.finish();
            if n != size || hash != sha256 {
                return Err(format!("{path} arrived damaged"));
            }
            file.sync_all().map_err(|e| format!("cannot write {path}: {e}"))?;
            dir.rename(&tmp, &dir, name).map_err(|e| format!("cannot write {path}: {e}"))?;
            dir.sync();
            Ok(true)
        })();
        if !matches!(done, Ok(true)) {
            let _ = dir.unlink(&tmp);
        }
        self.hashes.lock().remove(path);
        done
    }

    fn remove(&self, path: &str) -> Result<(), String> {
        if !in_mesh_set(path) {
            return Err(format!("{path} is not a file of the mesh set"));
        }
        let (sub, name) = split(path);
        let dir = match tree::Dir::open(&self.dir, sub, false) {
            Ok(d) => d,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(format!("cannot remove {path}: {e}")),
        };
        match dir.unlink(name) {
            Ok(()) => dir.sync(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("cannot remove {path}: {e}")),
        }
        self.hashes.lock().remove(path);
        Ok(())
    }

    fn open(&self, path: &str, sha256: &str) -> Option<(std::fs::File, u64)> {
        in_mesh_set(path).then(|| self.open_file(path, sha256)).flatten()
    }
}

/// At start, before the listeners: the peer client, the witness, the Hub's save hooks; an active node with a witness
/// holds off until the witness confirms it (checked once now, it may have been replaced while it was down), then the
/// loops.
pub fn start(c: &Arc<Cluster>, s: &Settings, hub: &Arc<crate::meet_hub::Hub>) -> Result<(), String> {
    c.set_client_ca(&s.client_ca);
    // a mesh asks its nodes through meet_mesh.rs; only a pair has the one peer
    if !c.is_mesh() {
        c.set_peer(Arc::new(HttpsPeer::new(s, &c.cfg)));
    }
    if !c.cfg.witness_file.is_empty() {
        c.set_witness(crate::meet_witness::open(Path::new(&c.cfg.witness_file), c.cfg.lease_s)?);
    }
    let (a, b) = (Arc::downgrade(hub), Arc::downgrade(hub));
    c.set_hooks(Hooks {
        flush: Box::new(move || a.upgrade().ok_or("relay stopping")?.save_synced()),
        barrier: Box::new(move || {
            if let Some(h) = b.upgrade() {
                h.save_barrier();
            }
        }),
    });
    c.hold_until_renewed();
    let st = c.state();
    log_info(&format!(
        "cluster: {} node={} mode={} role={} epoch={} peer={} witness={} auto_promote={}",
        c.cfg.id,
        c.cfg.node,
        c.cfg.mode_word(),
        st.role.word(),
        st.epoch,
        kv(c.cfg.peer_node()),
        if c.witness.get().is_some() { "on" } else { "none" },
        c.cfg.auto_promote
    ));
    if st.role != Role::Standby && c.witness.get().is_some() && c.witness_tick(None) == Step::Exit {
        restart("this node was replaced while it was down");
    }
    c.write_status();
    let r = c.clone();
    std::thread::Builder::new().name("relay-cluster".into()).spawn(move || r.run()).map_err(|e| e.to_string())?;
    c.spawn_fence_timer()?;
    // MR-2a 2: the whole-file pull is MR-1's; a mesh tails the change log (meet_mesh.rs)
    if !c.is_mesh() {
        let p = c.clone();
        std::thread::Builder::new().name("relay-cluster-pull".into()).spawn(move || p.pull_loop()).map_err(|e| e.to_string())?;
    }
    Ok(())
}

// ── `lucid-relay meet cluster ...` ───────────────────────────────────────────────────────────────────────────

const USAGE: &str = "usage: lucid-relay meet cluster status|promote [--force] --yes|demote --yes|handover [--to <node>] --yes|directory --in <wire.json> --config <relay.json>";

/// The words after the command: `--force`, `--yes`, `--to <node>` (handover), `--in <file>` (directory).
#[derive(Debug, Default, PartialEq)]
struct CliArgs {
    force: bool,
    yes: bool,
    to: Option<String>,
    input: Option<String>,
}

fn cli_args(cmd: &str, words: &[String]) -> Option<CliArgs> {
    let mut a = CliArgs::default();
    let mut it = words.iter();
    while let Some(w) = it.next() {
        match w.as_str() {
            "--force" if cmd == "promote" => a.force = true,
            "--yes" if cmd != "directory" => a.yes = true,
            "--to" if cmd == "handover" && a.to.is_none() => a.to = Some(it.next().filter(|n| word_ok(n))?.clone()),
            "--in" if cmd == "directory" && a.input.is_none() => a.input = Some(it.next()?.clone()),
            _ => return None,
        }
    }
    (["status", "promote", "demote", "handover", "directory"].contains(&cmd) && (cmd == "directory") == a.input.is_some()).then_some(a)
}

pub fn cli(argv: &[String]) -> ! {
    fn fail(code: i32, words: &str) -> ! {
        eprintln!("{words}");
        std::process::exit(code)
    }
    let (config, rest) = crate::meet::split_config(argv);
    let Some(config) = config else { fail(2, USAGE) };
    let cmd = rest.first().cloned().unwrap_or_default();
    let Some(args) = cli_args(&cmd, rest.get(1..).unwrap_or_default()) else { fail(2, USAGE) };
    let s = Settings::load(&config).unwrap_or_else(|e| fail(1, &e));
    let Some(cfg) = s.cluster.clone() else { fail(1, "relay settings: this relay has no cluster") };
    let dir = Path::new(&s.state_dir);
    let code = match args.input.as_deref() {
        Some(input) => cli_directory(&s, &cfg, dir, Path::new(input), &mut std::io::stdout()),
        None => run_cli_to(&s, &cfg, dir, &cmd, &args, &mut std::io::stdout()),
    };
    std::process::exit(code)
}

/// MR-2a 2 `cluster directory --in <wire.json>`: a v2 relay directory verified against `client_ca` (this cluster, this
/// node listed, newer than the one held) and stored as `relays-v2.json`; how a new replica gets its first one.
fn cli_directory(s: &Settings, cfg: &ClusterSettings, dir: &Path, input: &Path, out: &mut dyn Write) -> i32 {
    let answer = (|| -> Result<Value, String> {
        if !cfg.is_mesh() {
            return Err("This relay is not in mesh mode (cluster.mode); a v2 relay directory is for a mesh.".into());
        }
        let data = std::fs::read(input).map_err(|e| format!("cannot read {}: {e}", input.display()))?;
        let wire: Value = serde_json::from_slice(&data).map_err(|_| format!("{} is not JSON", input.display()))?;
        if wire.get("directory").and_then(|d| d.get("v")).and_then(Value::as_u64) != Some(2) {
            return Err(format!("{} is not a v2 relay directory", input.display()));
        }
        let mut why = "the relay directory is not signed by this relay's organization root (client_ca)".to_string();
        for root in org_roots(&s.client_ca) {
            match crate::meet_relays::post(dir, &root, Some(&cfg.node), &wire, pj::now() as i64) {
                Ok(v) => return Ok(v),
                Err((_, "sig", _)) => continue,
                Err((_, code, words)) => {
                    why = format!("{words} ({code})");
                    break;
                }
            }
        }
        Err(why)
    })();
    let v = answer.unwrap_or_else(|e| json!({"ok": false, "error": e}));
    let _ = writeln!(out, "{}", pj::dumps_indent(&v, 2));
    if v.get("ok") == Some(&Value::Bool(true)) {
        0
    } else {
        1
    }
}

/// The status of a stopped relay, from its files.
fn offline_status(cfg: &ClusterSettings, dir: &Path) -> Value {
    let st = read_state(dir).ok().flatten();
    let pulled = read_pulled(dir);
    let mut v = json!({
        "ok": true, "cluster": cfg.id, "node": cfg.node, "mode": cfg.mode_word(), "role": st.map_or(cfg.role, |s| s.role).word(), "epoch": st.map_or(1, |s| s.epoch),
        "generation": pulled.map(|p| p.generation), "lagS": Value::Null, "peer": cfg.peer_node(), "witness": !cfg.witness_file.is_empty(),
        "autoPromote": cfg.auto_promote, "directoryVersion": crate::meet_relays::version(dir), "directoryExpires": crate::meet_relays::expires(dir),
    });
    if cfg.is_mesh() {
        // a stopped mesh node knows no coordinator and pulls nothing whole-file
        let o = v.as_object_mut().expect("an object");
        o.remove("peer");
        o.insert("generation".into(), Value::Null);
        o.insert("coordinator".into(), Value::Null);
    }
    v
}

#[cfg(test)]
fn run_cli(s: &Settings, cfg: &ClusterSettings, dir: &Path, cmd: &str, force: bool, yes: bool, out: &mut dyn Write) -> i32 {
    run_cli_to(s, cfg, dir, cmd, &CliArgs { force, yes, ..CliArgs::default() }, out)
}

fn run_cli_to(s: &Settings, cfg: &ClusterSettings, dir: &Path, cmd: &str, args: &CliArgs, out: &mut dyn Write) -> i32 {
    let (force, yes) = (args.force, args.yes);
    let lock = crate::server::file_lock(&dir.join(LOCK_FILE));
    let running = lock.is_err();
    let print = |out: &mut dyn Write, v: &Value| {
        let _ = writeln!(out, "{}", pj::dumps_indent(v, 2));
    };
    if cmd == "status" {
        let live = running
            .then(|| std::fs::read(dir.join(STATUS_FILE)).ok().and_then(|d| serde_json::from_slice::<Value>(&d).ok()))
            .flatten()
            .filter(|v| v.get("at").and_then(Value::as_i64).is_some_and(|at| pj::now() as i64 - at <= STATUS_FRESH));
        let mut v = live.unwrap_or_else(|| offline_status(cfg, dir));
        v["running"] = Value::Bool(running);
        print(out, &v);
        return 0;
    }
    if !yes {
        eprintln!("This changes the relay's role: add --yes to {cmd} it.");
        return 2;
    }
    let answer = if running {
        // the running relay takes the command from its state folder and answers beside it
        let id = pj::token_hex(8);
        let _ = std::fs::remove_file(dir.join(RESULT_FILE));
        let mut command = json!({"id": id, "cmd": cmd, "force": force});
        if let Some(to) = &args.to {
            command["to"] = Value::from(to.clone());
        }
        if let Err(e) = write_synced(&dir.join(COMMAND_FILE), pj::dumps(&command).as_bytes()) {
            eprintln!("cannot write {COMMAND_FILE}: {e}");
            return 1;
        }
        let deadline = Instant::now() + HANDOVER_WAIT + Duration::from_secs(30);
        loop {
            let got = std::fs::read(dir.join(RESULT_FILE)).ok().and_then(|d| serde_json::from_slice::<Value>(&d).ok()).filter(|v| v.get("id").and_then(Value::as_str) == Some(id.as_str()));
            if let Some(v) = got {
                break v;
            }
            if Instant::now() >= deadline {
                let _ = std::fs::remove_file(dir.join(COMMAND_FILE));
                eprintln!("The running relay did not answer the {cmd} command.");
                return 1;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    } else {
        let r = (|| -> Result<Obj, String> {
            if cmd == "handover" {
                return Err("A handover needs the relay running: start it, then hand over again.".into());
            }
            let c = Cluster::new(cfg.clone(), dir, None)?;
            c.set_client_ca(&s.client_ca);
            if !cfg.is_mesh() {
                c.set_peer(Arc::new(HttpsPeer::new(s, cfg)));
            }
            if !cfg.witness_file.is_empty() {
                c.set_witness(crate::meet_witness::open(Path::new(&cfg.witness_file), cfg.lease_s)?);
            }
            c.command_to(cmd, force, args.to.as_deref())
        })();
        drop(lock);
        match r {
            Ok(mut o) => {
                o.remove("restart");
                Value::Object(o)
            }
            Err(e) => json!({"ok": false, "error": e}),
        }
    };
    print(out, &answer);
    if answer.get("ok") == Some(&Value::Bool(true)) {
        0
    } else {
        1
    }
}

/// The fakes the cluster, mesh and drill tests share: the witness blob on a fake clock and a scripted `MeshView`.
#[cfg(test)]
pub(crate) mod testkit {
    use super::*;
    use crate::meet_witness::BlobView;

    /// The blob: one lease (holder, expiry on the fake clock), the epoch and holder metadata. Each call may take time
    /// (`delay`, added to the clock) or fail (`set_epoch_fails`).
    pub(crate) struct Blob {
        pub clock: Mutex<f64>,
        pub lease: Mutex<Option<(String, f64)>>,
        pub epoch: Mutex<u64>,
        pub holder: Mutex<Option<String>>,
        pub delay: Mutex<f64>,
        pub set_epoch_fails: AtomicBool,
        /// The lease an acquire or renewal grants, as the real witness asks for it.
        pub lease_len: f64,
        /// Every call hangs (in real time) while set: a witness stuck past its tick.
        pub stall: AtomicBool,
    }

    impl Blob {
        /// A free blob at clock 1000 granting leases of `lease_len` seconds.
        pub fn new(lease_len: f64) -> Arc<Blob> {
            Arc::new(Blob {
                clock: Mutex::new(1000.0),
                lease: Mutex::new(None),
                epoch: Mutex::new(0),
                holder: Mutex::new(None),
                delay: Mutex::new(0.0),
                set_epoch_fails: AtomicBool::new(false),
                lease_len,
                stall: AtomicBool::new(false),
            })
        }

        pub fn at(&self, t: f64) {
            *self.clock.lock() = t;
        }
    }

    /// One node's way to the blob; `down` cuts it off.
    pub(crate) struct FakeWitness {
        pub blob: Arc<Blob>,
        pub down: AtomicBool,
    }

    impl FakeWitness {
        pub fn new(blob: Arc<Blob>) -> Arc<FakeWitness> {
            Arc::new(FakeWitness { blob, down: AtomicBool::new(false) })
        }

        fn reach(&self) -> Result<f64, String> {
            while self.blob.stall.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(20));
            }
            let mut c = self.blob.clock.lock();
            *c += *self.blob.delay.lock();
            if self.down.load(Ordering::SeqCst) {
                return Err("unreachable".into());
            }
            Ok(*c)
        }
    }

    impl Witness for FakeWitness {
        fn acquire(&self, id: &str) -> Result<bool, String> {
            let now = self.reach()?;
            let mut l = self.blob.lease.lock();
            if l.as_ref().is_some_and(|(h, exp)| *exp > now && h != id) {
                return Ok(false);
            }
            *l = Some((id.to_string(), now + self.blob.lease_len));
            Ok(true)
        }
        fn renew(&self, id: &str) -> Result<bool, String> {
            let now = self.reach()?;
            let mut l = self.blob.lease.lock();
            match l.as_mut() {
                Some((h, exp)) if h == id && *exp > now => {
                    *exp = now + self.blob.lease_len;
                    Ok(true)
                }
                _ => Ok(false),
            }
        }
        fn release(&self, id: &str) -> Result<(), String> {
            self.reach()?;
            let mut l = self.blob.lease.lock();
            if l.as_ref().is_some_and(|(h, _)| h == id) {
                *l = None;
            }
            Ok(())
        }
        fn read(&self) -> Result<BlobView, String> {
            let now = self.reach()?;
            Ok(BlobView { epoch: *self.blob.epoch.lock(), leased: self.blob.lease.lock().as_ref().is_some_and(|(_, exp)| *exp > now), holder: self.blob.holder.lock().clone() })
        }
        fn set_term(&self, id: &str, epoch: u64, holder: &str) -> Result<(), String> {
            let now = self.reach()?;
            if self.blob.set_epoch_fails.load(Ordering::SeqCst) || !self.blob.lease.lock().as_ref().is_some_and(|(h, exp)| h == id && *exp > now) {
                return Err("412".into());
            }
            *self.blob.epoch.lock() = epoch;
            *self.blob.holder.lock() = Some(holder.to_string());
            Ok(())
        }
    }

    /// A scripted mesh: what the lease logic asks of it is set by the test, and the calls are counted.
    pub(crate) struct FakeMesh {
        pub coordinator: Mutex<Option<String>>,
        pub heard: Mutex<Option<f64>>,
        pub eligible: AtomicBool,
        /// (responders, directory size, candidates, someone heard the coordinator)
        pub probe: Mutex<(usize, usize, Vec<Candidate>, bool)>,
        pub unacked: Mutex<Option<f64>>,
        pub catch_up_fails: AtomicBool,
        pub catch_ups: Mutex<Vec<Duration>>,
        pub keeps_state: AtomicBool,
        pub acked: AtomicBool,
        pub status: Mutex<Obj>,
    }

    impl FakeMesh {
        pub fn new() -> Arc<FakeMesh> {
            Arc::new(FakeMesh {
                coordinator: Mutex::new(None),
                heard: Mutex::new(None),
                eligible: AtomicBool::new(true),
                probe: Mutex::new((1, 1, Vec::new(), false)),
                unacked: Mutex::new(None),
                catch_up_fails: AtomicBool::new(false),
                catch_ups: Mutex::new(Vec::new()),
                keeps_state: AtomicBool::new(false),
                acked: AtomicBool::new(true),
                status: Mutex::new(Obj::new()),
            })
        }
    }

    impl MeshView for FakeMesh {
        fn route(&self, _method: &str, _path: &str, _query: &[(String, String)], _der: Option<&[u8]>) -> Option<Answer> {
            None
        }
        fn coordinator(&self) -> Option<String> {
            self.coordinator.lock().clone()
        }
        fn coordinator_heard(&self) -> Option<f64> {
            *self.heard.lock()
        }
        fn eligible(&self) -> bool {
            self.eligible.load(Ordering::SeqCst)
        }
        fn probe(&self) -> (usize, usize, Vec<Candidate>, bool) {
            self.probe.lock().clone()
        }
        fn unacked_age(&self) -> Option<f64> {
            *self.unacked.lock()
        }
        fn catch_up(&self, budget: Duration) -> Result<BTreeMap<String, u64>, String> {
            self.catch_ups.lock().push(budget);
            if self.catch_up_fails.load(Ordering::SeqCst) {
                return Err("no node to catch up from".into());
            }
            Ok(BTreeMap::new())
        }
        fn rejoin_keeps_state(&self, _epoch: u64) -> bool {
            self.keeps_state.load(Ordering::SeqCst)
        }
        fn handover_acked(&self, _to: &str) -> bool {
            self.acked.load(Ordering::SeqCst)
        }
        fn status(&self) -> Obj {
            self.status.lock().clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testkit::{Blob, FakeMesh, FakeWitness};
    use super::*;
    use crate::meet_tls::testpki::{dir, Ca, Key};
    use std::sync::atomic::AtomicU64;

    const ID: &str = "emertins-meet";

    fn pin(der: &[u8]) -> String {
        crate::codec::b64u(&crate::codec::sha256(&crate::meet_x509::Cert::from_der(der).unwrap().spki))
    }

    fn settings(node: &str, peer: &str, role: Role, peer_pin: &str) -> ClusterSettings {
        ClusterSettings {
            id: ID.into(),
            node: node.into(),
            role,
            topology: Topology::Pair(PeerSettings { node: peer.into(), url: format!("https://{peer}.example.org"), host: format!("{peer}.example.org"), port: 443, address: String::new(), spki_sha256: peer_pin.into() }),
            client_cert: "/c.crt".into(),
            client_key: "/c.key".into(),
            witness_file: String::new(),
            lease_s: 30,
            promote_after_s: 90,
            auto_promote: true,
        }
    }

    /// Two nodes: `lab` active and `azure` standby, each pinning the other's relay-client certificate.
    struct Pair {
        lab: Arc<Cluster>,
        azure: Arc<Cluster>,
        azure_der: Vec<u8>,
        other_der: Vec<u8>,
    }

    fn pair() -> Pair {
        pair_timed(30, 90)
    }

    fn pair_timed(lease_s: u64, promote_after_s: u64) -> Pair {
        let timed = |c: ClusterSettings| ClusterSettings { lease_s, promote_after_s, ..c };
        let ca = Ca::new("Lucid Meet CA");
        let lab_der = ca.leaf(&[0x51], "Lucid Meet Relay", None, &[crate::meet::RELAY_URI], &Key::new(), true);
        let azure_der = ca.leaf(&[0x52], "Lucid Meet Relay", None, &[crate::meet::RELAY_URI], &Key::new(), true);
        let other_der = ca.leaf(&[0x53], "Ann", Some("ann@x.org"), &["urn:lucid-meet:device:0123456789abcdef"], &Key::new(), true);
        let lab = Cluster::open(&timed(settings("lab", "azure", Role::Active, &pin(&azure_der))), &dir("cluster-lab")).unwrap();
        let azure = Cluster::open(&timed(settings("azure", "lab", Role::Standby, &pin(&lab_der))), &dir("cluster-azure")).unwrap();
        Pair { lab, azure, azure_der, other_der }
    }

    /// The active, reached in process with the standby's certificate.
    struct Local {
        active: Arc<Cluster>,
        der: Vec<u8>,
    }

    fn q(pairs: &[(&str, String)]) -> Vec<(String, String)> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()
    }

    impl Peer for Local {
        fn copied(&self, challenge: &str) -> Result<(), String> {
            match self.active.route("GET", "/v1/cluster/replica", &q(&[("copied", challenge.into())]), Some(&self.der)) {
                Some(Answer::Json(200, _)) => Ok(()),
                other => Err(format!("{other:?}")),
            }
        }

        fn replica(&self, have: u64, wait: u64) -> Result<Value, String> {
            match self.active.route("GET", "/v1/cluster/replica", &q(&[("have", have.to_string()), ("wait", wait.to_string())]), Some(&self.der)) {
                Some(Answer::Json(200, o)) => Ok(Value::Object(o)),
                other => Err(format!("{other:?}")),
            }
        }
        fn file(&self, path: &str, sha256: &str, _size: u64, out: &mut dyn Write) -> Result<bool, String> {
            match self.active.route("GET", "/v1/cluster/file", &q(&[("path", path.into()), ("sha256", sha256.into())]), Some(&self.der)) {
                Some(Answer::File(mut f, n)) => {
                    assert_eq!(std::io::copy(&mut f, out).map_err(|e| e.to_string())?, n);
                    Ok(true)
                }
                Some(Answer::Json(409, _)) => Ok(false),
                other => Err(format!("{other:?}")),
            }
        }
        fn health(&self) -> Result<Value, String> {
            Ok(Value::Object(self.active.health()))
        }
    }

    fn local(p: &Pair) -> Local {
        Local { active: p.lab.clone(), der: p.azure_der.clone() }
    }

    fn put(d: &Path, path: &str, data: &str) {
        let p = d.join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, data).unwrap();
    }

    fn read(d: &Path, path: &str) -> Option<String> {
        std::fs::read_to_string(d.join(path)).ok()
    }

    #[test]
    fn settings_are_strict() {
        let pin = crate::codec::b64u(&[7u8; 32]);
        let good = json!({"id": ID, "node": "lab", "role": "active", "peer": {"node": "azure", "url": "https://meet-azure.emertins.com:443", "address": "", "spki_sha256": pin},
            "client_cert": "/etc/lucid-meet/relay-client.crt", "client_key": "/etc/lucid-meet/relay-client.key", "witness_file": "/etc/lucid-meet/cluster-witness.url", "lease_s": 30, "promote_after_s": 90, "auto_promote": true});
        let c = parse(&good).unwrap();
        let peer = c.peer().unwrap();
        assert_eq!((peer.host.as_str(), peer.port, c.role, c.auto_promote), ("meet-azure.emertins.com", 443, Role::Active, true));
        let mut minimal = good.clone();
        for k in ["witness_file", "lease_s", "promote_after_s", "auto_promote"] {
            minimal.as_object_mut().unwrap().remove(k);
        }
        let m = parse(&minimal).unwrap();
        assert_eq!((m.witness_file.as_str(), m.lease_s, m.promote_after_s, m.auto_promote), ("", 10, 20, false));
        let refused = |f: &dyn Fn(&mut Value)| {
            let mut v = good.clone();
            f(&mut v);
            parse(&v).unwrap_err()
        };
        assert_eq!(refused(&|v| v["extra"] = json!(1)), "unknown relay settings: cluster.extra");
        assert_eq!(refused(&|v| v["peer"]["cert"] = json!("x")), "unknown relay settings: cluster.peer.cert");
        assert!(refused(&|v| v["id"] = json!("Emertins")).contains("cluster.id"));
        assert!(refused(&|v| v["role"] = json!("fenced")).contains("cluster.role"));
        assert!(refused(&|v| v["peer"]["node"] = json!("lab")).contains("cluster.peer.node"));
        for url in ["http://meet-azure.emertins.com", "https://10.0.0.1", "https://meet-azure.emertins.com/x", "https://Meet.example.org"] {
            assert!(refused(&|v| v["peer"]["url"] = json!(url)).contains("cluster.peer.url"), "{url}");
        }
        assert!(refused(&|v| v["peer"]["spki_sha256"] = json!("abc")).contains("spki_sha256"));
        assert!(refused(&|v| v["client_key"] = json!("")).contains("client_key"));
        assert!(refused(&|v| v["lease_s"] = json!(60)).contains("lease_s"));
        assert!(refused(&|v| v["lease_s"] = json!(51)).contains("lease_s"));
        assert!(refused(&|v| v["lease_s"] = json!(9)).contains("lease_s"));
        assert!(refused(&|v| v["promote_after_s"] = json!(14)).contains("promote_after_s"));
        assert!(refused(&|v| v["promote_after_s"] = json!(3601)).contains("promote_after_s"));
        for (lease_s, promote_after_s) in [(10, 15), (50, 3600)] {
            let mut v = good.clone();
            v["lease_s"] = json!(lease_s);
            v["promote_after_s"] = json!(promote_after_s);
            let c = parse(&v).unwrap();
            assert_eq!((c.lease_s, c.promote_after_s), (lease_s, promote_after_s));
        }
        assert!(refused(&|v| v["promote_after_s"] = json!(1.5)).contains("promote_after_s"));
        assert!(refused(&|v| v["auto_promote"] = json!("yes")).contains("auto_promote"));
        assert_eq!(parse(&json!([])).unwrap_err(), "relay settings: cluster must be an object");
        // a padded pin reads as the same pin
        let mut padded = good.clone();
        padded["peer"]["spki_sha256"] = json!(format!("{pin}="));
        assert_eq!(parse(&padded).unwrap().peer().unwrap().spki_sha256, pin);
        // MR-2a 2: `mode` pair (the default) needs the peer; mesh refuses it
        let mut pair_mode = good.clone();
        pair_mode["mode"] = json!("pair");
        assert_eq!(parse(&pair_mode).unwrap(), c);
        assert!(!c.is_mesh() && c.mode_word() == "pair");
        let mut no_peer = good.clone();
        no_peer.as_object_mut().unwrap().remove("peer");
        assert!(parse(&no_peer).unwrap_err().contains("cluster.peer"));
        let mut mesh = no_peer.clone();
        mesh["mode"] = json!("mesh");
        let m = parse(&mesh).unwrap();
        assert_eq!((m.topology.clone(), m.peer(), m.peer_node(), m.mode_word(), m.lease_s), (Topology::Mesh, None, "", "mesh", 30));
        assert!(refused(&|v| v["mode"] = json!("mesh")).contains("not used in mesh mode"));
        for bad in [json!("ring"), json!(1), json!(null)] {
            assert!(refused(&|v| v["mode"] = bad.clone()).contains("cluster.mode"), "{bad}");
        }
        // the other keys stay as strict in mesh mode
        let mut extra = mesh.clone();
        extra["extra"] = json!(1);
        assert_eq!(parse(&extra).unwrap_err(), "unknown relay settings: cluster.extra");
        let mut keyless = mesh.clone();
        keyless["client_key"] = json!("");
        assert!(parse(&keyless).unwrap_err().contains("client_key"));
    }

    #[test]
    fn the_first_start_takes_the_role_from_relay_json_then_the_file_wins() {
        let d = dir("cluster-state");
        let cfg = settings("lab", "azure", Role::Standby, &crate::codec::b64u(&[1u8; 32]));
        assert_eq!(open_state(&d, &cfg).unwrap().role, Role::Standby);
        write_state(&d, &NodeState { role: Role::Active, epoch: 4, since: 1 }).unwrap();
        let st = open_state(&d, &cfg).unwrap();
        assert_eq!((st.role, st.epoch), (Role::Active, 4));
        std::fs::write(d.join(STATE_FILE), r#"{"role": "boss", "epoch": 1}"#).unwrap();
        assert!(open_state(&d, &cfg).is_err());
        // one process per state folder
        let d2 = dir("cluster-lock");
        let _held = Cluster::open(&cfg, &d2).unwrap();
        assert!(Cluster::open(&cfg, &d2).is_err());
    }

    #[test]
    fn bound_delivery_requires_a_fresh_pinned_copy_after_durable_apply() {
        let p = pair();
        let peer = local(&p);
        put(&p.lab.dir, "state.json", r#"{"decision":"signing"}"#);
        assert!(p.lab.confirm_delivery(1, Duration::ZERO).is_err());
        let first = p.lab.replica(0, Duration::ZERO);
        let tag = first["checkpoint"].as_str().unwrap();
        let other = Local { active: p.lab.clone(), der: p.other_der.clone() };
        assert!(other.copied(tag).is_err());
        peer.copied("wrong").unwrap();
        assert!(p.lab.confirm_delivery(1, Duration::ZERO).is_err());
        p.azure.pull_once(&peer, 0).unwrap();
        p.lab.confirm_delivery(1, Duration::ZERO).unwrap();
        assert_eq!(read(&p.azure.dir, "state.json").unwrap(), r#"{"decision":"signing"}"#);
        put(&p.lab.dir, "state.json", r#"{"decision":"signed"}"#);
        assert!(p.lab.confirm_delivery(2, Duration::ZERO).is_err());
        peer.copied(tag).unwrap();
        assert!(p.lab.confirm_delivery(2, Duration::ZERO).is_err());
        p.azure.pull_once(&peer, 0).unwrap();
        p.lab.confirm_delivery(2, Duration::ZERO).unwrap();
        assert_eq!(read(&p.azure.dir, "state.json").unwrap(), r#"{"decision":"signed"}"#);
    }

    #[test]
    fn bound_delivery_admin_decision_waits_for_the_other_disk() {
        let p = pair();
        let peer = local(&p);
        let seed = json!({"enrollments":{"abcd":{"ts":pj::now(),"state":"waiting","delivery_hash":"digest",
            "principal":"eve@example.org","device":"aaaaaaaaaaaaaaaa","csr_pem":"csr"}}});
        put(&p.lab.dir, "state.json", &seed.to_string());
        let hub = crate::meet_hub::Hub::new(Some(p.lab.dir.clone()), &["admin@example.org".into()],
            168.0, 30.0, 365.0, None, Arc::new(crate::meet_console::LinkStats::new()));
        hub.set_cluster(p.lab.clone());
        let admin = crate::meet::Identity::console_admin("admin@example.org");
        let answer = std::thread::spawn(move || hub.admin_enrolled("", &admin, "abcd", None, None, Some(&json!("declined"))));
        {
            let deadline = Instant::now() + Duration::from_secs(3);
            let mut r = p.lab.repl.lock();
            while r.checkpoint.is_none() {
                assert!(!p.lab.changed.wait_until(&mut r, deadline).timed_out());
            }
        }
        assert!(!answer.is_finished());
        p.azure.pull_once(&peer, 0).unwrap();
        assert_eq!(answer.join().unwrap().unwrap()["ok"], true);
        let replicated: Value = serde_json::from_str(&read(&p.azure.dir, "state.json").unwrap()).unwrap();
        assert_eq!(replicated["enrollments"]["abcd"]["state"], "refused");
    }

    #[test]
    fn the_replica_routes_answer_only_the_pinned_peer() {
        let p = pair();
        let get = |path: &str, query: &[(&str, String)], der: Option<&[u8]>| p.lab.route("GET", path, &q(query), der);
        let wait0 = [("wait", "0".to_string())];
        assert!(matches!(get("/v1/cluster/replica", &wait0, Some(&p.azure_der)), Some(Answer::Json(200, _))));
        for der in [Some(p.other_der.as_slice()), None] {
            assert!(matches!(get("/v1/cluster/replica", &wait0, der), Some(Answer::Json(404, ref o)) if o["error"] == "unknown path"));
            assert!(matches!(get("/v1/cluster/file", &[("path", "state.json".into())], der), Some(Answer::Json(404, _))));
            // /healthz goes on to the main dispatch for anyone else
            assert!(get("/healthz", &[], der).is_none());
        }
        assert!(matches!(p.lab.route("POST", "/v1/cluster/replica", &[], Some(&p.azure_der)), Some(Answer::Json(404, _))));
        assert!(matches!(get("/v1/cluster/other", &[], Some(&p.azure_der)), Some(Answer::Json(404, _))));
        assert!(get("/v1/whoami", &[], Some(&p.azure_der)).is_none());
        match get("/healthz", &[], Some(&p.azure_der)) {
            Some(Answer::Json(200, o)) => assert_eq!(Value::Object(o), json!({"ok": true, "role": "active", "epoch": 1, "node": "lab"})),
            other => panic!("{other:?}"),
        }
        for bad in ["../relay.json", "license.lic", "files/../state.json", "files/.hidden", "files/a.part", "fleet.json", "/state.json"] {
            assert!(matches!(get("/v1/cluster/file", &[("path", bad.into()), ("sha256", "0".repeat(64))], Some(&p.azure_der)), Some(Answer::Json(404, _))), "{bad}");
        }
    }

    #[test]
    fn generation_and_file_sync_with_deletes() {
        let p = pair();
        let (a, b) = (&p.lab.dir, &p.azure.dir);
        put(a, "state.json", "{\"v\": 2}");
        put(a, "push.secret", "secret");
        put(a, "files/0123456789abcdef0123456789abcdef", "file one");
        put(a, "files/fedcba9876543210fedcba9876543210", "file two");
        put(a, "files/fedcba9876543210fedcba9876543211.part", "uploading");
        put(a, "emoji/abc", "emoji");
        let photo = format!("photos/{}.jpg", "ab".repeat(32));
        put(a, &photo, "a profile photo");
        put(a, "releases.json", "{\"version\": \"0.99.0\"}");
        put(a, "release-history.json", "[]");
        put(a, "license.lic", "lab license");
        put(b, "meet-time.json", "azure time");
        put(b, "relays.json", "azure directory");
        put(b, "emoji/old", "gone on the active");
        put(b, "photos/old.jpg", "a removed photo");
        let g0 = p.lab.scan();
        assert!(g0 > 1_700_000_000_000, "generations start at the clock");
        assert_eq!(p.lab.scan(), g0, "nothing changed");
        let peer = local(&p);
        let out = p.azure.pull_once(&peer, 0).unwrap();
        assert_eq!(out, PullOutcome::Applied { generation: g0, fetched: 8, deleted: 2 });
        assert_eq!(read(b, "photos/old.jpg"), None);
        for f in ["state.json", "push.secret", "files/0123456789abcdef0123456789abcdef", "files/fedcba9876543210fedcba9876543210", "emoji/abc", photo.as_str(), "releases.json", "release-history.json"] {
            assert_eq!(read(b, f), read(a, f), "{f}");
        }
        // per node: never copied, never deleted; no temporary file stays
        assert_eq!(read(b, "license.lic"), None);
        assert_eq!(read(b, "files/fedcba9876543210fedcba9876543211.part"), None);
        assert_eq!(read(b, "meet-time.json").as_deref(), Some("azure time"));
        assert_eq!(read(b, "relays.json").as_deref(), Some("azure directory"));
        assert_eq!(read(b, "emoji/old"), None);
        assert!(std::fs::read_dir(b.join("files")).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().starts_with('.')));
        let mark: Value = serde_json::from_str(&read(b, REPLICA_FILE).unwrap()).unwrap();
        assert_eq!((mark["epoch"].as_u64(), mark["generation"].as_u64()), (Some(1), Some(g0)));
        // the same generation again: nothing to copy (and the long-poll answers when the wait ends)
        assert_eq!(p.azure.pull_once(&peer, 0).unwrap(), PullOutcome::Applied { generation: g0, fetched: 0, deleted: 0 });
        // a change and a delete: one generation more
        put(a, "state.json", "{\"v\": 2, \"x\": 1}");
        std::fs::remove_file(a.join("files/0123456789abcdef0123456789abcdef")).unwrap();
        p.lab.note_saved();
        let out = p.azure.pull_once(&peer, 0).unwrap();
        assert_eq!(out, PullOutcome::Applied { generation: g0 + 1, fetched: 1, deleted: 1 });
        assert_eq!(read(b, "state.json"), read(a, "state.json"));
        assert_eq!(read(b, "files/0123456789abcdef0123456789abcdef"), None);
        // a file that changed since it was listed is 409
        let sha = crate::codec::sha256_hex(b"old bytes");
        assert!(matches!(p.lab.route("GET", "/v1/cluster/file", &q(&[("path", "state.json".into()), ("sha256", sha)]), Some(&p.azure_der)), Some(Answer::Json(409, _))));
        // the long-poll wakes at the next save
        let lab = p.lab.clone();
        let waiter = std::thread::spawn(move || lab.replica(g0 + 1, Duration::from_secs(20))["generation"].as_u64());
        std::thread::sleep(Duration::from_millis(200));
        put(a, "meet-seats.json", "{}");
        p.lab.note_saved();
        assert_eq!(waiter.join().unwrap(), Some(g0 + 2));
        // The heartbeat and the status read can straddle a whole-second boundary.
        let (heard, have) = p.lab.repl.lock().heard.expect("standby heartbeat");
        assert_eq!(have, g0 + 1);
        let before = pj::now() as i64;
        let s = p.lab.status();
        let after = pj::now() as i64;
        assert_eq!((s["role"].as_str(), s["generation"].as_u64(), s["peer"].as_str()), (Some("active"), Some(g0 + 2), Some("azure")));
        let lag = s["lagS"].as_i64().expect("heartbeat age in seconds");
        assert!(((before - heard).max(0)..=(after - heard).max(0)).contains(&lag));
        let s = p.azure.status();
        assert_eq!((s["role"].as_str(), s["generation"].as_u64(), s["witness"].as_bool()), (Some("standby"), Some(g0 + 1), Some(false)));
    }

    /// TH-1 3: the brand and its logo reach the standby, and a reset (or a removed logo) on the active removes them
    /// there too, while other top-level files the active lacks stay; an oversized brand file is refused.
    #[test]
    fn the_brand_replicates_and_its_reset_reaches_the_standby() {
        let p = pair();
        let (a, b) = (&p.lab.dir, &p.azure.dir);
        put(a, "brand.json", "{\"v\": 1}");
        put(a, "brand-logo", "logo bytes");
        put(b, "relays.json", "azure directory");
        p.lab.scan();
        let peer = local(&p);
        assert!(matches!(p.azure.pull_once(&peer, 0).unwrap(), PullOutcome::Applied { fetched: 2, deleted: 0, .. }));
        assert_eq!(read(b, "brand.json"), read(a, "brand.json"));
        assert_eq!(read(b, "brand-logo").as_deref(), Some("logo bytes"));
        std::fs::remove_file(a.join("brand-logo")).unwrap();
        p.lab.note_saved();
        assert!(matches!(p.azure.pull_once(&peer, 0).unwrap(), PullOutcome::Applied { fetched: 0, deleted: 1, .. }));
        assert_eq!(read(b, "brand-logo"), None);
        std::fs::remove_file(a.join("brand.json")).unwrap();
        p.lab.note_saved();
        assert!(matches!(p.azure.pull_once(&peer, 0).unwrap(), PullOutcome::Applied { fetched: 0, deleted: 1, .. }));
        assert_eq!(read(b, "brand.json"), None);
        assert_eq!(read(b, "relays.json").as_deref(), Some("azure directory"), "only the brand files are mirrored away");
        put(a, "brand-logo", &"x".repeat(crate::meet_brand::LOGO_MAX + 1));
        p.lab.note_saved();
        assert!(p.azure.pull_once(&peer, 0).unwrap_err().contains("brand-logo larger"));
    }

    /// MR-1 1.4 on the standby: the active's `relays.json` replaces this node's only when it verifies here.
    #[test]
    fn a_relay_directory_that_does_not_verify_here_is_not_taken() {
        let p = pair();
        put(&p.lab.dir, "relays.json", r#"{"directory": {"issued": "2026-11-26T04:00:00Z", "version": 9}, "sig": "AA=="}"#);
        put(&p.azure.dir, "relays.json", "azure directory");
        let out = p.azure.pull_once(&local(&p), 0).unwrap();
        assert!(matches!(out, PullOutcome::Applied { fetched: 0, .. }));
        assert_eq!(read(&p.azure.dir, "relays.json").as_deref(), Some("azure directory"));
        assert!(p.azure.status()["relaysError"].as_str().is_some_and(|e| e.contains("relay directory")));
        assert!(!p.azure.dir.join(".relays.json.pull").exists());
    }

    #[test]
    fn a_standby_refuses_every_client_route_but_three() {
        let p = pair();
        let want = json!({"ok": false, "code": "standby", "error": STANDBY_WORDS, "active": "lab"});
        for (method, path, _) in crate::meet_license::GATE {
            let exempt = matches!((*method, *path), ("GET", "/healthz") | ("GET", "/v1/relays") | ("GET", "/v1/crl"));
            match p.azure.refusal(method, path) {
                None => assert!(exempt, "{method} {path} was served"),
                Some((status, body)) => {
                    assert!(!exempt, "{method} {path} was refused");
                    // SC-1c 10.2: the call routes also name the call's fallback ("" without a directory)
                    let mut want = want.clone();
                    if matches!(*path, "/v1/join" | "/v1/events" | "/v1/signal" | "/v1/link" | "/v1/stage") {
                        want["fallback"] = json!("");
                    }
                    assert_eq!((status, Value::Object(body)), (503, want), "{method} {path}");
                }
            }
            assert!(p.azure.admit(method, path).is_err() != exempt, "{method} {path}");
            assert!(p.lab.refusal(method, path).is_none(), "the active serves {method} {path}");
            assert!(p.lab.admit(method, path).is_ok());
        }
        for (method, path) in [("GET", "/healthz"), ("GET", "/v1/relays"), ("GET", "/v1/crl")] {
            assert!(p.azure.refusal(method, path).is_none());
        }
        assert_eq!(Value::Object(p.azure.health()), json!({"ok": true, "role": "standby", "epoch": 1, "node": "azure"}));
        // fenced: the same shape, code fenced, no active named until the peer was seen active
        p.lab.persist(Role::Fenced, 1).unwrap();
        p.lab.peer_seen.lock().0 = pj::mono() - 100.0;
        let (status, body) = p.lab.refusal("POST", "/v1/hello").unwrap();
        assert_eq!((status, Value::Object(body)), (503, json!({"ok": false, "code": "fenced", "error": FENCED_WORDS, "active": null})));
        assert!(p.lab.saves_allowed() && !p.azure.saves_allowed());
    }

    /// Both nodes on one fake blob, each reading the blob's clock.
    fn witnessed(p: &Pair) -> (Arc<Blob>, Arc<FakeWitness>, Arc<FakeWitness>) {
        let blob = Blob::new(crate::meet_witness::blob_lease_s(p.lab.cfg.lease_s) as f64);
        let (wl, wa) = (FakeWitness::new(blob.clone()), FakeWitness::new(blob.clone()));
        for (c, w) in [(&p.lab, wl.clone()), (&p.azure, wa.clone())] {
            c.set_witness(w);
            let b = blob.clone();
            c.set_clock(Box::new(move || *b.clock.lock()));
        }
        (blob, wl, wa)
    }

    fn at(blob: &Blob, t: f64) {
        *blob.clock.lock() = t;
    }

    #[test]
    fn fencing_promotion_and_the_old_active_coming_back() {
        let p = pair();
        let (blob, wl, _wa) = witnessed(&p);
        let t0 = 1000.0;
        put(&p.lab.dir, "state.json", "{\"lab\": 1}");
        put(&p.lab.dir, "meet-seats.json", "{\"seats\": 1}");
        put(&p.lab.dir, "files/0123456789abcdef0123456789abcdef", "lab file");
        // the standby holds a complete copy before anything else
        p.azure.pull_once(&local(&p), 0).unwrap();
        put(&p.lab.dir, REPLICA_FILE, "{}");
        // the active takes the lease and writes its epoch
        assert_eq!(p.lab.witness_tick(None), Step::Stay);
        assert_eq!((p.lab.role(), *blob.epoch.lock()), (Role::Active, 1));
        // cut off from the witness: active until lease_s without a renewal, then fenced (and saved as fenced)
        wl.down.store(true, Ordering::SeqCst);
        at(&blob, t0 + 10.0);
        assert_eq!(p.lab.witness_tick(None), Step::Stay);
        at(&blob, t0 + 20.0);
        assert_eq!(p.lab.witness_tick(None), Step::Stay);
        assert_eq!(p.lab.role(), Role::Active);
        at(&blob, t0 + 30.0);
        assert_eq!(p.lab.witness_tick(None), Step::Stay);
        assert_eq!(p.lab.role(), Role::Fenced);
        assert_eq!(read_state(&p.lab.dir).unwrap().unwrap().role, Role::Fenced);
        assert!(!p.lab.serving() && p.lab.refusal("POST", "/v1/chat").is_some());
        // the standby: not before promote_after_s of silence, and the lease only after it expired (t0 + 60)
        p.azure.peer_seen.lock().0 = t0 - 60.0;
        at(&blob, t0 + 20.0);
        assert_eq!(p.azure.witness_tick(None), Step::Stay, "silent for 80 s only");
        at(&blob, t0 + 40.0);
        assert_eq!(p.azure.witness_tick(None), Step::Stay, "the lease is still the active's");
        assert_eq!(p.azure.role(), Role::Standby);
        // the peer answering as active keeps the standby where it is
        let lab_health = Value::Object(obj([("ok", Value::Bool(true)), ("role", Value::from("active")), ("epoch", Value::from(1))]));
        at(&blob, t0 + 61.0);
        assert_eq!(p.azure.witness_tick(Some(&lab_health)), Step::Stay);
        assert_eq!(p.azure.role(), Role::Standby);
        p.azure.peer_seen.lock().0 = t0 - 60.0;
        at(&blob, t0 + 62.0);
        assert_eq!(p.azure.witness_tick(None), Step::Exit);
        // the promotion is on disk; the process serves nothing until it restarts as active
        let st = read_state(&p.azure.dir).unwrap().unwrap();
        assert_eq!((st.role, st.epoch, *blob.epoch.lock()), (Role::Active, 2, 2));
        assert_eq!(p.azure.role(), Role::Standby);
        assert!(!p.azure.serving() && p.azure.admit("POST", "/v1/chat").is_err());
        assert!(p.azure.pull_once(&local(&p), 0).unwrap_err().contains("role change"));
        // the old active comes back: the blob's epoch is higher, so it moves its set aside and becomes standby
        wl.down.store(false, Ordering::SeqCst);
        at(&blob, t0 + 100.0);
        assert_eq!(p.lab.witness_tick(None), Step::Exit);
        let st = read_state(&p.lab.dir).unwrap().unwrap();
        assert_eq!((st.role, st.epoch), (Role::Standby, 2));
        let aside = p.lab.dir.join("state.before-epoch-2");
        assert_eq!(read(&aside, "state.json").as_deref(), Some("{\"lab\": 1}"));
        assert_eq!(read(&aside, "files/0123456789abcdef0123456789abcdef").as_deref(), Some("lab file"));
        assert_eq!(read(&p.lab.dir, "state.json"), None);
        // the seat file stays as a copy, or the relay would refuse to start as standby (live failover 2026-11-26)
        assert_eq!(read(&aside, "meet-seats.json").as_deref(), Some("{\"seats\": 1}"));
        assert_eq!(read(&p.lab.dir, "meet-seats.json").as_deref(), Some("{\"seats\": 1}"));
        assert_eq!(read(&p.lab.dir, REPLICA_FILE), None);
        assert!(!p.lab.serving());
        // without a witness nothing changes by itself
        let q = pair();
        q.azure.peer_seen.lock().0 = -1e9;
        assert_eq!(q.azure.witness_tick(None), Step::Stay);
        assert_eq!(q.lab.witness_tick(None), Step::Stay);
        assert_eq!((q.lab.role(), q.azure.role()), (Role::Active, Role::Standby));
    }

    /// Revision 2 timing: renewals every max(lease_s / 3, 2) s; with lease_s 10 and promote_after_s 20 a dead active
    /// is replaced within max(promote_after_s, 2 x lease_s) plus one tick (other pairs too), never before
    /// promote_after_s.
    #[test]
    fn a_dead_active_is_replaced_within_the_window() {
        for (lease_s, promote_after_s) in [(10u64, 20u64), (10, 15), (30, 15), (50, 60)] {
            let p = pair_timed(lease_s, promote_after_s);
            let tick = (lease_s / 3).max(2) as f64;
            assert_eq!(p.lab.tick_s(), tick);
            let (blob, _, _) = witnessed(&p);
            p.azure.pull_once(&local(&p), 0).unwrap();
            let t0 = 1000.0;
            let died = t0 + 100.0;
            let window = (promote_after_s as f64).max(2.0 * lease_s as f64) + tick;
            let (mut lab_last, mut azure_last) = (f64::MIN, f64::MIN);
            let mut promoted = None;
            // the run loop of each node, one second at a time
            for s in 0..400 {
                let t = t0 + s as f64;
                at(&blob, t);
                if t < died {
                    p.lab.fence_if_lapsed();
                    if t - lab_last >= tick {
                        lab_last = t;
                        assert_eq!(p.lab.witness_tick(None), Step::Stay);
                        assert!(p.lab.serving(), "a renewing active serves");
                    }
                }
                if t - azure_last >= tick {
                    azure_last = t;
                    let health = (t < died).then(|| Value::Object(obj([("ok", Value::Bool(true)), ("role", Value::from("active")), ("epoch", Value::from(p.lab.epoch()))])));
                    if p.azure.witness_tick(health.as_ref()) == Step::Exit {
                        promoted = Some(t);
                        break;
                    }
                }
            }
            let at_s = promoted.expect("the standby took over") - died;
            assert!(at_s >= promote_after_s as f64, "lease_s {lease_s}: not before promote_after_s ({at_s} s)");
            assert!(at_s <= window, "lease_s {lease_s}: replaced {at_s} s after the active died, window {window} s");
            assert_eq!(read_state(&p.azure.dir).unwrap().unwrap().role, Role::Active);
        }
    }

    /// Revision 2 timing: an active cut off from the witness fences itself (between rounds, every second) strictly
    /// before its blob lease can expire, and the standby acquires only after it expired.
    #[test]
    fn a_cut_off_active_fences_before_its_lease_can_pass() {
        for lease_s in [10u64, 20, 30, 45, 50] {
            let p = pair_timed(lease_s, 15);
            let tick = p.lab.tick_s();
            let (blob, wl, _) = witnessed(&p);
            p.azure.pull_once(&local(&p), 0).unwrap();
            let t0 = 1000.0;
            at(&blob, t0);
            assert_eq!(p.lab.witness_tick(None), Step::Stay);
            let expiry = blob.lease.lock().as_ref().unwrap().1;
            assert_eq!(expiry, t0 + crate::meet_witness::blob_lease_s(lease_s) as f64);
            wl.down.store(true, Ordering::SeqCst);
            p.azure.peer_seen.lock().0 = t0;
            let (mut lab_last, mut azure_last) = (t0, f64::MIN);
            let (mut fenced, mut promoted) = (None, None);
            for s in 1..200 {
                let t = t0 + s as f64;
                at(&blob, t);
                p.lab.fence_if_lapsed();
                if t - lab_last >= tick {
                    lab_last = t;
                    p.lab.witness_tick(None);
                }
                if fenced.is_none() && p.lab.role() == Role::Fenced {
                    fenced = Some(t);
                }
                if t - azure_last >= tick {
                    azure_last = t;
                    if p.azure.witness_tick(None) == Step::Exit {
                        promoted = Some(t);
                        break;
                    }
                }
            }
            let (fenced, promoted) = (fenced.unwrap(), promoted.unwrap());
            assert!(fenced < expiry, "lease_s {lease_s}: fenced at {fenced}, lease expires at {expiry}");
            assert_eq!(fenced, t0 + lease_s as f64, "lease_s {lease_s}: fenced as soon as lease_s passed");
            assert!(promoted >= expiry, "lease_s {lease_s}: acquired at {promoted}, before expiry {expiry}");
        }
    }

    /// A witness call stuck far past the tick: the fence timer, on its own thread, still fences at lease_s, before the
    /// blob lease can expire.
    #[test]
    fn a_stuck_witness_call_does_not_delay_the_fence() {
        let p = pair_timed(10, 20);
        let (blob, _, _) = witnessed(&p);
        let t0 = 1000.0;
        assert_eq!(p.lab.witness_tick(None), Step::Stay);
        let expiry = blob.lease.lock().as_ref().unwrap().1;
        p.lab.spawn_fence_timer().unwrap();
        blob.stall.store(true, Ordering::SeqCst);
        let lab = p.lab.clone();
        let stuck = std::thread::spawn(move || lab.witness_tick(None));
        // the round hangs over several ticks (3 s each) of the node's clock; the node serves until lease_s
        at(&blob, t0 + 9.0);
        std::thread::sleep(Duration::from_millis(1500));
        assert_eq!(p.lab.role(), Role::Active);
        at(&blob, t0 + 10.0);
        let waited = Instant::now();
        while p.lab.role() != Role::Fenced && waited.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(p.lab.role(), Role::Fenced, "fenced at lease_s while the witness call is still stuck");
        assert!(t0 + 10.0 < expiry && !p.lab.serving());
        assert!(!stuck.is_finished(), "the witness round was still blocked");
        blob.stall.store(false, Ordering::SeqCst);
        stuck.join().unwrap();
    }

    /// Review 1: a restarting active serves nobody until it renews with its own lease id and the blob holds its epoch.
    #[test]
    fn a_restarting_active_waits_for_the_witness() {
        let p = pair();
        let (blob, wl, _) = witnessed(&p);
        p.lab.hold_until_renewed();
        assert_eq!(p.lab.role(), Role::Fenced);
        assert!(!p.lab.serving());
        assert_eq!(read_state(&p.lab.dir).unwrap().unwrap().role, Role::Active, "only in memory");
        // the witness cannot be reached: still fenced
        wl.down.store(true, Ordering::SeqCst);
        assert_eq!(p.lab.witness_tick(None), Step::Stay);
        assert_eq!(p.lab.role(), Role::Fenced);
        wl.down.store(false, Ordering::SeqCst);
        // another node holds the lease (409): still fenced
        *blob.lease.lock() = Some(("someone-else".into(), 1000.0 + 50.0));
        assert_eq!(p.lab.witness_tick(None), Step::Stay);
        assert_eq!(p.lab.role(), Role::Fenced);
        // the lease is free and the blob epoch becomes its own: active
        *blob.lease.lock() = None;
        assert_eq!(p.lab.witness_tick(None), Step::Stay);
        assert_eq!((p.lab.role(), *blob.epoch.lock()), (Role::Active, 1));
        assert!(p.lab.serving());
        // a node whose epoch the blob passed while it was down steps down without serving
        let q = pair();
        let (blob, _, _) = witnessed(&q);
        *blob.epoch.lock() = 3;
        q.lab.hold_until_renewed();
        assert_eq!(q.lab.witness_tick(None), Step::Exit);
        assert_eq!(read_state(&q.lab.dir).unwrap().unwrap(), NodeState { role: Role::Standby, epoch: 3, since: read_state(&q.lab.dir).unwrap().unwrap().since });
    }

    /// Review 2: a renewal that answers after the deadline fences the node; nothing else is done with it.
    #[test]
    fn a_slow_witness_counts_against_the_deadline() {
        let p = pair();
        let (blob, _, _) = witnessed(&p);
        assert_eq!(p.lab.witness_tick(None), Step::Stay);
        assert_eq!(p.lab.role(), Role::Active);
        // each call now takes 20 s: the renewal goes out at t+10 and succeeds, but the read ends past the deadline
        *blob.delay.lock() = 20.0;
        at(&blob, 1000.0 + 25.0);
        assert_eq!(p.lab.witness_tick(None), Step::Stay);
        assert_eq!(p.lab.role(), Role::Fenced);
    }

    #[test]
    fn a_fenced_node_returns_to_active_when_it_renews_at_its_own_epoch() {
        let p = pair();
        let (blob, wl, _) = witnessed(&p);
        assert_eq!(p.lab.witness_tick(None), Step::Stay);
        wl.down.store(true, Ordering::SeqCst);
        at(&blob, 1000.0 + 35.0);
        p.lab.witness_tick(None);
        assert_eq!(p.lab.role(), Role::Fenced);
        wl.down.store(false, Ordering::SeqCst);
        at(&blob, 1000.0 + 40.0);
        assert_eq!(p.lab.witness_tick(None), Step::Stay);
        assert_eq!((p.lab.role(), read_state(&p.lab.dir).unwrap().unwrap().role), (Role::Active, Role::Active));
    }

    /// Reviews 3 and 4: no automatic promotion without a complete copy; a promotion is written to disk only and the
    /// process stays gated.
    #[test]
    fn promotion_needs_a_copy_and_leaves_the_process_gated() {
        let p = pair();
        let (blob, _, _) = witnessed(&p);
        p.azure.peer_seen.lock().0 = 0.0;
        assert_eq!(p.azure.witness_tick(None), Step::Stay, "no cluster-replica.json yet");
        assert!(blob.lease.lock().is_none(), "it did not even ask for the lease");
        assert!(p.azure.op_promote(false).unwrap_err().contains("no complete copy"));
        p.azure.pull_once(&local(&p), 0).unwrap();
        // the active then falls silent
        p.azure.peer_seen.lock().0 = 0.0;
        assert_eq!(p.azure.witness_tick(None), Step::Exit);
        assert_eq!(read_state(&p.azure.dir).unwrap().unwrap().role, Role::Active);
        assert_eq!(p.azure.role(), Role::Standby);
        assert!(p.azure.refusal("POST", "/v1/chat").is_some() && !p.azure.saves_allowed());
        // a forced operator promotion may go on without a copy
        let q = pair();
        assert_eq!(q.azure.op_promote(true).unwrap()["epoch"].as_u64(), Some(2));
        assert!(!q.azure.serving());
    }

    /// Review 11: the lease is released when the promotion fails before the epoch advanced, and kept (renewed) while
    /// the state file is written again after it advanced.
    #[test]
    fn a_failed_promotion_keeps_or_releases_the_lease() {
        let p = pair();
        let (blob, _, _) = witnessed(&p);
        p.azure.pull_once(&local(&p), 0).unwrap();
        p.azure.peer_seen.lock().0 = 0.0;
        blob.set_epoch_fails.store(true, Ordering::SeqCst);
        assert_eq!(p.azure.witness_tick(None), Step::Stay);
        assert!(blob.lease.lock().is_none(), "released before the epoch advanced");
        assert!(!p.azure.in_transit());
        blob.set_epoch_fails.store(false, Ordering::SeqCst);
        // the state file cannot be written (a folder in its place): the epoch advanced, so the lease stays
        std::fs::remove_file(p.azure.dir.join(STATE_FILE)).unwrap();
        std::fs::create_dir(p.azure.dir.join(STATE_FILE)).unwrap();
        assert_eq!(p.azure.witness_tick(None), Step::Stay);
        assert_eq!(*blob.epoch.lock(), 2);
        let holder = blob.lease.lock().clone().unwrap();
        assert_eq!(holder.0, crate::meet_witness::lease_id(ID, "azure"));
        at(&blob, 1000.0 + 50.0);
        assert_eq!(p.azure.witness_tick(None), Step::Stay);
        assert!(blob.lease.lock().as_ref().unwrap().1 > holder.1, "renewed while the write is retried");
        std::fs::remove_dir(p.azure.dir.join(STATE_FILE)).unwrap();
        assert_eq!(p.azure.witness_tick(None), Step::Exit);
        assert_eq!(read_state(&p.azure.dir).unwrap().unwrap().epoch, 2);
    }

    #[test]
    fn operator_promote_and_demote() {
        let p = pair();
        let (_blob, _wl, _wa) = witnessed(&p);
        p.azure.set_peer(Arc::new(local(&p)));
        p.azure.pull_once(&local(&p), 0).unwrap();
        assert_eq!(p.lab.witness_tick(None), Step::Stay);
        assert!(p.azure.op_promote(false).unwrap_err().contains("answers as the active relay"));
        assert!(p.azure.op_promote(true).unwrap_err().contains("lease is still held"));
        assert!(p.lab.op_promote(false).unwrap_err().contains("already the active"));
        let d = p.lab.op_demote().unwrap();
        assert_eq!((d["role"].as_str(), p.lab.role()), (Some("standby"), Role::Standby));
        assert!(p.lab.op_demote().is_err());
        let a = p.azure.op_promote(false).unwrap();
        assert_eq!((a["epoch"].as_u64(), read_state(&p.azure.dir).unwrap().unwrap().role), (Some(2), Role::Active));
    }

    #[test]
    fn support_handover_checks_the_last_admitted_filing_before_a_planned_move() {
        let p = pair();
        p.azure.pull_once(&local(&p), 0).unwrap();
        let writer = p.lab.admit("POST", "/v1/support/tickets").unwrap().unwrap();
        let lab = p.lab.clone();
        let handing = std::thread::spawn(move || lab.op_handover(Duration::from_secs(5)));
        let deadline = Instant::now() + Duration::from_secs(3);
        while p.lab.repl.lock().handover == Handover::Idle {
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        let mut local_store = crate::meet_support::test_store(&p.lab.dir);
        let b = json!({"case":"c_0123456789ab", "title":"Question", "body":"Private text"});
        let t = (pj::now() * 1000.0) as i64;
        let result = local_store.file("ann@x.org", "Ann", "10", b.as_object().unwrap(), t).unwrap();
        drop(writer);
        assert!(handing.join().unwrap().unwrap_err().contains("1 open"));
        assert!(p.lab.serving());
        let id = result["id"].as_str().unwrap();
        local_store.answer(id, "admin@x.org", Some(&json!("Reply")), t).unwrap();
        assert!(p.lab.op_demote().unwrap_err().contains("1 answered"));
        assert!(p.lab.serving());
        p.azure.pull_once(&local(&p), 0).unwrap();
        assert!(!p.azure.dir.join(crate::meet_support::SUPPORT_FILE).exists());
        assert_eq!(crate::meet_support::test_store(&p.azure.dir).mine("ann@x.org", "10", "", t).unwrap()["tickets"], json!([]));
        local_store.close(id, "admin@x.org", t).unwrap();
        assert_eq!(p.lab.op_demote().unwrap()["role"], "standby");
    }

    #[test]
    fn a_handover_loses_no_generation() {
        let p = pair();
        let (blob, _wl, _wa) = witnessed(&p);
        let a = p.lab.dir.clone();
        put(&a, "state.json", "{\"n\": 1}");
        assert_eq!(p.lab.witness_tick(None), Step::Stay);
        let peer = local(&p);
        // not while the standby is not copying
        assert!(p.lab.op_handover(Duration::from_secs(1)).unwrap_err().contains("not copying"));
        p.azure.pull_once(&peer, 0).unwrap();
        // the last writes before the handover
        put(&a, "state.json", "{\"n\": 2}");
        put(&a, "emoji/new", "new emoji");
        let lab = p.lab.clone();
        let handing = std::thread::spawn(move || lab.op_handover(Duration::from_secs(20)));
        let mut epoch = None;
        for _ in 0..50 {
            if let PullOutcome::Handover { epoch: e } = p.azure.pull_once(&peer, 1).unwrap() {
                epoch = Some(e);
                break;
            }
        }
        let epoch = epoch.expect("the standby saw the handover");
        let done = handing.join().unwrap().unwrap();
        assert_eq!((done["role"].as_str(), p.lab.role()), (Some("standby"), Role::Standby));
        assert_eq!(p.azure.handover_take(epoch).unwrap(), 2);
        assert_eq!((read_state(&p.azure.dir).unwrap().unwrap().epoch, *blob.epoch.lock()), (2, 2));
        // every file of the last generation is on the new active
        assert_eq!(done["generation"].as_u64(), p.azure.pulled.lock().map(|x| x.generation));
        assert_eq!(read(&p.azure.dir, "state.json").as_deref(), Some("{\"n\": 2}"));
        assert_eq!(read(&p.azure.dir, "emoji/new").as_deref(), Some("new emoji"));
        // the old active did not move its state aside
        assert_eq!(read(&a, "state.json").as_deref(), Some("{\"n\": 2}"));
    }

    #[test]
    fn failed_final_save_keeps_the_active_role_and_reopens_admission() {
        let p = pair();
        p.azure.pull_once(&local(&p), 0).unwrap();
        p.lab.set_hooks(Hooks { flush: Box::new(|| Err("test storage unavailable".into())), barrier: Box::new(|| {}) });
        let epoch = p.lab.epoch();
        assert!(p.lab.op_handover(Duration::from_secs(1)).unwrap_err().contains("final generation"));
        assert_eq!(p.lab.repl.lock().handover, Handover::Idle);
        assert!(p.lab.op_demote().unwrap_err().contains("final generation"));
        assert_eq!((p.lab.role(), p.lab.epoch()), (Role::Active, epoch));
        assert!(p.lab.admit("POST", "/v1/chat").unwrap().is_some());
    }

    #[test]
    fn shutdown_ends_replica_poll_without_offering_a_handover() {
        let p = pair();
        let generation = p.lab.replica(0, Duration::ZERO)["generation"].as_u64().unwrap();
        p.lab.stop_polls();
        let start = Instant::now();
        let answer = p.lab.replica(generation, Duration::from_secs(WAIT_MAX));
        assert!(start.elapsed() < Duration::from_secs(5));
        assert_eq!(answer["generation"], generation);
        assert!(!answer.contains_key("handover"));
    }

    /// Review 6: a handover waits for the writes admitted before it, and admits none after.
    #[test]
    fn a_handover_drains_admitted_writers() {
        let p = pair();
        let peer = local(&p);
        p.azure.pull_once(&peer, 0).unwrap();
        let writer = p.lab.admit("POST", "/v1/chat").unwrap().expect("a write is counted");
        assert!(p.lab.admit("GET", "/v1/inbox").unwrap().is_none(), "reads are not counted");
        let lab = p.lab.clone();
        let handing = std::thread::spawn(move || lab.op_handover(Duration::from_secs(20)));
        while p.lab.repl.lock().handover == Handover::Idle {
            std::thread::sleep(Duration::from_millis(10));
        }
        // draining: nobody new is admitted, and the standby is not told yet
        assert!(p.lab.admit("POST", "/v1/chat").is_err());
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(p.lab.repl.lock().handover, Handover::Draining);
        // the admitted writer's last write, then it finishes
        put(&p.lab.dir, "state.json", "{\"last\": true}");
        drop(writer);
        let mut handed = false;
        for _ in 0..50 {
            if let PullOutcome::Handover { .. } = p.azure.pull_once(&peer, 1).unwrap() {
                handed = true;
                break;
            }
        }
        assert!(handed);
        handing.join().unwrap().unwrap();
        assert_eq!(read(&p.azure.dir, "state.json").as_deref(), Some("{\"last\": true}"));
        // writers that never finish: the handover gives up and the node stays active
        let q = pair();
        q.azure.pull_once(&local(&q), 0).unwrap();
        let _stuck = q.lab.admit("POST", "/v1/chat").unwrap();
        assert!(q.lab.op_handover(Duration::from_millis(300)).unwrap_err().contains("still writing"));
        assert!(q.lab.serving());
    }

    #[test]
    fn a_handover_the_standby_does_not_follow_changes_nothing() {
        let p = pair();
        p.azure.pull_once(&local(&p), 0).unwrap();
        assert!(p.lab.op_handover(Duration::from_millis(300)).unwrap_err().contains("stays active"));
        assert!(p.lab.serving());
    }

    /// The active, whose file answers wait for a signal (a pull caught in the middle).
    struct Slow {
        inner: Local,
        entered: std::sync::mpsc::Sender<()>,
        go: Mutex<std::sync::mpsc::Receiver<()>>,
    }

    impl Peer for Slow {
        fn copied(&self, challenge: &str) -> Result<(), String> { self.inner.copied(challenge) }
        fn replica(&self, have: u64, wait: u64) -> Result<Value, String> {
            self.inner.replica(have, wait)
        }
        fn file(&self, path: &str, sha256: &str, size: u64, out: &mut dyn Write) -> Result<bool, String> {
            let _ = self.entered.send(());
            let _ = self.go.lock().recv();
            self.inner.file(path, sha256, size, out)
        }
        fn health(&self) -> Result<Value, String> {
            self.inner.health()
        }
    }

    /// Review 5: a role change waits for a pull's apply, and no pull applies once a role change is under way.
    #[test]
    fn a_role_change_and_a_pull_never_overlap() {
        let p = pair();
        put(&p.lab.dir, "state.json", "{\"n\": 1}");
        let (entered_tx, entered) = std::sync::mpsc::channel();
        let (go, go_rx) = std::sync::mpsc::channel();
        let slow = Slow { inner: local(&p), entered: entered_tx, go: Mutex::new(go_rx) };
        let azure = p.azure.clone();
        let pulling = std::thread::spawn(move || azure.pull_once(&slow, 0));
        entered.recv().unwrap();
        // the pull is inside its apply: a promotion waits for it
        let azure = p.azure.clone();
        let done = Arc::new(AtomicU64::new(0));
        let flag = done.clone();
        let promoting = std::thread::spawn(move || {
            let r = azure.op_promote(true);
            flag.store(1, Ordering::SeqCst);
            r
        });
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(done.load(Ordering::SeqCst), 0, "the promotion waited for the apply");
        assert_eq!(read_state(&p.azure.dir).unwrap().unwrap().role, Role::Standby);
        go.send(()).unwrap();
        assert!(pulling.join().unwrap().is_ok());
        assert!(promoting.join().unwrap().is_ok());
        assert_eq!(read(&p.azure.dir, "state.json").as_deref(), Some("{\"n\": 1}"));
        // from here on nothing is pulled
        assert!(p.azure.pull_once(&local(&p), 0).unwrap_err().contains("role change"));
    }

    /// A peer that lists and sends what the test says.
    struct Crafted {
        manifest: Value,
        body: Vec<u8>,
    }

    impl Peer for Crafted {
        fn copied(&self, _: &str) -> Result<(), String> { Err("unexpected copy confirmation".into()) }
        fn replica(&self, _have: u64, _wait: u64) -> Result<Value, String> {
            Ok(self.manifest.clone())
        }
        fn file(&self, _path: &str, _sha256: &str, _size: u64, out: &mut dyn Write) -> Result<bool, String> {
            out.write_all(&self.body).map_err(|e| e.to_string())?;
            Ok(true)
        }
        fn health(&self) -> Result<Value, String> {
            Ok(json!({"ok": true}))
        }
    }

    /// Review 9: the standby takes bounded answers only: entries, declared sizes, and files no longer than declared.
    #[test]
    fn peer_answers_are_bounded() {
        let p = pair();
        let manifest = |files: Value| json!({"ok": true, "cluster": ID, "node": "lab", "epoch": 1, "generation": 7, "files": files});
        let body = b"twelve bytes".to_vec();
        let sha = crate::codec::sha256_hex(&body);
        let pull = |m: Value, b: &[u8]| p.azure.pull_once(&Crafted { manifest: m, body: b.to_vec() }, 0);
        // declared 5 bytes, 12 arrive: refused while it arrives, nothing written
        let e = pull(manifest(json!([{"path": "state.json", "size": 5, "sha256": sha}])), &body).unwrap_err();
        assert!(e.contains("longer than its declared size") || e.contains("damaged"), "{e}");
        assert!(!p.azure.dir.join("state.json").exists() && !p.azure.dir.join(".state.json.pull").exists());
        // declared too large, too many entries, the same path twice
        assert!(pull(manifest(json!([{"path": "files/a", "size": FILE_MAX + 1, "sha256": sha}])), &body).unwrap_err().contains("larger than this node takes"));
        assert!(pull(manifest(json!([{"path": "relays.json", "size": RELAYS_MAX + 1, "sha256": sha}])), &body).unwrap_err().contains("larger"));
        let many: Vec<Value> = (0..=ENTRIES_MAX).map(|i| json!({"path": format!("files/f{i}"), "size": 1, "sha256": sha})).collect();
        assert!(pull(manifest(Value::Array(many)), &body).unwrap_err().contains("more than"));
        let twice = json!([{"path": "state.json", "size": 12, "sha256": sha}, {"path": "state.json", "size": 12, "sha256": sha}]);
        assert!(pull(manifest(twice), &body).is_err());
        // the honest answer is taken
        assert!(pull(manifest(json!([{"path": "state.json", "size": 12, "sha256": sha}])), &body).is_ok());
        assert_eq!(read(&p.azure.dir, "state.json").as_deref(), Some("twelve bytes"));
    }

    /// Review 8: links are no part of the replica tree: not listed, not served, written over never through.
    #[test]
    fn links_in_the_replica_tree_are_never_followed() {
        let p = pair();
        let outside = dir("cluster-outside");
        std::fs::write(outside.join("secret"), "outside").unwrap();
        put(&p.lab.dir, "files/0123456789abcdef0123456789abcdef", "real");
        // Unix always lets the test make links: it never skips there
        #[cfg(unix)]
        let linked = {
            std::os::unix::fs::symlink(outside.join("secret"), p.lab.dir.join("files/evil")).unwrap();
            std::os::unix::fs::symlink(&outside, p.lab.dir.join("emoji")).unwrap();
            true
        };
        #[cfg(windows)]
        let linked = std::os::windows::fs::symlink_file(outside.join("secret"), p.lab.dir.join("files/evil")).is_ok() && std::os::windows::fs::symlink_dir(&outside, p.lab.dir.join("emoji")).is_ok();
        if !linked {
            // this host does not let the test make links (Windows without the privilege)
            return;
        }
        let listed: Vec<String> = listing(&p.lab.dir).into_iter().map(|e| e.path).collect();
        assert_eq!(listed, vec!["files/0123456789abcdef0123456789abcdef".to_string()]);
        let sha = crate::codec::sha256_hex(b"outside");
        for path in ["files/evil", "emoji/secret"] {
            assert!(matches!(p.lab.route("GET", "/v1/cluster/file", &q(&[("path", path.into()), ("sha256", sha.clone())]), Some(&p.azure_der)), Some(Answer::Json(409 | 404, _))), "{path}");
        }
        // on the standby a link where a set file goes is replaced, its target untouched
        put(&p.lab.dir, "files/fedcba9876543210fedcba9876543210", "from the active");
        std::fs::create_dir_all(p.azure.dir.join("files")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(outside.join("secret"), p.azure.dir.join("files/fedcba9876543210fedcba9876543210")).unwrap();
        #[cfg(windows)]
        std::os::windows::fs::symlink_file(outside.join("secret"), p.azure.dir.join("files/fedcba9876543210fedcba9876543210")).unwrap();
        p.azure.pull_once(&local(&p), 0).unwrap();
        assert_eq!(read(&outside, "secret").as_deref(), Some("outside"));
        let m = std::fs::symlink_metadata(p.azure.dir.join("files/fedcba9876543210fedcba9876543210")).unwrap();
        assert!(m.file_type().is_file());
        assert_eq!(read(&p.azure.dir, "files/fedcba9876543210fedcba9876543210").as_deref(), Some("from the active"));
    }

    /// A missing client pair stops nothing: the standby reports it (status `pullError`) and picks the pair up once it
    /// is there; an active node never needs it.
    #[test]
    fn a_missing_client_pair_is_reported_and_retried() {
        let p = pair();
        let d = dir("cluster-pair");
        let mut cfg = p.azure.cfg.clone();
        cfg.client_cert = d.join("relay-client.crt").display().to_string();
        cfg.client_key = d.join("relay-client.key").display().to_string();
        if let Topology::Pair(peer) = &mut cfg.topology {
            peer.address = "127.0.0.1".into();
            peer.port = 9;
        }
        let ca = Ca::new("Lucid Meet CA");
        std::fs::write(d.join("ca.crt"), ca.pem()).unwrap();
        let s = Settings { client_ca: d.join("ca.crt").display().to_string(), ..Settings::default() };
        let peer = HttpsPeer::new(&s, &cfg);
        let e = p.azure.pull_reported(&peer, 0).unwrap_err();
        assert!(e.contains("the cluster client certificate does not load"), "{e}");
        assert_eq!(p.azure.status()["pullError"].as_str(), Some(e.as_str()));
        assert!(p.lab.status()["pullError"].is_null());
        // an unforced promotion cannot ask the peer without the pair
        p.azure.set_peer(Arc::new(HttpsPeer::new(&s, &cfg)));
        p.azure.pull_once(&local(&p), 0).unwrap();
        assert!(p.azure.op_promote(false).unwrap_err().contains("cannot be asked"));
        // the pair arrives: the next pull gets past it (to the peer, which is not listening here)
        let key = Key::new();
        std::fs::write(&cfg.client_cert, crate::meet_x509::der_to_pem(&ca.leaf(&[0x61], "Lucid Meet Relay", None, &[crate::meet::RELAY_URI], &key, true))).unwrap();
        std::fs::write(&cfg.client_key, key.key_pem()).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&cfg.client_key, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        let e = p.azure.pull_reported(&peer, 0).unwrap_err();
        assert!(e.contains("did not answer"), "{e}");
        assert_eq!(p.azure.status()["pullError"].as_str(), Some(e.as_str()));
        // a pull that works clears it
        p.azure.pull_reported(&local(&p), 0).unwrap();
        assert!(p.azure.status()["pullError"].is_null());
    }

    #[test]
    fn the_cli_works_on_a_stopped_relay() {
        let p = pair();
        let s = Settings { state_dir: p.azure.dir.display().to_string(), ..Settings::default() };
        let cfg = p.azure.cfg.clone();
        let dir = p.azure.dir.clone();
        drop(p);
        let mut out = Vec::new();
        assert_eq!(run_cli(&s, &cfg, &dir, "status", false, false, &mut out), 0);
        let v: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!((v["role"].as_str(), v["running"].as_bool(), v["node"].as_str()), (Some("standby"), Some(false), Some("azure")));
        assert_eq!(run_cli(&s, &cfg, &dir, "demote", false, false, &mut Vec::new()), 2, "--yes is required");
        assert_eq!(run_cli(&s, &cfg, &dir, "handover", false, true, &mut Vec::new()), 1);
        // no copy and no client certificate here: only a forced promotion goes on
        assert_eq!(run_cli(&s, &cfg, &dir, "promote", false, true, &mut Vec::new()), 1);
        let mut out = Vec::new();
        assert_eq!(run_cli(&s, &cfg, &dir, "promote", true, true, &mut out), 0);
        let st = read_state(&dir).unwrap().unwrap();
        assert_eq!((st.role, st.epoch), (Role::Active, 2));
        assert_eq!(run_cli(&s, &cfg, &dir, "demote", false, true, &mut Vec::new()), 0);
        assert_eq!(read_state(&dir).unwrap().unwrap().role, Role::Standby);
    }

    // ── MR-2a: the mesh lease ──

    /// One mesh node on the shared blob, with its scripted mesh.
    struct Node {
        c: Arc<Cluster>,
        m: Arc<FakeMesh>,
        w: Arc<FakeWitness>,
    }

    fn mesh_nodes(blob: &Arc<Blob>, names: &[(&str, Role)], lease_s: u64, promote_after_s: u64) -> Vec<Node> {
        names
            .iter()
            .map(|(name, role)| {
                let cfg = ClusterSettings { topology: Topology::Mesh, lease_s, promote_after_s, ..settings(name, "peer", *role, "") };
                let c = Cluster::open(&cfg, &dir(&format!("mesh-{name}"))).unwrap();
                let (m, w) = (FakeMesh::new(), FakeWitness::new(blob.clone()));
                c.set_witness(w.clone());
                c.set_mesh(m.clone());
                let b = blob.clone();
                c.set_clock(Box::new(move || *b.clock.lock()));
                Node { c, m, w }
            })
            .collect()
    }

    fn cand(node: &str, applied: u64, priority: u64) -> Candidate {
        Candidate { node: node.into(), applied, priority }
    }

    /// 6.2: with 3 nodes the freshest replica (b, applied 7, priority 20) takes over before the one with the better
    /// priority (c, applied 6, priority 10), within promote_after_s + 2 x lease_s + tick of the coordinator's death; c
    /// takes over one tick after b's turn only when b answered the probe and then died too. The holder is written.
    #[test]
    fn mesh_the_freshest_replica_takes_over_and_rank_one_only_when_rank_zero_is_dead() {
        let (lease_s, promote_after_s) = (10u64, 15u64);
        for rank0_dead in [false, true] {
            let blob = Blob::new(crate::meet_witness::blob_lease_s(lease_s) as f64);
            let n = mesh_nodes(&blob, &[("a", Role::Active), ("b", Role::Standby), ("c", Role::Standby)], lease_s, promote_after_s);
            let tick = n[0].c.tick_s();
            let (t0, died) = (1000.0, 1100.0);
            for x in &n[1..] {
                *x.m.probe.lock() = (2, 3, vec![cand("c", 6, 10), cand("b", 7, 20)], false);
            }
            let mut last = [f64::MIN; 3];
            let mut done = [false; 3];
            let mut exits: Vec<(&str, f64)> = Vec::new();
            for s in 0..300 {
                let t = t0 + s as f64;
                blob.at(t);
                if t <= died {
                    for x in &n[1..] {
                        *x.m.heard.lock() = Some(t);
                    }
                }
                for (i, (x, name)) in n.iter().zip(["a", "b", "c"]).enumerate() {
                    let alive = match i {
                        0 => t < died,
                        1 => !rank0_dead || t < died,
                        _ => true,
                    };
                    if !alive || done[i] {
                        continue;
                    }
                    if i == 0 {
                        x.c.fence_if_lapsed();
                    }
                    if t - last[i] >= tick {
                        last[i] = t;
                        if x.c.witness_tick(None) == Step::Exit {
                            done[i] = true;
                            exits.push((name, t));
                        }
                    }
                    if i == 0 && t == t0 {
                        assert_eq!((*blob.epoch.lock(), blob.holder.lock().as_deref()), (1, Some("a")), "the holder is written with the epoch");
                    }
                }
                if exits.first().is_some_and(|(_, at)| t > at + 15.0) {
                    break;
                }
            }
            assert_eq!(exits.len(), 1, "one replica takes over: {exits:?}");
            let (who, at) = exits[0];
            let began = died + promote_after_s as f64;
            let window = died + promote_after_s as f64 + 2.0 * lease_s as f64 + tick;
            if rank0_dead {
                assert_eq!(who, "c");
                assert!(at >= began + tick && at <= window + tick, "rank 1 at {at}, window {window}");
            } else {
                assert_eq!(who, "b");
                assert!(at >= began && at <= window, "rank 0 at {at}, window {window}");
                // caught up before the acquire (lease_s / 2) and once more after it (2 s)
                let ups = n[1].m.catch_ups.lock().clone();
                assert_eq!((ups.first(), ups.last()), (Some(&Duration::from_secs(5)), Some(&Duration::from_secs(2))));
                // the third node follows the new term and names its coordinator in the 503
                assert_eq!(n[2].c.epoch(), 2);
                let (status, body) = n[2].c.refusal("POST", "/v1/chat").unwrap();
                assert_eq!((status, body["code"].as_str(), body["active"].as_str()), (503, Some("standby"), Some("b")));
                assert_eq!(n[2].c.status()["coordinator"].as_str(), Some("b"));
            }
            let winner = &n[if rank0_dead { 2 } else { 1 }];
            let st = read_state(&winner.c.dir).unwrap().unwrap();
            assert_eq!((st.role, st.epoch), (Role::Active, 2));
            assert_eq!((*blob.epoch.lock(), blob.holder.lock().clone()), (2, Some(who.to_string())));
        }
    }

    /// 6.2: a replica does not try while a responder heard the coordinator, without a majority of a 3-node directory,
    /// while it is not eligible (not in v1, refused, not caught up), or when it cannot catch up.
    #[test]
    fn mesh_a_replica_does_not_try_without_every_condition() {
        for case in 0..4 {
            let blob = Blob::new(20.0);
            let n = mesh_nodes(&blob, &[("a", Role::Active), ("b", Role::Standby)], 10, 15);
            blob.at(1000.0);
            assert_eq!(n[0].c.witness_tick(None), Step::Stay);
            let b = &n[1];
            *b.m.heard.lock() = Some(1000.0);
            *b.m.probe.lock() = (2, 3, vec![cand("b", 7, 20)], false);
            match case {
                0 => b.m.probe.lock().3 = true,
                1 => b.m.probe.lock().0 = 1,
                2 => b.m.eligible.store(false, Ordering::SeqCst),
                _ => b.m.catch_up_fails.store(true, Ordering::SeqCst),
            }
            for s in 0..200 {
                blob.at(1000.0 + s as f64);
                assert_eq!(b.c.witness_tick(None), Step::Stay, "case {case}");
            }
            assert_eq!((*blob.epoch.lock(), b.c.role()), (1, Role::Standby), "case {case}");
            assert_eq!(b.m.catch_ups.lock().is_empty(), case != 3, "case {case}");
        }
    }

    /// 6.3 off with 2 nodes: the one replica takes over alone (1 of 2 answers), the MR-1 rule.
    #[test]
    fn mesh_two_nodes_skip_the_majority_rule() {
        let blob = Blob::new(20.0);
        let n = mesh_nodes(&blob, &[("a", Role::Active), ("b", Role::Standby)], 10, 15);
        blob.at(1000.0);
        n[0].c.witness_tick(None);
        *n[1].m.heard.lock() = Some(1000.0);
        *n[1].m.probe.lock() = (1, 2, vec![cand("b", 7, 20)], false);
        let mut promoted = None;
        for s in 0..100 {
            blob.at(1000.0 + s as f64);
            if n[1].c.witness_tick(None) == Step::Exit {
                promoted = Some(1000.0 + s as f64);
                break;
            }
        }
        assert_eq!(promoted, Some(1020.0), "at the blob expiry");
    }

    /// 6.3: a coordinator whose batches a majority has not acknowledged within lease_s fences and stops renewing; it
    /// unfences when the acknowledgments return while it still holds the lease; if they do not, a replica acquires
    /// after the blob expiry. 6.7: the old coordinator then keeps its state when the new term adopted all it wrote, and
    /// moves it aside otherwise.
    #[test]
    fn mesh_the_coordinator_fences_without_a_majority_and_rejoins_or_moves_aside() {
        // acknowledgments return in time: unfenced at its own epoch
        let blob = Blob::new(20.0);
        let n = mesh_nodes(&blob, &[("a", Role::Active)], 10, 15);
        let a = &n[0];
        blob.at(1000.0);
        a.c.witness_tick(None);
        let expiry = blob.lease.lock().as_ref().unwrap().1;
        *a.m.unacked.lock() = Some(11.0);
        blob.at(1003.0);
        a.c.fence_if_lapsed();
        assert_eq!(a.c.role(), Role::Fenced);
        assert!(!a.c.serving() && a.c.refusal("POST", "/v1/chat").unwrap().1["code"] == "fenced");
        assert_eq!(a.c.witness_tick(None), Step::Stay);
        assert_eq!(blob.lease.lock().as_ref().unwrap().1, expiry, "no renewal without a majority");
        *a.m.unacked.lock() = Some(4.0);
        blob.at(1006.0);
        assert_eq!(a.c.witness_tick(None), Step::Stay);
        assert_eq!(a.c.role(), Role::Active);
        assert_eq!(blob.lease.lock().as_ref().unwrap().1, 1026.0, "renewing again");

        for keeps in [true, false] {
            let blob = Blob::new(20.0);
            let n = mesh_nodes(&blob, &[("a", Role::Active), ("b", Role::Standby)], 10, 15);
            let (a, b) = (&n[0], &n[1]);
            put(&a.c.dir, "state.json", "{\"a\": 1}");
            blob.at(1000.0);
            a.c.witness_tick(None);
            let expiry = blob.lease.lock().as_ref().unwrap().1;
            // cut off from both replicas, not from the witness
            *a.m.unacked.lock() = Some(11.0);
            *b.m.heard.lock() = Some(1000.0);
            *b.m.probe.lock() = (2, 3, vec![cand("b", 7, 20)], false);
            let mut promoted = None;
            for s in 1..100 {
                let t = 1000.0 + s as f64;
                blob.at(t);
                a.c.fence_if_lapsed();
                if s % 3 == 0 {
                    a.c.witness_tick(None);
                    if b.c.witness_tick(None) == Step::Exit {
                        promoted = Some(t);
                        break;
                    }
                }
            }
            assert_eq!(a.c.role(), Role::Fenced);
            assert!(promoted.unwrap() >= expiry, "acquired only after the blob expiry");
            // the old coordinator sees the higher epoch
            a.m.keeps_state.store(keeps, Ordering::SeqCst);
            blob.at(promoted.unwrap() + 3.0);
            assert_eq!(a.c.witness_tick(None), Step::Exit);
            let st = read_state(&a.c.dir).unwrap().unwrap();
            assert_eq!((st.role, st.epoch), (Role::Standby, 2));
            let aside = a.c.dir.join("state.before-epoch-2");
            if keeps {
                assert!(!aside.exists());
                assert_eq!(read(&a.c.dir, "state.json").as_deref(), Some("{\"a\": 1}"));
            } else {
                assert_eq!(read(&aside, "state.json").as_deref(), Some("{\"a\": 1}"));
                assert_eq!(read(&a.c.dir, "state.json"), None);
            }
        }
    }

    /// MR-2a 6.6: pair mode writes the holder too.
    #[test]
    fn the_holder_is_written_in_pair_mode_too() {
        let p = pair();
        let (blob, _, _) = witnessed(&p);
        assert_eq!(p.lab.witness_tick(None), Step::Stay);
        assert_eq!((*blob.epoch.lock(), blob.holder.lock().as_deref()), (1, Some("lab")));
        let s = p.lab.status();
        assert_eq!((s["mode"].as_str(), s["peer"].as_str()), (Some("pair"), Some("azure")));
    }

    /// MR-2a 2 and 9.2: no `/v1/cluster/*` in a mesh, `/v1/mesh/*` only there; the mesh status keeps the lease's keys.
    #[test]
    fn mesh_routes_and_status() {
        let blob = Blob::new(20.0);
        let n = mesh_nodes(&blob, &[("a", Role::Active), ("b", Role::Standby)], 10, 15);
        let (a, b) = (&n[0], &n[1]);
        let not_found = |r: Option<Answer>| matches!(r, Some(Answer::Json(404, ref o)) if o["error"] == "unknown path");
        assert!(not_found(a.c.route("GET", "/v1/cluster/replica", &[], None)));
        assert!(not_found(a.c.route("GET", "/v1/mesh/status", &[], None)), "the fake mesh answers nothing");
        assert!(a.c.route("GET", "/healthz", &[], None).is_none());
        let p = pair();
        assert!(p.lab.route("GET", "/v1/mesh/status", &[], Some(&p.azure_der)).is_none(), "no mesh routes in pair mode");
        a.m.status.lock().insert("applied".into(), json!({"a": 5}));
        a.m.status.lock().insert("role".into(), json!("nonsense"));
        let s = a.c.status();
        assert_eq!((s["mode"].as_str(), s["role"].as_str(), s["coordinator"].as_str(), s["applied"]["a"].as_u64()), (Some("mesh"), Some("active"), Some("a"), Some(5)));
        assert!(s.get("peer").is_none());
        for k in ["generation", "lagS", "meshDirectoryVersion", "peers", "filesMissing", "pullError", "relaysError", "witness", "autoPromote", "directoryVersion"] {
            assert!(s.get(k).is_some(), "{k}");
        }
        // a replica that knows no coordinator names none; then the mesh's
        let (status, body) = b.c.refusal("POST", "/v1/hello").unwrap();
        assert_eq!((status, body["code"].as_str(), body["active"].clone()), (503, Some("standby"), Value::Null));
        *b.m.coordinator.lock() = Some("a".into());
        assert_eq!(b.c.refusal("POST", "/v1/hello").unwrap().1["active"], "a");
        assert!(b.c.refusal("GET", "/healthz").is_none());
        let off = offline_status(&b.c.cfg, &b.c.dir);
        assert_eq!((off["mode"].as_str(), off.get("peer")), (Some("mesh"), None));
    }

    /// MR-2a 6.7: promote on a replica runs 6.2 from step 3; handover waits for the target's acknowledgment, then
    /// releases the lease for it.
    #[test]
    fn mesh_operator_promote_and_handover() {
        let blob = Blob::new(20.0);
        let n = mesh_nodes(&blob, &[("a", Role::Active), ("b", Role::Standby)], 10, 15);
        let (a, b) = (&n[0], &n[1]);
        blob.at(1000.0);
        a.c.witness_tick(None);
        *b.m.heard.lock() = Some(1000.0);
        *b.m.coordinator.lock() = Some("a".into());
        *b.m.probe.lock() = (2, 3, vec![cand("b", 7, 20)], true);
        assert!(b.c.op_promote(false).unwrap_err().contains("still answers"));
        blob.at(1030.0);
        assert!(b.c.op_promote(false).unwrap_err().contains("hears the coordinator"));
        b.m.eligible.store(false, Ordering::SeqCst);
        assert!(b.c.op_promote(false).unwrap_err().contains("may not coordinate"));
        // the handover: no acknowledgment, nothing changes
        *a.m.probe.lock() = (2, 2, vec![cand("a", 9, 10), cand("b", 7, 20)], false);
        a.m.acked.store(false, Ordering::SeqCst);
        assert!(a.c.mesh_handover(Duration::from_millis(300), None).unwrap_err().contains("did not take"));
        assert!(a.c.serving() && a.c.handover_target().is_none());
        assert!(a.c.mesh_handover(Duration::from_millis(300), Some("a")).unwrap_err().contains("name a replica"));
        a.m.acked.store(true, Ordering::SeqCst);
        put(&a.c.dir, crate::meet_support::SUPPORT_FILE, "{");
        assert_eq!(a.c.command_to("handover", false, None).unwrap_err(), crate::meet_support::STORE_RECOVERY);
        assert!(a.c.serving() && a.c.handover_target().is_none());
        assert_eq!(read(&a.c.dir, crate::meet_support::SUPPORT_FILE).as_deref(), Some("{"));
        put(&a.c.dir, crate::meet_support::SUPPORT_FILE, r#"{"v":1,"tickets":[]}"#);
        let o = a.c.command_to("handover", false, None).unwrap();
        assert_eq!((o["role"].as_str(), o["to"].as_str()), (Some("standby"), Some("b")));
        assert_eq!(a.c.handover_target().as_deref(), Some("b"));
        assert_eq!(a.c.status()["handoverTo"].as_str(), Some("b"));
        assert!(blob.lease.lock().is_none(), "the lease is released for the target");
        assert_eq!(b.c.handover_take(1).unwrap(), 2);
        assert_eq!(blob.holder.lock().as_deref(), Some("b"));
        // pair mode takes no target
        let p = pair();
        assert!(p.lab.command_to("handover", false, Some("azure")).unwrap_err().contains("mesh mode only"));
        let _ = &b.w;
    }

    /// MR-2a 4.8: the mesh set through `SetStore`: no state.json, no journal, no per-node file; documents at most
    /// 256 KiB; writes whole, at the declared size and hash, never through a link.
    #[test]
    fn mesh_the_set_store_lists_reads_and_writes_safely() {
        let blob = Blob::new(20.0);
        let n = mesh_nodes(&blob, &[("a", Role::Active)], 10, 15);
        let c = &n[0].c;
        let d = c.dir.clone();
        let s = c.set_store();
        put(&d, "state.json", "{}");
        put(&d, "license.lic", "per node");
        put(&d, "relays-v2.json", "{\"v\": 2}");
        put(&d, "meet-seats.json", "{}");
        put(&d, "files/0123456789abcdef0123456789abcdef", "a file");
        put(&d, &format!("{}/{}", crate::meet_hub::journal::DIR, "000001.seg"), "[]");
        let listed: Vec<String> = s.list().into_iter().map(|f| f.path).collect();
        assert_eq!(listed, vec!["files/0123456789abcdef0123456789abcdef", "meet-seats.json", "relays-v2.json"]);
        assert_eq!(s.list()[2].sha256, crate::codec::sha256_hex(b"{\"v\": 2}"));
        assert_eq!(s.read("relays-v2.json").as_deref(), Some(&b"{\"v\": 2}"[..]));
        assert_eq!(s.read("state.json"), None);
        put(&d, "releases.json", &"x".repeat(DOC_MAX as usize + 1));
        assert_eq!(s.read("releases.json"), None, "larger than an inline document");
        let sha = crate::codec::sha256_hex(b"hello");
        let fill = |bytes: &'static [u8], same: bool| move |w: &mut dyn Write| -> Result<bool, String> {
            w.write_all(bytes).map_err(|e| e.to_string())?;
            Ok(same)
        };
        assert_eq!(s.put("emoji/abc", 5, &sha, &mut fill(b"hello", true)), Ok(true));
        assert_eq!(read(&d, "emoji/abc").as_deref(), Some("hello"));
        assert_eq!(s.hash("emoji/abc"), Some(sha.clone()));
        assert!(s.put("emoji/abc", 5, &sha, &mut fill(b"jello", true)).unwrap_err().contains("damaged"));
        assert!(s.put("emoji/abc", 3, &sha, &mut fill(b"hello", true)).is_err(), "longer than declared");
        assert_eq!(s.put("emoji/abc", 5, &sha, &mut fill(b"hello", false)), Ok(false));
        assert_eq!(read(&d, "emoji/abc").as_deref(), Some("hello"));
        assert!(std::fs::read_dir(d.join("emoji")).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().starts_with('.')), "no temporary file stays");
        assert!(s.put("state.json", 5, &sha, &mut fill(b"hello", true)).is_err());
        assert!(s.put("../x", 5, &sha, &mut fill(b"hello", true)).is_err());
        assert!(s.open("emoji/abc", &sha).is_some_and(|(_, n)| n == 5));
        assert!(s.open("emoji/abc", &"0".repeat(64)).is_none());
        assert!(s.open("state.json", &crate::codec::sha256_hex(b"{}")).is_none());
        s.remove("emoji/abc").unwrap();
        s.remove("emoji/abc").unwrap();
        assert_eq!(read(&d, "emoji/abc"), None);
        assert!(s.remove("state.json").is_err());
        // links: never listed, replaced by a write, their target untouched
        let outside = dir("mesh-outside");
        std::fs::write(outside.join("secret"), "outside").unwrap();
        let target = "files/fedcba9876543210fedcba9876543210";
        #[cfg(unix)]
        let linked = {
            std::os::unix::fs::symlink(outside.join("secret"), d.join("files/evil")).unwrap();
            std::os::unix::fs::symlink(outside.join("secret"), d.join(target)).unwrap();
            true
        };
        #[cfg(windows)]
        let linked = std::os::windows::fs::symlink_file(outside.join("secret"), d.join("files/evil")).is_ok() && std::os::windows::fs::symlink_file(outside.join("secret"), d.join(target)).is_ok();
        if !linked {
            // this host does not let the test make links (Windows without the privilege)
            return;
        }
        assert!(s.list().iter().all(|f| f.path != "files/evil" && f.path != target));
        assert_eq!(s.put(target, 5, &sha, &mut fill(b"hello", true)), Ok(true));
        assert_eq!(read(&outside, "secret").as_deref(), Some("outside"));
        assert!(std::fs::symlink_metadata(d.join(target)).unwrap().file_type().is_file());
        assert_eq!(read(&d, target).as_deref(), Some("hello"));
    }

    #[test]
    fn cli_words_are_strict() {
        let w = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(cli_args("promote", &w(&["--force", "--yes"])), Some(CliArgs { force: true, yes: true, ..CliArgs::default() }));
        assert_eq!(cli_args("handover", &w(&["--to", "azure", "--yes"])), Some(CliArgs { yes: true, to: Some("azure".into()), ..CliArgs::default() }));
        assert_eq!(cli_args("directory", &w(&["--in", "/tmp/w.json"])), Some(CliArgs { input: Some("/tmp/w.json".into()), ..CliArgs::default() }));
        for (cmd, words) in [("demote", vec!["--force"]), ("handover", vec!["--to"]), ("handover", vec!["--to", "Bad Node"]), ("promote", vec!["--to", "b"]), ("directory", vec![]), ("directory", vec!["--in", "x", "--yes"]), ("status", vec!["--in", "x"]), ("other", vec![])] {
            assert_eq!(cli_args(cmd, &w(&words)), None, "{cmd} {words:?}");
        }
        // a v2 directory is for a mesh only
        let p = pair();
        let s = Settings { state_dir: p.azure.dir.display().to_string(), ..Settings::default() };
        let mut out = Vec::new();
        assert_eq!(cli_directory(&s, &p.azure.cfg, &p.azure.dir, Path::new("/nonexistent"), &mut out), 1);
        assert!(String::from_utf8(out).unwrap().contains("not in mesh mode"));
    }
}
