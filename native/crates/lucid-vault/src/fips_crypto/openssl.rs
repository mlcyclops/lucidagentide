// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Linux: OpenSSL 3 (`libcrypto.so.3`), used only when its FIPS provider is active. The provider's own
//! algorithms are what `fips=yes` default properties let a fetch return.

use std::ffi::{CStr, c_char, c_int, c_uchar, c_void};
use std::ptr::{null, null_mut};

use libloading::Library;

use super::{
    CryptoError, CryptoModule, IV_LEN, Module, Outcome, Probe, SHA256_LEN, Sealed, TAG_LEN,
    c_functions, input, length, wipe,
};

const SET_IV_LEN: c_int = 0x9;
const GET_TAG: c_int = 0x10;
const SET_TAG: c_int = 0x11;

c_functions!(LibCrypto {
    OpenSSL_version(c_int) -> *const c_char;
    EVP_default_properties_is_fips_enabled(*mut c_void) -> c_int;
    OSSL_PROVIDER_available(*mut c_void, *const c_char) -> c_int;
    EVP_CIPHER_fetch(*mut c_void, *const c_char, *const c_char) -> *mut c_void;
    EVP_MD_fetch(*mut c_void, *const c_char, *const c_char) -> *mut c_void;
    EVP_CIPHER_CTX_new() -> *mut c_void;
    EVP_CIPHER_CTX_free(*mut c_void);
    EVP_CipherInit_ex(*mut c_void, *const c_void, *mut c_void, *const c_uchar, *const c_uchar, c_int) -> c_int;
    EVP_CipherUpdate(*mut c_void, *mut c_uchar, *mut c_int, *const c_uchar, c_int) -> c_int;
    EVP_CipherFinal_ex(*mut c_void, *mut c_uchar, *mut c_int) -> c_int;
    EVP_CIPHER_CTX_ctrl(*mut c_void, c_int, c_int, *mut c_void) -> c_int;
    PKCS5_PBKDF2_HMAC(*const c_char, c_int, *const c_uchar, c_int, c_int, *const c_void, c_int, *mut c_uchar) -> c_int;
    EVP_Digest(*const c_void, usize, *mut c_uchar, *mut u32, *const c_void, *mut c_void) -> c_int;
    HMAC(*const c_void, *const c_void, c_int, *const c_uchar, usize, *mut c_uchar, *mut u32) -> *mut c_uchar;
    RAND_bytes(*mut c_uchar, c_int) -> c_int;
});

pub(super) struct OpenSsl {
    lib: LibCrypto,
    /// Fetched once, never freed.
    cipher: *const c_void,
    digest: *const c_void,
    detail: String,
}

// SAFETY: a fetched algorithm is immutable and OpenSSL lets threads share it; the rest is function pointers.
unsafe impl Send for OpenSsl {}
// SAFETY: as above; every operation makes its own context.
unsafe impl Sync for OpenSsl {}

fn open() -> Result<LibCrypto, String> {
    // SAFETY: loading the distribution's OpenSSL runs only its own initializers.
    let lib = unsafe { Library::new("libcrypto.so.3") }.map_err(|e| e.to_string())?;
    // SAFETY: the declarations above are those of the OpenSSL 3 headers; that ABI is fixed by the soname.
    unsafe { LibCrypto::load(Box::leak(Box::new(lib))) }.map_err(|e| e.to_string())
}

fn version(lib: &LibCrypto) -> String {
    // SAFETY: takes an integer and returns a static string.
    let text = unsafe { (lib.OpenSSL_version)(0) };
    if text.is_null() {
        return "OpenSSL 3".into();
    }
    // SAFETY: not null, NUL-terminated and static, as documented.
    unsafe { CStr::from_ptr(text) }
        .to_string_lossy()
        .into_owned()
}

pub(super) fn probe() -> Probe {
    let lib = match open() {
        Ok(lib) => lib,
        Err(e) => {
            return Probe::none(format!(
                "OpenSSL 3 (libcrypto.so.3) could not be bound ({e})"
            ));
        }
    };
    let version = version(&lib);
    let refused = |policy: bool, why: &str| Probe {
        module: None,
        os_fips_policy: Some(policy),
        reason: format!("{version} {why}"),
    };
    // SAFETY: a null context is the default one.
    if unsafe { (lib.EVP_default_properties_is_fips_enabled)(null_mut()) } != 1 {
        return refused(
            false,
            "is present but its default properties do not require fips=yes (not a validated configuration)",
        );
    }
    // SAFETY: the default context and a C string.
    if unsafe { (lib.OSSL_PROVIDER_available)(null_mut(), c"fips".as_ptr()) } != 1 {
        return refused(
            true,
            "requires fips=yes but its FIPS provider is not loaded",
        );
    }
    let detail = format!(
        "{version} with the FIPS provider active (libcrypto.so.3): AES-256-GCM, PBKDF2-HMAC-SHA256, SHA-256, HMAC-SHA256 and the FIPS DRBG; see CMVP for the module certificate of your OS build"
    );
    match OpenSsl::fetch(lib, detail) {
        Some(module) => Probe {
            module: Some(Box::new(module)),
            os_fips_policy: Some(true),
            reason: String::new(),
        },
        None => refused(
            true,
            "FIPS provider did not supply AES-256-GCM and SHA2-256",
        ),
    }
}

/// A cipher context, freed on drop (OpenSSL clears the key in it).
struct Context<'a> {
    lib: &'a LibCrypto,
    raw: *mut c_void,
}

impl Drop for Context<'_> {
    fn drop(&mut self) {
        // SAFETY: `raw` came from EVP_CIPHER_CTX_new and is freed once.
        unsafe { (self.lib.EVP_CIPHER_CTX_free)(self.raw) };
    }
}

fn ok(code: c_int, what: &str) -> Outcome<()> {
    if code == 1 {
        return Ok(());
    }
    Err(CryptoError::Module(format!("{what} failed")))
}

impl OpenSsl {
    fn fetch(lib: LibCrypto, detail: String) -> Option<OpenSsl> {
        // SAFETY: the default context, a C string and no extra properties.
        let cipher = unsafe { (lib.EVP_CIPHER_fetch)(null_mut(), c"AES-256-GCM".as_ptr(), null()) };
        // SAFETY: as above.
        let digest = unsafe { (lib.EVP_MD_fetch)(null_mut(), c"SHA2-256".as_ptr(), null()) };
        (!cipher.is_null() && !digest.is_null()).then_some(OpenSsl {
            lib,
            cipher,
            digest,
            detail,
        })
    }

    /// A context set up for `key` and `iv`, with `aad` already fed. `direction`: 1 encrypts, 0 decrypts.
    fn context(&self, direction: c_int, key: &[u8], iv: &[u8], aad: &[u8]) -> Outcome<Context<'_>> {
        let lib = &self.lib;
        // SAFETY: takes nothing; null is checked below.
        let raw = unsafe { (lib.EVP_CIPHER_CTX_new)() };
        if raw.is_null() {
            return Err(CryptoError::Module("EVP_CIPHER_CTX_new failed".into()));
        }
        let ctx = Context { lib, raw };
        let iv_len = length(iv, "nonce")?;
        ok(
            // SAFETY: a live context and a fetched cipher; no key or nonce yet.
            unsafe {
                (lib.EVP_CipherInit_ex)(raw, self.cipher, null_mut(), null(), null(), direction)
            },
            "EVP_CipherInit_ex",
        )?;
        ok(
            // SAFETY: this control takes no pointer.
            unsafe { (lib.EVP_CIPHER_CTX_ctrl)(raw, SET_IV_LEN, iv_len, null_mut()) },
            "EVP_CTRL_AEAD_SET_IVLEN",
        )?;
        ok(
            // SAFETY: `key` is 32 and `iv` 12 bytes, checked by the caller; -1 keeps the direction.
            unsafe {
                (lib.EVP_CipherInit_ex)(raw, null(), null_mut(), key.as_ptr(), iv.as_ptr(), -1)
            },
            "EVP_CipherInit_ex(key, iv)",
        )?;
        if !aad.is_empty() {
            let (mut n, aad_len) = (0, length(aad, "associated data")?);
            ok(
                // SAFETY: a null output marks associated data; `aad` is readable for its length.
                unsafe {
                    (lib.EVP_CipherUpdate)(raw, null_mut(), &raw mut n, aad.as_ptr(), aad_len)
                },
                "EVP_CipherUpdate(aad)",
            )?;
        }
        Ok(ctx)
    }

    /// The whole body in one update. GCM is a stream mode: as many bytes come out as go in.
    fn body(&self, ctx: &Context<'_>, data: &[u8]) -> Outcome<Vec<u8>> {
        let mut out = vec![0u8; data.len()];
        if data.is_empty() {
            return Ok(out);
        }
        let (mut n, len) = (0, length(data, "AES-GCM")?);
        ok(
            // SAFETY: `data` is readable and `out` writable for `len` bytes.
            unsafe {
                (self.lib.EVP_CipherUpdate)(
                    ctx.raw,
                    out.as_mut_ptr(),
                    &raw mut n,
                    data.as_ptr(),
                    len,
                )
            },
            "EVP_CipherUpdate",
        )?;
        if n != len {
            wipe(&mut out);
            return Err(CryptoError::Module(format!(
                "EVP GCM produced {n} bytes, expected {len}"
            )));
        }
        Ok(out)
    }

    /// Finishes; true when it succeeded (for decryption: the tag is right).
    fn finish(&self, ctx: &Context<'_>) -> bool {
        // GCM writes nothing here; the buffer is a whole block all the same.
        let (mut block, mut n) = ([0u8; 16], 0);
        // SAFETY: a live context and a block-sized buffer.
        unsafe { (self.lib.EVP_CipherFinal_ex)(ctx.raw, block.as_mut_ptr(), &raw mut n) == 1 }
    }
}

impl Module for OpenSsl {
    fn module(&self) -> CryptoModule {
        CryptoModule::OpensslFips
    }
    fn fips(&self) -> bool {
        true
    }
    fn detail(&self) -> &str {
        &self.detail
    }

    fn random(&self, out: &mut [u8]) -> Outcome<()> {
        let n = length(out, "RAND_bytes")?;
        // SAFETY: `out` is writable for `n` bytes.
        ok(
            unsafe { (self.lib.RAND_bytes)(out.as_mut_ptr(), n) },
            "RAND_bytes",
        )
    }

    fn gcm_encrypt(&self, key: &[u8], iv: &[u8], plain: &[u8], aad: &[u8]) -> Outcome<Sealed> {
        debug_assert_eq!(iv.len(), IV_LEN, "checked by the caller");
        let ctx = self.context(1, key, iv, aad)?;
        let ct = self.body(&ctx, plain)?;
        if !self.finish(&ctx) {
            return Err(CryptoError::Module("EVP_CipherFinal_ex failed".into()));
        }
        let mut tag = [0u8; TAG_LEN];
        let n = length(&tag, "tag")?;
        ok(
            // SAFETY: `tag` is writable for the `n` bytes asked for.
            unsafe { (self.lib.EVP_CIPHER_CTX_ctrl)(ctx.raw, GET_TAG, n, tag.as_mut_ptr().cast()) },
            "EVP_CTRL_AEAD_GET_TAG",
        )?;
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
        let ctx = self.context(0, key, iv, aad)?;
        let mut plain = self.body(&ctx, ct)?;
        let (mut tag, n) = (tag.to_vec(), length(tag, "tag")?);
        // SAFETY: `tag` is `n` bytes; OpenSSL only reads it.
        let set =
            unsafe { (self.lib.EVP_CIPHER_CTX_ctrl)(ctx.raw, SET_TAG, n, tag.as_mut_ptr().cast()) };
        // Only the final step compares the tag.
        let failed = if set != 1 {
            CryptoError::Module("EVP_CTRL_AEAD_SET_TAG failed".into())
        } else if !self.finish(&ctx) {
            CryptoError::Auth
        } else {
            return Ok(plain);
        };
        wipe(&mut plain);
        Err(failed)
    }

    fn pbkdf2(&self, password: &[u8], salt: &[u8], rounds: u32, out: &mut [u8]) -> Outcome<()> {
        let rounds = c_int::try_from(rounds)
            .map_err(|_| CryptoError::BadInput("PBKDF2 iteration count is too large".into()))?;
        let (pw_len, salt_len, out_len) = (
            length(password, "PBKDF2")?,
            length(salt, "PBKDF2")?,
            length(out, "PBKDF2")?,
        );
        ok(
            // SAFETY: each pointer goes with its own length, and `digest` was fetched.
            unsafe {
                (self.lib.PKCS5_PBKDF2_HMAC)(
                    input(password).cast(),
                    pw_len,
                    input(salt),
                    salt_len,
                    rounds,
                    self.digest,
                    out_len,
                    out.as_mut_ptr(),
                )
            },
            "PKCS5_PBKDF2_HMAC",
        )
    }

    fn sha256(&self, data: &[u8]) -> Outcome<[u8; SHA256_LEN]> {
        let mut out = [0u8; SHA256_LEN];
        ok(
            // SAFETY: `data` is readable for its length and `out` holds one SHA-256 digest.
            unsafe {
                (self.lib.EVP_Digest)(
                    input(data).cast(),
                    data.len(),
                    out.as_mut_ptr(),
                    null_mut(),
                    self.digest,
                    null_mut(),
                )
            },
            "EVP_Digest",
        )?;
        Ok(out)
    }

    fn hmac(&self, key: &[u8], data: &[u8]) -> Outcome<[u8; SHA256_LEN]> {
        let mut out = [0u8; SHA256_LEN];
        let key_len = length(key, "HMAC")?;
        // SAFETY: each pointer goes with its own length and `out` holds one SHA-256 digest.
        let done = unsafe {
            (self.lib.HMAC)(
                self.digest,
                input(key).cast(),
                key_len,
                input(data),
                data.len(),
                out.as_mut_ptr(),
                null_mut(),
            )
        };
        if done.is_null() {
            return Err(CryptoError::Module("HMAC failed".into()));
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{RustCrypto, known_answers};
    use super::*;

    /// The binding itself, over whatever provider is active: a machine with the FIPS provider is rare, and
    /// the calls are the same. `None` where OpenSSL 3 is not installed.
    fn binding() -> Option<OpenSsl> {
        OpenSsl::fetch(open().ok()?, String::new())
    }

    #[test]
    fn the_binding_passes_the_known_answers() {
        let Some(m) = binding() else { return };
        let failed: Vec<_> = known_answers(&m).into_iter().filter(|k| !k.ok).collect();
        assert_eq!(failed, []);
    }

    /// Only a tag that does not verify says anything about the data.
    #[test]
    fn a_tag_openssl_will_not_take_is_a_module_failure() {
        let Some(m) = binding() else { return };
        let sealed = m.gcm_encrypt(&[1; 32], &[2; 12], b"text", b"").unwrap();
        let long = [sealed.tag.as_slice(), &[0]].concat();
        let opened = m.gcm_decrypt(&[1; 32], &[2; 12], &sealed.ct, &long, b"");
        assert!(matches!(opened, Err(CryptoError::Module(_))), "{opened:?}");
    }

    #[test]
    fn the_binding_and_the_compiled_in_module_agree() {
        let Some(m) = binding() else { return };
        let r = RustCrypto {
            detail: String::new(),
        };
        let bytes = |n: usize| (0..n).map(|i| u8::try_from(i % 251).unwrap()).collect();
        let (key, iv): (Vec<u8>, Vec<u8>) = (bytes(32), bytes(12));
        for n in [0, 1, 15, 16, 17, 4101] {
            let data: Vec<u8> = bytes(n);
            assert_eq!(m.sha256(&data), r.sha256(&data));
            for k in [0, 1, 64, 65] {
                let k: Vec<u8> = bytes(k);
                assert_eq!(m.hmac(&k, &data), r.hmac(&k, &data));
            }
            for aad in [vec![], bytes(20)] {
                let sealed = m.gcm_encrypt(&key, &iv, &data, &aad).unwrap();
                assert_eq!(Ok(sealed.clone()), r.gcm_encrypt(&key, &iv, &data, &aad));
                let open = |tag: &[u8]| m.gcm_decrypt(&key, &iv, &sealed.ct, tag, &aad);
                assert_eq!(open(&sealed.tag), Ok(data.clone()));
                let mut bad = sealed.tag;
                bad[15] ^= 1;
                assert_eq!(open(&bad), Err(CryptoError::Auth));
            }
        }
        for (pw, salt, rounds, len) in [(0, 16, 1, 32), (8, 16, 1000, 32), (65, 32, 5, 100)] {
            let (pw, salt): (Vec<u8>, Vec<u8>) = (bytes(pw), bytes(salt));
            let (mut a, mut b) = (vec![0; len], vec![0; len]);
            m.pbkdf2(&pw, &salt, rounds, &mut a).unwrap();
            r.pbkdf2(&pw, &salt, rounds, &mut b).unwrap();
            assert_eq!(a, b);
        }
    }
}
