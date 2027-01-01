// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The protector file of the main store: Lucid Vault Protector Spec v1, port of `harness/personal/protectors.ts`
//! (ADR-0454). The store's key is the spec's vault master key (VMK); each protector holds its own AES-256-GCM
//! wrapping of it, with `lucid-vmk-v1|<id>|<type>` as associated data, and `vmk_check` (a Fernet token) proves a
//! key before any data is opened.
//!
//! This side unwraps the `password` protector. `hello` and `sep` entries are unwrapped by the desktop app; here
//! they are checked and kept as they are. A file that is not wholly understood is refused.

use aes_gcm::KeyInit as _;
use aes_gcm::aes::Aes128;
use aes_gcm::aes::cipher::{BlockDecrypt as _, BlockEncrypt as _, generic_array::GenericArray};
use serde_json::{Map, Value, json};

use super::{Error, KDF_ROUNDS, ProtectorProblem, derive, key_from, now_iso};
use crate::fips_crypto::{CryptoError, FipsCrypto, IV_LEN, TAG_LEN};
use crate::vault_types::{Secret, VaultKey};

const VERSION: f64 = 1.0;
const MAX_ITERATIONS: f64 = 10_000_000.0;
const SALT_LEN: usize = 32;
const KDF_ALG: &str = "pbkdf2-sha256";
/// The Fernet plaintext `LUCID_VMK_V1`, with its PKCS#7 padding to one block.
const CHECK_BLOCK: [u8; 16] = *b"LUCID_VMK_V1\x04\x04\x04\x04";
/// Fernet: version byte, time, IV, then the ciphertext and a 32-byte MAC.
const FERNET_HEAD: usize = 1 + 8 + 16;

/// A checked protector file.
#[derive(Debug, Clone, PartialEq)]
pub struct Protectors(Map<String, Value>);

fn format_error(message: impl Into<String>) -> Error {
    Error::Protectors(ProtectorProblem::Format, message.into())
}

/// Compares without stopping at the first difference.
pub(super) fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len()
        && std::hint::black_box(a.iter().zip(b).fold(0, |d, (x, y)| d | (x ^ y))) == 0
}

fn aad(id: &str, kind: &str) -> Vec<u8> {
    format!("lucid-vmk-v1|{id}|{kind}").into_bytes()
}

fn text<'a>(entry: &'a Map<String, Value>, field: &str) -> &'a str {
    entry.get(field).and_then(Value::as_str).unwrap_or_default()
}

/// `entry[name]` is text that is not blank.
fn field(entry: &Map<String, Value>, name: &str) -> Result<(), Error> {
    if crate::js_trim(text(entry, name)).is_empty() {
        return Err(format_error(format!(
            "protector field '{name}' is missing or not text"
        )));
    }
    Ok(())
}

/// `entry[name]` is base64 in the standard alphabet.
fn b64(entry: &Map<String, Value>, name: &str) -> Result<(), Error> {
    field(entry, name)?;
    let all = text(entry, name);
    let body = all.trim_end_matches('=');
    let letter = |c: u8| c.is_ascii_alphanumeric() || c == b'+' || c == b'/';
    if body.is_empty() || all.len() - body.len() > 2 || !body.bytes().all(letter) {
        return Err(format_error(format!(
            "protector field '{name}' is not valid base64"
        )));
    }
    Ok(())
}

/// Checks the fields of one entry and gives its type.
fn check_entry(entry: &Map<String, Value>) -> Result<&str, Error> {
    field(entry, "id")?;
    field(entry, "type")?;
    let kind = text(entry, "type");
    if !["password", "hello", "sep"].contains(&kind) {
        return Err(Error::Protectors(
            ProtectorProblem::Unsupported,
            format!("protector type '{kind}' is not supported by this build"),
        ));
    }
    field(entry, "label")?;
    field(entry, "created")?;
    b64(entry, "wrapped_vmk")?;
    b64(entry, "nonce")?;
    match kind {
        "password" => {
            let Some(Value::Object(kdf)) = entry.get("kdf") else {
                return Err(format_error("the password protector has no kdf block"));
            };
            if text(kdf, "alg") != KDF_ALG {
                return Err(format_error("unsupported password kdf"));
            }
            let usable = kdf.get("iterations").and_then(Value::as_f64);
            if !usable.is_some_and(|n| n.fract() == 0.0 && (1.0..=MAX_ITERATIONS).contains(&n)) {
                return Err(format_error(
                    "the password protector has no usable iteration count",
                ));
            }
            b64(kdf, "salt")?;
        }
        "hello" => {
            b64(entry, "challenge")?;
            field(entry, "key_name")?;
        }
        _ => {
            b64(entry, "se_key")?;
            b64(entry, "eph_pub")?;
        }
    }
    Ok(kind)
}

fn make_check(crypto: &FipsCrypto, vmk: &VaultKey) -> Result<String, Error> {
    let (signing, encryption) = vmk.expose().split_at(16);
    let mut iv = [0; 16];
    crypto.random(&mut iv).map_err(Error::Crypto)?;
    let mut block = GenericArray::from(CHECK_BLOCK);
    for (b, i) in block.iter_mut().zip(iv) {
        *b ^= i;
    }
    Aes128::new(GenericArray::from_slice(encryption)).encrypt_block(&mut block);
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let mut token = vec![0x80];
    token.extend(seconds.to_be_bytes());
    token.extend(iv);
    token.extend(block);
    let mac = crypto.hmac_sha256(signing, &token).map_err(Error::Crypto)?;
    token.extend(mac);
    // URL-safe base64 with padding, as Python's Fernet writes and requires.
    Ok(crate::js::to_base64(&token)
        .replace('+', "-")
        .replace('/', "_"))
}

fn check_ok(crypto: &FipsCrypto, vmk: &VaultKey, token: &str) -> Result<bool, Error> {
    let (signing, encryption) = vmk.expose().split_at(16);
    let Some(raw) = crate::js::from_base64(&token.replace('-', "+").replace('_', "/")) else {
        return Ok(false);
    };
    // One block of ciphertext: a longer one cannot hold the constant.
    if raw.len() != FERNET_HEAD + 16 + 32 || raw.first() != Some(&0x80) {
        return Ok(false);
    }
    let (body, mac) = raw.split_at(raw.len() - 32);
    if !same(
        mac,
        &crypto.hmac_sha256(signing, body).map_err(Error::Crypto)?,
    ) {
        return Ok(false);
    }
    let (iv, sealed) = body[9..].split_at(16);
    let mut block = *GenericArray::from_slice(sealed);
    Aes128::new(GenericArray::from_slice(encryption)).decrypt_block(&mut block);
    for (b, i) in block.iter_mut().zip(iv) {
        *b ^= i;
    }
    Ok(same(&block, &CHECK_BLOCK))
}

fn password_entry(
    crypto: &FipsCrypto,
    vmk: &VaultKey,
    password: &Secret,
    id: Option<&str>,
) -> Result<Value, Error> {
    let mut salt = [0; SALT_LEN];
    let mut fresh = [0; 8];
    let mut nonce = [0; IV_LEN];
    for out in [&mut salt[..], &mut fresh[..], &mut nonce[..]] {
        crypto.random(out).map_err(Error::Crypto)?;
    }
    let id = id.map_or_else(|| crate::js::hex(&fresh), str::to_owned);
    let kek = derive(crypto, password, &salt, KDF_ROUNDS)?;
    let mut sealed = crypto
        .aes_gcm_encrypt(kek.expose(), &nonce, vmk.expose(), &aad(&id, "password"))
        .map_err(Error::Crypto)?;
    sealed.ct.extend(sealed.tag);
    let mut created = now_iso();
    // `YYYY-MM-DDTHH:MM:SSZ`, the Hub's stamp.
    created.truncate(19);
    created.push('Z');
    Ok(json!({
        "kdf": { "alg": KDF_ALG, "iterations": KDF_ROUNDS, "salt": crate::js::to_base64(&salt) },
        "id": id,
        "type": "password",
        "created": created,
        "label": "Password",
        "wrapped_vmk": crate::js::to_base64(&sealed.ct),
        "nonce": crate::js::to_base64(&nonce),
    }))
}

impl Protectors {
    /// A file with the password protector for `vmk`.
    ///
    /// # Errors
    /// [`Error::Crypto`].
    pub fn create(crypto: &FipsCrypto, vmk: &VaultKey, password: &Secret) -> Result<Self, Error> {
        let mut doc = Map::new();
        doc.insert("version".into(), json!(1));
        doc.insert("vmk_check".into(), make_check(crypto, vmk)?.into());
        doc.insert(
            "protectors".into(),
            vec![password_entry(crypto, vmk, password, None)?].into(),
        );
        Ok(Self(doc))
    }

    /// Checks the text of a protector file.
    ///
    /// # Errors
    /// [`Error::Protectors`]; nothing is understood in part.
    pub fn parse(bytes: &[u8]) -> Result<Self, Error> {
        let doc: Value = serde_json::from_slice(bytes)
            .map_err(|_| format_error("the protector file is not valid JSON"))?;
        let Value::Object(doc) = doc else {
            return Err(format_error("the protector file is not an object"));
        };
        let version = doc
            .get("version")
            .and_then(Value::as_f64)
            .filter(|v| v.fract() == 0.0)
            .ok_or_else(|| format_error("the protector file has no usable version"))?;
        if version != VERSION {
            return Err(Error::Protectors(
                ProtectorProblem::Version,
                format!(
                    "protector schema version {version} is newer than this build understands (expected 1)"
                ),
            ));
        }
        if text(&doc, "vmk_check").is_empty() {
            return Err(format_error("the protector file has no vmk_check"));
        }
        let list = doc
            .get("protectors")
            .and_then(Value::as_array)
            .filter(|l| !l.is_empty())
            .ok_or_else(|| format_error("the protector file lists no protectors"))?;
        let mut seen = std::collections::HashSet::new();
        let mut passwords = 0;
        for entry in list {
            let Value::Object(entry) = entry else {
                return Err(format_error("a protector entry is not an object"));
            };
            let kind = check_entry(entry)?;
            if !seen.insert(text(entry, "id")) {
                return Err(format_error("two protectors share one id"));
            }
            passwords += u32::from(kind == "password");
        }
        if passwords != 1 {
            return Err(format_error(
                "a vault must carry exactly one password protector - it is the mandatory recovery path",
            ));
        }
        Ok(Self(doc))
    }

    /// The password entry. A checked file has exactly one.
    fn password(&self) -> Option<&Map<String, Value>> {
        self.0
            .get("protectors")?
            .as_array()?
            .iter()
            .filter_map(Value::as_object)
            .find(|e| text(e, "type") == "password")
    }

    /// The VMK through the password protector, proven against `vmk_check`.
    ///
    /// # Errors
    /// [`Error::WrongPassphrase`] when the password does not open the entry, [`Error::Protectors`] when the key it
    /// holds is not the one of the file, [`Error::Crypto`].
    pub fn unlock_with_password(
        &self,
        crypto: &FipsCrypto,
        password: &Secret,
    ) -> Result<VaultKey, Error> {
        let missing = || format_error("the protector file has no password protector");
        let entry = self.password().ok_or_else(missing)?;
        let kdf = entry
            .get("kdf")
            .and_then(Value::as_object)
            .ok_or_else(missing)?;
        let salt = crate::js::from_base64(text(kdf, "salt")).ok_or(Error::WrongPassphrase)?;
        let rounds = kdf
            .get("iterations")
            .and_then(Value::as_f64)
            .and_then(|n| u32::try_from(crate::trunc_i64(n)).ok())
            .ok_or_else(missing)?;
        let kek = derive(crypto, password, &salt, rounds)?;
        let blob =
            crate::js::from_base64(text(entry, "wrapped_vmk")).ok_or(Error::WrongPassphrase)?;
        let nonce = crate::js::from_base64(text(entry, "nonce")).ok_or(Error::WrongPassphrase)?;
        let (ct, tag) = blob.split_at(blob.len().saturating_sub(TAG_LEN));
        let vmk = match crypto.aes_gcm_decrypt(
            kek.expose(),
            &nonce,
            ct,
            tag,
            &aad(text(entry, "id"), "password"),
        ) {
            Ok(plain) => key_from(plain)
                .ok_or_else(|| format_error("the wrapped key is not a 32-byte VMK"))?,
            Err(CryptoError::Auth | CryptoError::BadInput(_)) => {
                return Err(Error::WrongPassphrase);
            }
            Err(e) => return Err(Error::Crypto(e)),
        };
        if !check_ok(crypto, &vmk, text(&self.0, "vmk_check"))? {
            return Err(format_error(
                "the protector file's vmk_check does not match the key it unwrapped",
            ));
        }
        Ok(vmk)
    }

    /// The same VMK under a new password: the password entry keeps its id, every other entry stays as it is.
    ///
    /// # Errors
    /// [`Error::Crypto`].
    pub fn rewrap_password(
        &self,
        crypto: &FipsCrypto,
        vmk: &VaultKey,
        password: &Secret,
    ) -> Result<Self, Error> {
        let mut doc = self.0.clone();
        if let Some(Value::Array(list)) = doc.get_mut("protectors") {
            for entry in list {
                if entry.get("type").and_then(Value::as_str) == Some("password") {
                    let id = entry.get("id").and_then(Value::as_str).map(str::to_owned);
                    *entry = password_entry(crypto, vmk, password, id.as_deref())?;
                }
            }
        }
        Ok(Self(doc))
    }

    /// The file's text: `JSON.stringify(doc, null, 2)` and a newline.
    pub fn encode(&self) -> String {
        format!("{:#}\n", Value::Object(self.0.clone()))
    }
}
