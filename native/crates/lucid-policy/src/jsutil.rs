// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Small JavaScript-semantics helpers shared by the ports (not a TS module).

use std::collections::hash_map::RandomState;
use std::fmt::Write as _;
use std::hash::{BuildHasher, Hasher};

use crate::json::Value;

/// JS `WhiteSpace` + `LineTerminator` (what `String.prototype.trim` and regex `\s` use). Differs from
/// `char::is_whitespace`: includes U+FEFF, excludes U+0085.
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

pub(crate) fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_ws)
}

/// Regex character-class body for JS \s, for use inside [...].
pub(crate) const WS_CLASS: &str =
    "\\t\\n\\x0B\\x0C\\r \\u00A0\\u1680\\u2000-\\u200A\\u2028\\u2029\\u202F\\u205F\\u3000\\uFEFF";

pub(crate) fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// JS s.slice(0, n) (n UTF-16 units). A cut surrogate pair becomes U+FFFD.
pub(crate) fn utf16_head(s: &str, n: usize) -> String {
    let u: Vec<u16> = s.encode_utf16().collect();
    String::from_utf16_lossy(&u[..n.min(u.len())])
}

/// JS s.slice(-n).
pub(crate) fn utf16_tail(s: &str, n: usize) -> String {
    let u: Vec<u16> = s.encode_utf16().collect();
    String::from_utf16_lossy(&u[u.len().saturating_sub(n)..])
}

/// `Number.prototype.toString()`.
#[expect(
    clippy::unwrap_used,
    reason = "`{:e}` of a finite nonzero f64 always has one 'e' and an integer exponent"
)]
pub(crate) fn js_num_to_string(v: f64) -> String {
    if v.is_nan() {
        return "NaN".into();
    }
    if v == 0.0 {
        return "0".into();
    }
    if v.is_infinite() {
        return if v > 0.0 { "Infinity" } else { "-Infinity" }.into();
    }
    let sign = if v < 0.0 { "-" } else { "" };
    let sci = format!("{:e}", v.abs());
    let (mant, exp) = sci.split_once('e').unwrap();
    let digits: String = mant.chars().filter(|c| *c != '.').collect();
    // Shortest round-trip digits: at most 17, so the i32 conversion never saturates.
    let len = i32::try_from(digits.len()).unwrap_or(i32::MAX);
    let point = exp.parse::<i32>().unwrap() + 1;
    // Every call site below passes a value its branch guarantees is >= 0.
    let idx = |x: i32| usize::try_from(x).unwrap_or(0);
    let body = if len <= point && point <= 21 {
        format!("{digits}{}", "0".repeat(idx(point - len)))
    } else if 0 < point && point <= 21 {
        format!("{}.{}", &digits[..idx(point)], &digits[idx(point)..])
    } else if -6 < point && point <= 0 {
        format!("0.{}{digits}", "0".repeat(idx(-point)))
    } else {
        let exp10 = point - 1;
        let esign = if exp10 < 0 { '-' } else { '+' };
        if len == 1 {
            format!("{digits}e{esign}{}", exp10.abs())
        } else {
            format!("{}.{}e{esign}{}", &digits[..1], &digits[1..], exp10.abs())
        }
    };
    format!("{sign}{body}")
}

/// `Number(string)`: `StringNumericLiteral`. NaN when invalid.
pub(crate) fn js_to_number(s: &str) -> f64 {
    let trimmed = js_trim(s);
    if trimmed.is_empty() {
        return 0.0;
    }
    match trimmed {
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }
    let radix = match trimmed.get(..2) {
        Some("0x" | "0X") => Some(16),
        Some("0o" | "0O") => Some(8),
        Some("0b" | "0B") => Some(2),
        _ => None,
    };
    if let Some(radix) = radix {
        let body = &trimmed[2..];
        if body.is_empty() {
            return f64::NAN;
        }
        let mut acc = 0.0f64;
        for ch in body.chars() {
            match ch.to_digit(radix) {
                Some(digit) => acc = acc * f64::from(radix) + f64::from(digit),
                None => return f64::NAN,
            }
        }
        return acc;
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_digit() || matches!(c, '.' | 'e' | 'E' | '+' | '-'))
    {
        return f64::NAN;
    }
    trimmed.parse::<f64>().unwrap_or(f64::NAN)
}

/// JSON.stringify of a string.
pub(crate) fn json_quote(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            '\u{8}' => o.push_str("\\b"),
            '\u{c}' => o.push_str("\\f"),
            c if u32::from(c) < 0x20 => {
                // Writing to a String cannot fail.
                write!(o, "\\u{:04x}", u32::from(c)).ok();
            }
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

/// JSON.stringify of a parsed value.
pub(crate) fn stringify(v: &Value) -> String {
    match v {
        Value::Bool(b) => b.to_string(),
        Value::Number(n) if n.is_finite() => js_num_to_string(*n),
        Value::Null | Value::Number(_) => "null".to_owned(),
        Value::String(s) => json_quote(s),
        Value::Array(a) => {
            let items: Vec<String> = a.iter().map(stringify).collect();
            format!("[{}]", items.join(","))
        }
        Value::Object(m) => {
            let members: Vec<String> = m
                .iter()
                .map(|(k, v)| format!("{}:{}", json_quote(k), stringify(v)))
                .collect();
            format!("{{{}}}", members.join(","))
        }
    }
}

/// Minimal ordered JSON tree, so key order matches the TS object literals.
pub(crate) enum Json {
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(&'static str, Json)>),
}

impl Json {
    /// JSON.stringify(v, null, 2).
    pub(crate) fn pretty(&self) -> String {
        let mut o = String::new();
        self.write(&mut o, 0);
        o
    }
    fn write(&self, o: &mut String, depth: usize) {
        let pad = |o: &mut String, d: usize| o.push_str(&"  ".repeat(d));
        match self {
            Json::Bool(b) => o.push_str(if *b { "true" } else { "false" }),
            Json::Num(n) => o.push_str(&if n.is_finite() {
                js_num_to_string(*n)
            } else {
                "null".into()
            }),
            Json::Str(s) => o.push_str(&json_quote(s)),
            Json::Arr(a) if a.is_empty() => o.push_str("[]"),
            Json::Arr(a) => {
                o.push_str("[\n");
                for (i, v) in a.iter().enumerate() {
                    pad(o, depth + 1);
                    v.write(o, depth + 1);
                    o.push_str(if i + 1 < a.len() { ",\n" } else { "\n" });
                }
                pad(o, depth);
                o.push(']');
            }
            Json::Obj(m) if m.is_empty() => o.push_str("{}"),
            Json::Obj(m) => {
                o.push_str("{\n");
                for (i, (k, v)) in m.iter().enumerate() {
                    pad(o, depth + 1);
                    o.push_str(&json_quote(k));
                    o.push_str(": ");
                    v.write(o, depth + 1);
                    o.push_str(if i + 1 < m.len() { ",\n" } else { "\n" });
                }
                pad(o, depth);
                o.push('}');
            }
        }
    }
}

/// `Math.random()`: [0, 1) from std's randomly seeded hasher.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "the value is below 2^53 after the shift, so the f64 conversion is exact"
)]
pub(crate) fn math_random() -> f64 {
    (RandomState::new().build_hasher().finish() >> 11) as f64 / 9_007_199_254_740_992.0
}

/// Write `bytes` to `path` created with mode 0600 (unix) so no world-readable window exists;
/// an existing file is tightened too.
pub(crate) fn write_private(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        o.mode(0o600);
        let mut f = o.open(path)?;
        // Write first, then tighten (an existing file keeps its old mode on open). A failed
        // chmod is ignored as in the TS; failing before the write left an empty policy file.
        f.write_all(bytes)?;
        let _ = f.set_permissions(std::fs::Permissions::from_mode(0o600));
        Ok(())
    }
    #[cfg(not(unix))]
    {
        o.open(path)?.write_all(bytes)
    }
}

/// OS home directory (`std::env::home_dir`: HOME on unix with passwd fallback, USERPROFILE on
/// Windows, as node's `os.homedir()`); None when unknown or empty.
pub(crate) fn os_home_dir() -> Option<std::path::PathBuf> {
    std::env::home_dir().filter(|p| !p.as_os_str().is_empty())
}
