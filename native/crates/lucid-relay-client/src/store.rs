//! The controller pairing store: named pairings, each with an Argon2id-hashed bearer token, persisted
//! as `{"pairings":[...]}`.

use crate::support::{iso_from_ms, system_clock};
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::{Algorithm, Argon2, Params, Version};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Map, Value, json};
use std::collections::HashSet;
use std::fmt::Write as _;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Documentation of the node id format; use [`is_spoke_node`].
pub const SPOKE_NODE_RE_DOC: &str = "^n_[0-9a-f]{32}$";
/// The most live lanes one pairing may be granted.
pub const PAIRING_LANES_MAX: usize = 8;
const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

fn is_lower_hex(s: &str) -> bool {
    s.bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// `^n_[0-9a-f]{32}$`: a node id, `n_` and the first 32 hex of sha256(SPKI DER).
pub fn is_spoke_node(s: &str) -> bool {
    s.strip_prefix("n_")
        .is_some_and(|h| h.len() == 32 && is_lower_hex(h))
}

/// `^[A-Za-z0-9][A-Za-z0-9 _.-]{0,47}$`
pub fn is_pairing_name(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= 48
        && b[0].is_ascii_alphanumeric()
        && b[1..]
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || b" _.-".contains(c))
}

/// An integer from 1 to [`PAIRING_LANES_MAX`].
pub fn is_lane_count(n: i64) -> bool {
    usize::try_from(n).is_ok_and(|n| (1..=PAIRING_LANES_MAX).contains(&n))
}

/// A certificate revocation list snapshot held for a remote pairing.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Crl {
    /// Monotonic CRL version; the held list only ever moves forward.
    pub version: u64,
    /// Revoked certificate serials.
    pub serials: Vec<String>,
    /// The list's `nextUpdate` (seconds) when it carried one; once held, a list without it is never taken.
    pub next_update: Option<u64>,
    /// Fields this build does not know, written back unchanged (the TS keeps the parsed object).
    pub extra: Map<String, Value>,
}

/// The tiered remote policy a pairing's lanes run, set by the human at pairing time.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RemotePolicy {
    /// The owner root's P-256 public key, base64url SPKI DER; remote decisions are verified against it.
    pub root: String,
    /// How long a parked ask waits for a remote decision before it is denied (1 to 24).
    pub approval_hours: u32,
    /// Run the off-task check before a T0/T1 action runs on its own.
    pub off_task: bool,
    /// The newest root-signed CRL this engine has seen.
    pub crl: Crl,
    /// Every remote allow must carry user-presence evidence (`presence: "required"`).
    pub presence_required: bool,
    /// Fields this build does not know, written back unchanged (the TS keeps the parsed object).
    pub extra: Map<String, Value>,
}

/// root `/^[A-Za-z0-9_-]{40,400}$/`, hours 1 to 24, CRL numbers safe integers.
pub fn is_remote_policy(p: &RemotePolicy) -> bool {
    (40..=400).contains(&p.root.len())
        && p.root
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        && (1..=24).contains(&p.approval_hours)
        && p.crl.version <= MAX_SAFE_INTEGER
        && p.crl.next_update.is_none_or(|n| n <= MAX_SAFE_INTEGER)
}

/// One named controller pairing as persisted in the store file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pairing {
    /// 16 lowercase hex characters; also embedded in the pairing's token.
    pub id: String,
    /// Unique human name, `^[A-Za-z0-9][A-Za-z0-9 _.-]{0,47}$`.
    pub name: String,
    /// Absolute, resolved at pairing time. Every lane this pairing spawns runs here.
    pub workspace: String,
    /// Argon2id PHC string of the whole token.
    pub hash: String,
    /// ISO 8601 creation time.
    pub created_at: String,
    /// Lane ids this pairing spawned: the only lanes it can see or act on.
    pub lanes: Vec<String>,
    /// Issued for observation only; never widened in place.
    pub read_only: bool,
    /// Remote policy set by the human at pairing time; `None` for a local-only pairing.
    pub remote: Option<RemotePolicy>,
    /// How many live lanes this pairing may hold (1 to [`PAIRING_LANES_MAX`]); `None` means the default of two.
    pub max_lanes: Option<u32>,
    /// The paired spoke's node id; `None` accepts no remote decision until the spoke is paired again.
    pub spoke_node: Option<String>,
    /// Unknown fields from the file, written back after the known ones (the TS keeps the parsed object).
    pub extra: Map<String, Value>,
}

/// Optional settings for [`PairingStore::pair`].
#[derive(Debug, Clone, Default)]
pub struct PairOptions {
    /// Remote-control policy; must pass [`is_remote_policy`].
    pub remote: Option<RemotePolicy>,
    /// Live lane cap; must pass [`is_lane_count`].
    pub max_lanes: Option<i64>,
    /// Spoke node to pin to; must pass [`is_spoke_node`].
    pub spoke_node: Option<String>,
    /// Mint a watch-only pairing.
    pub read_only: bool,
}

/// A freshly minted pairing together with its one-time clear token.
pub struct Paired {
    /// The stored pairing.
    pub pairing: Pairing,
    /// The bearer token, `lucidctl_<id>_<secret>`; shown once, only its hash is kept.
    pub token: String,
}

impl std::fmt::Debug for Paired {
    /// Redacts the token so it never lands in logs.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Paired")
            .field("pairing", &self.pairing)
            .field("token", &"<redacted>")
            .finish()
    }
}

/// The pairing store backed by one JSON file.
#[derive(Debug)]
pub struct PairingStore {
    file: PathBuf,
    pairings: Vec<Pairing>,
    broken: Option<String>,
}

/// `f` as a `u32` when it is an integer from `lo` to `hi` (JSON `2.0` counts, as in JS).
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "f is checked integral and within lo..=hi first, so the f64 to u32 cast is exact; no TryFrom exists for floats"
)]
fn int_in(f: f64, lo: u32, hi: u32) -> Option<u32> {
    (f.fract() == 0.0 && (f64::from(lo)..=f64::from(hi)).contains(&f)).then_some(f as u32)
}

// ---- JSON shapes -------------------------------------------------------------------------------

/// A JS safe integer that is also non-negative (JSON `2.0` counts, as in JS).
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "2^53 - 1 is exact in f64, and f is checked integral and within 0..=2^53 - 1, so both casts are exact"
)]
fn safe_uint(v: &Value) -> Option<u64> {
    let f = v.as_f64()?;
    (f.fract() == 0.0 && (0.0..=MAX_SAFE_INTEGER as f64).contains(&f)).then_some(f as u64)
}

fn remote_from_json(v: &Value) -> Option<RemotePolicy> {
    let o = v.as_object()?;
    let root = o.get("root")?.as_str()?.to_string();
    let approval_hours = int_in(o.get("approvalHours")?.as_f64()?, 1, 24)?;
    let off_task = o.get("offTask")?.as_bool()?;
    let crl = o.get("crl")?.as_object()?;
    let serials = crl
        .get("serials")?
        .as_array()?
        .iter()
        .map(|s| s.as_str().map(str::to_string))
        .collect::<Option<Vec<_>>>()?;
    let next_update = match crl.get("nextUpdate") {
        None => None,
        Some(n) => Some(safe_uint(n)?),
    };
    let presence_required = match o.get("presence") {
        None => false,
        Some(Value::String(s)) if s == "required" => true,
        Some(_) => return None,
    };
    let policy = RemotePolicy {
        root,
        approval_hours,
        off_task,
        crl: Crl {
            version: safe_uint(crl.get("version")?)?,
            serials,
            next_update,
            extra: unknown(crl, &["version", "serials", "nextUpdate"]),
        },
        presence_required,
        extra: unknown(o, &["root", "approvalHours", "offTask", "crl", "presence"]),
    };
    is_remote_policy(&policy).then_some(policy)
}

/// The entries of `o` whose keys are not in `known`.
fn unknown(o: &Map<String, Value>, known: &[&str]) -> Map<String, Value> {
    o.iter()
        .filter(|(k, _)| !known.contains(&k.as_str()))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

fn remote_to_json(r: &RemotePolicy) -> Value {
    let mut crl = r.crl.extra.clone();
    crl.insert("version".into(), json!(r.crl.version));
    crl.insert("serials".into(), json!(r.crl.serials));
    if let Some(n) = r.crl.next_update {
        crl.insert("nextUpdate".into(), json!(n));
    }
    let mut m = r.extra.clone();
    m.insert("root".into(), json!(r.root));
    m.insert("approvalHours".into(), json!(r.approval_hours));
    m.insert("offTask".into(), json!(r.off_task));
    m.insert("crl".into(), Value::Object(crl));
    if r.presence_required {
        m.insert("presence".into(), json!("required"));
    }
    Value::Object(m)
}

const PAIRING_KNOWN: [&str; 10] = [
    "id",
    "name",
    "workspace",
    "hash",
    "createdAt",
    "lanes",
    "readOnly",
    "remote",
    "maxLanes",
    "spokeNode",
];

fn pairing_from_json(v: &Value) -> Option<Pairing> {
    let obj = v.as_object()?;
    let text = |k: &str| obj.get(k)?.as_str().map(str::to_string);
    let lanes = obj
        .get("lanes")?
        .as_array()?
        .iter()
        .map(|l| l.as_str().map(str::to_string))
        .collect::<Option<Vec<_>>>()?;
    let read_only = match obj.get("readOnly") {
        None => false,
        Some(b) => b.as_bool()?,
    };
    let remote = match obj.get("remote") {
        None => None,
        Some(r) => Some(remote_from_json(r)?),
    };
    let max_lanes = match obj.get("maxLanes") {
        None => None,
        Some(n) => Some(int_in(
            n.as_f64()?,
            1,
            u32::try_from(PAIRING_LANES_MAX).expect("PAIRING_LANES_MAX is 8"),
        )?),
    };
    let spoke_node = match obj.get("spokeNode") {
        None => None,
        Some(n) => Some(n.as_str().filter(|s| is_spoke_node(s))?.to_string()),
    };
    Some(Pairing {
        id: text("id")?,
        name: text("name")?,
        workspace: text("workspace")?,
        hash: text("hash")?,
        created_at: text("createdAt")?,
        lanes,
        read_only,
        remote,
        max_lanes,
        spoke_node,
        extra: unknown(obj, &PAIRING_KNOWN),
    })
}

fn pairing_to_json(p: &Pairing) -> Value {
    let mut m = Map::new();
    m.insert("id".into(), json!(p.id));
    m.insert("name".into(), json!(p.name));
    m.insert("workspace".into(), json!(p.workspace));
    m.insert("hash".into(), json!(p.hash));
    m.insert("createdAt".into(), json!(p.created_at));
    m.insert("lanes".into(), json!(p.lanes));
    if p.read_only {
        m.insert("readOnly".into(), json!(true));
    }
    if let Some(r) = &p.remote {
        m.insert("remote".into(), remote_to_json(r));
    }
    if let Some(n) = p.max_lanes {
        m.insert("maxLanes".into(), json!(n));
    }
    if let Some(n) = &p.spoke_node {
        m.insert("spokeNode".into(), json!(n));
    }
    for (k, v) in &p.extra {
        m.insert(k.clone(), v.clone());
    }
    Value::Object(m)
}

// ---- token + hashing ---------------------------------------------------------------------------

/// `^lucidctl_([0-9a-f]{16})_[A-Za-z0-9_-]{43}$`: the 16 hex id, or `None`.
fn token_id(token: &str) -> Option<&str> {
    let rest = token.strip_prefix("lucidctl_")?;
    let (id, secret) = rest.split_at_checked(16)?;
    let secret = secret.strip_prefix('_')?;
    (is_lower_hex(id)
        && secret.len() == 43
        && secret
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'))
    .then_some(id)
}

fn random_bytes<const N: usize>() -> Result<[u8; N], String> {
    let mut b = [0u8; N];
    getrandom::getrandom(&mut b).map_err(|e| e.to_string())?;
    Ok(b)
}

fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut out, b| {
            write!(out, "{b:02x}").expect("writing to a String cannot fail");
            out
        })
}

/// Argon2id with Bun.password's defaults (64 MiB, 2 passes, 1 lane), PHC string output.
fn hash_token(token: &str) -> Result<String, String> {
    let params = Params::new(65_536, 2, 1, None).map_err(|e| e.to_string())?;
    let salt = SaltString::encode_b64(&random_bytes::<16>()?).map_err(|e| e.to_string())?;
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password(token.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| e.to_string())
}

fn verify_token(token: &str, hash: &str) -> bool {
    PasswordHash::new(hash).is_ok_and(|h| {
        Argon2::default()
            .verify_password(token.as_bytes(), &h)
            .is_ok()
    })
}

// ---- store -------------------------------------------------------------------------------------

/// True when the nearest existing ancestor of `file` is a directory, or none exists. A regular file
/// there, or an ancestor that cannot be inspected, is not an absent store.
fn is_absent(file: &Path) -> bool {
    for dir in file.ancestors().skip(1) {
        match std::fs::metadata(dir) {
            Ok(m) => return m.is_dir(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return false,
        }
    }
    true
}

impl PairingStore {
    /// Never fails: an unreadable or malformed file sets [`broken`](Self::broken), a missing one is empty.
    pub fn open(file: &Path) -> Self {
        let mut store = Self {
            file: file.to_path_buf(),
            pairings: Vec::new(),
            broken: None,
        };
        let raw = match std::fs::read(file) {
            Ok(b) => String::from_utf8_lossy(&b).into_owned(),
            Err(e) => {
                // Windows reports a path under a regular file as NotFound, so that alone is not
                // proof of "no pairings yet".
                if e.kind() != std::io::ErrorKind::NotFound || !is_absent(file) {
                    store.broken = Some(format!("pairing store unreadable: {e}"));
                }
                return store;
            }
        };
        let parsed = lucid_base::json::parse(&raw).ok().and_then(|v| {
            v.get("pairings")?
                .as_array()?
                .iter()
                .map(pairing_from_json)
                .collect::<Option<Vec<_>>>()
        });
        match parsed {
            Some(p) => store.pairings = p,
            None => store.broken = Some("pairing store is malformed".into()),
        }
        store
    }

    /// Why the store refuses everything (an unreadable or malformed file), or `None`.
    pub fn broken(&self) -> Option<&str> {
        self.broken.as_deref()
    }

    /// Mint a pairing and its token. The token is returned once and never stored in the clear.
    ///
    /// # Errors
    ///
    /// Returns the reason when the store is broken, the name is invalid or taken, an option fails its
    /// check, the OS random source or Argon2id hashing fails, or the file cannot be written.
    pub fn pair(
        &mut self,
        name: &str,
        workspace: &str,
        opts: PairOptions,
    ) -> Result<Paired, String> {
        if let Some(b) = &self.broken {
            return Err(b.clone());
        }
        if !is_pairing_name(name) {
            return Err("invalid pairing name".into());
        }
        if self.pairings.iter().any(|p| p.name == name) {
            return Err("a pairing with that name exists".into());
        }
        if opts.remote.as_ref().is_some_and(|r| !is_remote_policy(r)) {
            return Err("invalid remote policy".into());
        }
        if opts.max_lanes.is_some_and(|n| !is_lane_count(n)) {
            return Err(format!(
                "maxLanes must be an integer from 1 to {PAIRING_LANES_MAX}"
            ));
        }
        if opts
            .spoke_node
            .as_deref()
            .is_some_and(|n| !is_spoke_node(n))
        {
            return Err("spokeNode must be n_ and 32 hex".into());
        }
        let id = hex(&random_bytes::<8>()?);
        let token = format!(
            "lucidctl_{id}_{}",
            URL_SAFE_NO_PAD.encode(random_bytes::<32>()?)
        );
        let pairing = Pairing {
            hash: hash_token(&token)?,
            created_at: iso_from_ms(system_clock()()).unwrap_or_default(),
            id,
            name: name.into(),
            workspace: workspace.into(),
            lanes: Vec::new(),
            read_only: opts.read_only,
            remote: opts.remote,
            // Validated by `is_lane_count` above, so 1..=8 always fits.
            max_lanes: opts.max_lanes.and_then(|n| u32::try_from(n).ok()),
            spoke_node: opts.spoke_node,
            extra: Map::new(),
        };
        self.pairings.push(pairing.clone());
        self.save().map_err(|e| e.to_string())?;
        Ok(Paired { pairing, token })
    }

    /// Revoke by name. The lanes it spawned stay.
    ///
    /// # Errors
    ///
    /// Returns the I/O error text when the updated file cannot be written.
    pub fn unpair(&mut self, name: &str) -> Result<Option<Pairing>, String> {
        if self.broken.is_some() {
            return Ok(None);
        }
        let Some(i) = self.pairings.iter().position(|p| p.name == name) else {
            return Ok(None);
        };
        let gone = self.pairings.remove(i);
        self.save().map_err(|e| e.to_string())?;
        Ok(Some(gone))
    }

    /// The live pairing a header token belongs to. Malformed, unknown, revoked or broken: `None`.
    pub fn verify(&self, token: Option<&str>) -> Option<Pairing> {
        let token = token.filter(|t| !t.is_empty())?;
        if self.broken.is_some() {
            return None;
        }
        let id = token_id(token)?;
        let p = self.pairings.iter().find(|p| p.id == id)?;
        verify_token(token, &p.hash).then(|| p.clone())
    }

    /// Record that `pairing_id` spawned `lane_id`; an unknown pairing id is ignored.
    ///
    /// # Errors
    ///
    /// Returns the I/O error text when the updated file cannot be written.
    pub fn add_lane(&mut self, pairing_id: &str, lane_id: &str) -> Result<(), String> {
        if let Some(p) = self.pairings.iter_mut().find(|p| p.id == pairing_id) {
            p.lanes.push(lane_id.into());
            self.save().map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// A closed lane is no longer this pairing's.
    ///
    /// # Errors
    ///
    /// Returns the I/O error text when the updated file cannot be written.
    pub fn remove_lane(&mut self, pairing_id: &str, lane_id: &str) -> Result<(), String> {
        let Some(p) = self.pairings.iter_mut().find(|p| p.id == pairing_id) else {
            return Ok(());
        };
        if !p.lanes.iter().any(|l| l == lane_id) {
            return Ok(());
        }
        p.lanes.retain(|l| l != lane_id);
        self.save().map_err(|e| e.to_string())
    }

    /// At boot, keep only the lane ids that came back.
    ///
    /// # Errors
    ///
    /// Returns the I/O error text when the updated file cannot be written.
    pub fn retain_lanes(&mut self, keep: &HashSet<String>) -> Result<(), String> {
        if self.broken.is_some() {
            return Ok(());
        }
        let mut changed = false;
        for p in &mut self.pairings {
            let before = p.lanes.len();
            p.lanes.retain(|l| keep.contains(l));
            changed |= p.lanes.len() != before;
        }
        if changed {
            self.save().map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// The pairing with id `pairing_id`, whatever the store's broken state.
    pub fn by_id(&self, pairing_id: &str) -> Option<&Pairing> {
        self.pairings.iter().find(|p| p.id == pairing_id)
    }

    /// The pairing that owns `lane_id`, if any.
    pub fn pairing_for_lane(&self, lane_id: &str) -> Option<&Pairing> {
        self.pairings
            .iter()
            .find(|p| p.lanes.iter().any(|l| l == lane_id))
    }

    /// Record a newer CRL for a remote pairing. An older or equal version changes nothing, and neither
    /// does a list without `next_update` once one with it is held.
    ///
    /// # Errors
    ///
    /// Returns the I/O error text when the updated file cannot be written.
    pub fn advance_crl(&mut self, pairing_id: &str, crl: &Crl) -> Result<(), String> {
        let Some(p) = self.pairings.iter_mut().find(|p| p.id == pairing_id) else {
            return Ok(());
        };
        let Some(r) = p.remote.as_mut() else {
            return Ok(());
        };
        if crl.version <= r.crl.version
            || (r.crl.next_update.is_some() && crl.next_update.is_none())
        {
            return Ok(());
        }
        r.crl = crl.clone();
        self.save().map_err(|e| e.to_string())
    }

    fn save(&self) -> std::io::Result<()> {
        if let Some(dir) = self.file.parent().filter(|d| !d.as_os_str().is_empty()) {
            let mut b = std::fs::DirBuilder::new();
            b.recursive(true);
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
            b.create(dir)?;
        }
        let mut tmp = self.file.clone().into_os_string();
        tmp.push(format!(".tmp-{}", std::process::id()));
        let tmp = PathBuf::from(tmp);
        let doc =
            json!({ "pairings": self.pairings.iter().map(pairing_to_json).collect::<Vec<_>>() });
        let mut text = serde_json::to_string_pretty(&doc).map_err(std::io::Error::other)?;
        text.push('\n');
        let mut opts = std::fs::OpenOptions::new();
        // Never into what an earlier run left under this name: its rights, or where a link there points, would stay.
        let _ = std::fs::remove_file(&tmp); // none there is the rule
        opts.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
        opts.open(&tmp)?.write_all(text.as_bytes())?;
        std::fs::rename(&tmp, &self.file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The Windows read error for these paths is NotFound; this runs the check on every OS.
    #[test]
    fn is_absent_rejects_a_regular_file_ancestor() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        assert!(is_absent(&root.join("no-such-dir").join("p.json")));
        assert!(!is_absent(&root.join("Cargo.toml").join("p.json")));
        assert!(!is_absent(
            &root.join("Cargo.toml").join("sub").join("p.json")
        ));
    }
}
