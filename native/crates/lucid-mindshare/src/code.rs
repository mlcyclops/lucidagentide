// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The recovery code: 32 random bytes, the user's root of trust, shown once as Crockford base32 in groups of
//! four plus one checksum group (`ABCD-EFGH-...-WXYZ`). Typed back case-insensitively, with or without dashes
//! and spaces, and with the Crockford look-alikes (O for 0, I and L for 1).

use std::fmt;

use crate::crypto;
use crate::error::{Error, Result};
use crate::util::sha256;

/// Crockford's base32 alphabet (no I, L, O, U).
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const CODE_BYTES: usize = 32;
/// 256 bits in 5-bit symbols.
const DATA_CHARS: usize = 52;
const CHECK_CHARS: usize = 4;
const GROUP: usize = 4;
const CHECK_DOMAIN: &[u8] = b"lucid-mindshare/code-check/v1\0";

/// The 32 bytes behind a recovery code. Never printed by `Debug`.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct RecoveryCode([u8; CODE_BYTES]);

impl fmt::Debug for RecoveryCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RecoveryCode(..)")
    }
}

impl RecoveryCode {
    /// A fresh code from the module's DRBG.
    pub(crate) fn generate() -> Result<Self> {
        Ok(Self(crypto::random::<CODE_BYTES>()?))
    }

    /// The raw bytes (the HKDF input).
    pub(crate) fn bytes(&self) -> &[u8; CODE_BYTES] {
        &self.0
    }

    /// The display form: 13 data groups and 1 checksum group of four symbols, joined by dashes.
    pub(crate) fn display(&self) -> String {
        let mut symbols = encode(&self.0);
        symbols.push_str(&checksum(&self.0));
        let chars: Vec<char> = symbols.chars().collect();
        chars
            .chunks(GROUP)
            .map(|group| group.iter().collect::<String>())
            .collect::<Vec<_>>()
            .join("-")
    }

    /// Parses what the user typed.
    ///
    /// # Errors
    /// A symbol outside the alphabet, the wrong length, or a checksum that does not match (a typo).
    pub(crate) fn parse(text: &str) -> Result<Self> {
        let symbols = normalize(text)?;
        if symbols.len() != DATA_CHARS + CHECK_CHARS {
            return Err(Error::msg(format!(
                "a recovery code has {} symbols; this one has {}",
                DATA_CHARS + CHECK_CHARS,
                symbols.len()
            )));
        }
        let (data, check) = symbols.split_at(DATA_CHARS);
        let bytes = decode(data).ok_or_else(|| Error::msg("the recovery code is not valid"))?;
        let bytes = <[u8; CODE_BYTES]>::try_from(bytes.as_slice())
            .map_err(|_| Error::msg("the recovery code is not valid"))?;
        if checksum(&bytes) != check {
            return Err(Error::msg(
                "the recovery code's checksum does not match: check it for a typo",
            ));
        }
        Ok(Self(bytes))
    }
}

/// Uppercase, without separators, look-alikes mapped; any other symbol is an error.
fn normalize(text: &str) -> Result<String> {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        let c = c.to_ascii_uppercase();
        let mapped = match c {
            '-' | ' ' | '\t' | '\r' | '\n' => continue,
            'O' => '0',
            'I' | 'L' => '1',
            other => other,
        };
        if !mapped.is_ascii() || !ALPHABET.contains(&u8::try_from(mapped).unwrap_or(0)) {
            return Err(Error::msg(format!(
                "'{c}' is not a recovery code symbol"
            )));
        }
        out.push(mapped);
    }
    Ok(out)
}

fn symbol(value: u32) -> char {
    usize::try_from(value & 31).map_or('0', |i| char::from(ALPHABET[i]))
}

fn encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity((bytes.len() * 8).div_ceil(5));
    let mut acc: u32 = 0;
    let mut bits: u32 = 0;
    for &b in bytes {
        acc = (acc << 8) | u32::from(b);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(symbol(acc >> bits));
        }
        acc &= (1 << bits) - 1;
    }
    if bits > 0 {
        out.push(symbol(acc << (5 - bits)));
    }
    out
}

/// Decodes symbols; `None` on a foreign symbol or non-zero padding bits.
fn decode(symbols: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(symbols.len() * 5 / 8);
    let mut acc: u32 = 0;
    let mut bits: u32 = 0;
    for c in symbols.bytes() {
        let value = ALPHABET.iter().position(|&a| a == c)?;
        acc = (acc << 5) | u32::try_from(value).ok()?;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push(u8::try_from((acc >> bits) & 0xff).ok()?);
            acc &= (1 << bits) - 1;
        }
    }
    (acc == 0).then_some(out)
}

/// Four symbols (20 bits) of SHA-256 over the bytes, so a typo is caught before any key is derived.
fn checksum(bytes: &[u8; CODE_BYTES]) -> String {
    let mut input = Vec::with_capacity(CHECK_DOMAIN.len() + CODE_BYTES);
    input.extend_from_slice(CHECK_DOMAIN);
    input.extend_from_slice(bytes);
    encode(&sha256(&input)).chars().take(CHECK_CHARS).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_known_bytes() {
        assert_eq!(encode(&[0x00]), "00");
        assert_eq!(encode(&[0xff]), "ZW");
        assert_eq!(encode(b"f"), "CR");
        assert_eq!(decode("CR"), Some(b"f".to_vec()));
        assert_eq!(decode("CS"), None, "non-zero padding bits are refused");
    }

    #[test]
    fn display_parses_back_and_has_fourteen_groups() {
        let code = RecoveryCode::generate().unwrap();
        let shown = code.display();
        assert_eq!(shown.split('-').count(), 14);
        assert!(shown.split('-').all(|g| g.len() == 4));
        assert_eq!(RecoveryCode::parse(&shown).unwrap(), code);
    }

    #[test]
    fn parse_normalizes_case_separators_and_look_alikes() {
        let code = RecoveryCode([0u8; 32]);
        let shown = code.display();
        assert!(shown.starts_with("0000-"));
        let typed = shown.to_lowercase().replace('-', " ").replace('0', "o");
        assert_eq!(RecoveryCode::parse(&typed).unwrap(), code);
        let ones = RecoveryCode([0x08u8; 32]).display(); // 00001000 bits put a 1 in the symbols
        let typed = ones.replace('1', "l").replace('-', "");
        assert_eq!(RecoveryCode::parse(&typed).unwrap(), RecoveryCode([0x08u8; 32]));
    }

    #[test]
    fn parse_rejects_typos_wrong_length_and_foreign_symbols() {
        let shown = RecoveryCode::generate().unwrap().display();
        let mut chars: Vec<char> = shown.chars().collect();
        chars[0] = if chars[0] == 'A' { 'B' } else { 'A' };
        let typo: String = chars.into_iter().collect();
        assert!(RecoveryCode::parse(&typo).is_err(), "a changed symbol fails the checksum");
        assert!(RecoveryCode::parse(&shown[..shown.len() - 5]).is_err());
        assert!(RecoveryCode::parse(&shown.replacen(|c: char| c.is_ascii_alphanumeric(), "U", 1)).is_err());
    }

    #[test]
    fn debug_never_shows_the_code() {
        assert_eq!(format!("{:?}", RecoveryCode([7u8; 32])), "RecoveryCode(..)");
    }
}
