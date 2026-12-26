// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Windows: CNG (`bcrypt.dll`), and the registry values the claim and the policy depend on.

use std::ptr::{null, null_mut};

use windows_sys::Wdk::System::SystemServices::RtlGetVersion;
use windows_sys::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, NTSTATUS, STATUS_AUTH_TAG_MISMATCH,
};
use windows_sys::Win32::Security::Cryptography::{
    BCRYPT_AES_ALGORITHM, BCRYPT_ALG_HANDLE, BCRYPT_ALG_HANDLE_HMAC_FLAG,
    BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO, BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO_VERSION,
    BCRYPT_CHAIN_MODE_GCM, BCRYPT_CHAINING_MODE, BCRYPT_KEY_HANDLE, BCRYPT_SHA256_ALGORITHM,
    BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptDecrypt, BCryptDeriveKeyPBKDF2, BCryptDestroyKey,
    BCryptEncrypt, BCryptGenRandom, BCryptGenerateSymmetricKey, BCryptHash,
    BCryptOpenAlgorithmProvider, BCryptSetProperty,
};
use windows_sys::Win32::System::Registry::{
    HKEY_LOCAL_MACHINE, REG_ROUTINE_FLAGS, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW,
};
use windows_sys::Win32::System::SystemInformation::OSVERSIONINFOW;
use windows_sys::core::PCWSTR;

use super::{
    Claim, CryptoError, CryptoModule, Module, Outcome, Probe, SHA256_LEN, Sealed, TAG_LEN, input,
    length, windows_cng_claim, wipe,
};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// Reads one value under `HKEY_LOCAL_MACHINE` into `out`; the byte count, `None` when there is no such
/// value, `Err` when it is there but unreadable, of another type or longer than `out`.
fn registry_value(
    key: &str,
    name: &str,
    kind: REG_ROUTINE_FLAGS,
    out: &mut [u16],
) -> Result<Option<usize>, ()> {
    let (key, name) = (wide(key), wide(name));
    let mut bytes = u32::try_from(size_of_val(out)).map_err(|_| ())?;
    // SAFETY: both names are NUL-terminated, and `out` is writable for `bytes` bytes.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            name.as_ptr(),
            kind,
            null_mut(),
            out.as_mut_ptr().cast(),
            &raw mut bytes,
        )
    };
    match status {
        0 => usize::try_from(bytes).map(Some).map_err(|_| ()),
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Ok(None),
        _ => Err(()),
    }
}

/// A `REG_DWORD` under `HKEY_LOCAL_MACHINE`.
pub(super) fn registry_dword(key: &str, name: &str) -> Result<Option<u32>, ()> {
    let mut out = [0u16; 2];
    let found = registry_value(key, name, RRF_RT_REG_DWORD, &mut out)?;
    Ok(found.map(|_| u32::from(out[1]) << 16 | u32::from(out[0])))
}

/// A `REG_SZ` under `HKEY_LOCAL_MACHINE`, up to 512 KiB.
pub(super) fn registry_text(key: &str, name: &str) -> Result<Option<String>, ()> {
    let mut out = vec![0u16; 256 * 1024];
    let found = registry_value(key, name, RRF_RT_REG_SZ, &mut out)?;
    Ok(found.map(|bytes| {
        let text = out.get(..bytes / 2).unwrap_or_default();
        String::from_utf16_lossy(text)
            .trim_end_matches('\0')
            .to_owned()
    }))
}

/// The running build (`10.0.<build>`), 0 when Windows does not say.
fn windows_build() -> u32 {
    let mut info = OSVERSIONINFOW {
        dwOSVersionInfoSize: u32::try_from(size_of::<OSVERSIONINFOW>()).unwrap_or_default(),
        ..OSVERSIONINFOW::default()
    };
    // SAFETY: `info` is live and carries its own size.
    if unsafe { RtlGetVersion(&raw mut info) } == 0 {
        info.dwBuildNumber
    } else {
        0
    }
}

pub(super) fn probe() -> Probe {
    // An absent value means the policy is off; one that cannot be read is unknown.
    let policy = registry_dword(
        "System\\CurrentControlSet\\Control\\Lsa\\FipsAlgorithmPolicy",
        "Enabled",
    )
    .ok()
    .map(|v| v.is_some_and(|n| n != 0));
    let build = windows_build();
    let ubr = registry_dword("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion", "UBR")
        .ok()
        .flatten();
    let claim = windows_cng_claim(policy, build, ubr);
    let detail = format!(
        "Windows CNG (bcrypt.dll over bcryptprimitives.dll, Windows 10.0.{build}): AES-256-GCM, PBKDF2-HMAC-SHA256, SHA-256, HMAC-SHA256 and the system-preferred DRBG; {}",
        claim.basis
    );
    match Cng::open(&claim, detail) {
        Ok(cng) => Probe {
            module: Some(Box::new(cng)),
            os_fips_policy: policy,
            reason: String::new(),
        },
        Err(e) => Probe {
            module: None,
            os_fips_policy: policy,
            reason: format!("Windows CNG could not be bound ({e})"),
        },
    }
}

fn check(status: NTSTATUS, what: &str) -> Outcome<()> {
    if status == 0 {
        return Ok(());
    }
    Err(CryptoError::Module(format!(
        "{what} failed (NTSTATUS 0x{status:x})"
    )))
}

struct Cng {
    /// Algorithm handles stay open for the life of the process.
    aes: BCRYPT_ALG_HANDLE,
    sha: BCRYPT_ALG_HANDLE,
    hmac: BCRYPT_ALG_HANDLE,
    fips: bool,
    detail: String,
}

// SAFETY: algorithm handles may be used from any thread at the same time once their properties are set.
unsafe impl Send for Cng {}
// SAFETY: as above; keys are made per operation.
unsafe impl Sync for Cng {}

struct Key(BCRYPT_KEY_HANDLE);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: the handle came from BCryptGenerateSymmetricKey and is destroyed once.
        unsafe { BCryptDestroyKey(self.0) };
    }
}

fn open_algorithm(name: PCWSTR, flags: u32) -> Outcome<BCRYPT_ALG_HANDLE> {
    let mut handle = null_mut();
    // SAFETY: `handle` is live and `name` a static wide string.
    let status = unsafe { BCryptOpenAlgorithmProvider(&raw mut handle, name, null(), flags) };
    check(status, "BCryptOpenAlgorithmProvider")?;
    Ok(handle)
}

#[derive(Clone, Copy)]
enum Direction {
    Encrypt,
    Decrypt,
}

impl Cng {
    fn open(claim: &Claim, detail: String) -> Outcome<Cng> {
        let aes = open_algorithm(BCRYPT_AES_ALGORITHM, 0)?;
        let mode_bytes = u32::try_from("ChainingModeGCM\0".len() * 2)
            .map_err(|_| CryptoError::Module("mode name".into()))?;
        // SAFETY: the mode is a static wide string of `mode_bytes` bytes with its NUL.
        let status = unsafe {
            BCryptSetProperty(
                aes,
                BCRYPT_CHAINING_MODE,
                BCRYPT_CHAIN_MODE_GCM.cast(),
                mode_bytes,
                0,
            )
        };
        check(status, "BCryptSetProperty(ChainingModeGCM)")?;
        Ok(Cng {
            aes,
            sha: open_algorithm(BCRYPT_SHA256_ALGORITHM, 0)?,
            hmac: open_algorithm(BCRYPT_SHA256_ALGORITHM, BCRYPT_ALG_HANDLE_HMAC_FLAG)?,
            fips: claim.fips,
            detail,
        })
    }

    fn gcm(
        &self,
        direction: Direction,
        key: &[u8],
        iv: &[u8],
        data: &[u8],
        tag: &mut [u8; TAG_LEN],
        aad: &[u8],
    ) -> Outcome<Vec<u8>> {
        let mut handle = null_mut();
        // SAFETY: no key object buffer, so CNG owns it; `key` is readable for its length.
        let status = unsafe {
            BCryptGenerateSymmetricKey(
                self.aes,
                &raw mut handle,
                null_mut(),
                0,
                key.as_ptr(),
                length(key, "AES key")?,
                0,
            )
        };
        check(status, "BCryptGenerateSymmetricKey")?;
        let handle = Key(handle);
        let (mut nonce, mut aad) = (iv.to_vec(), aad.to_vec());
        let info = BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO {
            cbSize: u32::try_from(size_of::<BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO>())
                .unwrap_or_default(),
            dwInfoVersion: BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO_VERSION,
            pbNonce: nonce.as_mut_ptr(),
            cbNonce: length(iv, "nonce")?,
            pbAuthData: if aad.is_empty() {
                null_mut()
            } else {
                aad.as_mut_ptr()
            },
            cbAuthData: length(&aad, "associated data")?,
            pbTag: tag.as_mut_ptr(),
            cbTag: length(&tag[..], "tag")?,
            ..BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO::default()
        };
        let len: u32 = length(data, "AES-GCM")?;
        // One byte at least: a null output is a size query.
        let mut out = vec![0u8; data.len().max(1)];
        let mut written = 0u32;
        let run = match direction {
            Direction::Encrypt => BCryptEncrypt,
            Direction::Decrypt => BCryptDecrypt,
        };
        // SAFETY: `info` and all it points to outlive the call; `out` is writable for `len` bytes.
        let status = unsafe {
            run(
                handle.0,
                input(data),
                len,
                (&raw const info).cast(),
                null_mut(),
                0,
                out.as_mut_ptr(),
                len,
                &raw mut written,
                0,
            )
        };
        if status != 0 {
            wipe(&mut out);
            return Err(match direction {
                Direction::Decrypt if status == STATUS_AUTH_TAG_MISMATCH => CryptoError::Auth,
                _ => CryptoError::Module(format!("BCrypt GCM failed (NTSTATUS 0x{status:x})")),
            });
        }
        if written != len {
            wipe(&mut out);
            return Err(CryptoError::Module(format!(
                "BCrypt GCM returned {written} bytes, expected {len}"
            )));
        }
        out.truncate(data.len());
        Ok(out)
    }

    /// `BCryptHash`; an empty HMAC key goes in as one zero byte, which HMAC pads to the same block.
    fn hash(
        algorithm: BCRYPT_ALG_HANDLE,
        key: Option<&[u8]>,
        data: &[u8],
    ) -> Outcome<[u8; SHA256_LEN]> {
        let mut out = [0u8; SHA256_LEN];
        let key = key.map(|k| if k.is_empty() { &[0u8][..] } else { k });
        // SAFETY: each pointer goes with its own length and `out` holds one SHA-256 digest.
        let status = unsafe {
            BCryptHash(
                algorithm,
                key.map_or(null(), <[u8]>::as_ptr),
                length(key.unwrap_or_default(), "HMAC key")?,
                input(data),
                length(data, "hash")?,
                out.as_mut_ptr(),
                length(&[0u8; SHA256_LEN], "digest")?,
            )
        };
        check(status, "BCryptHash")?;
        Ok(out)
    }
}

impl Module for Cng {
    fn module(&self) -> CryptoModule {
        CryptoModule::WindowsCng
    }
    fn fips(&self) -> bool {
        self.fips
    }
    fn detail(&self) -> &str {
        &self.detail
    }

    fn random(&self, out: &mut [u8]) -> Outcome<()> {
        let len = length(out, "BCryptGenRandom")?;
        // SAFETY: `out` is writable for `len` bytes; a null handle goes with this flag.
        let status = unsafe {
            BCryptGenRandom(
                null_mut(),
                out.as_mut_ptr(),
                len,
                BCRYPT_USE_SYSTEM_PREFERRED_RNG,
            )
        };
        check(status, "BCryptGenRandom")
    }

    fn gcm_encrypt(&self, key: &[u8], iv: &[u8], plain: &[u8], aad: &[u8]) -> Outcome<Sealed> {
        let mut tag = [0u8; TAG_LEN];
        let ct = self.gcm(Direction::Encrypt, key, iv, plain, &mut tag, aad)?;
        Ok(Sealed { ct, tag })
    }

    fn gcm_decrypt(
        &self,
        key: &[u8],
        iv: &[u8],
        ct: &[u8],
        tag: &[u8],
        aad: &[u8],
    ) -> Outcome<Vec<u8>> {
        let mut tag = <[u8; TAG_LEN]>::try_from(tag).map_err(|_| CryptoError::Auth)?;
        self.gcm(Direction::Decrypt, key, iv, ct, &mut tag, aad)
    }

    fn pbkdf2(&self, password: &[u8], salt: &[u8], rounds: u32, out: &mut [u8]) -> Outcome<()> {
        let password = if password.is_empty() {
            &[0u8][..]
        } else {
            password
        };
        let out_len = length(out, "PBKDF2")?;
        // SAFETY: each pointer goes with its own length.
        let status = unsafe {
            BCryptDeriveKeyPBKDF2(
                self.hmac,
                password.as_ptr(),
                length(password, "PBKDF2")?,
                input(salt),
                length(salt, "PBKDF2")?,
                u64::from(rounds),
                out.as_mut_ptr(),
                out_len,
                0,
            )
        };
        check(status, "BCryptDeriveKeyPBKDF2")
    }

    fn sha256(&self, data: &[u8]) -> Outcome<[u8; SHA256_LEN]> {
        Cng::hash(self.sha, None, data)
    }

    fn hmac(&self, key: &[u8], data: &[u8]) -> Outcome<[u8; SHA256_LEN]> {
        Cng::hash(self.hmac, Some(key), data)
    }
}
