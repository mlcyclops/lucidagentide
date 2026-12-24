// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Keys. From the recovery code (HKDF-SHA256, salt `lucid-mindshare/v1`): the root Ed25519 key (info `root`),
//! which signs device certificates and revocations, and the mind key (info `mind/epoch/0`), which encrypts every
//! segment. Each device has its own random Ed25519 key. The device and state files on a machine are sealed
//! under a key derived from the knowledge graph's VMK (info `lucid-mindshare/device-seal/v1`).

use ed25519_dalek::{Signature, Signer as _, SigningKey, VerifyingKey};
use lucid_vault::fips_crypto::KEY_LEN;

use crate::code::RecoveryCode;
use crate::crypto;
use crate::error::{Error, Result};
use crate::util::{b64, sha256, sha256_hex, unb64_array};

/// HKDF info of the root signing seed.
const ROOT_INFO: &str = "root";
/// HKDF info of the content key of epoch 0 (v0 has one epoch for all time).
const MIND_INFO: &str = "mind/epoch/0";
/// HKDF info of the key that seals this machine's device and state files.
const DEVICE_SEAL_INFO: &str = "lucid-mindshare/device-seal/v1";

/// What the recovery code yields.
pub(crate) struct Identity {
    pub(crate) root: SigningKey,
    pub(crate) mind: [u8; KEY_LEN],
}

impl Identity {
    /// Derives the root key and the mind key.
    pub(crate) fn from_code(code: &RecoveryCode) -> Result<Self> {
        let seed = crypto::derive_key(code.bytes(), ROOT_INFO)?;
        let mind = crypto::derive_key(code.bytes(), MIND_INFO)?;
        Ok(Self {
            root: SigningKey::from_bytes(&seed),
            mind,
        })
    }

    /// The root public key.
    pub(crate) fn root_pub(&self) -> VerifyingKey {
        self.root.verifying_key()
    }

    /// The user fingerprint: the folder this Mind Share lives in.
    pub(crate) fn user_fp(&self) -> String {
        user_fp(&self.root_pub())
    }
}

/// First 16 hex of SHA-256 of the root public key.
pub(crate) fn user_fp(root_pub: &VerifyingKey) -> String {
    sha256_hex(root_pub.as_bytes())[..16].to_owned()
}

/// First 16 hex of SHA-256 of a device public key.
pub(crate) fn device_id(device_pub: &VerifyingKey) -> String {
    sha256_hex(device_pub.as_bytes())[..16].to_owned()
}

/// A fresh device key from the module's DRBG.
pub(crate) fn new_device_key() -> Result<SigningKey> {
    Ok(SigningKey::from_bytes(&crypto::random::<32>()?))
}

/// The key that seals this machine's device and state files, from the knowledge graph's VMK.
pub(crate) fn device_seal_key(vmk: &[u8; KEY_LEN]) -> Result<[u8; KEY_LEN]> {
    crypto::derive_key(vmk, DEVICE_SEAL_INFO)
}

/// A public key as base64.
pub(crate) fn pub_b64(key: &VerifyingKey) -> String {
    b64(key.as_bytes())
}

/// A public key from base64.
pub(crate) fn pub_from_b64(text: &str, what: &str) -> Result<VerifyingKey> {
    let bytes = unb64_array::<32>(text, what)?;
    VerifyingKey::from_bytes(&bytes).map_err(|_| Error::msg(format!("{what} is not an Ed25519 public key")))
}

/// Ed25519 over SHA-256 of `canonical`, base64.
pub(crate) fn sign(key: &SigningKey, canonical: &[u8]) -> String {
    b64(&key.sign(&sha256(canonical)).to_bytes())
}

/// Checks [`sign`]'s output (strict verification: no malleable or small-order signatures).
pub(crate) fn verify(key: &VerifyingKey, canonical: &[u8], sig_b64: &str) -> Result<()> {
    let bytes = unb64_array::<64>(sig_b64, "signature")?;
    key.verify_strict(&sha256(canonical), &Signature::from_bytes(&bytes))
        .map_err(|_| Error::msg("signature does not verify"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_derivations_are_stable() {
        let code = RecoveryCode::parse(&RecoveryCode::generate().unwrap().display()).unwrap();
        let a = Identity::from_code(&code).unwrap();
        let b = Identity::from_code(&code).unwrap();
        assert_eq!(a.root_pub(), b.root_pub());
        assert_eq!(a.mind, b.mind);
        assert_eq!(a.user_fp().len(), 16);
        assert_ne!(a.root.to_bytes(), a.mind, "root seed and mind key are separate HKDF outputs");
        let other = Identity::from_code(&RecoveryCode::generate().unwrap()).unwrap();
        assert_ne!(a.user_fp(), other.user_fp());
    }

    #[test]
    fn signatures_bind_the_bytes_and_the_key() {
        let key = new_device_key().unwrap();
        let sig = sign(&key, b"header");
        verify(&key.verifying_key(), b"header", &sig).unwrap();
        assert!(verify(&key.verifying_key(), b"headeR", &sig).is_err());
        let other = new_device_key().unwrap();
        assert!(verify(&other.verifying_key(), b"header", &sig).is_err());
        assert_eq!(device_id(&key.verifying_key()).len(), 16);
        let round = pub_from_b64(&pub_b64(&key.verifying_key()), "k").unwrap();
        assert_eq!(round, key.verifying_key());
    }
}
