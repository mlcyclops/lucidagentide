// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! JS string helpers shared by the creator modules.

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
    let mut n = 0;
    for (i, c) in s.char_indices() {
        n += c.len_utf16();
        if n > max {
            return s[..i].to_string();
        }
    }
    s.to_string()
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
