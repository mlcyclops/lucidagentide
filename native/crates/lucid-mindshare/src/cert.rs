// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The signed public documents in the folder: device certificates and revocations (signed by the root key) and
//! device status files (signed by the device key). Each signature is Ed25519 over SHA-256 of a canonical
//! encoding: the JSON array of the document's fields in a fixed order, without `sig`.

use ed25519_dalek::{SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::error::{Error, Result};
use crate::keys::{self, device_id, pub_b64, pub_from_b64};

const CERT_KIND: &str = "lucid-mindshare-device";
const STATUS_KIND: &str = "lucid-mindshare-device-status";
const REVOCATION_KIND: &str = "lucid-mindshare-revocation";
/// The values of `device_kind`.
pub(crate) const DEVICE_KINDS: [&str; 3] = ["desktop", "laptop", "headless"];

/// A device certificate, signed by the root key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DeviceCert {
    pub(crate) v: u32,
    pub(crate) kind: String,
    pub(crate) user: String,
    pub(crate) device: String,
    pub(crate) name: String,
    pub(crate) os: String,
    pub(crate) arch: String,
    pub(crate) device_kind: String,
    pub(crate) sign_pub: String,
    pub(crate) created: String,
    pub(crate) sig: String,
}

/// What a new certificate says about its device.
#[derive(Debug, Clone)]
pub(crate) struct DeviceInfo {
    pub(crate) name: String,
    pub(crate) device_kind: String,
    pub(crate) os: String,
    pub(crate) arch: String,
}

impl DeviceCert {
    fn canonical(&self) -> Vec<u8> {
        json!([
            self.v,
            self.kind,
            self.user,
            self.device,
            self.name,
            self.os,
            self.arch,
            self.device_kind,
            self.sign_pub,
            self.created
        ])
        .to_string()
        .into_bytes()
    }

    /// Issues a certificate for `device_pub` under `root`.
    pub(crate) fn issue(root: &SigningKey, device_pub: &VerifyingKey, info: &DeviceInfo, created: &str) -> Self {
        let mut cert = Self {
            v: 1,
            kind: CERT_KIND.to_owned(),
            user: keys::user_fp(&root.verifying_key()),
            device: device_id(device_pub),
            name: info.name.clone(),
            os: info.os.clone(),
            arch: info.arch.clone(),
            device_kind: info.device_kind.clone(),
            sign_pub: pub_b64(device_pub),
            created: created.to_owned(),
            sig: String::new(),
        };
        cert.sig = keys::sign(root, &cert.canonical());
        cert
    }

    /// Verifies the certificate under the root public key and returns the device's public key.
    ///
    /// # Errors
    /// Wrong version or kind, another user, a device id that is not its key's, an unknown device kind, or a
    /// signature that does not verify.
    pub(crate) fn verify(&self, root_pub: &VerifyingKey) -> Result<VerifyingKey> {
        if self.v != 1 || self.kind != CERT_KIND {
            return Err(Error::msg("not a v1 device certificate"));
        }
        if self.user != keys::user_fp(root_pub) {
            return Err(Error::msg("the certificate belongs to another Mind Share"));
        }
        let device_pub = pub_from_b64(&self.sign_pub, "sign_pub")?;
        if self.device != device_id(&device_pub) {
            return Err(Error::msg("the certificate's device id is not its key's"));
        }
        if !DEVICE_KINDS.contains(&self.device_kind.as_str()) {
            return Err(Error::msg("unknown device kind"));
        }
        keys::verify(root_pub, &self.canonical(), &self.sig)
            .map_err(|_| Error::msg("the certificate's signature does not verify under the root key"))?;
        Ok(device_pub)
    }
}

/// A device's own status, signed by its device key and rewritten at every export.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DeviceStatus {
    pub(crate) v: u32,
    pub(crate) kind: String,
    pub(crate) user: String,
    pub(crate) device: String,
    pub(crate) last_seen: String,
    pub(crate) head_seq: u64,
    pub(crate) facts: u64,
    pub(crate) app_version: String,
    pub(crate) sig: String,
}

impl DeviceStatus {
    fn canonical(&self) -> Vec<u8> {
        json!([
            self.v,
            self.kind,
            self.user,
            self.device,
            self.last_seen,
            self.head_seq,
            self.facts,
            self.app_version
        ])
        .to_string()
        .into_bytes()
    }

    /// Signs a status for the device of `key`.
    pub(crate) fn issue(key: &SigningKey, user: &str, last_seen: &str, head_seq: u64, facts: u64) -> Self {
        let mut status = Self {
            v: 1,
            kind: STATUS_KIND.to_owned(),
            user: user.to_owned(),
            device: device_id(&key.verifying_key()),
            last_seen: last_seen.to_owned(),
            head_seq,
            facts,
            app_version: env!("CARGO_PKG_VERSION").to_owned(),
            sig: String::new(),
        };
        status.sig = keys::sign(key, &status.canonical());
        status
    }

    /// Verifies the status against its device's certified key.
    ///
    /// # Errors
    /// Wrong kind, user or device, or a signature that does not verify.
    pub(crate) fn verify(&self, user: &str, device: &str, device_pub: &VerifyingKey) -> Result<()> {
        if self.v != 1 || self.kind != STATUS_KIND || self.user != user || self.device != device {
            return Err(Error::msg("not this device's status"));
        }
        keys::verify(device_pub, &self.canonical(), &self.sig)
    }
}

/// A revocation, signed by the root key: segments of `device` after `cut_seq` are not applied.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Revocation {
    pub(crate) v: u32,
    pub(crate) kind: String,
    pub(crate) user: String,
    pub(crate) device: String,
    pub(crate) cut_seq: u64,
    pub(crate) created: String,
    pub(crate) sig: String,
}

impl Revocation {
    fn canonical(&self) -> Vec<u8> {
        json!([self.v, self.kind, self.user, self.device, self.cut_seq, self.created])
            .to_string()
            .into_bytes()
    }

    /// Signs a revocation of `device` under `root`.
    pub(crate) fn issue(root: &SigningKey, device: &str, cut_seq: u64, created: &str) -> Self {
        let mut revocation = Self {
            v: 1,
            kind: REVOCATION_KIND.to_owned(),
            user: keys::user_fp(&root.verifying_key()),
            device: device.to_owned(),
            cut_seq,
            created: created.to_owned(),
            sig: String::new(),
        };
        revocation.sig = keys::sign(root, &revocation.canonical());
        revocation
    }

    /// Verifies the revocation of `device` under the root public key.
    ///
    /// # Errors
    /// Wrong kind, user or device, or a signature that does not verify.
    pub(crate) fn verify(&self, root_pub: &VerifyingKey, device: &str) -> Result<()> {
        if self.v != 1 || self.kind != REVOCATION_KIND || self.user != keys::user_fp(root_pub) || self.device != device {
            return Err(Error::msg("not a revocation of this device"));
        }
        keys::verify(root_pub, &self.canonical(), &self.sig)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::new_device_key;

    fn info() -> DeviceInfo {
        DeviceInfo {
            name: "Mac | laptop".to_owned(),
            device_kind: "laptop".to_owned(),
            os: "macos".to_owned(),
            arch: "aarch64".to_owned(),
        }
    }

    #[test]
    fn a_certificate_verifies_only_under_its_root_and_unchanged() {
        let root = new_device_key().unwrap();
        let device = new_device_key().unwrap();
        let cert = DeviceCert::issue(&root, &device.verifying_key(), &info(), "2026-12-23T00:00:00.000Z");
        assert_eq!(cert.verify(&root.verifying_key()).unwrap(), device.verifying_key());
        let other_root = new_device_key().unwrap();
        assert!(cert.verify(&other_root.verifying_key()).is_err());
        let mut renamed = cert.clone();
        renamed.name = "Evil".to_owned();
        assert!(renamed.verify(&root.verifying_key()).is_err());
        let mut swapped = cert;
        swapped.sign_pub = pub_b64(&other_root.verifying_key());
        assert!(swapped.verify(&root.verifying_key()).is_err());
    }

    #[test]
    fn status_and_revocation_verify_and_reject_changes() {
        let root = new_device_key().unwrap();
        let device = new_device_key().unwrap();
        let user = keys::user_fp(&root.verifying_key());
        let id = device_id(&device.verifying_key());
        let status = DeviceStatus::issue(&device, &user, "2026-12-23T00:00:00.000Z", 3, 12);
        status.verify(&user, &id, &device.verifying_key()).unwrap();
        let mut more = status;
        more.facts = 13;
        assert!(more.verify(&user, &id, &device.verifying_key()).is_err());
        let revocation = Revocation::issue(&root, &id, 4, "2026-12-23T00:00:00.000Z");
        revocation.verify(&root.verifying_key(), &id).unwrap();
        assert!(revocation.verify(&root.verifying_key(), "0000000000000000").is_err());
        let mut later = revocation;
        later.cut_seq = 9;
        assert!(later.verify(&root.verifying_key(), &id).is_err());
    }
}
