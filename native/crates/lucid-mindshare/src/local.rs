// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! This machine's files under `<omp_home>/mindshare/`: `device.json` (public identity in clear, the device key,
//! mind key and root public key sealed), `state.json` (the sync state, sealed), the local `outbox/` of segments
//! not yet in the folder, and `backups/` of the store. Both seals are AES-256-GCM under a key derived from the
//! knowledge graph's VMK, so every run that needs a secret needs the knowledge graph unlocked, and the recovery
//! code itself is never stored here.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use ed25519_dalek::{SigningKey, VerifyingKey};
use lucid_vault::fips_crypto::KEY_LEN;
use serde::{Deserialize, Serialize};

use crate::cert::DeviceCert;
use crate::crypto;
use crate::error::{Error, Result};
use crate::journal::{Cursor, SealedSegment};
use crate::keys::{self, pub_b64, pub_from_b64};
use crate::util::{self, Access, b64, unb64, unb64_array};

/// `<omp_home>/mindshare/` and its files.
#[derive(Debug, Clone)]
pub(crate) struct Home {
    omp_home: PathBuf,
    dir: PathBuf,
}

impl Home {
    /// The paths under `omp_home`.
    pub(crate) fn new(omp_home: &Path) -> Self {
        Self {
            omp_home: omp_home.to_path_buf(),
            dir: omp_home.join("mindshare"),
        }
    }

    /// The LUCID home (where the store lives).
    pub(crate) fn omp_home(&self) -> &Path {
        &self.omp_home
    }

    /// `device.json`.
    pub(crate) fn device_path(&self) -> PathBuf {
        self.dir.join("device.json")
    }

    /// `state.json`.
    pub(crate) fn state_path(&self) -> PathBuf {
        self.dir.join("state.json")
    }

    /// `outbox/`.
    pub(crate) fn outbox(&self) -> PathBuf {
        self.dir.join("outbox")
    }

    /// `backups/`.
    pub(crate) fn backups(&self) -> PathBuf {
        self.dir.join("backups")
    }
}

/// An `{iv, tag, ct}` seal, base64, as the store's own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SealedBlob {
    pub(crate) iv: String,
    pub(crate) tag: String,
    pub(crate) ct: String,
}

impl SealedBlob {
    fn seal(key: &[u8; KEY_LEN], plain: &[u8], aad: &str) -> Result<Self> {
        let sealed = crypto::seal(key, plain, aad.as_bytes())?;
        Ok(Self {
            iv: b64(&sealed.iv),
            tag: b64(&sealed.tag),
            ct: b64(&sealed.ct),
        })
    }

    fn open(&self, key: &[u8; KEY_LEN], aad: &str, what: &str) -> Result<Vec<u8>> {
        let iv = unb64(&self.iv, what)?;
        let tag = unb64(&self.tag, what)?;
        let ct = unb64(&self.ct, what)?;
        crypto::open(key, &iv, &ct, &tag, aad.as_bytes()).map_err(|_| {
            Error::msg(format!(
                "{what} did not open with this knowledge graph's key (was the store replaced?)"
            ))
        })
    }
}

/// `device.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DeviceFile {
    pub(crate) v: u32,
    pub(crate) user: String,
    pub(crate) device: String,
    pub(crate) name: String,
    pub(crate) folder: String,
    /// The root public key (base64), in clear so `devices` and `status` work without the unlock.
    pub(crate) root_pub: String,
    pub(crate) cert: DeviceCert,
    pub(crate) sealed_secret: SealedBlob,
}

#[derive(Serialize, Deserialize)]
struct Secret {
    device_sign_seed: String,
    mind_key: String,
    root_pub: String,
}

/// The device's secrets, unsealed.
pub(crate) struct Secrets {
    pub(crate) device_key: SigningKey,
    pub(crate) mind_key: [u8; KEY_LEN],
}

fn device_aad(device: &str) -> String {
    format!("lucid-mindshare/device/v1|{device}")
}

fn state_aad(device: &str) -> String {
    format!("lucid-mindshare/state/v1|{device}")
}

impl DeviceFile {
    /// A new device file with its secrets sealed under `seal_key`.
    pub(crate) fn create(
        cert: DeviceCert,
        folder: &Path,
        root_pub: &VerifyingKey,
        secrets: &Secrets,
        seal_key: &[u8; KEY_LEN],
    ) -> Result<Self> {
        let secret = Secret {
            device_sign_seed: b64(&secrets.device_key.to_bytes()),
            mind_key: b64(&secrets.mind_key),
            root_pub: pub_b64(root_pub),
        };
        let plain = serde_json::to_vec(&secret).map_err(|e| Error::msg(format!("device secret encode: {e}")))?;
        Ok(Self {
            v: 1,
            user: cert.user.clone(),
            device: cert.device.clone(),
            name: cert.name.clone(),
            folder: folder.display().to_string(),
            root_pub: pub_b64(root_pub),
            sealed_secret: SealedBlob::seal(seal_key, &plain, &device_aad(&cert.device))?,
            cert,
        })
    }

    /// Reads `device.json`, or `None` when this machine is not in a Mind Share.
    pub(crate) fn load(home: &Home) -> Result<Option<Self>> {
        let path = home.device_path();
        let Some(bytes) = util::read_optional(&path)? else {
            return Ok(None);
        };
        let file: Self = serde_json::from_slice(&bytes)
            .map_err(|e| Error::msg(format!("{} is malformed: {e}", path.display())))?;
        if file.v != 1 || file.cert.device != file.device || file.cert.user != file.user {
            return Err(Error::msg(format!("{} is not a v1 device file", path.display())));
        }
        Ok(Some(file))
    }

    /// Reads `device.json`, or explains how to set this machine up.
    pub(crate) fn require(home: &Home) -> Result<Self> {
        Self::load(home)?.ok_or_else(|| {
            Error::msg("this machine is not in a Mind Share yet; run `lucid-mindshare init` or `lucid-mindshare join`")
        })
    }

    /// Writes `device.json` (owner only).
    pub(crate) fn save(&self, home: &Home) -> Result<()> {
        let path = home.device_path();
        util::ensure_dir(path.parent().unwrap_or(home.omp_home()))?;
        let bytes = serde_json::to_vec_pretty(self).map_err(|e| Error::msg(format!("device file encode: {e}")))?;
        util::atomic_write(&path, &bytes, Access::Private)
    }

    /// The root public key from the clear field.
    pub(crate) fn root_pub(&self) -> Result<VerifyingKey> {
        pub_from_b64(&self.root_pub, "device.json root_pub")
    }

    /// The folder root (without the user fingerprint).
    pub(crate) fn folder(&self) -> PathBuf {
        PathBuf::from(&self.folder)
    }

    /// Unseals the secrets and checks them against the clear fields (a swapped root key or device key fails).
    pub(crate) fn unseal(&self, seal_key: &[u8; KEY_LEN]) -> Result<Secrets> {
        let plain = self
            .sealed_secret
            .open(seal_key, &device_aad(&self.device), "device.json")?;
        let secret: Secret =
            serde_json::from_slice(&plain).map_err(|_| Error::msg("device.json's sealed secret is malformed"))?;
        if secret.root_pub != self.root_pub {
            return Err(Error::msg("device.json's root key does not match its sealed copy"));
        }
        let seed = unb64_array::<32>(&secret.device_sign_seed, "device seed")?;
        let device_key = SigningKey::from_bytes(&seed);
        if keys::device_id(&device_key.verifying_key()) != self.device {
            return Err(Error::msg("device.json's device key does not match its id"));
        }
        Ok(Secrets {
            device_key,
            mind_key: unb64_array::<KEY_LEN>(&secret.mind_key, "mind key")?,
        })
    }
}

/// What this device last exported (or imported) for one `sync_id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Exported {
    /// `active` or `forgotten` for facts; `active` or `removed` for links.
    pub(crate) status: String,
    pub(crate) at: String,
    /// For links: the link's content, so a link removed from the store can still be announced as removed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) link: Option<serde_json::Value>,
}

/// The sync state.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct State {
    pub(crate) seq: u64,
    pub(crate) prev_hash: String,
    #[serde(default)]
    pub(crate) exported: BTreeMap<String, Exported>,
    #[serde(default)]
    pub(crate) cursors: BTreeMap<String, Cursor>,
    #[serde(default)]
    pub(crate) known: BTreeMap<String, bool>,
}

#[derive(Serialize, Deserialize)]
struct StateFile {
    v: u32,
    device: String,
    sealed: SealedBlob,
}

impl State {
    /// Reads and unseals `state.json`; a missing file is a fresh state.
    pub(crate) fn load(home: &Home, device: &str, seal_key: &[u8; KEY_LEN]) -> Result<Self> {
        let path = home.state_path();
        let Some(bytes) = util::read_optional(&path)? else {
            return Ok(Self::default());
        };
        let file: StateFile = serde_json::from_slice(&bytes)
            .map_err(|_| Error::msg(format!("{} is malformed", path.display())))?;
        if file.v != 1 || file.device != device {
            return Err(Error::msg(format!("{} belongs to another device", path.display())));
        }
        let plain = file.sealed.open(seal_key, &state_aad(device), "state.json")?;
        serde_json::from_slice(&plain).map_err(|_| Error::msg("state.json's sealed state is malformed"))
    }

    /// Seals and writes `state.json` (owner only, atomic).
    pub(crate) fn save(&self, home: &Home, device: &str, seal_key: &[u8; KEY_LEN]) -> Result<()> {
        let plain = serde_json::to_vec(self).map_err(|e| Error::msg(format!("state encode: {e}")))?;
        let file = StateFile {
            v: 1,
            device: device.to_owned(),
            sealed: SealedBlob::seal(seal_key, &plain, &state_aad(device))?,
        };
        let path = home.state_path();
        util::ensure_dir(path.parent().unwrap_or(home.omp_home()))?;
        let bytes = serde_json::to_vec(&file).map_err(|e| Error::msg(format!("state encode: {e}")))?;
        util::atomic_write(&path, &bytes, Access::Private)
    }
}

// ---- the local outbox (C2: a segment is on the local disk before any route sees it) ----

/// Puts a sealed segment in the outbox.
pub(crate) fn outbox_put(home: &Home, segment: &SealedSegment) -> Result<()> {
    let dir = home.outbox();
    util::ensure_dir(&dir)?;
    util::atomic_write(&dir.join(&segment.name), &segment.bytes, Access::Private)
}

/// The segments waiting in the outbox, oldest first.
pub(crate) fn outbox_list(home: &Home) -> Result<Vec<SealedSegment>> {
    let dir = home.outbox();
    let mut out = Vec::new();
    for name in util::file_names(&dir)? {
        if crate::journal::parse_segment_name(&name).is_none() {
            continue;
        }
        let path = dir.join(&name);
        let bytes = fs::read(&path).map_err(Error::io(&path))?;
        let hash = util::sha256_hex(&bytes);
        out.push(SealedSegment { name, bytes, hash });
    }
    Ok(out)
}

/// Empties the outbox (a new enrollment must not publish a previous device's leftovers).
pub(crate) fn outbox_clear(home: &Home) -> Result<()> {
    for name in util::file_names(&home.outbox())? {
        outbox_done(home, &name)?;
    }
    Ok(())
}

/// Removes a published segment from the outbox.
pub(crate) fn outbox_done(home: &Home, name: &str) -> Result<()> {
    let path = home.outbox().join(name);
    match fs::remove_file(&path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(Error::Io(path.display().to_string(), e)),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cert::DeviceInfo;
    use crate::keys::new_device_key;

    #[test]
    fn device_and_state_files_seal_round_trip_and_bind_the_key() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(dir.path());
        let root = new_device_key().unwrap();
        let device_key = new_device_key().unwrap();
        let info = DeviceInfo {
            name: "Mac".to_owned(),
            device_kind: "laptop".to_owned(),
            os: "macos".to_owned(),
            arch: "aarch64".to_owned(),
        };
        let cert = DeviceCert::issue(&root, &device_key.verifying_key(), &info, "2026-12-23T00:00:00.000Z");
        let secrets = Secrets { device_key, mind_key: [5u8; 32] };
        let seal_key = [7u8; 32];
        let file = DeviceFile::create(cert, Path::new("/tmp/f"), &root.verifying_key(), &secrets, &seal_key).unwrap();
        file.save(&home).unwrap();
        let loaded = DeviceFile::require(&home).unwrap();
        assert_eq!(loaded, file);
        let back = loaded.unseal(&seal_key).unwrap();
        assert_eq!(back.mind_key, [5u8; 32]);
        assert!(loaded.unseal(&[8u8; 32]).is_err(), "another VMK does not open it");
        let mut swapped = loaded;
        swapped.root_pub = pub_b64(&new_device_key().unwrap().verifying_key());
        assert!(swapped.unseal(&seal_key).is_err(), "a swapped clear root key is caught");

        let mut state = State { seq: 3, ..State::default() };
        state.cursors.insert("x".to_owned(), Cursor { seq: 2, hash: "h".to_owned() });
        state.save(&home, &file.device, &seal_key).unwrap();
        assert_eq!(State::load(&home, &file.device, &seal_key).unwrap(), state);
        assert!(State::load(&home, &file.device, &[8u8; 32]).is_err());
        assert!(State::load(&home, "0000000000000000", &seal_key).is_err());
    }
}
