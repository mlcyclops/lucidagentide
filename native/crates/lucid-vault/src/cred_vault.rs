// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The OS-encrypted credential vault behind the network whitelist (port of `cred_vault.ts`).
//!
//! FAIL-CLOSED: when OS encryption is unavailable, storing or rotating a secret is an error and nothing is
//! written. There is no plaintext fallback. OS encryption and the filesystem are injected
//! ([`SafeStorage`], [`VaultIo`]), as in TS.

use std::fmt;
use std::io;
use std::sync::LazyLock;
use std::time::{SystemTime, UNIX_EPOCH};

use regex::Regex;
use serde_json::{Map, Value};

pub use lucid_policy::network_whitelist::AuthKind;

use crate::js;
use crate::js_trim;
use crate::oscrypt_seed::js_shape;

/// Milliseconds in a day.
const DAY_MS: f64 = 86_400_000.0;

/// An OS encryption call failed. Carries no detail, so no implementation can leak a secret through it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "a unit error implementors construct"
)]
pub struct SafeStorageError;

impl fmt::Display for SafeStorageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("os-encryption-failed")
    }
}

impl std::error::Error for SafeStorageError {}

/// The slice of Electron's `safeStorage` the vault depends on.
pub trait SafeStorage {
    /// Is an OS key store usable?
    fn is_encryption_available(&self) -> bool;
    /// Encrypts `plain` with the OS key.
    ///
    /// # Errors
    /// The OS refused.
    fn encrypt_string(&self, plain: &str) -> Result<Vec<u8>, SafeStorageError>;
    /// Decrypts what [`SafeStorage::encrypt_string`] produced.
    ///
    /// # Errors
    /// The blob is corrupt or the OS refused.
    fn decrypt_string(&self, encrypted: &[u8]) -> Result<String, SafeStorageError>;
}

/// The filesystem operations the vault needs. Paths are `<dir>/<ref>.<ext>`.
///
/// A real implementation writes files readable by the user only, replaces them atomically and bounds reads.
pub trait VaultIo {
    /// Creates `dir` and its parents.
    ///
    /// # Errors
    /// The directory cannot be created.
    fn ensure_dir(&self, dir: &str) -> io::Result<()>;
    /// Writes a whole file.
    ///
    /// # Errors
    /// The write failed.
    fn write_file(&self, path: &str, data: &[u8]) -> io::Result<()>;
    /// Reads a whole file.
    ///
    /// # Errors
    /// [`io::ErrorKind::NotFound`] when there is no such file, or the read failed.
    fn read_file(&self, path: &str) -> io::Result<Vec<u8>>;
    /// Removes a file.
    ///
    /// # Errors
    /// [`io::ErrorKind::NotFound`] when there was no such file, or the removal failed.
    fn remove(&self, path: &str) -> io::Result<()>;
    /// Base names of the files directly under `dir`; empty when the directory is absent.
    fn list(&self, dir: &str) -> Vec<String>;
}

/// Why a credential was not stored.
#[derive(Debug)]
#[non_exhaustive]
pub enum CredError {
    /// No OS encryption: nothing was written.
    OsEncryptionUnavailable,
    /// The ref is not a safe file name.
    InvalidRef,
    /// The secret is empty.
    EmptySecret,
    /// The OS refused to encrypt.
    Encryption,
    /// The OS random source failed while minting a ref.
    Random,
    /// The filesystem failed.
    Io(io::Error),
}

impl fmt::Display for CredError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CredError::OsEncryptionUnavailable => f.write_str("os-encryption-unavailable"),
            CredError::InvalidRef => f.write_str("invalid-ref"),
            CredError::EmptySecret => f.write_str("empty-secret"),
            CredError::Encryption => f.write_str("os-encryption-failed"),
            CredError::Random => f.write_str("random-source-unavailable"),
            CredError::Io(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for CredError {}

impl From<io::Error> for CredError {
    fn from(e: io::Error) -> Self {
        CredError::Io(e)
    }
}

impl From<SafeStorageError> for CredError {
    fn from(_: SafeStorageError) -> Self {
        CredError::Encryption
    }
}

/// Non-secret metadata of a stored credential. `last4` is at most the last four characters.
#[derive(Clone, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS interface")]
pub struct CredMeta {
    /// The vault handle (TS `ref`).
    pub reference: String,
    /// Credential kind; `None` when the file names none of the known kinds.
    pub kind: Option<AuthKind>,
    /// Non-secret display label.
    pub label: Option<String>,
    /// The last four characters of the secret.
    pub last4: Option<String>,
    /// Creation time, epoch ms.
    pub created_at: Option<f64>,
    /// When the secret was last set, epoch ms.
    pub rotated_at: Option<f64>,
    /// Hard expiry, epoch ms.
    pub expires_at: Option<f64>,
    /// Rotate every N days.
    pub rotation_interval_days: Option<f64>,
}

impl fmt::Debug for CredMeta {
    /// `last4` is part of a secret (all of it for a secret of four characters or fewer), so it is not printed.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CredMeta")
            .field("reference", &self.reference)
            .field("kind", &self.kind)
            .field("label", &self.label)
            .field("created_at", &self.created_at)
            .field("rotated_at", &self.rotated_at)
            .field("expires_at", &self.expires_at)
            .field("rotation_interval_days", &self.rotation_interval_days)
            .finish_non_exhaustive()
    }
}

impl CredMeta {
    /// The JSON object TS `JSON.stringify(meta)` writes: same keys, same order, absent fields left out.
    pub fn to_json(&self) -> Value {
        let text = |s: &String| Value::String(s.clone());
        let num = |n: f64| js::number_value(n);
        let fields = [
            ("ref", Some(text(&self.reference))),
            ("kind", self.kind.map(|k| Value::from(k.as_str()))),
            ("createdAt", self.created_at.map(num)),
            ("rotatedAt", self.rotated_at.map(num)),
            ("last4", self.last4.as_ref().map(text)),
            ("label", self.label.as_ref().map(text)),
            ("expiresAt", self.expires_at.map(num)),
            ("rotationIntervalDays", self.rotation_interval_days.map(num)),
        ];
        Value::Object(
            fields
                .into_iter()
                .filter_map(|(k, v)| Some((k.to_owned(), v?)))
                .collect(),
        )
    }

    /// Reads a metadata object; `None` without a string `ref`. A field of the wrong type reads as absent.
    fn from_map(m: &Map<String, Value>) -> Option<CredMeta> {
        let text = |k: &str| m.get(k).and_then(Value::as_str).map(str::to_owned);
        let num = |k: &str| m.get(k).and_then(Value::as_f64);
        Some(CredMeta {
            reference: text("ref")?,
            kind: text("kind").and_then(|k| k.parse().ok()),
            label: text("label"),
            last4: text("last4"),
            created_at: num("createdAt"),
            rotated_at: num("rotatedAt"),
            expires_at: num("expiresAt"),
            rotation_interval_days: num("rotationIntervalDays"),
        })
    }
}

/// JS `secret.replace(/\s+$/, "")`, then for a PEM the armor and all whitespace, then `trim`, then the tail.
///
/// The last four are UTF-16 units, as in JS; a surrogate pair the cut would split is dropped.
pub fn derive_last4(secret: &str, kind: Option<AuthKind>) -> String {
    static ARMOR: LazyLock<Regex> =
        LazyLock::new(|| Regex::new("-----[^-]*-----").expect("a literal pattern compiles"));
    let trimmed = secret.trim_end_matches(crate::is_js_space);
    let body = if kind == Some(AuthKind::Pem) {
        ARMOR
            .replace_all(trimmed, "")
            .chars()
            .filter(|c| !crate::is_js_space(*c))
            .collect()
    } else {
        String::new()
    };
    let s = js_trim(if body.is_empty() { trimmed } else { &body });
    js::utf16_tail(s, 4).to_owned()
}

/// A ref is used as a file name: `^[A-Za-z0-9_-]{1,120}$`.
pub fn is_valid_ref(reference: &str) -> bool {
    (1..=120).contains(&reference.len())
        && reference
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn file_path(dir: &str, reference: &str, ext: &str) -> String {
    format!("{dir}/{reference}.{ext}")
}

/// What [`store_credential`] stores.
#[derive(Clone, Copy)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS interface")]
pub struct StoreCredentialInput<'a> {
    /// Caller-supplied ref; `None` or empty mints one.
    pub reference: Option<&'a str>,
    /// Credential kind.
    pub kind: AuthKind,
    /// The plaintext to encrypt. Never persisted in the clear.
    pub secret: &'a str,
    /// Non-secret display label.
    pub label: Option<&'a str>,
    /// Creation time, epoch ms.
    pub created_at: Option<f64>,
    /// Hard expiry, epoch ms.
    pub expires_at: Option<f64>,
    /// Rotate every N days.
    pub rotation_interval_days: Option<f64>,
}

impl<'a> StoreCredentialInput<'a> {
    /// An input with every optional field unset.
    pub fn new(kind: AuthKind, secret: &'a str) -> Self {
        StoreCredentialInput {
            reference: None,
            kind,
            secret,
            label: None,
            created_at: None,
            expires_at: None,
            rotation_interval_days: None,
        }
    }
}

impl fmt::Debug for StoreCredentialInput<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StoreCredentialInput")
            .field("reference", &self.reference)
            .field("kind", &self.kind)
            .field("label", &self.label)
            .finish_non_exhaustive()
    }
}

/// Encrypts and persists a secret, returning its non-secret metadata.
///
/// # Errors
/// [`CredError`]; without OS encryption nothing is written.
pub fn store_credential(
    ss: &dyn SafeStorage,
    io: &dyn VaultIo,
    dir: &str,
    input: &StoreCredentialInput<'_>,
) -> Result<CredMeta, CredError> {
    if !ss.is_encryption_available() {
        return Err(CredError::OsEncryptionUnavailable);
    }
    let reference = match input.reference.filter(|r| !r.is_empty()) {
        Some(r) => r.to_owned(),
        None => mint_ref(input.kind, input.created_at)?,
    };
    if !is_valid_ref(&reference) {
        return Err(CredError::InvalidRef);
    }
    if input.secret.is_empty() {
        return Err(CredError::EmptySecret);
    }
    let meta = CredMeta {
        reference,
        kind: Some(input.kind),
        label: input.label.filter(|l| !l.is_empty()).map(str::to_owned),
        last4: Some(derive_last4(input.secret, Some(input.kind))),
        created_at: input.created_at,
        rotated_at: input.created_at,
        expires_at: input.expires_at,
        rotation_interval_days: input.rotation_interval_days,
    };
    io.ensure_dir(dir)?;
    let encrypted = ss.encrypt_string(input.secret)?;
    io.write_file(&file_path(dir, &meta.reference, "bin"), &encrypted)?;
    io.write_file(
        &file_path(dir, &meta.reference, "meta.json"),
        meta.to_json().to_string().as_bytes(),
    )?;
    Ok(meta)
}

/// Decrypts a stored secret. Main process only. `None` when the ref is unknown or invalid, encryption is
/// unavailable, or decryption fails.
pub fn read_credential(
    ss: &dyn SafeStorage,
    io: &dyn VaultIo,
    dir: &str,
    reference: &str,
) -> Option<String> {
    if !is_valid_ref(reference) || !ss.is_encryption_available() {
        return None;
    }
    let blob = io.read_file(&file_path(dir, reference, "bin")).ok()?;
    ss.decrypt_string(&blob).ok()
}

/// The metadata object in a file's bytes; `None` when it is not a JSON object.
fn meta_object(bytes: &[u8]) -> Option<Map<String, Value>> {
    match lucid_base::json::parse(&String::from_utf8_lossy(bytes)).ok()? {
        Value::Object(m) => Some(m),
        _ => None,
    }
}

/// Non-secret listing for the UI. Entries whose metadata cannot be read are skipped.
pub fn list_credentials(io: &dyn VaultIo, dir: &str) -> Vec<CredMeta> {
    io.list(dir)
        .iter()
        .filter_map(|name| name.strip_suffix(".meta.json"))
        .filter(|r| is_valid_ref(r))
        .filter_map(|r| {
            let bytes = io.read_file(&file_path(dir, r, "meta.json")).ok()?;
            CredMeta::from_map(&meta_object(&bytes)?)
        })
        .collect()
}

/// What [`rotate_credential`] replaces.
#[derive(Clone, Copy)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS interface")]
pub struct RotateCredentialInput<'a> {
    /// The credential to rotate.
    pub reference: &'a str,
    /// The new secret.
    pub secret: &'a str,
    /// Rotation time, epoch ms.
    pub rotated_at: Option<f64>,
    /// New expiry, epoch ms.
    pub expires_at: Option<f64>,
}

impl<'a> RotateCredentialInput<'a> {
    /// An input with no timestamps.
    pub fn new(reference: &'a str, secret: &'a str) -> Self {
        RotateCredentialInput {
            reference,
            secret,
            rotated_at: None,
            expires_at: None,
        }
    }
}

impl fmt::Debug for RotateCredentialInput<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RotateCredentialInput")
            .field("reference", &self.reference)
            .finish_non_exhaustive()
    }
}

/// Re-encrypts a new secret under the same ref, keeping every other metadata field.
///
/// `Ok(None)` when the ref is invalid or unknown, or its metadata is not a JSON object.
///
/// # Errors
/// [`CredError`]; without OS encryption the old secret is left untouched.
pub fn rotate_credential(
    ss: &dyn SafeStorage,
    io: &dyn VaultIo,
    dir: &str,
    input: &RotateCredentialInput<'_>,
) -> Result<Option<CredMeta>, CredError> {
    if !is_valid_ref(input.reference) {
        return Ok(None);
    }
    let meta_path = file_path(dir, input.reference, "meta.json");
    let read = io.read_file(&meta_path);
    if matches!(&read, Err(e) if e.kind() == io::ErrorKind::NotFound) {
        return Ok(None);
    }
    if !ss.is_encryption_available() {
        return Err(CredError::OsEncryptionUnavailable);
    }
    if input.secret.is_empty() {
        return Err(CredError::EmptySecret);
    }
    let Some(mut map) = read.ok().and_then(|b| meta_object(&b)) else {
        return Ok(None);
    };
    let kind = map
        .get("kind")
        .and_then(Value::as_str)
        .and_then(|k| k.parse().ok());
    map.insert("ref".into(), input.reference.into());
    map.insert("last4".into(), derive_last4(input.secret, kind).into());
    match input.rotated_at {
        Some(at) => {
            map.insert("rotatedAt".into(), js::number_value(at));
        }
        None => {
            map.shift_remove("rotatedAt");
        }
    }
    if let Some(at) = input.expires_at {
        map.insert("expiresAt".into(), js::number_value(at));
    }
    let meta = CredMeta::from_map(&map);
    let encrypted = ss.encrypt_string(input.secret)?;
    io.write_file(&file_path(dir, input.reference, "bin"), &encrypted)?;
    io.write_file(
        &meta_path,
        js_shape(Value::Object(map)).to_string().as_bytes(),
    )?;
    Ok(meta)
}

/// The timestamps [`rotation_status`] reads.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS Pick of CredMeta")]
pub struct RotationTimes {
    /// When the secret was last set, epoch ms.
    pub rotated_at: Option<f64>,
    /// Creation time, epoch ms.
    pub created_at: Option<f64>,
    /// Hard expiry, epoch ms.
    pub expires_at: Option<f64>,
    /// Rotate every N days.
    pub rotation_interval_days: Option<f64>,
}

impl From<&CredMeta> for RotationTimes {
    fn from(m: &CredMeta) -> Self {
        RotationTimes {
            rotated_at: m.rotated_at,
            created_at: m.created_at,
            expires_at: m.expires_at,
            rotation_interval_days: m.rotation_interval_days,
        }
    }
}

/// Rotation and expiry posture at a given time.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS interface")]
pub struct RotationStatus {
    /// Days since the secret was last set.
    pub age_days: Option<f64>,
    /// Past its rotation interval.
    pub overdue: bool,
    /// Days until rotation is due; negative when overdue.
    pub due_in_days: Option<f64>,
    /// Past its expiry.
    pub expired: bool,
    /// Days until expiry; negative when expired.
    pub expires_in_days: Option<f64>,
}

/// The posture of a credential at `now` (epoch ms).
pub fn rotation_status(meta: &RotationTimes, now: f64) -> RotationStatus {
    // `+ 0.0` turns JS's `-0` into `0`, which is how JS prints it.
    let days = |ms: f64, round: fn(f64) -> f64| round(ms / DAY_MS) + 0.0;
    let rotated_at = meta.rotated_at.or(meta.created_at);
    let mut status = RotationStatus {
        age_days: rotated_at.map(|at| days(now - at, f64::floor)),
        expired: meta.expires_at.is_some_and(|at| now >= at),
        expires_in_days: meta.expires_at.map(|at| days(at - now, f64::ceil)),
        ..RotationStatus::default()
    };
    if let (Some(interval), Some(at)) = (meta.rotation_interval_days, rotated_at)
        && interval > 0.0
    {
        let due_at = at + interval * DAY_MS;
        status.due_in_days = Some(days(due_at - now, f64::ceil));
        status.overdue = now >= due_at;
    }
    status
}

/// Badge severity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
pub enum RotationTone {
    /// Nothing to do.
    Ok,
    /// Due soon.
    Warn,
    /// Expired or overdue.
    Danger,
}

impl RotationTone {
    /// The TS string literal.
    pub fn as_str(self) -> &'static str {
        match self {
            RotationTone::Ok => "ok",
            RotationTone::Warn => "warn",
            RotationTone::Danger => "danger",
        }
    }
}

/// The rotation badge.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS object")]
pub struct RotationLabel {
    /// Short human text, possibly empty.
    pub text: String,
    /// Severity.
    pub tone: RotationTone,
}

/// The badge for a status; the worst state wins.
pub fn rotation_label(s: &RotationStatus) -> RotationLabel {
    let label = |text: String, tone| RotationLabel { text, tone };
    let count = |n: f64| js::number_text(n.max(0.0));
    if s.expired {
        return label("expired".into(), RotationTone::Danger);
    }
    if s.overdue {
        return label("rotation due".into(), RotationTone::Danger);
    }
    if let Some(n) = s.expires_in_days.filter(|n| *n <= 7.0) {
        return label(format!("expires in {}d", count(n)), RotationTone::Warn);
    }
    if let Some(n) = s.due_in_days.filter(|n| *n <= 7.0) {
        return label(format!("rotate in {}d", count(n)), RotationTone::Warn);
    }
    match s.age_days {
        Some(n) => label(
            format!("rotated {}d ago", js::number_text(n)),
            RotationTone::Ok,
        ),
        None => label(String::new(), RotationTone::Ok),
    }
}

/// Removes a secret and its metadata. True when the blob existed.
pub fn delete_credential(io: &dyn VaultIo, dir: &str, reference: &str) -> bool {
    if !is_valid_ref(reference) {
        return false;
    }
    // A removal that fails for another reason means the blob is there: TS answers `true` too.
    let existed = !matches!(
        io.remove(&file_path(dir, reference, "bin")),
        Err(e) if e.kind() == io::ErrorKind::NotFound
    );
    // Best effort, as in TS: a leftover metadata file only shows a listing entry.
    let _ = io.remove(&file_path(dir, reference, "meta.json"));
    existed
}

/// Base 36, as JS `n.toString(36)` for an integer.
fn base36(n: u64) -> String {
    let mut digits = Vec::new();
    let mut n = n;
    loop {
        let d = u32::try_from(n % 36).expect("a remainder below 36");
        digits.push(char::from_digit(d, 36).expect("a digit below the radix"));
        n /= 36;
        if n == 0 {
            break;
        }
    }
    digits.iter().rev().collect()
}

/// A file-name-safe, unique-enough public handle (not a secret).
fn mint_ref(kind: AuthKind, created_at: Option<f64>) -> Result<String, CredError> {
    let stamp = created_at.map_or_else(
        || {
            let since = SystemTime::now().duration_since(UNIX_EPOCH);
            since.map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        },
        crate::trunc_i64,
    );
    let mut random = [0u8; 8];
    getrandom::fill(&mut random).map_err(|_| CredError::Random)?;
    let sign = if stamp < 0 { "-" } else { "" };
    Ok(format!(
        "cred_{}_{sign}{}_{}",
        kind.as_str(),
        base36(stamp.unsigned_abs()),
        base36(u64::from_le_bytes(random) % 1_000_000_000)
    ))
}
