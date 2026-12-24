// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The LUCID personal knowledge graph store, byte-compatible with `harness/personal/store.ts` (`personal-kg.v1`)
//! and unlocked through `harness/personal/protectors.ts` (Lucid Vault Protector Spec v1).
//!
//! The store DEK is the VMK. This tool unlocks only through the mandatory `password` protector, or, without a
//! protector file, through the envelope's own passphrase custody. It never writes the protector file and never
//! reads the CUI store. Rewriting keeps `v`, `custody`, `kdf` and `wrappedDek` exactly and replaces `data` with a
//! fresh seal of the graph under the same DEK; every field this tool does not know is kept.

use std::fs;
use std::path::{Path, PathBuf};

use lucid_vault::fips_crypto::KEY_LEN;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::crypto;
use crate::error::{Error, Result};
use crate::util::{self, Access, b64, unb64};

/// The main store's file in the LUCID home.
pub(crate) const STORE_FILE: &str = "lucid-personal.kg.enc";
/// The protector file next to it.
pub(crate) const PROTECTORS_FILE: &str = "lucid-personal.kg.protectors.json";
const STORE_VERSION: &str = "personal-kg.v1";
const MAX_ITERATIONS: u64 = 10_000_000;
/// Backups kept in `mindshare/backups`.
const KEEP_BACKUPS: usize = 20;

// ---- the graph (field names of store.ts; unknown fields kept) ----

/// `PersonalEntity`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Entity {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) kind: String,
    pub(crate) trust_label: Value,
    pub(crate) confidence: Value,
    pub(crate) created_at: String,
    #[serde(flatten)]
    pub(crate) extra: Map<String, Value>,
}

/// `PersonalFact`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Fact {
    pub(crate) id: String,
    pub(crate) entity_id: String,
    pub(crate) statement: String,
    pub(crate) scope: String,
    pub(crate) trust_label: Value,
    pub(crate) confidence: Value,
    pub(crate) status: String,
    pub(crate) promoted_at: String,
    #[serde(flatten)]
    pub(crate) extra: Map<String, Value>,
}

/// `PersonalLink`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Link {
    pub(crate) id: String,
    pub(crate) from_entity_id: String,
    pub(crate) to_entity_id: String,
    pub(crate) relation: String,
    pub(crate) created_at: String,
    #[serde(flatten)]
    pub(crate) extra: Map<String, Value>,
}

/// `PersonalGraph`. `exports` is always written, as `decodeGraph` + `save` do.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Graph {
    #[serde(default)]
    pub(crate) entities: Vec<Entity>,
    #[serde(default)]
    pub(crate) facts: Vec<Fact>,
    #[serde(default)]
    pub(crate) links: Vec<Link>,
    #[serde(default)]
    pub(crate) exports: Vec<Value>,
    #[serde(flatten)]
    pub(crate) extra: Map<String, Value>,
}

/// An unlocked store: the file as read, its envelope, the DEK (= VMK) and the graph.
pub(crate) struct Store {
    path: PathBuf,
    raw: Vec<u8>,
    envelope: Map<String, Value>,
    dek: [u8; KEY_LEN],
    pub(crate) graph: Graph,
}

impl Store {
    /// Opens and unlocks `<home>/lucid-personal.kg.enc` with the passphrase.
    ///
    /// # Errors
    /// A missing or malformed store, a wrong passphrase, or a protector file that does not validate.
    pub(crate) fn open(home: &Path, passphrase: &str) -> Result<Self> {
        let path = home.join(STORE_FILE);
        let raw = util::read_optional(&path)?.ok_or_else(|| {
            Error::msg(format!(
                "no knowledge graph at {}; turn on personalization in LUCID first",
                path.display()
            ))
        })?;
        let envelope = parse_envelope(&raw)?;
        let dek = match util::read_optional(&home.join(PROTECTORS_FILE))? {
            Some(text) => {
                let text = String::from_utf8(text)
                    .map_err(|_| Error::msg("the protector file is not UTF-8 text"))?;
                unlock_with_password(&text, passphrase)?
            }
            None => dek_from_envelope(&envelope, passphrase)?,
        };
        let graph = decode_graph(&envelope, &dek)?;
        Ok(Self {
            path,
            raw,
            envelope,
            dek,
            graph,
        })
    }

    /// The VMK.
    pub(crate) fn vmk(&self) -> &[u8; KEY_LEN] {
        &self.dek
    }

    /// Writes `graph` back. Refuses when the file changed since it was read (LUCID saved in between). Copies the
    /// current file to `backups` first, keeps the newest 20, then writes atomically with owner-only access.
    ///
    /// # Errors
    /// The file changed underneath, or any read, seal or write failure; the store is then as it was.
    pub(crate) fn save(&self, graph: &Graph, backups: &Path) -> Result<()> {
        let now = fs::read(&self.path).map_err(Error::io(&self.path))?;
        if now != self.raw {
            return Err(Error::msg(
                "the knowledge graph changed while this sync ran (did LUCID save?); nothing was written, run sync again",
            ));
        }
        backup(&self.raw, backups)?;
        let plain = serde_json::to_vec(graph).map_err(|e| Error::msg(format!("graph encode: {e}")))?;
        let sealed = crypto::seal(&self.dek, &plain, b"")?;
        let mut envelope = self.envelope.clone();
        envelope.insert(
            "data".to_owned(),
            json!({ "iv": b64(&sealed.iv), "tag": b64(&sealed.tag), "ct": b64(&sealed.ct) }),
        );
        let bytes = serde_json::to_vec(&envelope).map_err(|e| Error::msg(format!("envelope encode: {e}")))?;
        util::atomic_write(&self.path, &bytes, Access::Private)
    }
}

fn parse_envelope(raw: &[u8]) -> Result<Map<String, Value>> {
    let value: Value =
        serde_json::from_slice(raw).map_err(|_| Error::msg("the knowledge graph file is not valid JSON"))?;
    let Value::Object(envelope) = value else {
        return Err(Error::msg("the knowledge graph file is not an object"));
    };
    if envelope.get("v").and_then(Value::as_str) == Some(STORE_VERSION) {
        return Ok(envelope);
    }
    let found = envelope.get("v").and_then(Value::as_str).unwrap_or("unversioned");
    Err(Error::msg(format!(
        "store format mismatch: file is {found}, expected {STORE_VERSION}"
    )))
}

fn text<'a>(map: &'a Map<String, Value>, field: &str, what: &str) -> Result<&'a str> {
    map.get(field)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| Error::msg(format!("{what}: field '{field}' is missing or not text")))
}

fn object<'a>(parent: &'a Map<String, Value>, field: &str, what: &str) -> Result<&'a Map<String, Value>> {
    parent
        .get(field)
        .and_then(Value::as_object)
        .ok_or_else(|| Error::msg(format!("{what}: '{field}' is missing")))
}

/// Opens an `{iv, tag, ct}` seal of store.ts.
fn open_sealed(sealed: &Map<String, Value>, key: &[u8; KEY_LEN], what: &str) -> Result<Vec<u8>> {
    let iv = unb64(text(sealed, "iv", what)?, what)?;
    let tag = unb64(text(sealed, "tag", what)?, what)?;
    let ct = unb64(sealed.get("ct").and_then(Value::as_str).unwrap_or_default(), what)?;
    crypto::open(key, &iv, &ct, &tag, b"")
}

fn decode_graph(envelope: &Map<String, Value>, dek: &[u8; KEY_LEN]) -> Result<Graph> {
    let data = object(envelope, "data", "the knowledge graph")?;
    let plain = open_sealed(data, dek, "the knowledge graph data")
        .map_err(|_| Error::msg("the knowledge graph did not open with that key"))?;
    serde_json::from_slice(&plain).map_err(|e| Error::msg(format!("the knowledge graph is malformed: {e}")))
}

/// `dekFromEnvelope`: PBKDF2 of the passphrase unwraps `wrappedDek`.
fn dek_from_envelope(envelope: &Map<String, Value>, passphrase: &str) -> Result<[u8; KEY_LEN]> {
    if envelope.get("custody").and_then(Value::as_str) != Some("passphrase") {
        return Err(Error::msg(
            "the knowledge graph is sealed by the OS keystore and has no protector file; this tool needs the passphrase",
        ));
    }
    let kdf = object(envelope, "kdf", "the store envelope")?;
    let wrapped = object(envelope, "wrappedDek", "the store envelope")?;
    let salt = unb64(text(kdf, "salt", "kdf")?, "kdf salt")?;
    let iters = kdf
        .get("iters")
        .and_then(Value::as_u64)
        .filter(|n| (1..=MAX_ITERATIONS).contains(n))
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| Error::msg("the store envelope has no usable iteration count"))?;
    let wrapping_key = crypto::pbkdf2(passphrase.as_bytes(), &salt, iters)?;
    let dek = open_sealed(wrapped, &wrapping_key, "wrappedDek").map_err(|_| wrong_passphrase())?;
    <[u8; KEY_LEN]>::try_from(dek.as_slice()).map_err(|_| Error::msg("the wrapped DEK is not 32 bytes"))
}

fn wrong_passphrase() -> Error {
    Error::msg("wrong passphrase: the knowledge graph did not unlock")
}

/// `parseProtectors` + `unlockWithPassword`: validates the whole file (fail closed), then unwraps the VMK
/// through the password protector and proves it against `vmk_check`. The `sep` and `hello` entries are
/// validated as the TS does and otherwise left alone.
fn unlock_with_password(text_doc: &str, passphrase: &str) -> Result<[u8; KEY_LEN]> {
    let bad = |why: &str| Error::msg(format!("the protector file is unusable: {why}"));
    let doc: Value = serde_json::from_str(text_doc).map_err(|_| bad("not valid JSON"))?;
    let doc = doc.as_object().ok_or_else(|| bad("not an object"))?;
    match doc.get("version").and_then(Value::as_u64) {
        Some(1) => {}
        Some(n) => return Err(bad(&format!("schema version {n} is newer than this build understands"))),
        None => return Err(bad("no usable version")),
    }
    let check = text(doc, "vmk_check", "protector file")?;
    let list = doc
        .get("protectors")
        .and_then(Value::as_array)
        .filter(|l| !l.is_empty())
        .ok_or_else(|| bad("it lists no protectors"))?;
    let mut ids = std::collections::BTreeSet::new();
    let mut password = None;
    for raw in list {
        let entry = raw.as_object().ok_or_else(|| bad("an entry is not an object"))?;
        let id = text(entry, "id", "protector")?;
        let kind = text(entry, "type", "protector")?;
        if !["password", "hello", "sep"].contains(&kind) {
            return Err(bad(&format!("protector type '{kind}' is not supported")));
        }
        if !ids.insert(id) {
            return Err(bad("two protectors share one id"));
        }
        text(entry, "label", "protector")?;
        text(entry, "created", "protector")?;
        unb64(text(entry, "wrapped_vmk", "protector")?, "wrapped_vmk")?;
        unb64(text(entry, "nonce", "protector")?, "nonce")?;
        if kind == "password" {
            if password.is_some() {
                return Err(bad("a vault must carry exactly one password protector"));
            }
            password = Some(entry);
        }
    }
    let entry = password.ok_or_else(|| bad("a vault must carry exactly one password protector"))?;
    let kdf = object(entry, "kdf", "the password protector")?;
    if kdf.get("alg").and_then(Value::as_str) != Some("pbkdf2-sha256") {
        return Err(bad("unsupported password kdf"));
    }
    let iterations = kdf
        .get("iterations")
        .and_then(Value::as_u64)
        .filter(|n| (1..=MAX_ITERATIONS).contains(n))
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| bad("the password protector has no usable iteration count"))?;
    let salt = unb64(text(kdf, "salt", "kdf")?, "kdf salt")?;
    let id = text(entry, "id", "protector")?;
    let blob = unb64(text(entry, "wrapped_vmk", "protector")?, "wrapped_vmk")?;
    let nonce = unb64(text(entry, "nonce", "protector")?, "nonce")?;
    let kek = crypto::pbkdf2(passphrase.as_bytes(), &salt, iterations)?;
    let binding = format!("lucid-vmk-v1|{id}|password");
    let vmk = crypto::open_joined(&kek, &nonce, &blob, binding.as_bytes()).map_err(|_| wrong_passphrase())?;
    let vmk = <[u8; KEY_LEN]>::try_from(vmk.as_slice()).map_err(|_| bad("the wrapped key is not a 32-byte VMK"))?;
    if !crypto::vmk_check_ok(&vmk, check) {
        return Err(bad("its vmk_check does not match the key it unwrapped"));
    }
    Ok(vmk)
}

/// Copies the current store to `backups/lucid-personal.kg.enc.<UTC stamp>` and keeps the newest 20.
fn backup(raw: &[u8], backups: &Path) -> Result<()> {
    util::ensure_dir(backups)?;
    let prefix = format!("{STORE_FILE}.");
    let mut target = backups.join(format!("{prefix}{}", util::file_stamp(util::now_ms())));
    let mut n = 1;
    while target.exists() {
        target = backups.join(format!("{prefix}{}-{n:03}", util::file_stamp(util::now_ms())));
        n += 1;
    }
    util::write_new(&target, raw, Access::Private)?;
    let names: Vec<String> = util::file_names(backups)?
        .into_iter()
        .filter(|name| name.starts_with(&prefix))
        .collect();
    let extra = names.len().saturating_sub(KEEP_BACKUPS);
    for name in &names[..extra] {
        let path = backups.join(name);
        fs::remove_file(&path).map_err(Error::io(&path))?;
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod testing {
    //! Writes stores and protector files the way store.ts and protectors.ts do, with a small iteration count.

    use serde_json::json;

    use super::{Graph, KEY_LEN, PROTECTORS_FILE, Path, STORE_FILE, STORE_VERSION, b64, crypto};

    pub(crate) const TEST_ITERS: u32 = 1_000;

    /// How a test store's key is reachable.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum Unlock {
        /// A protector file with the password protector, as LUCID writes since ADR-0454.
        Protectors,
        /// Only the envelope's own passphrase custody.
        Envelope,
    }

    /// `PersonalStore.createWithPassphrase` + `writeProtectors(createProtectors(vmk, passphrase))`.
    pub(crate) fn create(home: &Path, passphrase: &str, graph: &Graph, unlock: Unlock) -> [u8; KEY_LEN] {
        std::fs::create_dir_all(home).expect("home");
        let vmk = crypto::random::<KEY_LEN>().expect("random");
        let salt = crypto::random::<16>().expect("random");
        let kek = crypto::pbkdf2(passphrase.as_bytes(), &salt, TEST_ITERS).expect("kdf");
        let wrapped = crypto::seal(&kek, &vmk, b"").expect("seal");
        let data = crypto::seal(&vmk, &serde_json::to_vec(graph).expect("json"), b"").expect("seal");
        let envelope = json!({
            "v": STORE_VERSION, "custody": "passphrase",
            "kdf": { "algo": "pbkdf2-hmac-sha256", "iters": TEST_ITERS, "salt": b64(&salt) },
            "wrappedDek": { "iv": b64(&wrapped.iv), "tag": b64(&wrapped.tag), "ct": b64(&wrapped.ct) },
            "data": { "iv": b64(&data.iv), "tag": b64(&data.tag), "ct": b64(&data.ct) },
        });
        std::fs::write(home.join(STORE_FILE), envelope.to_string()).expect("write store");
        if unlock == Unlock::Protectors {
            let salt = crypto::random::<32>().expect("random");
            let kek = crypto::pbkdf2(passphrase.as_bytes(), &salt, TEST_ITERS).expect("kdf");
            let id = "0123456789abcdef";
            let wrap = crypto::seal(&kek, &vmk, format!("lucid-vmk-v1|{id}|password").as_bytes()).expect("seal");
            let doc = json!({
                "version": 1,
                "vmk_check": crypto::testing::make_vmk_check(&vmk),
                "protectors": [{
                    "id": id, "type": "password", "created": "2026-12-23T00:00:00Z", "label": "Password",
                    "kdf": { "alg": "pbkdf2-sha256", "iterations": TEST_ITERS, "salt": b64(&salt) },
                    "wrapped_vmk": b64(&wrap.joined()), "nonce": b64(&wrap.iv),
                }],
            });
            std::fs::write(home.join(PROTECTORS_FILE), doc.to_string()).expect("write protectors");
        }
        vmk
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{Unlock, create};
    use super::*;

    fn sample() -> Graph {
        serde_json::from_value(json!({
            "entities": [{ "id": "e1", "name": "Rust", "kind": "user:skill", "trust_label": "trusted", "confidence": 1, "created_at": "2026-01-01T00:00:00.000Z" }],
            "facts": [{ "id": "f1", "entity_id": "e1", "statement": "Writes Rust", "scope": "work", "trust_label": "trusted",
                        "confidence": 0.9, "source_run_id": "r1", "status": "active", "promoted_at": "2026-01-01T00:00:00.000Z" }],
            "links": [],
            "future_field": { "kept": true },
        }))
        .unwrap()
    }

    #[test]
    fn opens_with_protectors_and_with_the_envelope_and_keeps_unknown_fields() {
        let dir = tempfile::tempdir().unwrap();
        for unlock in [Unlock::Protectors, Unlock::Envelope] {
            let home = dir.path().join(format!("{unlock:?}"));
            let vmk = create(&home, "pass phrase", &sample(), unlock);
            let store = Store::open(&home, "pass phrase").unwrap();
            assert_eq!(store.vmk(), &vmk);
            assert_eq!(store.graph, sample());
            assert!(Store::open(&home, "wrong").is_err());
            let text = serde_json::to_string(&store.graph).unwrap();
            assert!(text.contains("\"future_field\":{\"kept\":true}"));
            assert!(text.contains("\"source_run_id\":\"r1\""));
            assert!(text.contains("\"confidence\":1,") && text.contains("\"confidence\":0.9"));
        }
    }

    #[test]
    fn hub_protector_file_unlocks_with_its_password() {
        // Written by the Hub (pinned in harness/personal/protectors.test.ts).
        let hub = r#"{"version":1,"vmk_check":"gAAAAABq2taxi9OS9-PSziVV-dyzwSUVM_MYEHoXC1pVVLRH_W9Y-Pch7o1qXDI38lpBRjRbf2rRcd2nZw8UwjbykMPLMS9rKg==",
            "protectors":[{"id":"01326f81d7f7681d","type":"password","created":"2026-10-23T03:38:25Z","label":"Password",
            "kdf":{"alg":"pbkdf2-sha256","iterations":600000,"salt":"uBmRdma3qT2CMHRLo51Ua+eTM9kXEXQtMzHBczHogwE="},
            "wrapped_vmk":"l6isi5hh6aaWtO8PGE/4TL6KfeO6Nj4sWbD6WXHbBwI9GMtDLH+2bnfDIjIgnPIx","nonce":"7T1qFo2dqBU6IO1C"}]}"#;
        let vmk = unlock_with_password(hub, "correct-horse-battery").unwrap();
        assert_eq!(crate::util::hex(&vmk), "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff");
        assert!(unlock_with_password(hub, "wrong-password").is_err());
        let two = hub.replace("\"protectors\":[{", "\"protectors\":[{\"id\":\"aa\",\"type\":\"password\",\"created\":\"x\",\"label\":\"x\",\"wrapped_vmk\":\"AAAA\",\"nonce\":\"AAAA\"},{");
        assert!(unlock_with_password(&two, "correct-horse-battery").is_err(), "two password protectors fail closed");
    }

    #[test]
    fn save_rewrites_only_data_backs_up_and_refuses_a_changed_file() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        create(&home, "pw", &sample(), Unlock::Protectors);
        let before: Value = serde_json::from_slice(&fs::read(home.join(STORE_FILE)).unwrap()).unwrap();
        let store = Store::open(&home, "pw").unwrap();
        let mut graph = store.graph.clone();
        graph.facts[0].status = "forgotten".to_owned();
        let backups = home.join("mindshare/backups");
        store.save(&graph, &backups).unwrap();
        let after: Value = serde_json::from_slice(&fs::read(home.join(STORE_FILE)).unwrap()).unwrap();
        for field in ["v", "custody", "kdf", "wrappedDek"] {
            assert_eq!(before[field], after[field], "{field} is kept");
        }
        assert_ne!(before["data"], after["data"]);
        assert_eq!(util::file_names(&backups).unwrap().len(), 1);
        assert_eq!(Store::open(&home, "pw").unwrap().graph, graph);
        // The file changed since `store` read it: refused.
        assert!(store.save(&graph, &backups).is_err());
    }

    #[test]
    fn backups_keep_the_newest_twenty() {
        let dir = tempfile::tempdir().unwrap();
        for _ in 0..23 {
            backup(b"x", dir.path()).unwrap();
        }
        assert_eq!(util::file_names(dir.path()).unwrap().len(), KEEP_BACKUPS);
    }
}
