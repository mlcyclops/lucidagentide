// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Small JavaScript-semantics helpers shared by the ports (not a TS module).

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};

/// JS WhiteSpace + LineTerminator (what String.prototype.trim and regex \s use). Differs from
/// char::is_whitespace: includes U+FEFF, excludes U+0085.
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

/// Number.prototype.toString().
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
    let e = format!("{:e}", v.abs());
    let (mant, exp) = e.split_once('e').unwrap();
    let digits: String = mant.chars().filter(|c| *c != '.').collect();
    let k = digits.len() as i32;
    let n = exp.parse::<i32>().unwrap() + 1;
    let body = if k <= n && n <= 21 {
        format!("{digits}{}", "0".repeat((n - k) as usize))
    } else if 0 < n && n <= 21 {
        format!("{}.{}", &digits[..n as usize], &digits[n as usize..])
    } else if -6 < n && n <= 0 {
        format!("0.{}{digits}", "0".repeat((-n) as usize))
    } else {
        let x = n - 1;
        let s = if x < 0 { '-' } else { '+' };
        if k == 1 {
            format!("{digits}e{s}{}", x.abs())
        } else {
            format!("{}.{}e{s}{}", &digits[..1], &digits[1..], x.abs())
        }
    };
    format!("{sign}{body}")
}

/// Number(string): StringNumericLiteral. NaN when invalid.
pub(crate) fn js_to_number(s: &str) -> f64 {
    let t = js_trim(s);
    if t.is_empty() {
        return 0.0;
    }
    match t {
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }
    let radix = match t.get(..2) {
        Some("0x" | "0X") => Some(16),
        Some("0o" | "0O") => Some(8),
        Some("0b" | "0B") => Some(2),
        _ => None,
    };
    if let Some(r) = radix {
        let d = &t[2..];
        if d.is_empty() {
            return f64::NAN;
        }
        let mut v = 0.0f64;
        for c in d.chars() {
            match c.to_digit(r) {
                Some(x) => v = v * r as f64 + x as f64,
                None => return f64::NAN,
            }
        }
        return v;
    }
    if !t
        .chars()
        .all(|c| c.is_ascii_digit() || matches!(c, '.' | 'e' | 'E' | '+' | '-'))
    {
        return f64::NAN;
    }
    t.parse::<f64>().unwrap_or(f64::NAN)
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
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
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

/// Math.random(): [0, 1) from std's randomly seeded hasher.
pub(crate) fn math_random() -> f64 {
    (RandomState::new().build_hasher().finish() >> 11) as f64 / (1u64 << 53) as f64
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
        f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        f.write_all(bytes)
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
