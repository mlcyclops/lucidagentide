// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The JavaScript string, number and JSON behaviour several ported modules share.

use std::fmt::Write as _;

use serde_json::{Number, Value};

/// JS `s.slice(0, n)` in UTF-16 units. A surrogate pair the cut would split is dropped whole.
pub(crate) fn utf16_head(s: &str, n: usize) -> &str {
    let mut units = 0;
    for (i, c) in s.char_indices() {
        units += c.len_utf16();
        if units > n {
            return s.get(..i).unwrap_or(s);
        }
    }
    s
}

/// JS `s.slice(-n)` in UTF-16 units, `n > 0`. A surrogate pair the cut would split is dropped whole.
pub(crate) fn utf16_tail(s: &str, n: usize) -> &str {
    let mut units = 0;
    let mut start = s.len();
    for (i, c) in s.char_indices().rev() {
        units += c.len_utf16();
        if units > n {
            break;
        }
        start = i;
    }
    s.get(start..).unwrap_or_default()
}

/// JS `String(n)`.
pub(crate) fn number_text(n: f64) -> String {
    if n.is_nan() {
        return "NaN".into();
    }
    // `-0.0 + 0.0` is `0.0`: JS prints both zeros as "0".
    let n = n + 0.0;
    if n < 0.0 {
        format!("-{}", crate::vault_hint::js_num(-n))
    } else {
        crate::vault_hint::js_num(n)
    }
}

/// A JS number as `JSON.stringify` writes it: integers without `.0`, non-finite values as `null`.
pub(crate) fn number_value(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 9e15 {
        Value::Number(Number::from(crate::trunc_i64(n)))
    } else {
        Number::from_f64(n).map_or(Value::Null, Value::Number)
    }
}

/// `JSON.parse`, `None` where it throws. Unpaired surrogate escapes, which JS keeps and Rust strings
/// cannot hold, become U+FFFD instead of failing the whole document.
pub(crate) fn parse_json(text: &str) -> Option<Value> {
    serde_json::from_str(text)
        .or_else(|_| serde_json::from_str(&fix_lone_surrogates(text)))
        .ok()
}

/// The code unit of a `\uXXXX` escape at the start of `s`.
fn escape_unit(s: &str) -> Option<u16> {
    let hex = s.strip_prefix("\\u")?.get(..4)?;
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u16::from_str_radix(hex, 16).ok()
}

/// Rewrites every unpaired surrogate escape as `\ufffd`.
fn fix_lone_surrogates(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.char_indices();
    while let Some((i, c)) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let rest = &s[i..];
        // How many ASCII chars after the backslash belong to this step.
        let (text, skip) = match escape_unit(rest) {
            Some(0xD800..=0xDBFF)
                if matches!(rest.get(6..).and_then(escape_unit), Some(0xDC00..=0xDFFF)) =>
            {
                (rest.get(..12).unwrap_or(rest), 11)
            }
            Some(0xD800..=0xDFFF) => ("\\ufffd", 5),
            _ => {
                out.push(c);
                if let Some((_, next)) = chars.next() {
                    out.push(next);
                }
                continue;
            }
        };
        out.push_str(text);
        chars.by_ref().take(skip).for_each(drop);
    }
    out
}

/// JS `encodeURIComponent`.
pub(crate) fn encode_uri_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(char::from(b));
        } else {
            // Writing to a String cannot fail.
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}
