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
        format!("{x}")
    } else {
        let s = format!("{x:e}");
        if s.contains("e-") {
            s
        } else {
            s.replacen('e', "e+", 1)
        }
    }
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
        Value::String(s) => {
            let t = js_trim(s);
            if t.is_empty() {
                0.0
            } else if let Some(h) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
                #[expect(
                    clippy::as_conversions,
                    clippy::cast_precision_loss,
                    reason = "JS Number() rounds large hex literals to the nearest f64 too"
                )]
                let v = u64::from_str_radix(h, 16).map_or(f64::NAN, |x| x as f64);
                v
            } else if t
                .chars()
                .all(|c| c.is_ascii_digit() || matches!(c, '+' | '-' | '.' | 'e' | 'E'))
            {
                t.parse().unwrap_or(f64::NAN)
            } else if matches!(t, "Infinity" | "+Infinity") {
                f64::INFINITY
            } else if t == "-Infinity" {
                f64::NEG_INFINITY
            } else {
                f64::NAN
            }
        }
        Value::Array(a) => match a.len() {
            0 => 0.0,
            1 => js_number(&Value::String(js_string(&a[0]))),
            _ => f64::NAN,
        },
        Value::Object(_) => f64::NAN,
    }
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
