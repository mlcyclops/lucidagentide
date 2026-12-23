// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! JS string and number helpers shared by the creator modules.

use serde::Serializer;
use serde_json::Value;

/// TS `parts.join("/")` then collapse runs of `/`.
pub(crate) fn join(parts: &[&str]) -> String {
    let joined = parts.join("/");
    let mut out = String::with_capacity(joined.len());
    for c in joined.chars() {
        if c == '/' && out.ends_with('/') {
            continue;
        }
        out.push(c);
    }
    out
}

/// JS `s.slice(0, max)` in UTF-16 units; a surrogate pair split at the boundary drops its dangling half.
pub(crate) fn slice_utf16(s: &str, max: usize) -> String {
    prefix_utf16(s, max).to_string()
}

/// [`slice_utf16`] without the copy.
pub(crate) fn prefix_utf16(s: &str, max: usize) -> &str {
    let mut n = 0;
    for (i, c) in s.char_indices() {
        n += c.len_utf16();
        if n > max {
            return &s[..i];
        }
    }
    s
}

/// JS `s.slice(-max)` in UTF-16 units; a surrogate pair split at the boundary drops its dangling half.
pub(crate) fn tail_utf16(s: &str, max: usize) -> &str {
    let mut n = 0;
    for (i, c) in s.char_indices().rev() {
        n += c.len_utf16();
        if n > max {
            return &s[i + c.len_utf8()..];
        }
    }
    s
}

/// Untrusted film or model text as data: C0 and C1 controls, bidi overrides, zero-width and BOM characters
/// dropped, runs of spaces collapsed, at most `max` UTF-16 units. TS `untrustedText`.
pub(crate) fn untrusted_text(text: &str, max: usize) -> String {
    let mut out = String::new();
    let mut units = 0;
    let mut space = false;
    for c in text.chars() {
        if matches!(c, '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}' | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
        {
            if matches!(c, '\t' | '\n' | '\r') {
                space = !out.is_empty();
            }
            continue;
        }
        if c == ' ' {
            space = !out.is_empty();
            continue;
        }
        if space {
            out.push(' ');
            units += 1;
            space = false;
        }
        out.push(c);
        units += c.len_utf16();
        if units >= max {
            break;
        }
    }
    out.truncate(prefix_utf16(&out, max).len());
    out
}

/// `JSON.parse` of a reply's bytes: invalid UTF-8 replaced and a BOM skipped. A lone surrogate escape, which
/// Rust text cannot hold, reads as U+FFFD so that one odd string does not lose the whole reply.
pub(crate) fn parse_json(body: &[u8]) -> Option<Value> {
    let text = String::from_utf8_lossy(body);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    serde_json::from_str(text)
        .ok()
        .or_else(|| serde_json::from_str(&without_lone_surrogates(text)?).ok())
}

/// `text` with every unpaired `\uD8xx` or `\uDCxx` escape written as `\ufffd`, or `None` when there is none.
fn without_lone_surrogates(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let unit = |at: usize| {
        let hex = bytes.get(at..at + 6)?.strip_prefix(b"\\u")?;
        u16::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()
    };
    let mut lone = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] != b'\\' {
            at += 1;
            continue;
        }
        at += match unit(at) {
            Some(0xd800..=0xdbff) if matches!(unit(at + 6), Some(0xdc00..=0xdfff)) => 12,
            Some(0xd800..=0xdfff) => {
                lone.push(at);
                6
            }
            Some(_) => 6,
            None => 2,
        };
    }
    if lone.is_empty() {
        return None;
    }
    let mut out = text.to_string();
    for at in lone {
        // An escape is six ASCII bytes, so the offsets stay put.
        out.replace_range(at..at + 6, "\\ufffd");
    }
    Some(out)
}

/// JS `Math.round`: ties go towards positive infinity.
pub(crate) fn js_round(x: f64) -> f64 {
    (x + 0.5).floor()
}

/// JS `WhiteSpace` + `LineTerminator` (`trim` and regex `\s`): includes U+FEFF, excludes U+0085.
pub(crate) fn is_js_ws(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

/// JS `s.trim()`.
pub(crate) fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_ws)
}

/// JS `s.length`.
pub(crate) fn utf16_len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// JS `Number(x.toFixed(digits))` for a non-negative `x`: an exact tie rounds up, where Rust's
/// formatting rounds to even.
pub(crate) fn to_fixed(x: f64, digits: u8) -> f64 {
    let scale = 10_f64.powi(i32::from(digits));
    // A tie at `digits` places is a binary fraction of at most `digits + 1` bits.
    let exact = (x * 2_f64.powi(i32::from(digits) + 1)).fract() == 0.0;
    #[expect(clippy::float_cmp, reason = "an exact binary half")]
    if exact && (x * scale).fract() == 0.5 {
        return ((x * scale).floor() + 1.0) / scale;
    }
    format!("{x:.*}", usize::from(digits)).parse().unwrap_or(x)
}

/// Serialize a JS number as `JSON.stringify` writes it: no `.0` on a whole number, `null` for NaN and the
/// infinities.
#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's serialize_with passes a reference"
)]
pub(crate) fn ser_num<S: Serializer>(x: &f64, s: S) -> Result<S::Ok, S::Error> {
    serde::Serialize::serialize(&js_num(*x), s)
}

/// [`ser_num`] for a number that may be `null`.
#[expect(
    clippy::ref_option,
    reason = "serde's serialize_with passes a reference"
)]
pub(crate) fn ser_opt_num<S: Serializer>(x: &Option<f64>, s: S) -> Result<S::Ok, S::Error> {
    match x {
        Some(v) => ser_num(v, s),
        None => s.serialize_none(),
    }
}

/// A number as a `JSON.parse` of `JSON.stringify` output holds it: whole numbers are integers, NaN and the
/// infinities are `null`.
pub(crate) fn js_num(x: f64) -> Value {
    /// 2^63: every whole `f64` below it converts to `i64` exactly, and JS writes it without an exponent.
    const I64_END: f64 = 9_223_372_036_854_775_808.0;
    if x.fract() == 0.0 && x.abs() < I64_END {
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            reason = "a whole number that fits i64"
        )]
        let whole = x as i64;
        Value::from(whole)
    } else {
        Value::from(x)
    }
}

/// JS `String(n)`, for numbers below 1e21.
pub(crate) fn js_num_string(n: f64) -> String {
    if n.is_infinite() {
        let sign = if n < 0.0 { "-" } else { "" };
        format!("{sign}Infinity")
    } else {
        // Adding zero turns -0 into 0.
        (n + 0.0).to_string()
    }
}

/// JS `s.replace(/[^a-zA-Z0-9_-]/g, "-")`: one dash per UTF-16 unit.
pub(crate) fn safe_name(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
            out.push(c);
        } else {
            out.extend(std::iter::repeat_n('-', c.len_utf16()));
        }
    }
    out
}

/// A JS object's `Object.entries` order: array-index keys ascending, then the rest as written.
pub(crate) fn js_entries(map: &serde_json::Map<String, Value>) -> Vec<(&String, &Value)> {
    let index = |k: &str| {
        k.parse::<u32>()
            .ok()
            .filter(|n| *n != u32::MAX && n.to_string() == k)
    };
    let mut entries: Vec<_> = map.iter().collect();
    // Stable: keys that are not indexes keep their order.
    entries.sort_by_key(|(k, _)| index(k).map_or((true, 0), |n| (false, n)));
    entries
}
