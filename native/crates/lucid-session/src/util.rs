// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! JS-compatible string helpers shared by the ports. Lengths and caps count UTF-16 code units.
use serde_json::Value;
use std::cmp::Ordering;

/// JS `\s` / `String.prototype.trim` whitespace (differs from `char::is_whitespace`: has U+FEFF, lacks U+0085).
pub fn is_js_ws(c: char) -> bool {
    matches!(c, '\u{FEFF}') || (c.is_whitespace() && c != '\u{85}')
}

/// JS `String.prototype.trim`.
pub fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_ws)
}

/// JS `s.length` (UTF-16 code units).
pub fn len_utf16(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// `s.slice(0, n)` without ever splitting a surrogate pair (a pair that would straddle `n` is dropped).
pub fn slice_utf16(s: &str, n: usize) -> &str {
    let mut used = 0;
    for (i, c) in s.char_indices() {
        used += c.len_utf16();
        if used > n {
            return &s[..i];
        }
    }
    s
}

/// `s.slice(-n)` (the last `n` code units, never splitting a pair).
pub fn tail_utf16(s: &str, n: usize) -> &str {
    let mut used = 0;
    for (i, c) in s.char_indices().rev() {
        used += c.len_utf16();
        if used > n {
            return &s[i + c.len_utf8()..];
        }
    }
    s
}

/// `s.replace(/\s+/g, " ")`.
pub fn collapse_ws(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_ws = false;
    for c in s.chars() {
        if is_js_ws(c) {
            if !in_ws {
                out.push(' ');
            }
            in_ws = true;
        } else {
            out.push(c);
            in_ws = false;
        }
    }
    out
}

/// Default JS `Array.prototype.sort` string order (UTF-16 code units).
pub fn cmp_utf16(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

/// JS `Number.prototype.toString` for a number.
pub fn js_num(x: f64) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "Infinity" } else { "-Infinity" }.into();
    }
    if x == 0.0 {
        return "0".into();
    }
    let a = x.abs();
    if (1e-6..1e21).contains(&a) {
        even_tie(x, format!("{x}"))
    } else {
        let s = format!("{x:e}");
        if s.contains("e-") {
            s
        } else {
            s.replacen('e', "e+", 1)
        }
    }
}

/// Of two shortest numerals equally near `x`, JavaScript takes the one that ends in an even digit, where Rust takes
/// the larger (`1700001248884.15625` is `"…884.1562"`, not `"…884.1563"`). `written` is what Rust wrote.
fn even_tie(x: f64, written: String) -> String {
    let decimals = written.split_once('.').map_or(0, |(_, f)| f.len());
    // Only a number with exactly one binary place more than the numeral has decimals lies halfway.
    let bits = x.to_bits();
    let exponent = i64::from(u16::try_from((bits >> 52) & 0x7ff).unwrap_or(0));
    let fraction = bits & ((1 << 52) - 1);
    let mantissa = if exponent == 0 {
        fraction
    } else {
        fraction | 1 << 52
    };
    let places = 1075 - exponent.max(1) - i64::from(mantissa.trailing_zeros());
    if decimals == 0 || usize::try_from(places) != Ok(decimals + 1) {
        return written;
    }
    // Exact, so its last digit is the 5 of the tie.
    let mut digits = format!("{x:.*}", decimals + 1).into_bytes();
    digits.pop();
    if digits.last().is_some_and(|d| d % 2 == 1) {
        for digit in digits.iter_mut().rev() {
            match *digit {
                b'9' => *digit = b'0',
                b'0'..=b'8' => {
                    *digit += 1;
                    break;
                }
                _ => {}
            }
        }
    }
    let mut even = String::from_utf8(digits).unwrap_or_default();
    // A trailing zero would not be the shortest numeral.
    while even.contains('.') && (even.ends_with('0') || even.ends_with('.')) {
        even.pop();
    }
    if even.parse() == Ok(x) { even } else { written }
}

/// `os.homedir()`: USERPROFILE on Windows (HOME from Git Bash or MSYS2 is ignored), `$HOME`
/// elsewhere. None when unset or empty, so no caller builds a relative path.
pub fn home_dir() -> Option<std::path::PathBuf> {
    #[cfg(windows)]
    let h = std::env::home_dir();
    #[cfg(not(windows))]
    let h = std::env::var_os("HOME").map(std::path::PathBuf::from);
    h.filter(|h| !h.as_os_str().is_empty())
}

/// Stable sort on the JS comparator `key(b) - key(a)` (largest first; a NaN difference keeps the
/// order). Insertion sort, not `sort_by`: a NaN comparator is not a total order and std may panic.
pub fn js_sort_desc_by<T>(v: &mut [T], key: impl Fn(&T) -> f64) {
    for i in 1..v.len() {
        let mut j = i;
        while j > 0 && key(&v[j]) - key(&v[j - 1]) > 0.0 {
            v.swap(j - 1, j);
            j -= 1;
        }
    }
}

/// JS `String(v)` for JSON values (`null` -> "null"; callers handle `??` themselves).
pub fn js_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => js_num(n.as_f64().unwrap_or(f64::NAN)),
        Value::Array(a) => a
            .iter()
            .map(|x| {
                if x.is_null() {
                    String::new()
                } else {
                    js_string(x)
                }
            })
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(_) => "[object Object]".into(),
    }
}

/// JS `Number(v)` for JSON values (NaN when not convertible).
pub fn js_number(v: &Value) -> f64 {
    match v {
        Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        Value::Null => 0.0,
        Value::Bool(b) => f64::from(u8::from(*b)),
        Value::String(s) => text_number(s),
        // `Number(array)` reads the array's text, in which a null element is empty.
        Value::Array(_) => text_number(&js_string(v)),
        Value::Object(_) => f64::NAN,
    }
}

/// `Number(s)` of a string.
fn text_number(s: &str) -> f64 {
    let t = js_trim(s);
    let bits = match t.get(..2) {
        Some("0x" | "0X") => Some(4),
        Some("0o" | "0O") => Some(3),
        Some("0b" | "0B") => Some(1),
        _ => None,
    };
    if let Some(bits) = bits {
        return radix_number(&t[2..], bits);
    }
    match t {
        "" => 0.0,
        "Infinity" | "+Infinity" => f64::INFINITY,
        "-Infinity" => f64::NEG_INFINITY,
        // The filter keeps out the words Rust reads and JavaScript does not (`inf`, `nan`).
        _ if t
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '+' | '-' | '.' | 'e' | 'E')) =>
        {
            t.parse().unwrap_or(f64::NAN)
        }
        _ => f64::NAN,
    }
}

/// The digits after `0x`, `0o` or `0b`, each `bits` wide, as the nearest f64 (ties to even), however many there
/// are. NaN for no digit or a wrong one.
fn radix_number(digits: &str, bits: u32) -> f64 {
    if digits.is_empty() {
        return f64::NAN;
    }
    // The first 64 significant bits, the power of two they are short by, and whether a later bit is set.
    let (mut head, mut exponent, mut rest) = (0_u64, 0_i32, false);
    for c in digits.chars() {
        let Some(digit) = c.to_digit(1 << bits) else {
            return f64::NAN;
        };
        for shift in (0..bits).rev() {
            let bit = u64::from(digit >> shift & 1);
            if head >> 63 == 0 {
                head = head << 1 | bit;
            } else {
                exponent = exponent.saturating_add(1);
                rest |= bit == 1;
            }
        }
    }
    // Bits were dropped only from a full head, whose lowest bit is far below the one that decides the rounding:
    // setting it for them turns a false tie into "round up".
    #[expect(
        clippy::as_conversions,
        clippy::cast_precision_loss,
        reason = "u64 to f64 rounds to nearest, ties to even, which is what Number() does"
    )]
    let head = (head | u64::from(rest)) as f64;
    head * 2_f64.powi(exponent)
}

/// JS truthiness of a JSON value.
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0 && !x.is_nan()),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::{js_num, js_number};
    use serde_json::json;

    #[test]
    fn strings_and_arrays_read_as_number_does() {
        let wide = format!("0x{}", "f".repeat(20));
        for (value, want) in [
            (json!("0b101"), 5.0),
            (json!("0B101"), 5.0),
            (json!("0o17"), 15.0),
            (json!(" 0X1f\u{feff}"), 31.0),
            (json!(wide), 1.208_925_819_614_629_2e24),
            (json!("0x20000000000001"), 9_007_199_254_740_992.0),
            (json!("0x20000000000003"), 9_007_199_254_740_996.0),
            (json!(format!("0b1{}", "0".repeat(1100))), f64::INFINITY),
            (json!("5."), 5.0),
            (json!(".5"), 0.5),
            (json!([null]), 0.0),
            (json!([[["0x10"]]]), 16.0),
            (json!([]), 0.0),
        ] {
            assert_eq!(js_number(&value).to_bits(), want.to_bits(), "{value}");
        }
        for value in [
            json!("0x+5"),
            json!("0x"),
            json!("0b2"),
            json!("+0x1"),
            json!("-0b1"),
            json!("e5"),
            json!("1e"),
            json!("infinity"),
            json!([true]),
            json!([1, 2]),
            json!({}),
        ] {
            assert!(js_number(&value).is_nan(), "{value}");
        }
    }

    #[test]
    #[expect(
        clippy::excessive_precision,
        reason = "the exact halfway values are the cases"
    )]
    fn a_number_halfway_between_two_numerals_ends_in_an_even_digit_as_in_javascript() {
        for (x, want) in [
            (1_700_001_248_884.156_25, "1700001248884.1562"),
            (-1_700_001_248_884.156_25, "-1700001248884.1562"),
            (1_700_001_248_884.156_738_3, "1700001248884.1567"),
            (1_125_899_906_842_624.25, "1125899906842624.2"),
            (1_125_899_906_842_624.75, "1125899906842624.8"),
            (100_000_000_000_000.015_625, "100000000000000.02"),
            (2.5, "2.5"),
            (0.000_001_430_511_474_609_375, "0.000001430511474609375"),
        ] {
            assert_eq!(js_num(x), want);
        }
    }
}
