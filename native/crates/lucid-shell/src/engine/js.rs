// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The few JavaScript semantics the spec leans on: `Number(string)`, `String(number)`, `trim` and
//! `Date.toISOString`. Kept in one place so every port reads the same quirks.

#![expect(
    clippy::many_single_char_names,
    reason = "date algorithms keep their textbook names"
)]
#![expect(
    clippy::float_cmp,
    reason = "JS numbers compare exactly, as the TypeScript `===` does"
)]

use std::fmt::Write as _;

/// JS `WhiteSpace` and `LineTerminator`, what `String.prototype.trim` and `Number()` strip.
pub(crate) fn is_ws(c: char) -> bool {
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

/// JS `String.prototype.trim`.
pub(crate) fn trim(s: &str) -> &str {
    s.trim_matches(is_ws)
}

/// JS `Number(s)` for a string: trimmed, `""` is 0, `Infinity`, `0x`/`0o`/`0b` radix literals,
/// decimal with optional sign, fraction and exponent; anything else is NaN.
pub(crate) fn number(s: &str) -> f64 {
    let t = trim(s);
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
    if let Some(radix) = radix {
        let digits = &t[2..];
        if digits.is_empty() {
            return f64::NAN;
        }
        let mut v = 0.0_f64;
        for c in digits.chars() {
            let Some(d) = c.to_digit(radix) else {
                return f64::NAN;
            };
            v = v * f64::from(radix) + f64::from(d);
        }
        return v;
    }
    if !is_decimal_literal(t) {
        return f64::NAN;
    }
    t.parse::<f64>().unwrap_or(f64::NAN)
}

/// `[+-]? (digits [. digits?] | . digits) ([eE] [+-]? digits)?`
fn is_decimal_literal(t: &str) -> bool {
    let b = t.as_bytes();
    let mut i = usize::from(matches!(b.first(), Some(b'+' | b'-')));
    let int_start = i;
    while b.get(i).is_some_and(u8::is_ascii_digit) {
        i += 1;
    }
    let mut mantissa_digits = i - int_start;
    if b.get(i) == Some(&b'.') {
        i += 1;
        let frac_start = i;
        while b.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        mantissa_digits += i - frac_start;
    }
    if mantissa_digits == 0 {
        return false;
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        i += 1;
        if matches!(b.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        let exp_start = i;
        while b.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        if i == exp_start {
            return false;
        }
    }
    i == b.len()
}

/// JS `Number.isInteger`.
pub(crate) fn is_integer(v: f64) -> bool {
    v.is_finite() && v.trunc() == v
}

/// JS `Number.isSafeInteger`.
pub(crate) fn is_safe_integer(v: f64) -> bool {
    is_integer(v) && v.abs() <= 9_007_199_254_740_991.0
}

/// A JS number that is a whole number in `u32` range, as `u32`.
pub(crate) fn to_u32(v: f64) -> Option<u32> {
    if !is_integer(v) || !(0.0..=f64::from(u32::MAX)).contains(&v) {
        return None;
    }
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a whole number checked to be in u32 range converts exactly"
    )]
    Some(v as u32)
}

/// JS `String(number)` for the values the spec prints (pids, ports, ms).
pub(crate) fn fmt_num(v: f64) -> String {
    if v.is_nan() {
        return "NaN".to_owned();
    }
    if v.is_infinite() {
        return if v > 0.0 { "Infinity" } else { "-Infinity" }.to_owned();
    }
    if v == 0.0 {
        return "0".to_owned();
    }
    let a = v.abs();
    if (1e-6..1e21).contains(&a) {
        return format!("{v}");
    }
    let e = format!("{v:e}");
    match e.split_once('e') {
        Some((m, x)) if !x.starts_with('-') => format!("{m}e+{x}"),
        _ => e,
    }
}

/// ECMAScript time value range: +-8.64e15 ms around the epoch.
const MAX_TIME: f64 = 8.64e15;

/// `(year, month 1..=12, day)` of a day count from the epoch.
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// Lossless for the whole-number, range-checked values this module feeds it.
fn whole(v: f64) -> Option<i64> {
    if !is_integer(v) || v.abs() > 1e17 {
        return None;
    }
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "a whole number under 1e17 converts exactly"
    )]
    Some(v as i64)
}

/// `new Date(ms).toISOString()`; None where JS throws `RangeError` (non-finite or out of range).
pub(crate) fn iso_from_ms(ms: f64) -> Option<String> {
    if !ms.is_finite() || ms.abs() > MAX_TIME {
        return None;
    }
    let ms = whole(ms.trunc())?;
    let days = ms.div_euclid(86_400_000);
    let rem = ms.rem_euclid(86_400_000);
    let (y, m, d) = civil_from_days(days);
    let mut out = String::with_capacity(24);
    if (0..=9999).contains(&y) {
        let _ = write!(out, "{y:04}");
    } else {
        let _ = write!(out, "{}{:06}", if y < 0 { '-' } else { '+' }, y.abs());
    }
    let _ = write!(
        out,
        "-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z",
        rem / 3_600_000,
        rem / 60_000 % 60,
        rem / 1000 % 60,
        rem % 1000
    );
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn number_follows_js() {
        assert_eq!(number(" 0x10 "), 16.0);
        assert_eq!(number("1e3"), 1000.0);
        assert_eq!(number(""), 0.0);
        assert_eq!(number("12.5"), 12.5);
        assert_eq!(number("-Infinity"), f64::NEG_INFINITY);
        for bad in [
            "inf", "nan", "NaN", "1e", ".", "0x", "-0x5", "1_0", "infinity",
        ] {
            assert!(number(bad).is_nan(), "{bad}");
        }
    }

    #[test]
    fn iso_dates_and_number_text() {
        assert_eq!(
            iso_from_ms(1_756_300_000_000.0).as_deref(),
            Some("2025-08-27T13:06:40.000Z")
        );
        assert_eq!(
            iso_from_ms(-1000.0).as_deref(),
            Some("1969-12-31T23:59:59.000Z")
        );
        assert_eq!(fmt_num(5.0), "5");
        assert_eq!(fmt_num(1e21), "1e+21");
    }
}
