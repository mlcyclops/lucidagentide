// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The encrypted `.lucidvault` backup of the engine vault (port of `vault_backup.ts`, ADR-0475).
//!
//! `{"v":1,"kdf":{"algo":"PBKDF2-HMAC-SHA256","iter","salt"},"alg":"A256GCM","iv","tag","ct"}`, binary
//! fields in base64. The key is derived from the passphrase, so the backup does not depend on the master
//! key of any vault. The header is the associated data: no field of it can be edited. The content is
//! `{"entries":[..],"exportedAt"}`.
//!
//! Nobody can open a backup without its passphrase, and LUCID does not keep it. A restore authenticates the
//! whole file before the vault is touched, then writes once.

use std::fmt;

use serde::Serialize;
use serde_json::{Value, json};

use crate::engine_vault::{EntryOut, Repaired, VaultEntry, VaultError, VaultMetaPatch, content};
use crate::fips_crypto::{CryptoError, FipsCrypto, IV_LEN, KEY_LEN, TAG_LEN, wipe};
use crate::js;
use crate::vault_store::{ImportCounts, ImportEntry, Stored, VaultStore};
use crate::vault_types::{VaultKey, VaultSource};

/// File name ending of a backup.
pub const BACKUP_FILE_EXT: &str = ".lucidvault";
/// The key derivation of a backup.
pub const BACKUP_KDF_ALGO: &str = "PBKDF2-HMAC-SHA256";
/// Rounds of a new backup (OWASP 2023).
pub const BACKUP_KDF_ITER: u32 = 600_000;
/// Fewest characters of the passphrase of a new backup.
pub const BACKUP_MIN_PASSPHRASE: usize = 10;
/// Fewer rounds in a file mean it was weakened, more would keep the engine busy for minutes.
const ACCEPTED_ITER: std::ops::RangeInclusive<u32> = 100_000..=10_000_000;
const SALT_LEN: usize = 16;
const ALG: &str = "A256GCM";

/// A refusal the UI can show as it is. Never carries a secret.
#[derive(Debug)]
#[non_exhaustive]
pub enum VaultBackupError {
    /// The passphrase of a new backup is too short.
    WeakPassphrase,
    /// The file is not a backup this build reads.
    NotABackup(&'static str),
    /// Wrong passphrase, or the file was altered.
    Auth,
    /// It opened, but it does not hold a vault export.
    Malformed,
    /// The cryptography was refused or failed.
    Crypto(CryptoError),
    /// The vault refused.
    Vault(VaultError),
}

impl VaultBackupError {
    /// The TS `code`; `None` for a refusal that is not about the backup.
    pub fn code(&self) -> Option<&'static str> {
        match self {
            Self::WeakPassphrase => Some("weak-passphrase"),
            Self::NotABackup(_) => Some("not-a-backup"),
            Self::Auth => Some("auth"),
            Self::Malformed => Some("malformed"),
            Self::Crypto(_) | Self::Vault(_) => None,
        }
    }
}

impl fmt::Display for VaultBackupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WeakPassphrase => write!(
                f,
                "use a passphrase of at least {BACKUP_MIN_PASSPHRASE} characters"
            ),
            Self::NotABackup(why) => f.write_str(why),
            Self::Auth => f.write_str("the passphrase is wrong or the backup file was altered"),
            Self::Malformed => {
                f.write_str("the backup decrypted but does not contain a vault export")
            }
            Self::Crypto(e) => e.fmt(f),
            Self::Vault(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for VaultBackupError {}

impl From<CryptoError> for VaultBackupError {
    fn from(e: CryptoError) -> Self {
        match e {
            CryptoError::Auth => Self::Auth,
            other => Self::Crypto(other),
        }
    }
}

impl From<VaultError> for VaultBackupError {
    fn from(e: VaultError) -> Self {
        Self::Vault(e)
    }
}

const NOT_A_BACKUP: VaultBackupError =
    VaultBackupError::NotABackup("this is not a LUCID vault backup");

/// A backup whose header is within what this build accepts. Ciphertext: it may leave the engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultBackupEnvelope {
    iter: u32,
    salt: String,
    iv: String,
    tag: String,
    ct: String,
}

/// The bytes of a base64 field with at least one character, and `len` bytes when given.
fn field(value: &Value, len: Option<usize>) -> Result<String, VaultBackupError> {
    let text = value
        .as_str()
        .filter(|t| !t.is_empty())
        .ok_or(NOT_A_BACKUP)?;
    let bytes = js::from_base64(text).ok_or(NOT_A_BACKUP)?;
    if len.is_some_and(|len| bytes.len() != len) {
        return Err(NOT_A_BACKUP);
    }
    Ok(text.to_owned())
}

impl VaultBackupEnvelope {
    /// Reads the text of a backup file.
    ///
    /// # Errors
    /// [`VaultBackupError::NotABackup`].
    pub fn parse(file: &str) -> Result<Self, VaultBackupError> {
        Self::from_json(&lucid_base::json::parse(file).map_err(|_| NOT_A_BACKUP)?)
    }

    /// Reads a parsed backup file.
    ///
    /// # Errors
    /// [`VaultBackupError::NotABackup`].
    pub fn from_json(file: &Value) -> Result<Self, VaultBackupError> {
        let kdf = &file["kdf"];
        if file["v"].as_f64() != Some(1.0) || file["alg"] != ALG || kdf["algo"] != BACKUP_KDF_ALGO {
            return Err(VaultBackupError::NotABackup(
                "this is not a LUCID vault backup (or it was made by a newer LUCID)",
            ));
        }
        // `1e6` is as whole a number as `1000000`.
        let iter = kdf["iter"]
            .as_f64()
            .filter(|n| n.fract() == 0.0)
            .and_then(|n| u32::try_from(crate::trunc_i64(n)).ok())
            .filter(|n| ACCEPTED_ITER.contains(n))
            .ok_or(VaultBackupError::NotABackup(
                "the backup's key-derivation settings are outside the accepted range",
            ))?;
        Ok(VaultBackupEnvelope {
            iter,
            salt: field(&kdf["salt"], Some(SALT_LEN))?,
            iv: field(&file["iv"], Some(IV_LEN))?,
            tag: field(&file["tag"], Some(TAG_LEN))?,
            ct: field(&file["ct"], None)?,
        })
    }

    /// The backup file as JSON.
    pub fn to_json(&self) -> Value {
        json!({
            "v": 1,
            "kdf": {"algo": BACKUP_KDF_ALGO, "iter": self.iter, "salt": self.salt},
            "alg": ALG,
            "iv": self.iv,
            "tag": self.tag,
            "ct": self.ct,
        })
    }

    /// Rounds of the key derivation.
    pub fn rounds(&self) -> u32 {
        self.iter
    }
}

/// `JSON.stringify` of the header. `salt` is base64, which needs no escaping.
fn header(iter: u32, salt: &str) -> String {
    format!(
        r#"{{"v":1,"kdf":{{"algo":"{BACKUP_KDF_ALGO}","iter":{iter},"salt":"{salt}"}},"alg":"{ALG}"}}"#
    )
}

fn derive_key(
    crypto: &FipsCrypto,
    passphrase: &str,
    salt: &[u8],
    iter: u32,
) -> Result<VaultKey, CryptoError> {
    let mut key = [0u8; KEY_LEN];
    crypto.pbkdf2_sha256(passphrase.as_bytes(), salt, iter, &mut key)?;
    let derived = VaultKey::from(key);
    wipe(&mut key);
    Ok(derived)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Export<'a> {
    entries: Vec<EntryOut<'a>>,
    exported_at: Value,
}

/// Seals entries under a passphrase.
///
/// # Errors
/// [`VaultBackupError::WeakPassphrase`] or [`VaultBackupError::Crypto`].
pub fn seal_vault_backup(
    crypto: &FipsCrypto,
    entries: &[VaultEntry],
    passphrase: &str,
) -> Result<VaultBackupEnvelope, VaultBackupError> {
    if passphrase.chars().count() < BACKUP_MIN_PASSPHRASE {
        return Err(VaultBackupError::WeakPassphrase);
    }
    let (mut salt, mut iv) = ([0u8; SALT_LEN], [0u8; IV_LEN]);
    crypto.random(&mut salt)?;
    crypto.random(&mut iv)?;
    let key = derive_key(crypto, passphrase, &salt, BACKUP_KDF_ITER)?;
    let salt = js::to_base64(&salt);
    let export = Export {
        entries: entries.iter().map(EntryOut::as_read).collect(),
        exported_at: js::number_value(js::now_ms()),
    };
    let mut plain = serde_json::to_vec(&export).map_err(|_| VaultBackupError::Malformed)?;
    let aad = header(BACKUP_KDF_ITER, &salt);
    let sealed = crypto.aes_gcm_encrypt(key.expose(), &iv, &plain, aad.as_bytes());
    wipe(&mut plain);
    let sealed = sealed?;
    Ok(VaultBackupEnvelope {
        iter: BACKUP_KDF_ITER,
        salt,
        iv: js::to_base64(&iv),
        tag: js::to_base64(&sealed.tag),
        ct: js::to_base64(&sealed.ct),
    })
}

/// Opens a backup. The entries' refs and kinds are checked by [`VaultStore::import_entries`].
///
/// # Errors
/// [`VaultBackupError`].
pub fn open_vault_backup(
    crypto: &FipsCrypto,
    envelope: &VaultBackupEnvelope,
    passphrase: &str,
) -> Result<Vec<ImportEntry>, VaultBackupError> {
    if passphrase.is_empty() {
        return Err(VaultBackupError::Auth);
    }
    let bytes = |text: &str| js::from_base64(text).ok_or(NOT_A_BACKUP);
    let (salt, iv) = (bytes(&envelope.salt)?, bytes(&envelope.iv)?);
    let (tag, ct) = (bytes(&envelope.tag)?, bytes(&envelope.ct)?);
    let key = derive_key(crypto, passphrase, &salt, envelope.iter)?;
    let aad = header(envelope.iter, &envelope.salt);
    let mut plain = crypto.aes_gcm_decrypt(key.expose(), &iv, &ct, &tag, aad.as_bytes())?;
    let parsed = content(&plain);
    wipe(&mut plain);
    let (parsed, repaired) = parsed.map_err(|_| VaultBackupError::Malformed)?;
    let Value::Object(mut parsed) = parsed else {
        return Err(VaultBackupError::Malformed);
    };
    let Some(Value::Array(entries)) = parsed.shift_remove("entries") else {
        return Err(VaultBackupError::Malformed);
    };
    entries
        .into_iter()
        .map(|e| import_entry(e, repaired).ok_or(VaultBackupError::Malformed))
        .collect()
}

fn import_entry(entry: Value, repaired: Repaired) -> Option<ImportEntry> {
    let Value::Object(mut entry) = entry else {
        return None;
    };
    let (Some(Value::String(value)), Some(Value::String(reference))) =
        (entry.shift_remove("value"), entry.shift_remove("ref"))
    else {
        return None;
    };
    Some(ImportEntry {
        reference,
        value: repaired.secret(value)?,
        meta: VaultMetaPatch::from_json(&entry, VaultSource::Restore),
    })
}

/// Backs up a whole vault; also the number of entries in it.
///
/// # Errors
/// [`VaultBackupError`]; an unreadable vault refuses, so a backup is never empty by accident.
pub fn create_vault_backup(
    store: &VaultStore,
    passphrase: &str,
) -> Result<(VaultBackupEnvelope, usize), VaultBackupError> {
    let entries = store.export_entries()?;
    let envelope = seal_vault_backup(store.vault().crypto(), &entries, passphrase)?;
    Ok((envelope, entries.len()))
}

/// What a restore did.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Restored {
    /// Entries by what became of them.
    pub counts: ImportCounts,
    /// Every ref in the backup, skipped ones too.
    pub refs: Vec<String>,
    /// An older vault that did not open was kept under this name: tell the user.
    pub set_aside: Option<std::path::PathBuf>,
}

/// Restores a backup into a vault, the newer entry of each ref winning.
///
/// # Errors
/// [`VaultBackupError`]: nothing was written, except as said at
/// [`EngineVault::mutate`](crate::engine_vault::EngineVault::mutate).
pub fn restore_vault_backup(
    store: &VaultStore,
    envelope: &VaultBackupEnvelope,
    passphrase: &str,
) -> Result<Restored, VaultBackupError> {
    let entries = open_vault_backup(store.vault().crypto(), envelope, passphrase)?;
    let Stored {
        value: counts,
        set_aside,
    } = store.import_entries(&entries)?;
    Ok(Restored {
        counts,
        refs: entries.into_iter().map(|e| e.reference).collect(),
        set_aside,
    })
}

/// A local date and time to the minute.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the parts of a file name")]
pub struct LocalMinute {
    /// Year.
    pub year: i32,
    /// 1 to 12.
    pub month: u32,
    /// 1 to 31.
    pub day: u32,
    /// 0 to 23.
    pub hour: u32,
    /// 0 to 59.
    pub minute: u32,
}

/// The suggested file name: `lucid-vault-YYYYMMDD-HHMM.lucidvault`.
pub fn backup_file_name(at: LocalMinute) -> String {
    let LocalMinute {
        year,
        month,
        day,
        hour,
        minute,
    } = at;
    format!("lucid-vault-{year}{month:02}{day:02}-{hour:02}{minute:02}{BACKUP_FILE_EXT}")
}
