// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The envelope of a store file (`Envelope` of `harness/personal/store.ts`):
//! `{"v", "custody", "kdf"?, "wrappedDek"?, "data": {"iv", "tag", "ct"}}`, AES-256-GCM without associated data.
//! `kdf` and `wrappedDek` are written back as they were read.

use std::io;
use std::path::Path;

use serde_json::{Map, Value, json};

use super::graph::Graph;
use super::{Error, KDF_ROUNDS, Which, derive, key_from};
use crate::fips_crypto::{CryptoError, FipsCrypto, IV_LEN, wipe};
use crate::vault_types::{Secret, VaultKey};

const KDF_ALG: &str = "pbkdf2-hmac-sha256";
const SALT_LEN: usize = 16;

/// A store file as it was read.
pub(super) struct Envelope {
    fields: Map<String, Value>,
}

/// `{"iv", "tag", "ct"}` of `plain`, under a nonce never used before.
fn seal(crypto: &FipsCrypto, key: &VaultKey, plain: &[u8]) -> Result<Value, Error> {
    let mut iv = [0; IV_LEN];
    crypto.random(&mut iv).map_err(Error::Crypto)?;
    let sealed = crypto
        .aes_gcm_encrypt(key.expose(), &iv, plain, &[])
        .map_err(Error::Crypto)?;
    Ok(json!({
        "iv": crate::js::to_base64(&iv),
        "tag": crate::js::to_base64(&sealed.tag),
        "ct": crate::js::to_base64(&sealed.ct),
    }))
}

/// The plaintext of a sealed value; [`CryptoError::Auth`] comes through for the caller to name.
fn unseal(
    crypto: &FipsCrypto,
    key: &VaultKey,
    sealed: Option<&Value>,
) -> Result<Result<Vec<u8>, CryptoError>, Error> {
    let part = |name: &str| {
        sealed
            .and_then(|s| s.get(name))
            .and_then(Value::as_str)
            .and_then(crate::js::from_base64)
            .ok_or(Error::Damaged(
                "a sealed value of the store is not readable",
            ))
    };
    let (iv, tag, ct) = (part("iv")?, part("tag")?, part("ct")?);
    match crypto.aes_gcm_decrypt(key.expose(), &iv, &ct, &tag, &[]) {
        Err(CryptoError::BadInput(_)) => Err(Error::Damaged(
            "a sealed value of the store is not readable",
        )),
        Err(CryptoError::Auth) => Ok(Err(CryptoError::Auth)),
        Err(e) => Err(Error::Crypto(e)),
        Ok(plain) => Ok(Ok(plain)),
    }
}

impl Envelope {
    /// The envelope of a new passphrase store. It has no data until [`Envelope::set_graph`].
    pub(super) fn new(
        crypto: &FipsCrypto,
        which: Which,
        key: &VaultKey,
        passphrase: &Secret,
    ) -> Result<Self, Error> {
        let mut fields = Map::new();
        fields.insert("v".into(), which.version().into());
        fields.insert("custody".into(), "passphrase".into());
        let mut envelope = Self { fields };
        envelope.wrap(crypto, key, passphrase)?;
        Ok(envelope)
    }

    /// Reads the file of `which`.
    pub(super) fn read(path: &Path, which: Which) -> Result<Self, Error> {
        let bytes = std::fs::read(path).map_err(|e| {
            if e.kind() == io::ErrorKind::NotFound {
                Error::Missing
            } else {
                Error::Io(e)
            }
        })?;
        // The parser's own words are not passed on: they can quote the file.
        let Ok(Value::Object(fields)) = serde_json::from_slice(&bytes) else {
            return Err(Error::Damaged("the store file is not a JSON object"));
        };
        if fields.get("v").and_then(Value::as_str) != Some(which.version()) {
            return Err(Error::Damaged("the store file has another format"));
        }
        Ok(Self { fields })
    }

    /// The store's key from the passphrase envelope.
    pub(super) fn unwrap_key(
        &self,
        crypto: &FipsCrypto,
        passphrase: &Secret,
    ) -> Result<VaultKey, Error> {
        if !self.passphrase_sealed() {
            return Err(Error::NotPassphrase);
        }
        let bad = || Error::Damaged("the key envelope of the store is not readable");
        let kdf = self.fields.get("kdf").ok_or_else(bad)?;
        let salt = kdf
            .get("salt")
            .and_then(Value::as_str)
            .and_then(crate::js::from_base64)
            .ok_or_else(bad)?;
        let rounds = kdf
            .get("iters")
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(bad)?;
        let kek = derive(crypto, passphrase, &salt, rounds)?;
        let plain = unseal(crypto, &kek, self.fields.get("wrappedDek"))?
            .map_err(|_| Error::WrongPassphrase)?;
        key_from(plain).ok_or_else(bad)
    }

    /// Whether the store has a passphrase envelope.
    pub(super) fn passphrase_sealed(&self) -> bool {
        self.fields.get("custody").and_then(Value::as_str) == Some("passphrase")
            && self.fields.get("kdf").is_some_and(Value::is_object)
            && self.fields.get("wrappedDek").is_some_and(Value::is_object)
    }

    /// The whole graph. [`Error::WrongKey`] when `key` does not open it.
    pub(super) fn graph(
        &self,
        crypto: &FipsCrypto,
        key: &VaultKey,
        which: Which,
    ) -> Result<Graph, Error> {
        match self.fields.get("custody").and_then(Value::as_str) {
            Some("keystore") => {}
            Some("passphrase") if self.passphrase_sealed() => {}
            _ => return Err(Error::Damaged("the store has no usable key envelope")),
        }
        let mut plain =
            unseal(crypto, key, self.fields.get("data"))?.map_err(|_| Error::WrongKey)?;
        let graph = Graph::decode(&plain, which);
        wipe(&mut plain);
        graph
    }

    /// Seals `graph` as the data, under a fresh nonce.
    pub(super) fn set_graph(
        &mut self,
        crypto: &FipsCrypto,
        key: &VaultKey,
        graph: &Graph,
    ) -> Result<(), Error> {
        let mut plain = graph.encode().into_bytes();
        let sealed = seal(crypto, key, &plain);
        wipe(&mut plain);
        self.fields.insert("data".into(), sealed?);
        Ok(())
    }

    /// Wraps `key` under `passphrase` with a fresh salt.
    pub(super) fn wrap(
        &mut self,
        crypto: &FipsCrypto,
        key: &VaultKey,
        passphrase: &Secret,
    ) -> Result<(), Error> {
        let mut salt = [0; SALT_LEN];
        crypto.random(&mut salt).map_err(Error::Crypto)?;
        let kek = derive(crypto, passphrase, &salt, KDF_ROUNDS)?;
        let wrapped = seal(crypto, &kek, key.expose())?;
        self.fields.insert(
            "kdf".into(),
            json!({ "algo": KDF_ALG, "iters": KDF_ROUNDS, "salt": crate::js::to_base64(&salt) }),
        );
        self.fields.insert("wrappedDek".into(), wrapped);
        Ok(())
    }

    /// The file's text.
    pub(super) fn encode(&self) -> Vec<u8> {
        serde_json::to_vec(&self.fields).expect("a map with text keys serializes")
    }
}
