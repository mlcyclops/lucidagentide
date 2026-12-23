// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The kinds, sources and secret types of vault entries (the pure items of `engine_vault.ts`), used by the
//! modules above and below [`crate::engine_vault`].

use std::fmt;

use crate::fips_crypto::wipe;

/// JS `isEnvName`: `^[A-Za-z_][A-Za-z0-9_]*$`, at most 128 long.
pub fn is_env_name(s: &str) -> bool {
    s.len() <= 128 && is_identifier(s)
}

/// `^[A-Za-z_][A-Za-z0-9_]*$`, any length.
pub(crate) fn is_identifier(s: &str) -> bool {
    let mut bytes = s.bytes();
    bytes
        .next()
        .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// What a vault entry holds (`VaultKind`, a closed set).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirroring a fixed TS string union"
)]
pub enum VaultKind {
    /// Provider or service API key.
    Apikey,
    /// Access token.
    Token,
    /// Bearer token.
    Bearer,
    /// Personal access token.
    Pat,
    /// OAuth sign-in record.
    Oauth,
    /// Password.
    Password,
    /// Basic auth pair.
    Basic,
    /// PEM block.
    Pem,
    /// JSON Web Token.
    Jwt,
    /// SAML assertion.
    Saml,
    /// JSON document.
    Json,
    /// Anything else.
    Other,
}

impl VaultKind {
    /// The name stored in the vault and sent to the UI.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Apikey => "apikey",
            Self::Token => "token",
            Self::Bearer => "bearer",
            Self::Pat => "pat",
            Self::Oauth => "oauth",
            Self::Password => "password",
            Self::Basic => "basic",
            Self::Pem => "pem",
            Self::Jwt => "jwt",
            Self::Saml => "saml",
            Self::Json => "json",
            Self::Other => "other",
        }
    }

    /// Every kind, in the order of the TS `VAULT_KINDS`.
    pub const ALL: [VaultKind; 12] = [
        Self::Apikey,
        Self::Token,
        Self::Bearer,
        Self::Pat,
        Self::Oauth,
        Self::Password,
        Self::Basic,
        Self::Pem,
        Self::Jwt,
        Self::Saml,
        Self::Json,
        Self::Other,
    ];

    /// The kind of that name.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == name)
    }
}

/// How a secret came into the vault (`VaultSource`, a closed set).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirroring a fixed TS string union"
)]
pub enum VaultSource {
    /// Typed by the user.
    Typed,
    /// Moved out of the settings file.
    MigratedSettings,
    /// Moved out of Electron's `safeStorage`.
    MigratedSafestorage,
    /// Read from a `.env` file.
    EnvImport,
    /// Asked for by an agent, typed by the user.
    AgentRequest,
    /// Restored from a backup.
    Restore,
    /// Pulled from a vault destination.
    DestinationPull,
}

impl VaultSource {
    /// Every source, in the order of the TS `VAULT_SOURCES`.
    pub const ALL: [VaultSource; 7] = [
        Self::Typed,
        Self::MigratedSettings,
        Self::MigratedSafestorage,
        Self::EnvImport,
        Self::AgentRequest,
        Self::Restore,
        Self::DestinationPull,
    ];

    /// The name stored in the vault and sent to the UI.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Typed => "typed",
            Self::MigratedSettings => "migrated-settings",
            Self::MigratedSafestorage => "migrated-safestorage",
            Self::EnvImport => "env-import",
            Self::AgentRequest => "agent-request",
            Self::Restore => "restore",
            Self::DestinationPull => "destination-pull",
        }
    }

    /// The source of that name.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.as_str() == name)
    }
}

/// A secret text. Never printed; overwritten when dropped.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Secret(String);

impl Secret {
    /// The plaintext.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl From<String> for Secret {
    fn from(text: String) -> Self {
        Secret(text)
    }
}

impl From<&str> for Secret {
    fn from(text: &str) -> Self {
        Secret(text.to_owned())
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(..)")
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        wipe(&mut std::mem::take(&mut self.0).into_bytes());
    }
}

/// A 32-byte key. Never printed; overwritten when dropped.
#[derive(Clone, PartialEq, Eq)]
pub struct VaultKey([u8; 32]);

impl VaultKey {
    /// The key bytes.
    pub fn expose(&self) -> &[u8; 32] {
        &self.0
    }
}

impl From<[u8; 32]> for VaultKey {
    fn from(bytes: [u8; 32]) -> Self {
        VaultKey(bytes)
    }
}

impl fmt::Debug for VaultKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("VaultKey(..)")
    }
}

impl Drop for VaultKey {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}
