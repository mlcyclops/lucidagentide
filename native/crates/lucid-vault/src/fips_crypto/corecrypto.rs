// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! macOS: Apple corecrypto through `CommonCrypto`. The one-shot GCM functions are SPI
//! (`CommonCryptorSPI.h`, macOS 10.13 and later), so they are looked up, never linked.

use std::ffi::{CStr, c_char, c_int, c_uchar, c_void};
use std::ptr::null_mut;

use libloading::Library;

use super::{
    CryptoError, CryptoModule, Module, Outcome, Probe, SHA256_LEN, Sealed, TAG_LEN, c_functions,
    corecrypto_claim, input, length, wipe,
};

const ALGORITHM_AES: u32 = 0;
const PBKDF2: u32 = 2;
const PRF_HMAC_SHA256: u32 = 3;
const HMAC_SHA256: u32 = 2;

c_functions!(CommonCrypto {
    CCRandomGenerateBytes(*mut c_void, usize) -> c_int;
    CCKeyDerivationPBKDF(u32, *const c_char, usize, *const u8, usize, u32, u32, *mut u8, usize) -> c_int;
    CC_SHA256(*const c_void, u32, *mut c_uchar) -> *mut c_uchar;
    CCHmac(u32, *const c_void, usize, *const c_void, usize, *mut c_void);
    CCCryptorGCMOneshotEncrypt(u32, *const c_void, usize, *const c_void, usize, *const c_void, usize, *const c_void, usize, *mut c_void, *mut c_void, usize) -> c_int;
    CCCryptorGCMOneshotDecrypt(u32, *const c_void, usize, *const c_void, usize, *const c_void, usize, *const c_void, usize, *mut c_void, *const c_void, usize) -> c_int;
});

struct Corecrypto {
    cc: CommonCrypto,
    fips: bool,
    detail: String,
}

unsafe extern "C" {
    fn sysctlbyname(
        name: *const c_char,
        old: *mut c_void,
        old_len: *mut usize,
        new: *mut c_void,
        new_len: usize,
    ) -> c_int;
}

/// `os.release()`: the Darwin version, empty when the kernel does not say.
fn darwin_release() -> String {
    let mut buf = [0u8; 256];
    let mut len = buf.len();
    // SAFETY: `buf` is writable for `len` bytes, and nothing is set.
    let status = unsafe {
        sysctlbyname(
            c"kern.osrelease".as_ptr(),
            buf.as_mut_ptr().cast(),
            &raw mut len,
            null_mut(),
            0,
        )
    };
    if status != 0 {
        return String::new();
    }
    CStr::from_bytes_until_nul(&buf)
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

pub(super) fn probe() -> Probe {
    let mut problems = Vec::new();
    for path in [
        "/usr/lib/system/libcommonCrypto.dylib",
        "/usr/lib/libSystem.B.dylib",
    ] {
        // SAFETY: a system library, already loaded into every process.
        let bound = unsafe { Library::new(path) }.and_then(|lib| {
            // SAFETY: the declarations above are those of CommonCrypto.h and CommonCryptorSPI.h.
            unsafe { CommonCrypto::load(Box::leak(Box::new(lib))) }
        });
        match bound {
            Ok(cc) => {
                let release = darwin_release();
                let arch = match std::env::consts::ARCH {
                    "aarch64" => "arm64",
                    "x86_64" => "x64",
                    other => other,
                };
                let claim = corecrypto_claim(&release, arch);
                return Probe {
                    module: Some(Box::new(Corecrypto {
                        cc,
                        fips: claim.fips,
                        detail: format!(
                            "Apple corecrypto through CommonCrypto (Darwin {release}): AES-256-GCM, PBKDF2-HMAC-SHA256, SHA-256, HMAC-SHA256 and the system DRBG; {}",
                            claim.basis
                        ),
                    })),
                    os_fips_policy: None,
                    reason: String::new(),
                };
            }
            Err(e) => problems.push(format!("{path}: {e}")),
        }
    }
    Probe::none(format!(
        "CommonCrypto could not be bound ({})",
        problems.join("; ")
    ))
}

fn ok(status: c_int, what: &str) -> Outcome<()> {
    if status == 0 {
        return Ok(());
    }
    Err(CryptoError::Module(format!(
        "{what} failed (status {status})"
    )))
}

impl Module for Corecrypto {
    fn module(&self) -> CryptoModule {
        CryptoModule::MacosCorecrypto
    }
    fn fips(&self) -> bool {
        self.fips
    }
    fn detail(&self) -> &str {
        &self.detail
    }

    fn random(&self, out: &mut [u8]) -> Outcome<()> {
        // SAFETY: `out` is writable for its length.
        let status = unsafe { (self.cc.CCRandomGenerateBytes)(out.as_mut_ptr().cast(), out.len()) };
        ok(status, "CCRandomGenerateBytes")
    }

    fn gcm_encrypt(&self, key: &[u8], iv: &[u8], plain: &[u8], aad: &[u8]) -> Outcome<Sealed> {
        // One byte at least, so the output pointer is real for an empty text.
        let mut ct = vec![0u8; plain.len().max(1)];
        let mut tag = [0u8; TAG_LEN];
        // SAFETY: each pointer goes with its own length; `ct` holds `plain.len()` bytes.
        let status = unsafe {
            (self.cc.CCCryptorGCMOneshotEncrypt)(
                ALGORITHM_AES,
                key.as_ptr().cast(),
                key.len(),
                iv.as_ptr().cast(),
                iv.len(),
                input(aad).cast(),
                aad.len(),
                input(plain).cast(),
                plain.len(),
                ct.as_mut_ptr().cast(),
                tag.as_mut_ptr().cast(),
                TAG_LEN,
            )
        };
        ok(status, "CCCryptorGCMOneshotEncrypt")?;
        ct.truncate(plain.len());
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
        let mut plain = vec![0u8; ct.len().max(1)];
        // SAFETY: as in `gcm_encrypt`; `tag` is only read.
        let status = unsafe {
            (self.cc.CCCryptorGCMOneshotDecrypt)(
                ALGORITHM_AES,
                key.as_ptr().cast(),
                key.len(),
                iv.as_ptr().cast(),
                iv.len(),
                input(aad).cast(),
                aad.len(),
                input(ct).cast(),
                ct.len(),
                plain.as_mut_ptr().cast(),
                tag.as_ptr().cast(),
                tag.len(),
            )
        };
        // The lengths were checked before, so what is left to fail is the tag.
        if status != 0 {
            wipe(&mut plain);
            return Err(CryptoError::Auth);
        }
        plain.truncate(ct.len());
        Ok(plain)
    }

    fn pbkdf2(&self, password: &[u8], salt: &[u8], rounds: u32, out: &mut [u8]) -> Outcome<()> {
        // SAFETY: each pointer goes with its own length.
        let status = unsafe {
            (self.cc.CCKeyDerivationPBKDF)(
                PBKDF2,
                input(password).cast(),
                password.len(),
                input(salt),
                salt.len(),
                PRF_HMAC_SHA256,
                rounds,
                out.as_mut_ptr(),
                out.len(),
            )
        };
        ok(status, "CCKeyDerivationPBKDF")
    }

    fn sha256(&self, data: &[u8]) -> Outcome<[u8; SHA256_LEN]> {
        let mut out = [0u8; SHA256_LEN];
        let len = length(data, "CC_SHA256")?;
        // SAFETY: `data` is readable for `len` bytes and `out` holds one SHA-256 digest.
        let done = unsafe { (self.cc.CC_SHA256)(input(data).cast(), len, out.as_mut_ptr()) };
        if done.is_null() {
            return Err(CryptoError::Module("CC_SHA256 failed".into()));
        }
        Ok(out)
    }

    fn hmac(&self, key: &[u8], data: &[u8]) -> Outcome<[u8; SHA256_LEN]> {
        let mut out = [0u8; SHA256_LEN];
        // SAFETY: each pointer goes with its own length and `out` holds one SHA-256 digest.
        unsafe {
            (self.cc.CCHmac)(
                HMAC_SHA256,
                input(key).cast(),
                key.len(),
                input(data).cast(),
                data.len(),
                out.as_mut_ptr().cast(),
            );
        }
        Ok(out)
    }
}
