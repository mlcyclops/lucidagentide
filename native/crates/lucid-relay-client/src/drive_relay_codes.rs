//! Reconnect codes kept in a Drive file, optionally PIN-encrypted (AES-256-GCM, PBKDF2-SHA256).

use crate::support::{atob, js_number};
use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine;
use serde_json::{Value, json};

/// Name of the app's relay-codes file in the user's Drive.
pub const RELAY_FILE_NAME: &str = "lucid_relay_codes";
/// How long a code stays usable after it is written: a 12 hour safety cap, in milliseconds.
pub const DEFAULT_CODE_TTL_MS: f64 = 43_200_000.0;
/// How many codes the file keeps; older ones are dropped on append so the file stays bounded.
pub const MAX_CODES: usize = 20;
const PBKDF2_ITERS: u32 = 210_000;
const ENVELOPE_VERSION: u8 = 1;

/// One reconnect entry. `link` carries the real end-to-end secret; `room_id` is metadata only.
#[derive(Debug, Clone, PartialEq)]
pub struct RelayCode {
    /// When the code was written, epoch milliseconds (JS `number`).
    pub ts: f64,
    /// Relay room the link joins; informational, never a credential.
    pub room_id: String,
    /// Epoch milliseconds after which the code is ignored.
    pub expiry_ms: f64,
    /// The share link, secret included.
    pub link: String,
    /// `true` when `link` is an edit (drive-capable) link rather than a view link.
    pub edit: bool,
}

/// Inputs to [`choose_reconnect_link`]; absent and empty links are treated alike (JS truthiness).
#[derive(Debug, Clone, Default)]
pub struct ReconnectOpts {
    /// The current share grants edit rights.
    pub allow_edit: bool,
    /// Edit-capable share link, if the session has one.
    pub full_link: Option<String>,
    /// View-only share link, if the session has one.
    pub view_link: Option<String>,
    /// The previous share was an edit share, so reconnecting keeps edit rights.
    pub last_was_edit: bool,
}

/// The link a reconnecting client should store, and whether it grants edit rights.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReconnectLink {
    /// Share link to store in the codes file.
    pub link: String,
    /// `true` when `link` is the edit-capable one.
    pub edit: bool,
}

/// JS truthiness of an optional string: absent and "" are both falsy.
fn truthy(s: Option<&str>) -> Option<&str> {
    s.filter(|s| !s.is_empty())
}

/// Pick the link to save: view by default, the edit link when the share is or was an edit share, and the
/// edit link as a last resort when no view link exists. `None` when neither link is set.
pub fn choose_reconnect_link(opts: &ReconnectOpts) -> Option<ReconnectLink> {
    let want_edit = opts.allow_edit || opts.last_was_edit;
    let full = truthy(opts.full_link.as_deref());
    let view = truthy(opts.view_link.as_deref());
    if want_edit && let Some(l) = full {
        return Some(ReconnectLink {
            link: l.into(),
            edit: true,
        });
    }
    if let Some(l) = view {
        return Some(ReconnectLink {
            link: l.into(),
            edit: false,
        });
    }
    full.map(|l| ReconnectLink {
        link: l.into(),
        edit: true,
    })
}

/// A code for `link` written at `now` that expires `ttl_ms` later.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "mirrors TS buildCode(link, edit, roomId, now, ttlMs); `edit` is stored verbatim in RelayCode.edit"
)]
pub fn build_code(link: &str, edit: bool, room_id: &str, now: f64, ttl_ms: f64) -> RelayCode {
    RelayCode {
        ts: now,
        room_id: room_id.into(),
        expiry_ms: now + ttl_ms,
        link: link.into(),
        edit,
    }
}

/// Append a code, keeping at most `cap` (oldest dropped).
pub fn append_code(codes: &[RelayCode], code: RelayCode, cap: usize) -> Vec<RelayCode> {
    let mut next = codes.to_vec();
    next.push(code);
    if next.len() > cap {
        next.drain(..next.len() - cap);
    }
    next
}

/// The freshest code not yet expired at `now` (what a reconnecting client uses); ties keep the earlier one.
pub fn latest_valid_code(codes: &[RelayCode], now: f64) -> Option<RelayCode> {
    let mut best: Option<&RelayCode> = None;
    for c in codes {
        if c.expiry_ms > now && best.is_none_or(|b| c.ts > b.ts) {
            best = Some(c);
        }
    }
    best.cloned()
}

fn as_relay_code(v: &Value) -> Option<RelayCode> {
    let o = v.as_object()?;
    Some(RelayCode {
        ts: o.get("ts")?.as_f64()?,
        room_id: o.get("roomId")?.as_str()?.to_string(),
        expiry_ms: o.get("expiryMs")?.as_f64()?,
        link: o.get("link")?.as_str()?.to_string(),
        edit: o.get("edit")?.as_bool()?,
    })
}

/// The well-formed codes in a JSON array; malformed entries are skipped and a non-array yields none.
pub fn parse_codes(value: &Value) -> Vec<RelayCode> {
    value
        .as_array()
        .map(|a| a.iter().filter_map(as_relay_code).collect())
        .unwrap_or_default()
}

fn codes_json(codes: &[RelayCode]) -> String {
    let arr: Vec<Value> = codes
        .iter()
        .map(|c| json!({ "ts": js_number(c.ts), "roomId": c.room_id, "expiryMs": js_number(c.expiry_ms), "link": c.link, "edit": c.edit }))
        .collect();
    Value::Array(arr).to_string()
}

fn derive_key(pin: &str, salt: &[u8]) -> [u8; 32] {
    let mut key = [0u8; 32];
    pbkdf2::pbkdf2_hmac::<sha2::Sha256>(pin.as_bytes(), salt, PBKDF2_ITERS, &mut key);
    key
}

fn random_bytes<const N: usize>() -> Result<[u8; N], getrandom::Error> {
    let mut b = [0u8; N];
    getrandom::getrandom(&mut b)?;
    Ok(b)
}

fn encrypt_string(plain: &str, pin: &str) -> Option<String> {
    let salt = random_bytes::<16>().ok()?;
    let iv = random_bytes::<12>().ok()?;
    let cipher = Aes256Gcm::new_from_slice(&derive_key(pin, &salt)).ok()?;
    let ct = cipher
        .encrypt(Nonce::from_slice(&iv), plain.as_bytes())
        .ok()?;
    let mut env = Vec::with_capacity(29 + ct.len());
    env.push(ENVELOPE_VERSION);
    env.extend_from_slice(&salt);
    env.extend_from_slice(&iv);
    env.extend_from_slice(&ct);
    Some(base64::engine::general_purpose::STANDARD.encode(env))
}

/// `None` on a wrong PIN, tamper or malformed blob (fail-closed).
fn decrypt_string(blob: &str, pin: &str) -> Option<String> {
    let env = atob(blob)?;
    if env.len() < 30 || env[0] != ENVELOPE_VERSION {
        return None;
    }
    let cipher = Aes256Gcm::new_from_slice(&derive_key(pin, &env[1..17])).ok()?;
    let pt = cipher
        .decrypt(Nonce::from_slice(&env[17..29]), &env[29..])
        .ok()?;
    Some(String::from_utf8_lossy(&pt).into_owned())
}

/// The whole Drive-file body: a versioned envelope, plaintext JSON or a PIN-encrypted blob.
/// If the OS RNG fails (practically unreachable) an encrypted body cannot be made, and the result is an
/// empty string, which `read_file_content` rejects; the secret is never written in the clear.
pub fn build_file_content(codes: &[RelayCode], pin: Option<&str>) -> String {
    let payload = codes_json(codes);
    match pin.filter(|p| !p.is_empty()) {
        Some(pin) => match encrypt_string(&payload, pin) {
            Some(data) => json!({ "v": ENVELOPE_VERSION, "enc": "pin", "data": data }).to_string(),
            None => String::new(),
        },
        None => json!({ "v": ENVELOPE_VERSION, "enc": "none", "data": payload }).to_string(),
    }
}

/// `None` when encrypted and the PIN is absent/wrong, or the body is unreadable.
pub fn read_file_content(text: &str, pin: Option<&str>) -> Option<Vec<RelayCode>> {
    let file: Value = serde_json::from_str(text).ok()?;
    let o = file.as_object()?;
    let (enc, data) = (o.get("enc")?, o.get("data")?);
    let data = data.as_str()?;
    match enc.as_str() {
        Some("pin") => {
            let pin = pin.filter(|p| !p.is_empty())?;
            let plain = decrypt_string(data, pin)?;
            serde_json::from_str::<Value>(&plain)
                .ok()
                .map(|v| parse_codes(&v))
        }
        Some("none") => serde_json::from_str::<Value>(data)
            .ok()
            .map(|v| parse_codes(&v)),
        _ => None,
    }
}

/// Whether a file body is PIN-encrypted, so the UI knows to prompt for a PIN before reading.
pub fn file_is_encrypted(text: &str) -> bool {
    serde_json::from_str::<Value>(text).is_ok_and(|f| {
        f.as_object()
            .and_then(|o| o.get("enc"))
            .is_some_and(|e| e.as_str() == Some("pin"))
    })
}

/// Outcome of resolving a relay-codes file, the exact states a reader UI branches on. Fail-closed: an
/// encrypted file with no or a wrong PIN never yields a link.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirroring the TypeScript union"
)]
pub enum ReconnectResolution {
    /// A usable code was found.
    Ok {
        /// Share link to reconnect with.
        link: String,
        /// `true` when `link` is the edit-capable one.
        edit: bool,
    },
    /// The file is encrypted and no PIN was given.
    Locked,
    /// The file is encrypted and the PIN did not decrypt it (or the blob was tampered with).
    BadPin,
    /// The file holds codes, but all have expired.
    Expired,
    /// The file holds no codes, or its body is unreadable.
    Empty,
}

/// Resolve a file body to the freshest usable reconnect link at `now`.
pub fn resolve_reconnect(text: &str, pin: Option<&str>, now: f64) -> ReconnectResolution {
    let encrypted = file_is_encrypted(text);
    let pin = pin.filter(|p| !p.is_empty());
    if encrypted && pin.is_none() {
        return ReconnectResolution::Locked;
    }
    let Some(codes) = read_file_content(text, pin) else {
        return if encrypted {
            ReconnectResolution::BadPin
        } else {
            ReconnectResolution::Empty
        };
    };
    match latest_valid_code(&codes, now) {
        Some(l) => ReconnectResolution::Ok {
            link: l.link,
            edit: l.edit,
        },
        None if codes.is_empty() => ReconnectResolution::Empty,
        None => ReconnectResolution::Expired,
    }
}
