// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! JavaScript string, number and node:path (POSIX) semantics the ports need.

use std::cmp::Ordering;

/// ECMAScript `WhiteSpace` + `LineTerminator` (what `String.prototype.trim` strips). Not Rust's `char::is_whitespace`:
/// that one strips U+0085 and keeps U+FEFF.
pub(crate) fn is_js_ws(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{0B}' | '\u{0C}' | '\r' | ' ' | '\u{A0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200A}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202F}'
                | '\u{205F}'
                | '\u{3000}'
                | '\u{FEFF}'
    )
}

/// [`is_js_ws`] as a regex class (JS `\s`); `[^` in place of `[` gives `\S`.
pub(crate) const WS_CLASS: &str =
    r"[\t\n\x0B\x0C\r \u00A0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000\uFEFF]";

pub(crate) fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_ws)
}

/// JS string order (UTF-16 code units).
pub(crate) fn js_cmp(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

/// `Number(s)` for a string; NaN when it does not parse.
pub(crate) fn js_number(s: &str) -> f64 {
    let t = js_trim(s);
    if t.is_empty() {
        return 0.0;
    }
    for (p, radix) in [
        ("0x", 16),
        ("0X", 16),
        ("0o", 8),
        ("0O", 8),
        ("0b", 2),
        ("0B", 2),
    ] {
        if let Some(rest) = t.strip_prefix(p) {
            if rest.is_empty() {
                return f64::NAN;
            }
            // Exact u128 accumulation, rounded once (JS rounds the exact value). Past u128
            // (> ~38 hex digits) it falls back to per-digit f64 accumulation, which can
            // differ from JS by an ulp or two; no real version string reaches that.
            let mut exact: Option<u128> = Some(0);
            let mut approx = 0.0f64;
            for ch in rest.chars() {
                let Some(d) = ch.to_digit(radix) else {
                    return f64::NAN;
                };
                exact = exact
                    .and_then(|v| v.checked_mul(u128::from(radix)))
                    .and_then(|v| v.checked_add(u128::from(d)));
                approx = approx * f64::from(radix) + f64::from(d);
            }
            #[expect(
                clippy::cast_precision_loss,
                clippy::as_conversions,
                reason = "JS rounds the exact integer to the nearest f64"
            )]
            return exact.map_or(approx, |v| v as f64);
        }
    }
    let (sign, body) = match t.as_bytes()[0] {
        b'-' => (-1.0, &t[1..]),
        b'+' => (1.0, &t[1..]),
        _ => (1.0, t),
    };
    // A second sign is NaN in JS; Rust's f64 parser would accept it.
    if body.starts_with(['+', '-']) {
        return f64::NAN;
    }
    if body == "Infinity" {
        return sign * f64::INFINITY;
    }
    if body.is_empty()
        || !body
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'e' | b'E' | b'+' | b'-'))
    {
        return f64::NAN;
    }
    body.parse::<f64>().map_or(f64::NAN, |v| sign * v)
}

/// `Math.max` / `Math.min`: NaN propagates (`f64::max` would drop it).
pub(crate) fn js_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.max(b)
    }
}
pub(crate) fn js_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.min(b)
    }
}

/// `Math.sign`: NaN stays NaN, zero stays zero.
pub(crate) fn js_sign(x: f64) -> f64 {
    if x.is_nan() || x == 0.0 {
        x
    } else if x > 0.0 {
        1.0
    } else {
        -1.0
    }
}

/// `String(n)` for a number: `Infinity`, `NaN`, plain digits below 1e21, else `d.ddde+N`.
pub(crate) fn js_number_to_string(x: f64) -> String {
    if x.is_nan() {
        "NaN".into()
    } else if x.is_infinite() {
        if x > 0.0 { "Infinity" } else { "-Infinity" }.into()
    } else if x.abs() >= 1e21 {
        let e = format!("{x:e}");
        match e.split_once('e') {
            Some((m, ex)) if !ex.starts_with('-') => format!("{m}e+{ex}"),
            _ => e,
        }
    } else {
        format!("{x}")
    }
}

/// `Math.round`: ties toward +Infinity.
pub(crate) fn js_round(x: f64) -> f64 {
    let f = x.floor();
    if x - f >= 0.5 { f + 1.0 } else { f }
}

/// node:path.posix.normalize
pub(crate) fn posix_normalize(p: &str) -> String {
    if p.is_empty() {
        return ".".into();
    }
    let abs = p.starts_with('/');
    let trailing = p.ends_with('/');
    let mut out: Vec<&str> = Vec::new();
    for seg in p.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if out.last().is_some_and(|l| *l != "..") {
                    out.pop();
                } else if !abs {
                    out.push("..");
                }
            }
            s => out.push(s),
        }
    }
    let mut r = out.join("/");
    if r.is_empty() {
        return if abs {
            "/".into()
        } else if trailing {
            "./".into()
        } else {
            ".".into()
        };
    }
    if trailing {
        r.push('/');
    }
    if abs { format!("/{r}") } else { r }
}

/// node:path.posix.join
pub(crate) fn posix_join(parts: &[&str]) -> String {
    let joined = parts
        .iter()
        .filter(|s| !s.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join("/");
    posix_normalize(&joined)
}

/// node:path.posix.dirname
pub(crate) fn posix_dirname(p: &str) -> String {
    if p.is_empty() {
        return ".".into();
    }
    let t = p.trim_end_matches('/');
    if t.is_empty() {
        return "/".into();
    }
    match t.rfind('/') {
        None => ".".into(),
        Some(i) => {
            let d = t[..i].trim_end_matches('/');
            if d.is_empty() { "/".into() } else { d.into() }
        }
    }
}

/// `decodeURIComponent`: every `%XX` run must be UTF-8; `None` where JS throws `URIError`.
pub(crate) fn decode_uri_component(s: &str) -> Option<String> {
    let mut parts = s.split('%');
    let mut out = parts.next().unwrap_or("").as_bytes().to_vec();
    for part in parts {
        let hex = part
            .get(..2)
            .filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit()))?;
        out.push(u8::from_str_radix(hex, 16).ok()?);
        out.extend_from_slice(&part.as_bytes()[2..]);
    }
    // The input is valid UTF-8, so any invalid byte here came from a `%XX` run.
    String::from_utf8(out).ok()
}

/// `JSON.parse` of text a program wrote: an unpaired `\uD800`-`\uDFFF` escape, which `serde_json`
/// refuses, becomes U+FFFD so it cannot fail the whole document. `None` when it is not JSON.
pub(crate) fn parse_json_lenient(s: &str) -> Option<serde_json::Value> {
    serde_json::from_str(s).ok().or_else(|| {
        let fixed = replace_lone_surrogates(s)?;
        serde_json::from_str(&fixed).ok()
    })
}

/// The code unit of a `\uXXXX` escape at byte `i`.
fn escaped_unit(s: &str, i: usize) -> Option<u16> {
    let hex = s.get(i..i + 6)?.strip_prefix("\\u")?;
    u16::from_str_radix(hex, 16).ok()
}

/// `None` when there is no unpaired surrogate escape to replace.
fn replace_lone_surrogates(s: &str) -> Option<String> {
    let mut out = String::new();
    let (mut from, mut next) = (0, 0);
    for (i, _) in s.match_indices('\\') {
        if i < next {
            continue;
        }
        next = match escaped_unit(s, i) {
            Some(0xD800..=0xDBFF) if matches!(escaped_unit(s, i + 6), Some(0xDC00..=0xDFFF)) => {
                i + 12
            }
            Some(0xD800..=0xDFFF) => {
                out.push_str(&s[from..i]);
                out.push_str("\\ufffd");
                from = i + 6;
                from
            }
            Some(_) => i + 6,
            // Any other escape is two bytes, so a `\\\\` cannot start a `\u`.
            None => i + 2,
        };
    }
    if from == 0 {
        return None;
    }
    out.push_str(&s[from..]);
    Some(out)
}
