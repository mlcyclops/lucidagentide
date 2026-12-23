// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! JS string semantics the TS modules rely on.

fn is_js_space(c: char) -> bool {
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

/// `String.prototype.trim` (differs from `str::trim` on U+0085 and U+FEFF).
pub(crate) fn trim(s: &str) -> &str {
    s.trim_matches(is_js_space)
}

/// `String.prototype.length`.
pub(crate) fn len16(s: &str) -> usize {
    s.encode_utf16().count()
}

/// `s.slice(0, n)` by UTF-16 units; a cut surrogate pair becomes U+FFFD (a lone surrogate is unrepresentable).
pub(crate) fn head16(s: &str, n: usize) -> String {
    let u: Vec<u16> = s.encode_utf16().take(n).collect();
    String::from_utf16_lossy(&u)
}

/// `JSON.parse` leniency about half emoji: it accepts an unpaired `\uD800`-`\uDFFF` escape (text cut
/// mid-character), `serde_json` does not, and one such escape must not lose a whole message. Each is
/// read as U+FFFD. The rewrite runs only after a parse failure.
///
/// # Errors
/// The `serde_json` error of the text as sent, when it still does not parse.
pub(crate) fn parse_json(s: &str) -> Result<serde_json::Value, serde_json::Error> {
    serde_json::from_str(s).or_else(|error| match lone_surrogates_to_fffd(s) {
        Some(fixed) => serde_json::from_str(&fixed),
        None => Err(error),
    })
}

/// Whether `serde_json` refused the text for nesting over 128 levels, which `JSON.parse` accepts.
/// Its error has no kind for this, only the words; a test pins them.
pub(crate) fn nested_too_deep(error: &serde_json::Error) -> bool {
    error.to_string().starts_with("recursion limit exceeded")
}

/// None when there is no unpaired surrogate escape.
fn lone_surrogates_to_fffd(s: &str) -> Option<String> {
    fn unit(b: &[u8], i: usize) -> Option<u16> {
        if b.get(i) != Some(&b'\\') || b.get(i + 1) != Some(&b'u') {
            return None;
        }
        u16::from_str_radix(std::str::from_utf8(b.get(i + 2..i + 6)?).ok()?, 16).ok()
    }
    let b = s.as_bytes();
    let mut out = String::new();
    let (mut i, mut copied) = (0, 0);
    while i < b.len() {
        if b[i] != b'\\' {
            i += 1;
            continue;
        }
        match unit(b, i) {
            Some(0xD800..=0xDBFF) if matches!(unit(b, i + 6), Some(0xDC00..=0xDFFF)) => i += 12,
            Some(0xD800..=0xDFFF) => {
                // `i` sits on an ASCII backslash, so these are character boundaries.
                out.push_str(&s[copied..i]);
                out.push_str("\\ufffd");
                i += 6;
                copied = i;
            }
            Some(_) => i += 6,
            None => i += 2,
        }
    }
    if copied == 0 {
        return None;
    }
    out.push_str(&s[copied..]);
    Some(out)
}

/// `Math.round`: halves go up.
pub(crate) fn round(n: f64) -> f64 {
    let floor = n.floor();
    if n - floor >= 0.5 { floor + 1.0 } else { floor }
}
