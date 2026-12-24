// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The primitives, run through `lucid-vault`'s FIPS module (AES-256-GCM, PBKDF2-HMAC-SHA256, HMAC-SHA256,
//! random bytes), plus HKDF-SHA256 built on that HMAC (RFC 5869) and the protector file's Fernet `vmk_check`.

use cbc::cipher::block_padding::Pkcs7;
use cbc::cipher::{BlockDecryptMut as _, KeyIvInit as _};
use lucid_vault::fips_crypto::{FipsCrypto, IV_LEN, KEY_LEN, TAG_LEN};

use crate::error::{Error, Result};
use crate::util::ct_eq;

/// The HKDF salt of every Mind Share key.
pub(crate) const HKDF_SALT: &[u8] = b"lucid-mindshare/v1";

fn fips() -> &'static FipsCrypto {
    FipsCrypto::system()
}

/// `N` random bytes from the module's DRBG.
pub(crate) fn random<const N: usize>() -> Result<[u8; N]> {
    let mut out = [0u8; N];
    fips().random(&mut out)?;
    Ok(out)
}

/// PBKDF2-HMAC-SHA256 to a 32-byte key.
pub(crate) fn pbkdf2(password: &[u8], salt: &[u8], rounds: u32) -> Result<[u8; KEY_LEN]> {
    let mut out = [0u8; KEY_LEN];
    fips().pbkdf2_sha256(password, salt, rounds, &mut out)?;
    Ok(out)
}

/// HMAC-SHA256.
pub(crate) fn hmac(key: &[u8], data: &[u8]) -> Result<[u8; 32]> {
    Ok(fips().hmac_sha256(key, data)?)
}

/// An AES-256-GCM seal: nonce, ciphertext and tag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Gcm {
    pub(crate) iv: [u8; IV_LEN],
    pub(crate) ct: Vec<u8>,
    pub(crate) tag: [u8; TAG_LEN],
}

impl Gcm {
    /// `ct || tag`, the layout Python's `AESGCM` and the segment files use.
    pub(crate) fn joined(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.ct.len() + TAG_LEN);
        out.extend_from_slice(&self.ct);
        out.extend_from_slice(&self.tag);
        out
    }
}

/// AES-256-GCM with a fresh random 12-byte nonce.
pub(crate) fn seal(key: &[u8; KEY_LEN], plain: &[u8], aad: &[u8]) -> Result<Gcm> {
    let iv = random::<IV_LEN>()?;
    let sealed = fips().aes_gcm_encrypt(key, &iv, plain, aad)?;
    Ok(Gcm {
        iv,
        ct: sealed.ct,
        tag: sealed.tag,
    })
}

/// Opens [`seal`]'s output. A wrong key, wrong `aad` or any changed byte is an error.
pub(crate) fn open(key: &[u8; KEY_LEN], iv: &[u8], ct: &[u8], tag: &[u8], aad: &[u8]) -> Result<Vec<u8>> {
    Ok(fips().aes_gcm_decrypt(key, iv, ct, tag, aad)?)
}

/// Opens a `ct || tag` blob.
pub(crate) fn open_joined(key: &[u8; KEY_LEN], iv: &[u8], blob: &[u8], aad: &[u8]) -> Result<Vec<u8>> {
    if blob.len() < TAG_LEN {
        return Err(Error::msg("sealed data is shorter than its tag"));
    }
    let (ct, tag) = blob.split_at(blob.len() - TAG_LEN);
    open(key, iv, ct, tag, aad)
}

/// HKDF-SHA256 (RFC 5869): extract with `salt`, expand with `info` into `out` (at most 255 blocks).
pub(crate) fn hkdf(ikm: &[u8], salt: &[u8], info: &[u8], out: &mut [u8]) -> Result<()> {
    let prk = hmac(salt, ikm)?;
    let mut previous: Vec<u8> = Vec::new();
    let mut counter: u8 = 1;
    for chunk in out.chunks_mut(32) {
        let mut message = Vec::with_capacity(previous.len() + info.len() + 1);
        message.extend_from_slice(&previous);
        message.extend_from_slice(info);
        message.push(counter);
        let block = hmac(&prk, &message)?;
        chunk.copy_from_slice(&block[..chunk.len()]);
        previous = block.to_vec();
        counter = counter
            .checked_add(1)
            .ok_or_else(|| Error::msg("HKDF output too long"))?;
    }
    Ok(())
}

/// A 32-byte key from `ikm` for `info`, under the Mind Share salt.
pub(crate) fn derive_key(ikm: &[u8], info: &str) -> Result<[u8; KEY_LEN]> {
    let mut out = [0u8; KEY_LEN];
    hkdf(ikm, HKDF_SALT, info.as_bytes(), &mut out)?;
    Ok(out)
}

// ---- Fernet vmk_check (https://github.com/fernet/spec), as harness/personal/protectors.ts ----

const VMK_CHECK_PLAINTEXT: &[u8] = b"LUCID_VMK_V1";

/// Does `token` prove `vmk`? The exact check of `vmkCheckOk`: version byte 0x80, HMAC-SHA256 under the first
/// half of the key, then AES-128-CBC under the second half decrypting to `LUCID_VMK_V1`.
pub(crate) fn vmk_check_ok(vmk: &[u8], token: &str) -> bool {
    let standard: String = token
        .chars()
        .map(|c| match c {
            '-' => '+',
            '_' => '/',
            other => other,
        })
        .collect();
    let Ok(raw) = crate::util::unb64(&standard, "vmk_check") else {
        return false;
    };
    if vmk.len() != KEY_LEN || raw.len() < 1 + 8 + 16 + 16 + 32 || raw[0] != 0x80 {
        return false;
    }
    let (body, mac) = raw.split_at(raw.len() - 32);
    let Ok(expected) = hmac(&vmk[..16], body) else {
        return false;
    };
    if !ct_eq(mac, &expected) {
        return false;
    }
    let Ok(decryptor) = cbc::Decryptor::<aes::Aes128>::new_from_slices(&vmk[16..32], &body[9..25]) else {
        return false;
    };
    let mut buffer = body[25..].to_vec();
    decryptor
        .decrypt_padded_mut::<Pkcs7>(&mut buffer)
        .is_ok_and(|plain| plain == VMK_CHECK_PLAINTEXT)
}

#[cfg(test)]
pub(crate) mod testing {
    //! Writers that only tests need: a Fernet `vmk_check`, as `makeVmkCheck`.

    use cbc::cipher::{BlockEncryptMut as _, KeyIvInit as _};

    use super::{KEY_LEN, Pkcs7, VMK_CHECK_PLAINTEXT, hmac, random};

    pub(crate) fn make_vmk_check(vmk: &[u8; KEY_LEN]) -> String {
        let iv = random::<16>().expect("random");
        let mut block = [0u8; 16];
        block[..VMK_CHECK_PLAINTEXT.len()].copy_from_slice(VMK_CHECK_PLAINTEXT);
        let encryptor = cbc::Encryptor::<aes::Aes128>::new_from_slices(&vmk[16..32], &iv).expect("key");
        let ct = encryptor
            .encrypt_padded_mut::<Pkcs7>(&mut block, VMK_CHECK_PLAINTEXT.len())
            .expect("one block")
            .to_vec();
        let mut body = vec![0x80];
        body.extend_from_slice(&1_766_484_900u64.to_be_bytes());
        body.extend_from_slice(&iv);
        body.extend_from_slice(&ct);
        let mac = hmac(&vmk[..16], &body).expect("hmac");
        body.extend_from_slice(&mac);
        crate::util::b64(&body).replace('+', "-").replace('/', "_")
    }
}

#[cfg(test)]
mod tests {
    use super::testing::make_vmk_check;
    use super::*;
    use crate::util::hex;

    fn unhex(text: &str) -> Vec<u8> {
        (0..text.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn hkdf_matches_rfc_5869_case_1() {
        let ikm = [0x0bu8; 22];
        let salt = unhex("000102030405060708090a0b0c");
        let info = unhex("f0f1f2f3f4f5f6f7f8f9");
        let mut output = [0u8; 42];
        hkdf(&ikm, &salt, &info, &mut output).unwrap();
        assert_eq!(
            hex(&output),
            "3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf34007208d5b887185865"
        );
    }

    #[test]
    fn derived_keys_are_stable_and_separated() {
        let a = derive_key(b"some input key material", "root").unwrap();
        assert_eq!(a, derive_key(b"some input key material", "root").unwrap());
        assert_ne!(a, derive_key(b"some input key material", "mind/epoch/0").unwrap());
        assert_ne!(a, derive_key(b"other input key material", "root").unwrap());
    }

    #[test]
    fn hub_vmk_check_verifies_and_rejects_other_keys() {
        // Written by the Hub's vault_protectors.py (pinned in harness/personal/protectors.test.ts).
        let vmk = unhex("00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff");
        let token = "gAAAAABq2taxi9OS9-PSziVV-dyzwSUVM_MYEHoXC1pVVLRH_W9Y-Pch7o1qXDI38lpBRjRbf2rRcd2nZw8UwjbykMPLMS9rKg==";
        assert!(vmk_check_ok(&vmk, token));
        let mut other = vmk.clone();
        other[31] ^= 1;
        assert!(!vmk_check_ok(&other, token));
        assert!(!vmk_check_ok(&vmk, "gAAAA"));
    }

    #[test]
    fn our_vmk_check_round_trips() {
        let vmk = random::<32>().unwrap();
        assert!(vmk_check_ok(&vmk, &make_vmk_check(&vmk)));
    }

    #[test]
    fn gcm_rejects_a_flipped_bit_and_a_wrong_aad() {
        let key = random::<32>().unwrap();
        let sealed = seal(&key, b"hello", b"aad").unwrap();
        assert_eq!(open(&key, &sealed.iv, &sealed.ct, &sealed.tag, b"aad").unwrap(), b"hello");
        assert!(open(&key, &sealed.iv, &sealed.ct, &sealed.tag, b"other").is_err());
        let mut joined = sealed.joined();
        joined[0] ^= 1;
        assert!(open_joined(&key, &sealed.iv, &joined, b"aad").is_err());
    }
}
