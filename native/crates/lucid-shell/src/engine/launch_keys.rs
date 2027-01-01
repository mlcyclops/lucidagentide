// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The per-launch secrets `main.ts` mints with `randomBytes(n).toString("hex")`
//! (`desktop/main.ts:936,` :1121, :1133). Their `Debug` redacts and they have no `Display`, so a secret
//! can only leave through [`Token::expose`] / [`Nonce::expose`], at the env or header it is meant for.

use std::fmt;
use std::io;

fn random_hex(bytes: usize) -> io::Result<String> {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut buf = vec![0_u8; bytes];
    getrandom::fill(&mut buf).map_err(io::Error::other)?;
    let mut out = String::with_capacity(bytes * 2);
    for b in buf {
        out.push(char::from(HEX[usize::from(b >> 4)]));
        out.push(char::from(HEX[usize::from(b & 0xf)]));
    }
    Ok(out)
}

/// A capability token: `LUCID_MAIN_TOKEN` (the UI token, sent as `x-lucid-token`) or
/// `LUCID_VAULT_MAIN_TOKEN` (main-only vault routes). 32 random bytes as lowercase hex.
#[derive(Clone, PartialEq, Eq)]
pub struct Token(String);

impl Token {
    /// Mint a fresh token, as `randomBytes(32).toString("hex")` (`desktop/main.ts:1121,` :936).
    ///
    /// # Errors
    /// The OS random source failed.
    pub fn generate() -> io::Result<Self> {
        random_hex(32).map(Self)
    }

    /// Wrap a token read from elsewhere (a discovery file).
    pub fn new(value: String) -> Self {
        Self(value)
    }

    /// The secret itself, for the env var or header that carries it.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token(<redacted>)")
    }
}

/// The per-launch engine identity nonce `LUCID_ENGINE_NONCE` (ADR-0305): 16 random bytes as hex. The
/// engine echoes it from `/api/health`; it is not a credential, but it is redacted like one.
#[derive(Clone, PartialEq, Eq)]
pub struct Nonce(String);

impl Nonce {
    /// Mint a fresh nonce, as `randomBytes(16).toString("hex")` (`desktop/main.ts:1133`).
    ///
    /// # Errors
    /// The OS random source failed.
    pub fn generate() -> io::Result<Self> {
        random_hex(16).map(Self)
    }

    /// Wrap a nonce read from elsewhere (a discovery or nonce record).
    pub fn new(value: String) -> Self {
        Self(value)
    }

    /// The nonce itself.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Nonce {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Nonce(<redacted>)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minted_like_main_ts_and_redacted() {
        let t = Token::generate().expect("urandom");
        let n = Nonce::generate().expect("urandom");
        assert_eq!(t.expose().len(), 64);
        assert_eq!(n.expose().len(), 32);
        assert!(
            t.expose()
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        );
        assert_ne!(t, Token::generate().expect("urandom"));
        assert!(!format!("{t:?}{n:?}").contains(t.expose()));
        assert!(!format!("{n:?}").contains(n.expose()));
    }
}
