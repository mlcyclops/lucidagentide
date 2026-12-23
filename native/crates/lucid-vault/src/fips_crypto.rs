// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The at-rest primitives (AES-256-GCM, PBKDF2-HMAC-SHA256, SHA-256, HMAC-SHA256, random bytes), done by
//! the operating system's FIPS 140 validated module where one is usable (port of
//! `harness/crypto/fips_crypto.ts`, ADR-0473).
//!
//! | Platform | Module | Claimed as validated |
//! | --- | --- | --- |
//! | Windows | CNG (`bcrypt.dll`) | a listed release in its approved mode ([`windows_cng_claim`]) |
//! | macOS | corecrypto through `CommonCrypto` | a listed release and architecture ([`corecrypto_claim`]) |
//! | Linux | OpenSSL 3 (`libcrypto.so.3`) | only when its FIPS provider is active; else it is not used |
//! | any | `RustCrypto`, compiled in | never |
//!
//! A native module is used only after its known-answer tests pass. Every module gives the same bytes for the
//! same input, so nothing on disk depends on which one ran. When a policy requires FIPS ([`FipsPolicy`]) and
//! the module is not a validated one, every operation is refused with [`CryptoError::FipsRequired`].

use std::fmt;
use std::sync::{Arc, OnceLock};

use aes_gcm::aead::AeadInPlace as _;
use aes_gcm::{Aes256Gcm, KeyInit as _, Nonce, Tag};
use hmac::{Hmac, Mac as _};
use sha2::{Digest as _, Sha256};

#[cfg(windows)]
mod cng;
#[cfg(target_os = "macos")]
mod corecrypto;
#[cfg(target_os = "linux")]
mod openssl;
mod policy;

pub use policy::{FipsPolicy, RegistryValues, registry_requires_fips, requires_fips};

/// AES-256 key length.
pub const KEY_LEN: usize = 32;
/// GCM nonce length.
pub const IV_LEN: usize = 12;
/// GCM tag length.
pub const TAG_LEN: usize = 16;
const SHA256_LEN: usize = 32;

/// Overwrites key material that is no longer needed.
pub(crate) fn wipe(bytes: &mut [u8]) {
    bytes.fill(0);
    // Keeps the compiler from dropping the write to memory nothing reads again.
    std::hint::black_box(bytes);
}

/// Who performs the operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum CryptoModule {
    /// Windows CNG.
    WindowsCng,
    /// Apple corecrypto.
    MacosCorecrypto,
    /// OpenSSL 3 with its FIPS provider.
    OpensslFips,
    /// The Rust implementation compiled into LUCID. Not validated.
    RustCrypto,
}

impl CryptoModule {
    /// The name reports and logs use.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::WindowsCng => "windows-cng",
            Self::MacosCorecrypto => "macos-corecrypto",
            Self::OpensslFips => "openssl-fips",
            Self::RustCrypto => "rust-crypto",
        }
    }
}

/// What performs the operations and whether that is a validated module (`cryptoInfo`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct CryptoInfo {
    /// The module in use.
    pub module: CryptoModule,
    /// True only for a FIPS 140 validated operating system module.
    pub fips: bool,
    /// Module, version and the reason for `fips`.
    pub detail: String,
    /// The operating system's own FIPS switch; `None` when unknown or not applicable.
    pub os_fips_policy: Option<bool>,
    /// A policy requires FIPS right now.
    pub required: bool,
}

/// Why an operation gave no result.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum CryptoError {
    /// Policy requires a validated module and none is usable (TS `FipsRequiredError`).
    FipsRequired(String),
    /// Wrong key, wrong associated data or changed bytes (TS `CryptoAuthError`).
    Auth,
    /// A key, nonce, tag, count or length outside what the operation accepts (TS `RangeError`).
    BadInput(String),
    /// The module itself failed.
    Module(String),
}

impl fmt::Display for CryptoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Auth => f.write_str("AES-GCM authentication failed (wrong key or tampered data)"),
            Self::FipsRequired(m) | Self::BadInput(m) | Self::Module(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for CryptoError {}

/// Ciphertext and its tag.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS object")]
pub struct Sealed {
    /// Ciphertext, as long as the plaintext.
    pub ct: Vec<u8>,
    /// Authentication tag.
    pub tag: [u8; TAG_LEN],
}

type Outcome<T> = Result<T, CryptoError>;

/// What a status of `CCCryptorGCMOneshotDecrypt` says. Kept here so that every platform tests it.
#[cfg(any(target_os = "macos", test))]
fn cc_decrypted(status: std::ffi::c_int) -> Outcome<()> {
    match status {
        0 => Ok(()),
        // A tag that does not verify: `kCCUnspecifiedError` carries corecrypto's integrity failure, and
        // `kCCDecodeError` is documented for data that does not decrypt.
        -4308 | -4304 => Err(CryptoError::Auth),
        other => Err(CryptoError::Module(format!(
            "CCCryptorGCMOneshotDecrypt failed (status {other})"
        ))),
    }
}

/// One implementation. [`FipsCrypto`] checks lengths before calling it.
trait Module: Send + Sync {
    fn module(&self) -> CryptoModule;
    fn fips(&self) -> bool;
    fn detail(&self) -> &str;
    fn random(&self, out: &mut [u8]) -> Outcome<()>;
    fn gcm_encrypt(&self, key: &[u8], iv: &[u8], plain: &[u8], aad: &[u8]) -> Outcome<Sealed>;
    fn gcm_decrypt(
        &self,
        key: &[u8],
        iv: &[u8],
        ct: &[u8],
        tag: &[u8],
        aad: &[u8],
    ) -> Outcome<Vec<u8>>;
    fn pbkdf2(&self, password: &[u8], salt: &[u8], rounds: u32, out: &mut [u8]) -> Outcome<()>;
    fn sha256(&self, data: &[u8]) -> Outcome<[u8; SHA256_LEN]>;
    fn hmac(&self, key: &[u8], data: &[u8]) -> Outcome<[u8; SHA256_LEN]>;
}

/// What looking for a native module found.
struct Probe {
    module: Option<Box<dyn Module>>,
    os_fips_policy: Option<bool>,
    /// Why there is no module.
    reason: String,
}

#[cfg_attr(
    windows,
    expect(dead_code, reason = "Windows reports its policy even without a module")
)]
impl Probe {
    fn none(reason: impl Into<String>) -> Self {
        Probe {
            module: None,
            os_fips_policy: None,
            reason: reason.into(),
        }
    }
}

// ---- the compiled-in fallback ----

struct RustCrypto {
    detail: String,
}

impl Module for RustCrypto {
    fn module(&self) -> CryptoModule {
        CryptoModule::RustCrypto
    }
    fn fips(&self) -> bool {
        false
    }
    fn detail(&self) -> &str {
        &self.detail
    }
    fn random(&self, out: &mut [u8]) -> Outcome<()> {
        getrandom::fill(out)
            .map_err(|e| CryptoError::Module(format!("the OS random source failed ({e})")))
    }
    fn gcm_encrypt(&self, key: &[u8], iv: &[u8], plain: &[u8], aad: &[u8]) -> Outcome<Sealed> {
        let mut ct = plain.to_vec();
        let tag = cipher(key)?
            .encrypt_in_place_detached(Nonce::from_slice(iv), aad, &mut ct)
            .map_err(|_| CryptoError::Module("AES-GCM input is too long".into()))?;
        Ok(Sealed {
            ct,
            tag: tag.into(),
        })
    }
    fn gcm_decrypt(
        &self,
        key: &[u8],
        iv: &[u8],
        ct: &[u8],
        tag: &[u8],
        aad: &[u8],
    ) -> Outcome<Vec<u8>> {
        let mut plain = ct.to_vec();
        cipher(key)?
            .decrypt_in_place_detached(Nonce::from_slice(iv), aad, &mut plain, Tag::from_slice(tag))
            .map_err(|_| CryptoError::Auth)?;
        Ok(plain)
    }
    fn pbkdf2(&self, password: &[u8], salt: &[u8], rounds: u32, out: &mut [u8]) -> Outcome<()> {
        pbkdf2::pbkdf2_hmac::<Sha256>(password, salt, rounds, out);
        Ok(())
    }
    fn sha256(&self, data: &[u8]) -> Outcome<[u8; SHA256_LEN]> {
        Ok(Sha256::digest(data).into())
    }
    fn hmac(&self, key: &[u8], data: &[u8]) -> Outcome<[u8; SHA256_LEN]> {
        let mut mac = <Hmac<Sha256> as hmac::Mac>::new_from_slice(key)
            .map_err(|_| CryptoError::Module("HMAC key refused".into()))?;
        mac.update(data);
        Ok(mac.finalize().into_bytes().into())
    }
}

fn cipher(key: &[u8]) -> Outcome<Aes256Gcm> {
    Aes256Gcm::new_from_slice(key).map_err(|_| CryptoError::Module("AES-256 key refused".into()))
}

// ---- helpers of the native modules ----

/// A pointer to `bytes` that is valid even when it is empty: CNG treats a null buffer as a size query.
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
fn input(bytes: &[u8]) -> *const u8 {
    static EMPTY: [u8; 1] = [0];
    if bytes.is_empty() {
        EMPTY.as_ptr()
    } else {
        bytes.as_ptr()
    }
}

/// A length in the integer type a C function takes.
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
fn length<T: TryFrom<usize>>(bytes: &[u8], what: &str) -> Outcome<T> {
    T::try_from(bytes.len())
        .map_err(|_| CryptoError::BadInput(format!("{what} input is too large")))
}

/// Declares the C functions of a dynamic library and how to load them all.
#[cfg(any(target_os = "linux", target_os = "macos"))]
macro_rules! c_functions {
    ($name:ident { $($symbol:ident($($arg:ty),*) $(-> $ret:ty)?;)* }) => {
        #[expect(non_snake_case, reason = "the names of the C functions")]
        struct $name { $($symbol: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)* }
        impl $name {
            /// # Safety
            /// The library's functions have the declared signatures.
            unsafe fn load(lib: &'static libloading::Library) -> Result<Self, libloading::Error> {
                Ok(Self { $(
                    // SAFETY: the caller vouches for the signatures, and `lib` is never unloaded.
                    $symbol: *unsafe { lib.get(concat!(stringify!($symbol), "\0").as_bytes()) }?,
                )* })
            }
        }
    };
}
#[cfg(any(target_os = "linux", target_os = "macos"))]
use c_functions;

// ---- FIPS claims ----

/// Whether a module may be reported as validated, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Claim {
    /// The claim holds.
    pub fips: bool,
    /// The reason either way.
    pub basis: String,
}

fn cng_listed(build: u32) -> Option<&'static str> {
    Some(match build {
        10240 => "Windows 10 1507 (CMVP #2606)",
        10586 => "Windows 10 1511 (CMVP #2606)",
        14393 => "Windows 10 1607 / Server 2016 (CMVP #2937)",
        15063 => "Windows 10 1703 (CMVP #3095)",
        16299 => "Windows 10 1709 (CMVP #3197)",
        17134 => "Windows 10 1803 (CMVP #3197)",
        17763 => "Windows 10 1809 / Server 2019 (CMVP #3197)",
        18362 => "Windows 10 1903 (CMVP #4536)",
        18363 => "Windows 10 1909 (CMVP #4536)",
        19041 => "Windows 10 2004 (CMVP #4536)",
        19042 => "Windows 10 20H2 (CMVP #4825)",
        19043 => "Windows 10 21H1 (CMVP #4825)",
        20348 => "Windows Server 2022 (CMVP #4825; #5410 from build 20348.1668)",
        22000 => "Windows 11 21H2 (CMVP #4825)",
        22621 => "Windows 11 22H2 (CMVP #5410)",
        _ => return None,
    })
}

/// First patch level whose module tests itself without the Windows FIPS policy, and its certificate.
fn cng_auto_selftest(build: u32) -> Option<(u32, &'static str)> {
    match build {
        22621 => Some((3447, "CMVP #5410")),
        20348 => Some((2402, "CMVP #5410 (build 20348.1668)")),
        _ => None,
    }
}

/// May Windows CNG be reported as validated? The build must be a release Microsoft lists as validated, and
/// the module must run in its approved mode: the FIPS policy is on, or the build tests itself without it.
/// `None` is an unknown policy or patch level. Sources of the tables: `harness/crypto/fips_crypto.ts`.
pub fn windows_cng_claim(policy: Option<bool>, build: u32, ubr: Option<u32>) -> Claim {
    let policy_text = match policy {
        Some(true) => "the Windows FIPS mode policy is on (FipsAlgorithmPolicy\\Enabled=1)",
        Some(false) => "the Windows FIPS mode policy is off",
        None => "the Windows FIPS mode policy could not be read",
    };
    let Some(listed) = cng_listed(build) else {
        return Claim {
            fips: false,
            basis: format!(
                "not claimed as FIPS 140 validated: build {build} is not a Microsoft-listed FIPS 140 validated release ({policy_text})"
            ),
        };
    };
    let listing = format!("{listed} is a Microsoft-listed FIPS 140 validated release");
    if policy == Some(true) {
        return Claim {
            fips: true,
            basis: format!("{policy_text}; {listing}"),
        };
    }
    let auto = cng_auto_selftest(build);
    if let (Some((min, cert)), Some(ubr)) = (auto, ubr)
        && ubr >= min
    {
        return Claim {
            fips: true,
            basis: format!(
                "{listing} ({cert}) whose module self-tests run without the FIPS policy at build {build}.{ubr}"
            ),
        };
    }
    let why = match auto {
        Some((min, _)) => {
            let ubr = ubr.map_or_else(|| "?".to_owned(), |u| u.to_string());
            format!(" but build {build}.{ubr} predates its automatic self-tests ({build}.{min})")
        }
        None => " whose self-tests need that policy".to_owned(),
    };
    Claim {
        fips: false,
        basis: format!(
            "not claimed as FIPS 140 validated: {policy_text} and {listing}{why}; enable \"System cryptography: Use FIPS compliant algorithms\" to run CNG in its approved mode"
        ),
    }
}

/// May Apple corecrypto be reported as validated? Only for a Darwin release and architecture (`x64` or
/// `arm64`, Node's names) whose user-space module holds an active certificate.
pub fn corecrypto_claim(darwin_release: &str, arch: &str) -> Claim {
    let major = darwin_release.split('.').next().unwrap_or_default();
    let row = match major {
        "20" => Some(("macOS 11 Big Sur", Some("#4389"), Some("#4391"))),
        "21" => Some(("macOS 12 Monterey", Some("#4951"), None)),
        "22" => Some(("macOS 13 Ventura", Some("#5348"), Some("#5065"))),
        "23" => Some(("macOS 14 Sonoma", Some("#5201"), Some("#5216"))),
        "24" => Some(("macOS 15 Sequoia", Some("#5217"), Some("#5184"))),
        _ => None,
    };
    let found = row.and_then(|(name, x64, arm64)| match arch {
        "arm64" => arm64.map(|cert| (name, "Apple silicon", cert)),
        "x64" => x64.map(|cert| (name, "Intel", cert)),
        _ => None,
    });
    match found {
        Some((name, chip, cert)) => Claim {
            fips: true,
            basis: format!(
                "the {name} user-space corecrypto module for {chip} is FIPS 140 validated (CMVP {cert}; see its Security Policy for the approved mode)"
            ),
        },
        None => Claim {
            fips: false,
            basis: format!(
                "not claimed as FIPS 140 validated: no active CMVP certificate is listed for the user-space corecrypto module of Darwin {darwin_release} on {arch}"
            ),
        },
    }
}

// ---- known-answer tests ----

/// One known-answer test.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct KatResult {
    /// What was tested.
    pub name: &'static str,
    /// The module gave the known answer.
    pub ok: bool,
}

/// GCM specification test case 16 (`McGrew` and Viega).
mod vectors {
    pub(super) const KEY: &str = "feffe9928665731c6d6a8f9467308308feffe9928665731c6d6a8f9467308308";
    pub(super) const IV: &str = "cafebabefacedbaddecaf888";
    pub(super) const AAD: &str = "feedfacedeadbeeffeedfacedeadbeefabaddad2";
    pub(super) const PLAIN: &str = "d9313225f88406e5a55909c5aff5269a86a7a9531534f7da2e4c303d8a318a721c3c0c95956809532fcf0e2449a6b525b16aedf5aa0de657ba637b39";
    pub(super) const CT: &str = "522dc1f099567d07f47f37a32a84427d643a8cdcbfe5c0c97598a2bd2555d1aa8cb08e48590dbb3da7b08b1056828838c5f61e6393ba7a0abcc9f662";
    pub(super) const TAG: &str = "76fc6ece0f4e1768cddf8853bb2d551b";
    /// OpenSSL `evpkdf_pbkdf2.txt`: 4096 rounds.
    pub(super) const PBKDF2: &str =
        "348c89dbcbd32b2f32d814b8116e84cf2b17347ebc1800181c4e2a1fb8dd53e1c635518c7dac47e9";
    /// FIPS 180-4, `abc`.
    pub(super) const SHA256: &str =
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    /// RFC 4231 case 2.
    pub(super) const HMAC: &str =
        "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843";
}

/// The bytes of a hex constant.
fn unhex(hex: &str) -> Vec<u8> {
    let digit = |b: u8| match b {
        b'0'..=b'9' => b - b'0',
        _ => b - b'a' + 10,
    };
    hex.as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|[hi, lo]| digit(*hi) << 4 | digit(*lo))
        .collect()
}

fn known_answers(m: &dyn Module) -> Vec<KatResult> {
    let (key, iv, aad) = (unhex(vectors::KEY), unhex(vectors::IV), unhex(vectors::AAD));
    let (plain, ct, tag) = (
        unhex(vectors::PLAIN),
        unhex(vectors::CT),
        unhex(vectors::TAG),
    );
    let mut flipped = tag.clone();
    flipped[0] ^= 1;
    let mut derived = [0u8; 40];
    let derived_ok = m
        .pbkdf2(
            b"passwordPASSWORDpassword",
            b"saltSALTsaltSALTsaltSALTsaltSALTsalt",
            4096,
            &mut derived,
        )
        .is_ok();
    let (mut a, mut b) = ([0u8; 32], [0u8; 32]);
    let drawn = m.random(&mut a).is_ok() && m.random(&mut b).is_ok();
    [
        (
            "AES-256-GCM encrypt (GCM test case 16)",
            m.gcm_encrypt(&key, &iv, &plain, &aad)
                .is_ok_and(|s| s.ct == ct && s.tag[..] == tag[..]),
        ),
        (
            "AES-256-GCM decrypt (GCM test case 16)",
            m.gcm_decrypt(&key, &iv, &ct, &tag, &aad)
                .is_ok_and(|p| p == plain),
        ),
        (
            "AES-256-GCM rejects a flipped tag bit",
            m.gcm_decrypt(&key, &iv, &ct, &flipped, &aad) == Err(CryptoError::Auth),
        ),
        (
            "PBKDF2-HMAC-SHA256 (4096 iterations, 40 bytes)",
            derived_ok && derived[..] == unhex(vectors::PBKDF2)[..],
        ),
        (
            "SHA-256(\"abc\")",
            m.sha256(b"abc")
                .is_ok_and(|d| d[..] == unhex(vectors::SHA256)[..]),
        ),
        (
            "HMAC-SHA256 (RFC 4231 case 2)",
            m.hmac(b"Jefe", b"what do ya want for nothing?")
                .is_ok_and(|d| d[..] == unhex(vectors::HMAC)[..]),
        ),
        ("DRBG returns distinct 32-byte draws", drawn && a != b),
    ]
    .into_iter()
    .map(|(name, ok)| KatResult { name, ok })
    .collect()
}

// ---- choosing the module ----

fn probe_native() -> Probe {
    #[cfg(all(windows, any(target_arch = "x86_64", target_arch = "aarch64")))]
    {
        cng::probe()
    }
    #[cfg(target_os = "macos")]
    {
        corecrypto::probe()
    }
    #[cfg(target_os = "linux")]
    {
        openssl::probe()
    }
    #[cfg(not(any(
        all(windows, any(target_arch = "x86_64", target_arch = "aarch64")),
        target_os = "macos",
        target_os = "linux"
    )))]
    {
        Probe::none(format!(
            "no FIPS 140-validated module binding for {} on {}",
            std::env::consts::OS,
            std::env::consts::ARCH
        ))
    }
}

/// The primitives over one module, refused whenever `policy` requires a validated module and it is not one.
pub struct FipsCrypto {
    module: Box<dyn Module>,
    os_fips_policy: Option<bool>,
    policy: FipsPolicy,
}

impl fmt::Debug for FipsCrypto {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FipsCrypto")
            .field("module", &self.module.module())
            .field("fips", &self.module.fips())
            .field("policy", &self.policy)
            .finish_non_exhaustive()
    }
}

impl FipsCrypto {
    /// The instance of this process: this machine's module and policy, probed on first use.
    pub fn system() -> &'static Arc<FipsCrypto> {
        static SYSTEM: OnceLock<Arc<FipsCrypto>> = OnceLock::new();
        SYSTEM.get_or_init(|| Arc::new(FipsCrypto::probe(FipsPolicy::current())))
    }

    /// This machine's module under `policy`.
    pub fn probe(policy: FipsPolicy) -> FipsCrypto {
        FipsCrypto::from_probe(probe_native(), policy)
    }

    /// The compiled-in module under `policy`, as on a machine without a native one (`_forceModuleForTest`).
    pub fn without_native_module(policy: FipsPolicy) -> FipsCrypto {
        FipsCrypto::from_probe(
            Probe {
                module: None,
                os_fips_policy: None,
                reason: "the native module was forced unavailable (test seam)".into(),
            },
            policy,
        )
    }

    fn from_probe(probe: Probe, policy: FipsPolicy) -> FipsCrypto {
        let mut reason = probe.reason;
        let tested = probe.module.filter(|m| {
            let failed: Vec<&str> = known_answers(&**m)
                .into_iter()
                .filter(|k| !k.ok)
                .map(|k| k.name)
                .collect();
            if !failed.is_empty() {
                reason = format!(
                    "{} failed its power-on self-test ({})",
                    m.module().as_str(),
                    failed.join("; ")
                );
            }
            failed.is_empty()
        });
        let module = tested.unwrap_or_else(|| {
            Box::new(RustCrypto {
                detail: format!(
                    "RustCrypto (compiled into LUCID), not a FIPS 140-validated module: {reason}"
                ),
            })
        });
        FipsCrypto {
            module,
            os_fips_policy: probe.os_fips_policy,
            policy,
        }
    }

    /// The module, or a refusal. The policy is read again on every call, so a change applies at once.
    fn active(&self) -> Outcome<&dyn Module> {
        if !self.module.fips() {
            let by = self.policy.required_by();
            if !by.is_empty() {
                return Err(CryptoError::FipsRequired(format!(
                    "FIPS 140-validated cryptography is required ({}) but no validated module is usable: {}",
                    by.join("; "),
                    self.module.detail()
                )));
            }
        }
        Ok(&*self.module)
    }

    /// Does any policy source require a validated module right now?
    pub fn required(&self) -> bool {
        !self.policy.required_by().is_empty()
    }

    /// The module in use and the policy. Never refused.
    pub fn info(&self) -> CryptoInfo {
        CryptoInfo {
            module: self.module.module(),
            fips: self.module.fips(),
            detail: self.module.detail().to_owned(),
            os_fips_policy: self.os_fips_policy,
            required: self.required(),
        }
    }

    /// Runs the known-answer tests again.
    ///
    /// # Errors
    /// [`CryptoError::FipsRequired`].
    pub fn self_test(&self) -> Result<Vec<KatResult>, CryptoError> {
        Ok(known_answers(self.active()?))
    }

    /// Fills `out` with random bytes.
    ///
    /// # Errors
    /// [`CryptoError::FipsRequired`], or the random source failed; `out` must not be used then.
    pub fn random(&self, out: &mut [u8]) -> Result<(), CryptoError> {
        let module = self.active()?;
        if out.is_empty() {
            return Ok(());
        }
        module.random(out)
    }

    /// AES-256-GCM: a 32-byte key and a 12-byte `iv` never used before with that key.
    ///
    /// # Errors
    /// Any [`CryptoError`] except [`CryptoError::Auth`].
    pub fn aes_gcm_encrypt(
        &self,
        key: &[u8],
        iv: &[u8],
        plain: &[u8],
        aad: &[u8],
    ) -> Result<Sealed, CryptoError> {
        check_len("key", key, KEY_LEN)?;
        check_len("iv", iv, IV_LEN)?;
        self.active()?.gcm_encrypt(key, iv, plain, aad)
    }

    /// Opens what [`FipsCrypto::aes_gcm_encrypt`] made.
    ///
    /// # Errors
    /// [`CryptoError::Auth`] on a wrong key, wrong `aad` or any changed byte, or another [`CryptoError`].
    pub fn aes_gcm_decrypt(
        &self,
        key: &[u8],
        iv: &[u8],
        ct: &[u8],
        tag: &[u8],
        aad: &[u8],
    ) -> Result<Vec<u8>, CryptoError> {
        check_len("key", key, KEY_LEN)?;
        check_len("iv", iv, IV_LEN)?;
        check_len("tag", tag, TAG_LEN)?;
        self.active()?.gcm_decrypt(key, iv, ct, tag, aad)
    }

    /// PBKDF2-HMAC-SHA256, filling `out`.
    ///
    /// # Errors
    /// [`CryptoError`]; `rounds` and the length of `out` must be 1 to 2147483647.
    pub fn pbkdf2_sha256(
        &self,
        password: &[u8],
        salt: &[u8],
        rounds: u32,
        out: &mut [u8],
    ) -> Result<(), CryptoError> {
        if i32::try_from(rounds).map_or(true, |r| r < 1) {
            return Err(CryptoError::BadInput(format!(
                "pbkdf2Sha256: bad iteration count {rounds}"
            )));
        }
        if out.is_empty() || i32::try_from(out.len()).is_err() {
            return Err(CryptoError::BadInput(format!(
                "pbkdf2Sha256: bad key length {}",
                out.len()
            )));
        }
        self.active()?.pbkdf2(password, salt, rounds, out)
    }

    /// SHA-256.
    ///
    /// # Errors
    /// [`CryptoError::FipsRequired`], or the module failed.
    pub fn sha256(&self, data: &[u8]) -> Result<[u8; 32], CryptoError> {
        self.active()?.sha256(data)
    }

    /// HMAC-SHA256.
    ///
    /// # Errors
    /// [`CryptoError::FipsRequired`], or the module failed.
    pub fn hmac_sha256(&self, key: &[u8], data: &[u8]) -> Result<[u8; 32], CryptoError> {
        self.active()?.hmac(key, data)
    }
}

fn check_len(what: &str, bytes: &[u8], want: usize) -> Outcome<()> {
    if bytes.len() == want {
        return Ok(());
    }
    Err(CryptoError::BadInput(format!(
        "bad {what} length {}, want {want}",
        bytes.len()
    )))
}

#[cfg(test)]
pub(crate) mod testing {
    //! A module that passes its self-test and breaks later.

    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};

    use super::*;

    /// What is broken now.
    #[derive(Default)]
    pub(crate) struct Faults {
        /// Decryption fails for a reason that is not the tag.
        pub(crate) decrypt: AtomicBool,
        /// Encryption gives other bytes than it should.
        pub(crate) encrypt: AtomicBool,
    }

    struct Breakable(RustCrypto, Arc<Faults>);

    impl Module for Breakable {
        fn module(&self) -> CryptoModule {
            self.0.module()
        }
        fn fips(&self) -> bool {
            false
        }
        fn detail(&self) -> &str {
            self.0.detail()
        }
        fn random(&self, out: &mut [u8]) -> Outcome<()> {
            self.0.random(out)
        }
        fn gcm_encrypt(&self, key: &[u8], iv: &[u8], plain: &[u8], aad: &[u8]) -> Outcome<Sealed> {
            let mut sealed = self.0.gcm_encrypt(key, iv, plain, aad)?;
            sealed.tag[0] ^= u8::from(self.1.encrypt.load(SeqCst));
            Ok(sealed)
        }
        fn gcm_decrypt(
            &self,
            key: &[u8],
            iv: &[u8],
            ct: &[u8],
            tag: &[u8],
            aad: &[u8],
        ) -> Outcome<Vec<u8>> {
            if self.1.decrypt.load(SeqCst) {
                return Err(CryptoError::Module("the module is gone".into()));
            }
            self.0.gcm_decrypt(key, iv, ct, tag, aad)
        }
        fn pbkdf2(&self, pw: &[u8], salt: &[u8], rounds: u32, out: &mut [u8]) -> Outcome<()> {
            self.0.pbkdf2(pw, salt, rounds, out)
        }
        fn sha256(&self, data: &[u8]) -> Outcome<[u8; 32]> {
            self.0.sha256(data)
        }
        fn hmac(&self, key: &[u8], data: &[u8]) -> Outcome<[u8; 32]> {
            self.0.hmac(key, data)
        }
    }

    pub(crate) fn breakable() -> (Arc<FipsCrypto>, Arc<Faults>) {
        let faults = Arc::new(Faults::default());
        let detail = String::new();
        let module = Breakable(RustCrypto { detail }, Arc::clone(&faults));
        let crypto = FipsCrypto::from_probe(
            Probe {
                module: Some(Box::new(module)),
                os_fips_policy: None,
                reason: String::new(),
            },
            FipsPolicy::new(None, None, None),
        );
        (Arc::new(crypto), faults)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Broken;

    /// A module that claims validation and answers wrongly.
    impl Module for Broken {
        fn module(&self) -> CryptoModule {
            CryptoModule::OpensslFips
        }
        fn fips(&self) -> bool {
            true
        }
        fn detail(&self) -> &'static str {
            "broken"
        }
        fn random(&self, _: &mut [u8]) -> Outcome<()> {
            Ok(())
        }
        fn gcm_encrypt(&self, _: &[u8], _: &[u8], plain: &[u8], _: &[u8]) -> Outcome<Sealed> {
            Ok(Sealed {
                ct: plain.to_vec(),
                tag: [0; TAG_LEN],
            })
        }
        fn gcm_decrypt(
            &self,
            _: &[u8],
            _: &[u8],
            ct: &[u8],
            _: &[u8],
            _: &[u8],
        ) -> Outcome<Vec<u8>> {
            Ok(ct.to_vec())
        }
        fn pbkdf2(&self, _: &[u8], _: &[u8], _: u32, _: &mut [u8]) -> Outcome<()> {
            Ok(())
        }
        fn sha256(&self, _: &[u8]) -> Outcome<[u8; 32]> {
            Ok([0; 32])
        }
        fn hmac(&self, _: &[u8], _: &[u8]) -> Outcome<[u8; 32]> {
            Ok([0; 32])
        }
    }

    fn broken(policy: FipsPolicy) -> FipsCrypto {
        FipsCrypto::from_probe(
            Probe {
                module: Some(Box::new(Broken)),
                os_fips_policy: Some(true),
                reason: String::new(),
            },
            policy,
        )
    }

    #[test]
    fn a_native_module_that_fails_its_self_test_is_not_used() {
        let info = broken(FipsPolicy::new(None, None, None)).info();
        assert_eq!(info.module, CryptoModule::RustCrypto);
        assert!(!info.fips);
        assert!(
            info.detail
                .contains("openssl-fips failed its power-on self-test")
        );
        assert_eq!(info.detail.matches("; ").count(), 6, "all seven are named");
        let required = broken(FipsPolicy::new(Some("1".into()), None, None));
        assert!(matches!(
            required.sha256(b"abc"),
            Err(CryptoError::FipsRequired(_))
        ));
    }

    #[test]
    fn only_the_statuses_commoncrypto_gives_for_a_wrong_tag_say_so() {
        assert_eq!(cc_decrypted(0), Ok(()));
        // kCCUnspecifiedError and kCCDecodeError.
        for status in [-4308, -4304] {
            assert_eq!(cc_decrypted(status), Err(CryptoError::Auth));
        }
        // kCCParamError, kCCMemoryFailure, kCCUnimplemented, kCCRNGFailure.
        for status in [-4300, -4302, -4305, -4307] {
            let e = cc_decrypted(status);
            assert!(matches!(e, Err(CryptoError::Module(_))), "{status}: {e:?}");
        }
    }
}
