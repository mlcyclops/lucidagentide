// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The pure items of `engine_vault.ts` that modules ported before it need. The sealing layer itself
//! (OS key stores, the lock, the sealed file) is not ported.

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
}
