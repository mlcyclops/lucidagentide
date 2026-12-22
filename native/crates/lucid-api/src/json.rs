// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The one JSON reader for everything the engine sends.

use serde::de::DeserializeOwned;

/// `serde_json::from_slice`, but lenient about half emoji the way `JSON.parse` is. The fix-up runs only after a
/// parse failure, so a well-formed reply costs nothing extra.
///
/// # Errors
///
/// The `serde_json` error of the reply as sent, when it still does not parse.
pub fn from_slice<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, serde_json::Error> {
    serde_json::from_slice(bytes).or_else(|e| {
        match std::str::from_utf8(bytes)
            .ok()
            .and_then(lone_surrogates_to_fffd)
        {
            Some(s) => serde_json::from_str(&s),
            None => Err(e),
        }
    })
}

/// `JSON.parse` accepts an unpaired `\uD800`-`\uDFFF` escape (the engine cuts text mid-emoji); `serde_json` does
/// not. Rewrite each unpaired one to `\ufffd`, the character the renderer shows for it. `None` if there is none.
fn lone_surrogates_to_fffd(s: &str) -> Option<String> {
    fn unit(b: &[u8], i: usize) -> Option<u16> {
        if b.get(i) != Some(&b'\\') || b.get(i + 1) != Some(&b'u') {
            return None;
        }
        u16::from_str_radix(std::str::from_utf8(b.get(i + 2..i + 6)?).ok()?, 16).ok()
    }
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let (mut i, mut from, mut changed) = (0, 0, false);
    while i < b.len() {
        if b[i] != b'\\' {
            i += 1;
            continue;
        }
        match unit(b, i) {
            Some(0xD800..=0xDBFF) if matches!(unit(b, i + 6), Some(0xDC00..=0xDFFF)) => i += 12,
            Some(0xD800..=0xDFFF) => {
                out.push_str(&s[from..i]);
                out.push_str("\\ufffd");
                i += 6;
                from = i;
                changed = true;
            }
            Some(_) => i += 6,
            None => i += 2,
        }
    }
    if !changed {
        return None;
    }
    out.push_str(&s[from..]);
    Some(out)
}

/// [`from_slice`] for a UI reading an engine reply as a value.
///
/// # Errors
///
/// The `serde_json` error when `s` is not JSON even with half emoji replaced.
pub fn parse_json(s: &str) -> Result<serde_json::Value, serde_json::Error> {
    from_slice(s.as_bytes())
}
