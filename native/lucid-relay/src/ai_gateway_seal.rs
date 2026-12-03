// Contract AI-1 revision 6 R6.2 and R6.5 for the AI gateway: the seal key (`lucid-relay ai seal-key`, kept in
// `<state_dir>/seal.key`, owner-only, never logged) and the gateway side of the sealed relay path. Phones (and a Hub
// whose direct connection fails) send `{"v", "gateway", "eph", "nonce", "ct"}` to the relay; the gateway polls
// `GET /v1/ai/sealed/next` over its app identity, derives the keys (ECDH P-384, HKDF-SHA-384 with
// info lp("lucid-meet-ai-seal-v1", eph SPKI, seal SPKI, gateway principal), 64 bytes: k_req then k_resp), opens
// `ct` (AES-256-GCM, aad lp("lucid-meet-ai-seal-req-v1", the relay's `from`)), checks the inner request exactly as
// mutual TLS checks a device (chain to the org CA, a current CRL, kind person, the principal's domain in the
// policy), that the certificate's principal is `from`, the device's ECDSA signature and the time, then answers it
// through the same handler as the direct route and posts the sealed answer (aad lp("lucid-meet-ai-seal-resp-v1",
// request nonce)). A request that does not decrypt is dropped at once (`{"id", "drop": true}`); any later failure
// is a sealed 403 `policy`.
//
// Security review of R6.5: the time is at most 10 minutes old and 2 minutes ahead; each accepted ephemeral key is
// remembered (SHA-256 of its SubjectPublicKeyInfo, until `ts` + 10 minutes, in `<state_dir>/sealed-seen.json`
// written before the request is handled) so no sealed request runs twice (F1); seal.key is owner-only (0600 on unix,
// on Windows inheritance removed and only the gateway's account and Administrators granted) and refused at start
// when others can read it (F2); every answer's plaintext is padded (1024 bytes for a refusal, a multiple of 4096
// for a 200) so its size tells nothing (F3); at most 4 sealed requests per person and 64 in all run at once (F4);
// the relay's `from` is logged only when it has a principal's shape (F8).

use crate::ai_gateway::{self as gateway, Gateway};
use crate::ai_gateway_ask::{self as ask, Refusal};
use crate::ai_gateway_policy::Pair;
use crate::codec::{lower_hex_ok, now_ms, sha256_hex};
use crate::meet::{log_info, log_warn, Identity};
use crate::meet_json::{b64, b64_strict};
use crate::meet_org_policy::{canonical_json, lp};
use crate::meet_x509::Cert;
use aws_lc_rs::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM};
use aws_lc_rs::agreement::{self, PrivateKey, UnparsedPublicKey, ECDH_P384};
use aws_lc_rs::encoding::{AsDer, Pkcs8V1Der};
use aws_lc_rs::error::Unspecified;
use aws_lc_rs::hkdf::{KeyType, Salt, HKDF_SHA384};
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

pub const SEAL_INFO: &str = "lucid-meet-ai-seal-v1";
pub const REQ_AAD: &str = "lucid-meet-ai-seal-req-v1";
pub const RESP_AAD: &str = "lucid-meet-ai-seal-resp-v1";
pub const SIG_DOMAIN: &str = "lucid-meet-ai-sealsig-v1";
/// The seal key's file in the state folder (PKCS #8 PEM, owner-only).
pub const KEY_FILE: &str = "seal.key";
/// A sealed request's `ts` may be at most this old.
pub const SKEW_MS: i64 = 10 * 60 * 1000;
/// ... and at most this far ahead of the gateway's clock.
pub const AHEAD_MS: i64 = 2 * 60 * 1000;
/// The replay guard's file in the state folder.
pub const SEEN_FILE: &str = "sealed-seen.json";
/// The replay guard holds at most this many ephemeral keys (each for at most 12 minutes).
pub const SEEN_MAX: usize = 20_000;
/// Sealed requests at once: per person, and in all.
pub const PER_PERSON: usize = 4;
pub const IN_FLIGHT: usize = 64;
/// The plaintext of a refusal is exactly this long; of a 200, a multiple of `PAD_OK`.
pub const PAD_REFUSAL: usize = 1024;
pub const PAD_OK: usize = 4096;
/// The relay holds a `next` poll at most 25 s.
const WAIT_S: u32 = 25;
const BACKOFF_MIN: Duration = Duration::from_secs(1);
const BACKOFF_MAX: Duration = Duration::from_secs(60);
/// A device chain has at most this many certificates.
const CHAIN_MAX: usize = 8;
const INNER_KEYS: [&str; 6] = ["body", "chain", "path", "sig", "ts", "v"];
/// SubjectPublicKeyInfo DER of a P-384 key up to its uncompressed point (id-ecPublicKey, secp384r1): 120 bytes in all.
const P384_SPKI_PREFIX: [u8; 23] = [0x30, 0x76, 0x30, 0x10, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x05, 0x2b, 0x81, 0x04, 0x00, 0x22, 0x03, 0x62, 0x00];
const P384_POINT_LEN: usize = 97;

pub const UNREADABLE: &str = "the sealed request does not read";
pub const BAD_CHAIN: &str = "the sealed request's device certificate is not valid for this organization";
pub const NOT_FROM: &str = "the sealed request's certificate is not its sender's";
pub const BAD_SIG: &str = "the sealed request's signature does not verify";
pub const STALE: &str = "the sealed request's time is more than 10 minutes old or more than 2 minutes ahead of the gateway's";
pub const REPLAYED_SEAL: &str = "that sealed request was already used";
pub const SEEN_FULL: &str = "the gateway is answering too many sealed requests to remember them all; try again soon";
pub const SEEN_UNKEPT: &str = "the gateway could not keep a record of this sealed request; try again soon";

// ── keys ─────────────────────────────────────────────────────────────────────────────────────────────────────

/// The uncompressed point of a P-384 SubjectPublicKeyInfo DER (exactly 120 bytes), None for anything else.
pub fn p384_point(spki: &[u8]) -> Option<&[u8]> {
    let point = spki.strip_prefix(&P384_SPKI_PREFIX[..])?;
    (point.len() == P384_POINT_LEN && point[0] == 0x04).then_some(point)
}

/// The SubjectPublicKeyInfo DER of a P-384 uncompressed point.
pub fn p384_spki(point: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(P384_SPKI_PREFIX.len() + point.len());
    out.extend_from_slice(&P384_SPKI_PREFIX);
    out.extend_from_slice(point);
    out
}

/// ECDH P-384 of a private key with the peer's SubjectPublicKeyInfo DER: the shared x coordinate (48 bytes).
pub fn shared_secret(private: &PrivateKey, peer_spki: &[u8]) -> Option<Vec<u8>> {
    let point = p384_point(peer_spki)?;
    agreement::agree(private, UnparsedPublicKey::new(&ECDH_P384, point), Unspecified, |s| Ok(s.to_vec())).ok()
}

struct Okm64;

impl KeyType for Okm64 {
    fn len(&self) -> usize {
        64
    }
}

/// `info` of the key derivation: lp(SEAL_INFO, eph SPKI DER, seal SPKI DER, gateway principal).
pub fn hkdf_info(eph_spki: &[u8], seal_spki: &[u8], gateway: &str) -> Vec<u8> {
    lp(&[SEAL_INFO.as_bytes(), eph_spki, seal_spki, gateway.as_bytes()])
}

/// HKDF-SHA-384 (salt 32 zero bytes) of the shared secret: 64 bytes, `k_req` then `k_resp`.
pub fn okm(shared: &[u8], eph_spki: &[u8], seal_spki: &[u8], gateway: &str) -> Option<[u8; 64]> {
    let info = hkdf_info(eph_spki, seal_spki, gateway);
    let mut out = [0u8; 64];
    Salt::new(HKDF_SHA384, &[0u8; 32]).extract(shared).expand(&[info.as_slice()], Okm64).ok()?.fill(&mut out).ok()?;
    Some(out)
}

/// `(k_req, k_resp)` of an `okm`.
pub fn split(okm: &[u8; 64]) -> ([u8; 32], [u8; 32]) {
    let (mut req, mut resp) = ([0u8; 32], [0u8; 32]);
    req.copy_from_slice(&okm[..32]);
    resp.copy_from_slice(&okm[32..]);
    (req, resp)
}

fn aes_key(key: &[u8; 32]) -> Option<LessSafeKey> {
    UnboundKey::new(&AES_256_GCM, key).ok().map(LessSafeKey::new)
}

/// AES-256-GCM: the ciphertext with its 16-byte tag appended.
pub fn aes_seal(key: &[u8; 32], nonce: &[u8; 12], aad: &[u8], plain: &[u8]) -> Option<Vec<u8>> {
    let mut buf = plain.to_vec();
    aes_key(key)?.seal_in_place_append_tag(Nonce::assume_unique_for_key(*nonce), Aad::from(aad), &mut buf).ok()?;
    Some(buf)
}

/// AES-256-GCM open: None when the tag does not verify.
pub fn aes_open(key: &[u8; 32], nonce: &[u8; 12], aad: &[u8], ct: &[u8]) -> Option<Vec<u8>> {
    let mut buf = ct.to_vec();
    let plain = aes_key(key)?.open_in_place(Nonce::assume_unique_for_key(*nonce), Aad::from(aad), &mut buf).ok()?;
    Some(plain.to_vec())
}

/// The bytes the device signs: lp(SIG_DOMAIN, gateway principal, eph SPKI DER, path, canonical JSON of the body)
/// followed by `ts` as an 8-byte big-endian integer.
pub fn sig_input(gateway: &str, eph_spki: &[u8], path: &str, body_canonical: &[u8], ts: i64) -> Vec<u8> {
    let mut out = lp(&[SIG_DOMAIN.as_bytes(), gateway.as_bytes(), eph_spki, path.as_bytes(), body_canonical]);
    out.extend_from_slice(&(ts as u64).to_be_bytes());
    out
}

/// The gateway's P-384 seal key (separate from its TLS key).
pub struct SealKey {
    key: PrivateKey,
    spki: Vec<u8>,
}

fn pem(label: &str, der: &[u8]) -> String {
    let b = b64(der);
    let lines: Vec<&str> = b.as_bytes().chunks(64).map(|c| std::str::from_utf8(c).unwrap_or_default()).collect();
    format!("-----BEGIN {label}-----\n{}\n-----END {label}-----\n", lines.join("\n"))
}

// ── the key at rest (F2) ─────────────────────────────────────────────────────────────────────────────────────

/// The account running the gateway, lower case (`whoami`).
#[cfg(windows)]
fn whoami() -> Option<String> {
    let out = std::process::Command::new("whoami").stdin(std::process::Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_ascii_lowercase()).filter(|w| !w.is_empty())
}

/// The principals `icacls` lists for one file, lower case.
#[cfg(windows)]
fn icacls_principals(text: &str, path: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.strip_prefix(path).unwrap_or(line).trim();
        if let Some((who, _)) = line.split_once(":(") {
            out.push(who.trim().to_ascii_lowercase());
        }
    }
    out
}

/// Windows: inheritance removed, full control for the gateway's account and Administrators only.
#[cfg(windows)]
fn restrict(path: &Path) -> Result<(), String> {
    let me = whoami().ok_or("the gateway's account could not be read")?;
    let out = std::process::Command::new("icacls")
        .arg(path)
        .arg("/inheritance:r")
        .arg("/grant:r")
        .arg(format!("{me}:(F)"))
        .arg("*S-1-5-32-544:(F)")
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err("its access could not be limited to the gateway's account and Administrators".into());
    }
    Ok(())
}

/// Err (the reason) when anyone but the gateway's account may read the file: on unix, another owner or any group
/// or other bit; on Windows, any entry but the gateway's account and Administrators.
fn owner_only(path: &Path) -> Result<(), &'static str> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let m = std::fs::metadata(path).map_err(|_| "unreadable")?;
        // SAFETY: geteuid has no preconditions and cannot fail.
        if m.uid() != unsafe { libc::geteuid() } {
            return Err("another account owns it");
        }
        if m.mode() & 0o077 != 0 {
            return Err("its group or others may read it");
        }
    }
    #[cfg(windows)]
    {
        let me = whoami().ok_or("the gateway's account could not be read")?;
        let out = std::process::Command::new("icacls").arg(path).stdin(std::process::Stdio::null()).output().map_err(|_| "its access could not be read")?;
        let names = icacls_principals(&String::from_utf8_lossy(&out.stdout), &path.display().to_string());
        let allowed = |n: &str| n == me || n == "builtin\\administrators" || n == "*s-1-5-32-544";
        if names.is_empty() || !names.iter().all(|n| allowed(n)) {
            return Err("accounts other than the gateway's and Administrators may read it");
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = path;
    }
    Ok(())
}

/// Write the key atomically: a new temporary file in the same folder, made owner-only before any byte of the key
/// is written (0600 on unix; the Windows access of `restrict`), fsynced, renamed over `path`, the folder fsynced.
fn write_key(path: &Path, data: &[u8]) -> Result<(), String> {
    let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let tmp = dir.join(format!("{}{KEY_FILE}-{}-{}", crate::connector_seal::TMP_PREFIX, std::process::id(), crate::meet_json::token_hex(6)));
    let written = (|| -> Result<(), String> {
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        let mut f = o.open(&tmp).map_err(|e| e.to_string())?;
        #[cfg(windows)]
        restrict(&tmp)?;
        f.write_all(data).and_then(|_| f.sync_all()).map_err(|e| e.to_string())
    })();
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    crate::connector_seal::sync_dir(dir).map_err(|e| e.to_string())
}

impl SealKey {
    fn of(key: PrivateKey) -> Result<SealKey, String> {
        let public = key.compute_public_key().map_err(|_| "the seal key has no public key")?;
        let spki = p384_spki(public.as_ref());
        if p384_point(&spki).is_none() {
            return Err("the seal key is not a P-384 key".into());
        }
        Ok(SealKey { key, spki })
    }

    /// A key from its private scalar (48 bytes, big-endian).
    pub fn from_scalar(scalar: &[u8]) -> Result<SealKey, String> {
        SealKey::of(PrivateKey::from_private_key(&ECDH_P384, scalar).map_err(|_| "the seal key is not a P-384 key")?)
    }

    pub fn path(state_dir: &Path) -> PathBuf {
        state_dir.join(KEY_FILE)
    }

    /// The key in `<state_dir>/seal.key`; None when there is none. A key file anyone but the gateway's account (and
    /// Administrators on Windows) may read is refused (F2).
    pub fn load(state_dir: &Path) -> Result<Option<SealKey>, String> {
        let path = SealKey::path(state_dir);
        match std::fs::symlink_metadata(&path) {
            Ok(m) if !m.is_file() => return Err(format!("the seal key {} is not a regular file", path.display())),
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("cannot read the seal key {}: {e}", path.display())),
        }
        if let Err(why) = owner_only(&path) {
            return Err(format!("the seal key {} is refused: {why}; limit it to the gateway's account (and Administrators on Windows) or make a new one", path.display()));
        }
        let data = std::fs::read(&path).map_err(|e| format!("cannot read the seal key {}: {e}", path.display()))?;
        let der = crate::meet_x509::pem_blocks(&data, "PRIVATE KEY").into_iter().next().map(|(_, d)| d).ok_or_else(|| format!("the seal key {} holds no key", path.display()))?;
        let key = PrivateKey::from_private_key_der(&ECDH_P384, &der).map_err(|_| format!("the seal key {} is not a P-384 key", path.display()))?;
        SealKey::of(key).map(Some)
    }

    /// R6.2: the key in the state folder, made (and written atomically, owner-only) when there is none.
    pub fn make_or_load(state_dir: &Path) -> Result<SealKey, String> {
        if let Some(k) = SealKey::load(state_dir)? {
            return Ok(k);
        }
        let key = PrivateKey::generate(&ECDH_P384).map_err(|_| "cannot make a seal key")?;
        let der: Pkcs8V1Der = key.as_der().map_err(|_| "cannot encode the seal key")?;
        let pkcs8: &[u8] = (*der).as_ref();
        let path = SealKey::path(state_dir);
        write_key(&path, pem("PRIVATE KEY", pkcs8).as_bytes()).map_err(|e| format!("cannot keep the seal key {}: {e}", path.display()))?;
        let made = SealKey::of(key)?;
        log_info(&format!("ai_seal_key_made seal_sha256={}", crate::codec::sha256_hex(&made.spki)));
        Ok(made)
    }

    /// The SubjectPublicKeyInfo DER (120 bytes).
    pub fn spki(&self) -> &[u8] {
        &self.spki
    }

    /// The AI map's `seal` value: standard padded base64 of the SubjectPublicKeyInfo DER.
    pub fn seal_value(&self) -> String {
        b64(&self.spki)
    }

    /// `(k_req, k_resp)` for a request with this ephemeral key to `gateway`.
    pub fn keys(&self, eph_spki: &[u8], gateway: &str) -> Option<([u8; 32], [u8; 32])> {
        let shared = shared_secret(&self.key, eph_spki)?;
        okm(&shared, eph_spki, &self.spki, gateway).map(|o| split(&o))
    }

    #[cfg(test)]
    pub(crate) fn shared(&self, eph_spki: &[u8]) -> Option<Vec<u8>> {
        shared_secret(&self.key, eph_spki)
    }
}

pub const SEAL_MISSING: &str = "the pinned AI map gives this gateway no seal key, so phones cannot reach it through the relay; set its Seal key in the Admin Console to the value `lucid-relay ai seal-key` prints";
pub const SEAL_DIFFERS: &str = "the pinned AI map's seal key for this gateway is not the one in seal.key, so phones cannot reach it through the relay; set its Seal key in the Admin Console to the value `lucid-relay ai seal-key` prints";

/// R6.2: whether the pinned map's `seal` for this gateway (principal and device) is this gateway's seal value; the
/// warning when it is missing or differs.
pub fn map_seal_problem(pair: &Pair, me: (&str, &str), seal_value: &str) -> Option<&'static str> {
    match pair.gateway(me.0, me.1).map(|g| g.seal.as_str()) {
        None | Some("") => Some(SEAL_MISSING),
        Some(s) if s != seal_value => Some(SEAL_DIFFERS),
        Some(_) => None,
    }
}

// ── the inner request ────────────────────────────────────────────────────────────────────────────────────────

/// The opened request.
#[derive(Debug)]
pub struct Inner {
    pub path: String,
    pub body: Value,
    pub ts: i64,
    /// DER, the device certificate first.
    pub chain: Vec<Vec<u8>>,
    pub sig: Vec<u8>,
}

/// The inner JSON: exactly `v` 1, `path` one of the person routes, `body` an object, `ts`, `chain` (1 to 8 base64 DER
/// certificates) and `sig` (base64 DER ECDSA).
pub fn parse_inner(plain: &[u8]) -> Result<Inner, &'static str> {
    let v: Value = serde_json::from_slice(plain).map_err(|_| UNREADABLE)?;
    let o = v.as_object().ok_or(UNREADABLE)?;
    if o.len() != INNER_KEYS.len() || !INNER_KEYS.iter().all(|k| o.contains_key(*k)) || o.get("v").and_then(Value::as_i64) != Some(1) {
        return Err(UNREADABLE);
    }
    let path = o.get("path").and_then(Value::as_str).filter(|p| gateway::PERSON_ROUTES.contains(p)).ok_or(UNREADABLE)?;
    let body = o.get("body").filter(|b| b.is_object()).cloned().ok_or(UNREADABLE)?;
    let ts = o.get("ts").and_then(Value::as_i64).ok_or(UNREADABLE)?;
    let list = o.get("chain").and_then(Value::as_array).filter(|a| (1..=CHAIN_MAX).contains(&a.len())).ok_or(UNREADABLE)?;
    let chain = list.iter().map(|c| c.as_str().and_then(b64_strict).filter(|d| !d.is_empty())).collect::<Option<Vec<_>>>().ok_or(UNREADABLE)?;
    let sig = o.get("sig").and_then(Value::as_str).and_then(b64_strict).filter(|s| !s.is_empty()).ok_or(UNREADABLE)?;
    Ok(Inner { path: path.to_string(), body, ts, chain, sig })
}

/// R6.5: what mutual TLS checks (the chain to the org CA with a current CRL, kind person, the principal's domain in
/// the pinned policy), the certificate's principal equal to the relay's `from`, the signature, and the time. Ok is
/// the person, the path and the body's canonical bytes for the route's handler.
pub fn check_inner(gw: &Gateway, inner: &Inner, from: &str, eph_spki: &[u8], now_ms: i64) -> Result<(Identity, Vec<u8>), &'static str> {
    gw.check_device_chain(&inner.chain, now_ms.div_euclid(1000)).map_err(|_| BAD_CHAIN)?;
    let leaf = inner.chain[0].as_slice();
    let who = gateway::person(Some(leaf), &gw.cfg.admin_spki).map_err(|_| gateway::NOT_PERSON)?;
    if who.principal != from {
        return Err(NOT_FROM);
    }
    if !gw.pins.current().is_some_and(|p| p.covers(&who.principal)) {
        return Err(ask::NOT_COVERED);
    }
    let body = canonical_json(&inner.body).map_err(|_| UNREADABLE)?;
    let spki = Cert::from_der(leaf).map(|c| c.spki).ok_or(BAD_CHAIN)?;
    if !crate::meet_x509::ecdsa_sha256_verified(&spki, &sig_input(&gw.me.0, eph_spki, &inner.path, &body, inner.ts), &inner.sig) {
        return Err(BAD_SIG);
    }
    if !ts_fresh(inner.ts, now_ms) {
        return Err(STALE);
    }
    Ok((who, body))
}

/// `ts` at most 10 minutes old and at most 2 minutes ahead (F1).
pub fn ts_fresh(ts: i64, now_ms: i64) -> bool {
    now_ms.saturating_sub(ts) <= SKEW_MS && ts.saturating_sub(now_ms) <= AHEAD_MS
}

/// The relay's `from` has a principal's shape (lower case `local@domain.tld`, at most 254 characters of
/// `a-z 0-9 . _ % + -`); only then is it used or logged (F8).
pub fn principal_ok(p: &str) -> bool {
    let Some((local, domain)) = p.split_once('@') else { return false };
    p.len() <= 254 && !local.is_empty() && domain.contains('.') && !domain.contains('@') && !domain.starts_with('.') && !domain.ends_with('.') && p.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._%+-@".contains(&b))
}

/// The plaintext `{"body", "pad", "status"}` with `pad` spaces to `target` bytes; None when it is already longer.
fn padded(status: u16, body: &Value, target: impl Fn(usize) -> usize) -> Option<Vec<u8>> {
    let bare = canonical_json(&json!({"status": status, "body": body, "pad": ""})).ok()?;
    let want = target(bare.len());
    let n = want.checked_sub(bare.len())?;
    let out = canonical_json(&json!({"status": status, "body": body, "pad": " ".repeat(n)})).ok()?;
    (out.len() == want).then_some(out)
}

/// The sealed answer's plaintext (F3): canonical JSON `{"status", "body", "pad"}`, exactly 1024 bytes for a refusal
/// and a multiple of 4096 bytes for a 200, so the relay cannot tell answers apart by size. A body that cannot be
/// canonical, a 200 larger than 6.1 allows, or a refusal that does not fit answers the 500 of 6.7, as the direct
/// route does.
pub fn answer_plain(status: u16, body: &Value) -> Vec<u8> {
    let made = if status == 200 {
        padded(status, body, |n| n.div_ceil(PAD_OK) * PAD_OK).filter(|b| b.len() <= ask::BODY_OUT_MAX.div_ceil(PAD_OK) * PAD_OK)
    } else {
        padded(status, body, |_| PAD_REFUSAL)
    };
    made.or_else(|| padded(500, &Refusal::failed().body(), |_| PAD_REFUSAL)).unwrap_or_default()
}

/// F1: the ephemeral keys of accepted sealed requests (SHA-256 hex of the SubjectPublicKeyInfo, kept until `ts` +
/// 10 minutes), written to `<state_dir>/sealed-seen.json` before a request is handled so a restart keeps them.
pub struct Seen {
    path: PathBuf,
    m: Mutex<HashMap<String, i64>>,
}

impl Seen {
    /// The guard from its file (none yet: empty); a file that does not read stops the gateway.
    pub fn open(state_dir: &Path) -> Result<Seen, String> {
        let path = state_dir.join(SEEN_FILE);
        let m = match std::fs::read(&path) {
            Ok(d) => serde_json::from_slice::<HashMap<String, i64>>(&d).map_err(|_| format!("{} does not read; the sealed path keeps no replay guard without it", path.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => HashMap::new(),
            Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
        };
        Ok(Seen { path, m: Mutex::new(m) })
    }

    /// Take this ephemeral key once: Err when it was taken before, when the guard is full, or when it cannot be
    /// written (fail closed: the request is not handled).
    pub fn take(&self, eph_spki: &[u8], ts: i64, now_ms: i64) -> Result<(), &'static str> {
        let key = sha256_hex(eph_spki);
        let mut m = self.m.lock();
        m.retain(|_, until| *until >= now_ms);
        if m.contains_key(&key) {
            return Err(REPLAYED_SEAL);
        }
        if m.len() >= SEEN_MAX {
            return Err(SEEN_FULL);
        }
        m.insert(key.clone(), ts + SKEW_MS);
        let data = serde_json::to_vec(&*m).unwrap_or_default();
        if let Err(e) = crate::connector_seal::write_private(&self.path, &data) {
            m.remove(&key);
            log_warn(&format!("ai_sealed_seen_unsaved error={e}"));
            return Err(SEEN_UNKEPT);
        }
        Ok(())
    }
}

/// The gateway's sealed path: its seal key, the replay guard, and the limits on sealed requests at once (F4).
pub struct SealedPath {
    pub key: Arc<SealKey>,
    seen: Seen,
    total: Arc<Semaphore>,
    people: Mutex<HashMap<String, Arc<Semaphore>>>,
}

/// The two places a sealed request holds while it runs.
pub struct Permits {
    _person: OwnedSemaphorePermit,
    _total: OwnedSemaphorePermit,
}

impl SealedPath {
    pub fn open(state_dir: &Path, key: Arc<SealKey>) -> Result<SealedPath, String> {
        Ok(SealedPath { key, seen: Seen::open(state_dir)?, total: Arc::new(Semaphore::new(IN_FLIGHT)), people: Mutex::new(HashMap::new()) })
    }

    /// Wait for a place: first one of the person's 4 (so one person waiting never holds a place of the 64), then
    /// one of the 64.
    pub async fn admit(&self, from: &str) -> Option<Permits> {
        let person = self.people.lock().entry(from.to_string()).or_insert_with(|| Arc::new(Semaphore::new(PER_PERSON))).clone();
        let p = person.acquire_owned().await.ok()?;
        let t = self.total.clone().acquire_owned().await.ok()?;
        Some(Permits { _person: p, _total: t })
    }

    /// Forget the people with nothing running or waiting.
    pub fn forget_idle(&self) {
        self.people.lock().retain(|_, s| Arc::strong_count(s) > 1);
    }

    #[cfg(test)]
    pub(crate) fn people(&self) -> usize {
        self.people.lock().len()
    }
}

/// One relay item `{"id", "from", "device", "eph", "nonce", "ct"}`: the answer to post, `{"id", "nonce", "ct"}`, or
/// `{"id", "drop": true}` when it does not read or decrypt (F5: the relay ends the device's wait at once); None only
/// for an item without a usable `id`.
pub async fn answer_item(gw: &Gateway, path: &SealedPath, item: &Value, now_ms: i64) -> Option<Value> {
    let id = item["id"].as_str().filter(|i| lower_hex_ok(i, 32))?;
    let opened = (|| {
        let from = item["from"].as_str().filter(|f| principal_ok(f))?;
        let eph = item["eph"].as_str().and_then(b64_strict).filter(|e| p384_point(e).is_some())?;
        let nonce: [u8; 12] = item["nonce"].as_str().and_then(b64_strict)?.try_into().ok()?;
        let ct = item["ct"].as_str().and_then(b64_strict)?;
        let (k_req, k_resp) = path.key.keys(&eph, &gw.me.0)?;
        let plain = aes_open(&k_req, &nonce, &lp(&[REQ_AAD.as_bytes(), from.as_bytes()]), &ct)?;
        Some((from, eph, nonce, k_resp, plain))
    })();
    let Some((from, eph, nonce, k_resp, plain)) = opened else {
        log_warn(&format!("ai_sealed_unopened id={id}"));
        return Some(json!({"id": id, "drop": true}));
    };
    let checked = parse_inner(&plain).and_then(|inner| {
        let (who, body) = check_inner(gw, &inner, from, &eph, now_ms)?;
        path.seen.take(&eph, inner.ts, now_ms)?;
        Ok((who, inner.path, body))
    });
    let (status, body) = match checked {
        Ok((who, path, body)) => gw.handle_as(&who, &path, &body).await,
        Err(why) => {
            log_warn(&format!("ai_sealed_refused id={id} from={from} why={why}"));
            let r = Refusal::new(403, "policy", why);
            (r.status, r.body())
        }
    };
    let nonce2: [u8; 12] = crate::meet_json::random_bytes(12).try_into().ok()?;
    let ct2 = aes_seal(&k_resp, &nonce2, &lp(&[RESP_AAD.as_bytes(), &nonce]), &answer_plain(status, &body))?;
    log_info(&format!("ai_sealed id={id} from={from} status={status}"));
    Some(json!({"id": id, "nonce": b64(&nonce2), "ct": b64(&ct2)}))
}

/// The sealed path's loop (only with a seal key): poll the relay, answer each item on a task of its own once it has
/// a place (F4), back off from 1 s to 60 s while the relay fails.
pub async fn run(gw: Arc<Gateway>, path: Arc<SealedPath>) {
    let mut backoff = BACKOFF_MIN;
    loop {
        let relay = gw.relay.clone();
        let next = tokio::task::spawn_blocking(move || relay.sealed_next(WAIT_S)).await.unwrap_or_else(|e| Err(e.to_string()));
        let items = match next {
            Ok(items) => items,
            Err(e) => {
                log_warn(&format!("ai_sealed_poll_failed error={e}"));
                tokio::time::sleep(backoff).await;
                backoff = (backoff * 2).min(BACKOFF_MAX);
                continue;
            }
        };
        backoff = BACKOFF_MIN;
        for item in items {
            let (gw, path) = (gw.clone(), path.clone());
            tokio::spawn(async move {
                // a `from` without a principal's shape is dropped by answer_item; it waits under no person
                let from = item["from"].as_str().filter(|f| principal_ok(f)).unwrap_or_default().to_string();
                let permits = path.admit(&from).await;
                let answer = answer_item(&gw, &path, &item, now_ms()).await;
                drop(permits);
                path.forget_idle();
                let Some(answer) = answer else { return };
                let id = answer["id"].as_str().unwrap_or_default().to_string();
                let relay = gw.relay.clone();
                match tokio::task::spawn_blocking(move || relay.sealed_answer(&answer)).await {
                    Ok(Ok(true)) => {}
                    Ok(Ok(false)) => log_warn(&format!("ai_sealed_answer_dropped id={id}")),
                    Ok(Err(e)) => log_warn(&format!("ai_sealed_answer_failed id={id} error={e}")),
                    Err(e) => log_warn(&format!("ai_sealed_answer_failed id={id} error={e}")),
                }
            });
        }
    }
}

/// The device's side, for tests: seal `inner` to the gateway's seal key as `from` would.
#[cfg(test)]
pub(crate) mod testseal {
    use super::*;

    pub struct Sealed {
        pub eph_spki: Vec<u8>,
        pub nonce: [u8; 12],
        pub k_resp: [u8; 32],
        pub item: Value,
    }

    /// An ephemeral key, the keys, and the relay item (the relay's `id` and `from` included) for the inner request
    /// `inner` makes from the ephemeral key's SubjectPublicKeyInfo (the device signs over it).
    pub fn seal(seal_spki: &[u8], gateway: &str, from: &str, aad_principal: &str, id: &str, inner: impl FnOnce(&[u8]) -> Vec<u8>) -> Sealed {
        let eph = PrivateKey::generate(&ECDH_P384).unwrap();
        let eph_spki = p384_spki(eph.compute_public_key().unwrap().as_ref());
        let shared = shared_secret(&eph, seal_spki).unwrap();
        let (k_req, k_resp) = split(&okm(&shared, &eph_spki, seal_spki, gateway).unwrap());
        let nonce: [u8; 12] = crate::meet_json::random_bytes(12).try_into().unwrap();
        let ct = aes_seal(&k_req, &nonce, &lp(&[REQ_AAD.as_bytes(), aad_principal.as_bytes()]), &inner(&eph_spki)).unwrap();
        let item = json!({"id": id, "from": from, "device": "0123456789abcdef", "eph": b64(&eph_spki), "nonce": b64(&nonce), "ct": b64(&ct)});
        Sealed { eph_spki, nonce, k_resp, item }
    }

    /// The device opening the gateway's answer: `{"status", "body"}`.
    pub fn open_answer(s: &Sealed, answer: &Value) -> Value {
        let nonce2: [u8; 12] = b64_strict(answer["nonce"].as_str().unwrap()).unwrap().try_into().unwrap();
        let plain = aes_open(&s.k_resp, &nonce2, &lp(&[RESP_AAD.as_bytes(), &s.nonce]), &b64_strict(answer["ct"].as_str().unwrap()).unwrap()).unwrap();
        serde_json::from_slice(&plain).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vector() -> Value {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("ai_seal_v1.json");
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    }

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    fn b(v: &Value) -> Vec<u8> {
        b64_strict(v.as_str().unwrap()).unwrap()
    }

    fn hex(v: &Value) -> Vec<u8> {
        unhex(v.as_str().unwrap())
    }

    /// tests/ai_seal_v1.json (a copy of meet-detect tests/vectors/ai_seal_v1.json): the same shared secret from both
    /// sides, the same keys, the request opened to `inner_hex`, the same signed bytes, the device's signature
    /// accepted, and the answer sealed to the same ciphertext.
    #[test]
    fn the_shared_vector_reproduces() {
        let v = vector();
        let gateway = v["gateway"].as_str().unwrap();
        let principal = v["principal"].as_str().unwrap();
        let seal = SealKey::from_scalar(&hex(&v["seal_private_scalar_hex"])).unwrap();
        assert_eq!(seal.spki(), b(&v["seal_spki_b64"]).as_slice());
        assert_eq!(seal.seal_value(), v["seal_spki_b64"].as_str().unwrap());
        let eph_spki = b(&v["eph_spki_b64"]);
        assert_eq!(seal.shared(&eph_spki).unwrap(), hex(&v["shared_hex"]));
        // the device's side gets the same secret
        let eph = PrivateKey::from_private_key(&ECDH_P384, &hex(&v["eph_private_scalar_hex"])).unwrap();
        assert_eq!(p384_spki(eph.compute_public_key().unwrap().as_ref()), eph_spki);
        assert_eq!(shared_secret(&eph, seal.spki()).unwrap(), hex(&v["shared_hex"]));
        assert_eq!(hkdf_info(&eph_spki, seal.spki(), gateway), hex(&v["hkdf_info_hex"]));
        let o = okm(&hex(&v["shared_hex"]), &eph_spki, seal.spki(), gateway).unwrap();
        assert_eq!(o.to_vec(), hex(&v["okm_hex"]));
        let (k_req, k_resp) = seal.keys(&eph_spki, gateway).unwrap();
        assert_eq!((k_req.to_vec(), k_resp.to_vec()), (hex(&v["k_req_hex"]), hex(&v["k_resp_hex"])));

        // the request: aad, ciphertext, opening
        let r = &v["request"];
        let aad = lp(&[REQ_AAD.as_bytes(), principal.as_bytes()]);
        assert_eq!(aad, hex(&r["aad_hex"]));
        let nonce: [u8; 12] = b(&r["nonce_b64"]).try_into().unwrap();
        assert_eq!(aes_seal(&k_req, &nonce, &aad, &hex(&r["inner_hex"])).unwrap(), b(&r["ct_b64"]));
        let inner = aes_open(&k_req, &nonce, &aad, &b(&r["ct_b64"])).unwrap();
        assert_eq!(inner, hex(&r["inner_hex"]));
        // the vector's chain is a placeholder (no certificate), so the inner JSON is read here without parse_inner
        let opened: Value = serde_json::from_slice(&inner).unwrap();
        assert_eq!(canonical_json(&opened).unwrap(), inner, "the inner request is canonical JSON");
        assert_eq!((opened["path"].as_str(), opened["ts"].as_i64(), &opened["body"]), (Some("/v1/ai/task"), r["ts"].as_i64(), &r["body"]));
        assert_eq!(r["wire"]["ct"], r["ct_b64"]);

        // the signed bytes and the device's signature
        let body = canonical_json(&r["body"]).unwrap();
        let signed = sig_input(gateway, &eph_spki, r["path"].as_str().unwrap(), &body, r["ts"].as_i64().unwrap());
        assert_eq!(signed, hex(&r["sig_input_hex"]));
        let sig = b(&opened["sig"]);
        assert_eq!(sig, b(&r["sig_b64"]));
        let device = b(&r["device_spki_b64"]);
        assert!(crate::meet_x509::ecdsa_sha256_verified(&device, &signed, &sig));
        let mut other = signed.clone();
        *other.last_mut().unwrap() ^= 1;
        assert!(!crate::meet_x509::ecdsa_sha256_verified(&device, &other, &sig), "another ts is another message");

        // the answer
        let a = &v["answer"];
        let aad2 = lp(&[RESP_AAD.as_bytes(), &nonce]);
        assert_eq!(aad2, hex(&a["aad_hex"]));
        let plain: Value = serde_json::from_slice(&hex(&a["plain_hex"])).unwrap();
        // the vector's answer predates `pad` (devices ignore it); the gateway's own is the same answer padded
        assert_eq!(canonical_json(&plain).unwrap(), hex(&a["plain_hex"]));
        let ours: Value = serde_json::from_slice(&answer_plain(200, &plain["body"])).unwrap();
        assert_eq!((&ours["status"], &ours["body"]), (&plain["status"], &plain["body"]));
        let nonce2: [u8; 12] = b(&a["nonce_b64"]).try_into().unwrap();
        assert_eq!(aes_seal(&k_resp, &nonce2, &aad2, &hex(&a["plain_hex"])).unwrap(), b(&a["ct_b64"]));
        assert_eq!(aes_open(&k_resp, &nonce2, &aad2, &b(&a["ct_b64"])).unwrap(), hex(&a["plain_hex"]));
    }

    /// The vector's refusals: a relay that names another sender cannot open the request; a time more than 10 minutes
    /// away is refused.
    #[test]
    fn the_vector_refusals_hold() {
        let v = vector();
        let gateway = v["gateway"].as_str().unwrap();
        let seal = SealKey::from_scalar(&hex(&v["seal_private_scalar_hex"])).unwrap();
        let (k_req, _) = seal.keys(&b(&v["eph_spki_b64"]), gateway).unwrap();
        let r = &v["request"];
        let nonce: [u8; 12] = b(&r["nonce_b64"]).try_into().unwrap();
        let wrong = &v["refusals"][0];
        assert_eq!(wrong["expect"], "decryption fails");
        assert!(aes_open(&k_req, &nonce, &lp(&[REQ_AAD.as_bytes(), wrong["principal"].as_str().unwrap().as_bytes()]), &b(&r["ct_b64"])).is_none());
        // another gateway principal derives other keys
        let (k_other, _) = seal.keys(&b(&v["eph_spki_b64"]), "ai2@apps.acme.example").unwrap();
        assert!(aes_open(&k_other, &nonce, &lp(&[REQ_AAD.as_bytes(), b"ann@acme.example"]), &b(&r["ct_b64"])).is_none());
        let skew = v["refusals"][1]["skew_ms"].as_i64().unwrap();
        let ts = r["ts"].as_i64().unwrap();
        assert!(!ts_fresh(ts, ts + skew) && !ts_fresh(ts, ts - skew));
        // at most 10 minutes old, at most 2 minutes ahead
        assert!(ts_fresh(ts, ts + SKEW_MS) && ts_fresh(ts, ts - AHEAD_MS) && ts_fresh(ts, ts));
        assert!(!ts_fresh(ts, ts - AHEAD_MS - 1) && !ts_fresh(ts, ts - (skew - 1)));
    }

    #[test]
    fn only_p384_keys_and_whole_inner_requests_are_taken() {
        let v = vector();
        assert!(p384_point(&b(&v["seal_spki_b64"])).is_some());
        assert!(p384_point(&b(&v["request"]["device_spki_b64"])).is_none(), "a P-256 key is not a seal key");
        let inner = |o: Value| parse_inner(&canonical_json(&o).unwrap());
        let good = json!({"v": 1, "path": "/v1/ai/ask", "body": {}, "ts": 1, "chain": [b64(b"x")], "sig": b64(b"s")});
        assert!(inner(good.clone()).is_ok());
        for (k, bad) in [("path", json!("/v1/ai/admin/cards")), ("body", json!([])), ("chain", json!([])), ("sig", json!("not base64!")), ("v", json!(2))] {
            let mut o = good.clone();
            o[k] = bad;
            assert_eq!(inner(o).unwrap_err(), UNREADABLE, "{k}");
        }
        let mut extra = good;
        extra["more"] = json!(1);
        assert!(inner(extra).is_err());
        assert!(parse_inner(b"not json").is_err());
    }

    /// R6.2: the map's `seal` for this gateway's own entry (principal and device) must be its seal value.
    #[test]
    fn the_map_entry_must_carry_this_seal_value() {
        use crate::ai_gateway_policy::testpairs;
        let me = ("ai@apps.acme.example", "00112233445566ff");
        let with = |seal: Value| {
            let mut m = testpairs::map(1, &[], &[]);
            m["gateways"][0]["seal"] = seal;
            testpairs::pair(&"01".repeat(32), testpairs::policy(1, &["org"], "none", &[], &[]), m)
        };
        let none = testpairs::pair(&"01".repeat(32), testpairs::policy(1, &["org"], "none", &[], &[]), testpairs::map(1, &[], &[]));
        assert_eq!(map_seal_problem(&none, me, "AAAA"), Some(SEAL_MISSING));
        assert_eq!(map_seal_problem(&with(json!("")), me, "AAAA"), Some(SEAL_MISSING));
        assert_eq!(map_seal_problem(&with(json!("BBBB")), me, "AAAA"), Some(SEAL_DIFFERS));
        assert_eq!(map_seal_problem(&with(json!("AAAA")), me, "AAAA"), None);
        assert_eq!(map_seal_problem(&with(json!("AAAA")), (me.0, "ffffffffffffffff"), "AAAA"), Some(SEAL_MISSING), "another device's entry is not ours");
    }

    /// R6.2: `seal-key` makes the key once (owner-only) and gives the same `seal` value every time after.
    #[test]
    fn the_seal_key_is_made_once() {
        let d = crate::meet_tls::testpki::dir("ai-seal-key");
        assert!(SealKey::load(&d).unwrap().is_none());
        let first = SealKey::make_or_load(&d).unwrap();
        let again = SealKey::make_or_load(&d).unwrap();
        assert_eq!(first.seal_value(), again.seal_value());
        assert_eq!(SealKey::load(&d).unwrap().unwrap().seal_value(), first.seal_value());
        assert_eq!(b64_strict(&first.seal_value()).unwrap().len(), 120);
        assert!(p384_point(first.spki()).is_some());
        let text = std::fs::read_to_string(SealKey::path(&d)).unwrap();
        assert!(text.starts_with("-----BEGIN PRIVATE KEY-----\n") && !text.contains(&first.seal_value()));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(SealKey::path(&d)).unwrap().permissions().mode() & 0o777, 0o600);
        }
        // the keys agree with a device sealing to the printed value
        let s = testseal::seal(first.spki(), "ai@apps.acme.example", "ann@acme.example", "ann@acme.example", &"ab".repeat(16), |_| b"{}".to_vec());
        let (_, k_resp) = again.keys(&s.eph_spki, "ai@apps.acme.example").unwrap();
        assert_eq!(k_resp, s.k_resp);
        // a file that is not a key is an error, never replaced
        std::fs::write(SealKey::path(&d), b"junk").unwrap();
        assert!(SealKey::make_or_load(&d).is_err());
    }

    /// F2 on unix: a key file its group or others may read is refused at start.
    #[cfg(unix)]
    #[test]
    fn a_seal_key_others_can_read_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let d = crate::meet_tls::testpki::dir("ai-seal-key-open");
        let made = SealKey::make_or_load(&d).unwrap();
        for mode in [0o640, 0o604, 0o644] {
            std::fs::set_permissions(SealKey::path(&d), std::fs::Permissions::from_mode(mode)).unwrap();
            let e = SealKey::load(&d).err().unwrap();
            assert!(e.contains("its group or others may read it"), "{mode:o}: {e}");
        }
        std::fs::set_permissions(SealKey::path(&d), std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(SealKey::load(&d).unwrap().unwrap().seal_value(), made.seal_value());
    }

    /// F2 on Windows: inheritance is removed and only this account and Administrators are granted; one more entry
    /// (here Users) makes the key refused.
    #[cfg(windows)]
    #[test]
    fn a_seal_key_others_can_read_is_refused() {
        let d = crate::meet_tls::testpki::dir("ai-seal-key-open");
        let made = SealKey::make_or_load(&d).unwrap();
        let path = SealKey::path(&d);
        let out = std::process::Command::new("icacls").arg(&path).output().unwrap();
        let names = icacls_principals(&String::from_utf8_lossy(&out.stdout), &path.display().to_string());
        let me = whoami().unwrap();
        assert!(names.iter().any(|n| *n == me), "{names:?}");
        assert!(names.iter().all(|n| *n == me || n == "builtin\\administrators" || n == "*s-1-5-32-544"), "{names:?}");
        assert_eq!(SealKey::load(&d).unwrap().unwrap().seal_value(), made.seal_value());
        assert!(std::process::Command::new("icacls").arg(&path).arg("/grant").arg("*S-1-5-32-545:(R)").output().unwrap().status.success());
        let e = SealKey::load(&d).err().unwrap();
        assert!(e.contains("accounts other than the gateway's and Administrators may read it"), "{e}");
    }

    /// F3: a refusal's plaintext is exactly 1024 bytes, a 200's a multiple of 4096; both still read as the answer.
    #[test]
    fn answers_are_padded_to_fixed_sizes() {
        for (status, body) in [(403, Refusal::new(403, "policy", STALE).body()), (409, Refusal::new(409, "conflict", "x").body()), (500, Refusal::failed().body())] {
            let p = answer_plain(status, &body);
            assert_eq!(p.len(), PAD_REFUSAL, "{status}");
            let v: Value = serde_json::from_slice(&p).unwrap();
            assert_eq!((v["status"].as_u64(), &v["body"]), (Some(u64::from(status)), &body));
            assert_eq!(canonical_json(&v).unwrap(), p, "the padded answer is canonical JSON");
        }
        for n in [1, 4000, 5000, 60_000] {
            let body = json!({"v": 1, "text": "x".repeat(n)});
            let p = answer_plain(200, &body);
            assert_eq!(p.len() % PAD_OK, 0, "{n}");
            assert!(p.len() >= n && p.len() < n + 2 * PAD_OK);
            assert_eq!(serde_json::from_slice::<Value>(&p).unwrap()["body"], body);
        }
        // a refusal too big for 1024 bytes, or a 200 past 6.1's limit, is the padded 500
        let failed: Value = serde_json::from_slice(&answer_plain(403, &json!({"error": "x".repeat(2000), "code": "policy"}))).unwrap();
        assert_eq!(failed["status"], 500);
        let p = answer_plain(200, &json!({"text": "x".repeat(ask::BODY_OUT_MAX + 5000)}));
        assert_eq!((p.len(), serde_json::from_slice::<Value>(&p).unwrap()["status"].as_u64()), (PAD_REFUSAL, Some(500)));
    }

    /// F1: an ephemeral key is taken once, kept on disk for a restart, and forgotten after `ts` + 10 minutes.
    #[test]
    fn the_replay_guard_takes_each_key_once_and_survives_a_restart() {
        let d = crate::meet_tls::testpki::dir("ai-seal-seen");
        let now = 1_796_000_000_000;
        let seen = Seen::open(&d).unwrap();
        assert_eq!(seen.take(b"eph-1", now, now), Ok(()));
        assert_eq!(seen.take(b"eph-1", now, now + 1000), Err(REPLAYED_SEAL));
        assert_eq!(seen.take(b"eph-2", now, now), Ok(()));
        let file: Value = serde_json::from_slice(&std::fs::read(d.join(SEEN_FILE)).unwrap()).unwrap();
        assert_eq!(file[sha256_hex(b"eph-1")].as_i64(), Some(now + SKEW_MS), "kept by hash until ts + 10 minutes");
        assert!(!String::from_utf8_lossy(&std::fs::read(d.join(SEEN_FILE)).unwrap()).contains("eph-1"));
        let again = Seen::open(&d).unwrap();
        assert_eq!(again.take(b"eph-1", now, now + 60_000), Err(REPLAYED_SEAL));
        // after ts + 10 minutes the key is forgotten (a request that old is refused as stale anyway)
        assert_eq!(again.take(b"eph-1", now + SKEW_MS + 1, now + SKEW_MS + 1), Ok(()));
        // a guard that cannot be written (a folder where its file goes) refuses and keeps nothing
        let blocked = d.join("blocked");
        std::fs::create_dir_all(blocked.join(SEEN_FILE)).unwrap();
        let unkept = Seen { path: blocked.join(SEEN_FILE), m: Mutex::new(HashMap::new()) };
        assert_eq!(unkept.take(b"eph-3", now, now), Err(SEEN_UNKEPT));
        assert!(unkept.m.lock().is_empty());
        // a full guard refuses
        let full = Seen { path: d.join("full.json"), m: Mutex::new((0..SEEN_MAX).map(|i| (format!("{i}"), now + SKEW_MS)).collect()) };
        assert_eq!(full.take(b"eph-4", now, now), Err(SEEN_FULL));
        // a file that does not read stops the gateway
        let bad = d.join("bad");
        std::fs::create_dir_all(&bad).unwrap();
        std::fs::write(bad.join(SEEN_FILE), b"junk").unwrap();
        assert!(Seen::open(&bad).is_err());
    }

    /// F4: a person runs at most 4 sealed requests at once and everyone together 64; the rest wait.
    #[tokio::test]
    async fn sealed_requests_wait_for_a_place() {
        let d = crate::meet_tls::testpki::dir("ai-seal-places");
        let key = Arc::new(SealKey::make_or_load(&d).unwrap());
        let path = SealedPath::open(&d, key).unwrap();
        let soon = Duration::from_millis(100);
        let mut ann = Vec::new();
        for _ in 0..PER_PERSON {
            ann.push(path.admit("ann@acme.example").await.unwrap());
        }
        assert!(tokio::time::timeout(soon, path.admit("ann@acme.example")).await.is_err(), "a fifth for Ann waits");
        let bob = path.admit("bob@acme.example").await.unwrap();
        drop(ann.pop());
        assert!(tokio::time::timeout(soon, path.admit("ann@acme.example")).await.is_ok(), "a place came free");
        drop((ann, bob));
        path.forget_idle();
        assert_eq!(path.people(), 0);
        // 64 in all, over many people
        let mut all = Vec::new();
        for i in 0..IN_FLIGHT {
            all.push(path.admit(&format!("p{}@acme.example", i / PER_PERSON)).await.unwrap());
        }
        assert!(tokio::time::timeout(soon, path.admit("carol@acme.example")).await.is_err(), "the 65th waits");
        all.pop();
        assert!(tokio::time::timeout(soon, path.admit("carol@acme.example")).await.is_ok());
    }

    /// F8: only a principal-shaped `from` is used or logged.
    #[test]
    fn only_principal_shaped_senders_are_taken() {
        for good in ["ann@acme.example", "a.b+c_d-e%f@sub.acme.example", "x1@a.b"] {
            assert!(principal_ok(good), "{good}");
        }
        let long = format!("{}@acme.example", "a".repeat(250));
        for bad in ["", "ann", "@acme.example", "ann@acme", "ann@acme.example\nai_sealed id=x", "Ann@acme.example", "ann@@acme.example", "ann@.acme.example", "ann@acme.example.", "ann bob@acme.example", long.as_str()] {
            assert!(!principal_ok(bad), "{bad:?}");
        }
    }
}
