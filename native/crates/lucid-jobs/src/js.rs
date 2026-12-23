// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Small JavaScript semantics helpers (String.trim, \s, Math.round, Number#toString, toFixed).

/// JS `\s` / `String.prototype.trim` whitespace (differs from Rust: includes U+FEFF, excludes U+0085).
pub(crate) fn is_ws(c: char) -> bool {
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

/// A JS line terminator: where `.` stops and `^`/`$` anchor with the `m` flag.
pub(crate) fn is_line_end(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

pub(crate) fn trim(s: &str) -> &str {
    s.trim_matches(is_ws)
}

/// `s.slice(0, units)` in UTF-16 code units. A surrogate pair split by the cut is dropped whole
/// (JS would keep a lone surrogate, which Rust strings cannot hold).
pub(crate) fn head(s: &str, units: usize) -> &str {
    let mut used = 0;
    for (i, c) in s.char_indices() {
        used += c.len_utf16();
        if used > units {
            return &s[..i];
        }
    }
    s
}

/// `Math.round`: ties toward +Infinity.
pub(crate) fn round(x: f64) -> f64 {
    let f = x.floor();
    if x - f >= 0.5 { f + 1.0 } else { f }
}

/// `Math.max` (NaN propagates).
pub(crate) fn max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.max(b)
    }
}

/// `Math.min` (NaN propagates).
pub(crate) fn min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.min(b)
    }
}

/// `String(n)` for a number.
pub(crate) fn number_to_string(x: f64) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    if x == 0.0 {
        return "0".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "Infinity" } else { "-Infinity" }.into();
    }
    if x < 0.0 {
        return format!("-{}", number_to_string(-x));
    }
    let sci = format!("{x:e}");
    let (mant, exp) = sci
        .split_once('e')
        .expect("`{:e}` output always contains an exponent");
    let digits: String = mant.chars().filter(|c| *c != '.').collect();
    let k = i32::try_from(digits.len()).expect("a shortest-round-trip f64 has at most 17 digits");
    let n = exp
        .parse::<i32>()
        .expect("`{:e}` exponent is a decimal integer")
        + 1;
    // Every `idx` argument sits behind a branch guard that keeps it non-negative.
    let idx = |v: i32| usize::try_from(v).expect("branch guard keeps the index non-negative");
    if k <= n && n <= 21 {
        format!("{digits}{}", "0".repeat(idx(n - k)))
    } else if 0 < n && n <= 21 {
        format!("{}.{}", &digits[..idx(n)], &digits[idx(n)..])
    } else if -6 < n && n <= 0 {
        format!("0.{}{digits}", "0".repeat(idx(-n)))
    } else {
        let e = n - 1;
        let sign = if e < 0 { '-' } else { '+' };
        if k == 1 {
            format!("{digits}e{sign}{}", e.abs())
        } else {
            format!("{}.{}e{sign}{}", &digits[..1], &digits[1..], e.abs())
        }
    }
}

/// `n.toFixed(d)`: exact-decimal rounding with ties away from zero (Rust rounds ties to even).
pub(crate) fn to_fixed(x: f64, d: usize) -> String {
    if !x.is_finite() || x.abs() >= 1e21 {
        return number_to_string(x);
    }
    if x < 0.0 {
        let s = to_fixed(-x, d);
        // JS: toFixed of a negative that rounds to zero keeps the sign ("-0.00"); of -0 it does not.
        return format!("-{s}");
    }
    let x = x + 0.0;
    let wide = format!("{:.*}", d + 30, x);
    let tail = &wide[wide.len() - 30..];
    let tie = tail.starts_with('5') && tail[1..].bytes().all(|b| b == b'0');
    let x = if tie { x.next_up() } else { x };
    format!("{x:.d$}")
}
