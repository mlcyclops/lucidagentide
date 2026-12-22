// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Tiny presentation helpers (`desktop/renderer/format.ts`): number, money, percent and age text,
//! the load and good color ramps, HTML escaping.

/// `f` clamped to 0..=1; NaN and infinities read as 0.
pub fn clamp01(f: f64) -> f64 {
    if f.is_finite() {
        f.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// JavaScript `Math.round`: halves round toward positive infinity.
fn js_round(x: f64) -> f64 {
    let f = x.floor();
    let r = if x - f >= 0.5 { f + 1.0 } else { f };
    if r == 0.0 { 0.0 } else { r } // no "-0"
}

/// JavaScript `Number.prototype.toFixed` for |x| < 1e21: the exact binary value rounded half up
/// on its magnitude (Rust's `{:.N}` breaks exact ties to even, so 1.25 would read 1.2, not 1.3).
fn to_fixed(x: f64, digits: usize) -> String {
    let exact = format!("{:.1100}", x.abs());
    let (int, frac) = exact.split_once('.').unwrap_or((&exact, ""));
    let mut kept: Vec<u8> = int.bytes().chain(frac.bytes().take(digits)).collect();
    if frac.as_bytes().get(digits).is_some_and(|&d| d >= b'5') {
        let mut i = kept.len();
        loop {
            if i == 0 {
                kept.insert(0, b'1');
                break;
            }
            i -= 1;
            if kept[i] == b'9' {
                kept[i] = b'0';
            } else {
                kept[i] += 1;
                break;
            }
        }
    }
    let split = kept.len() - digits;
    let (i, f) = kept.split_at(split);
    let (i, f) = (String::from_utf8_lossy(i), String::from_utf8_lossy(f));
    let sign = if x < 0.0 { "-" } else { "" };
    if digits == 0 {
        format!("{sign}{i}")
    } else {
        format!("{sign}{i}.{f}")
    }
}

/// `1.23M`, `4.5k`, or the rounded integer; `-` for a non-finite number.
pub fn fmt_num(n: f64) -> String {
    if !n.is_finite() {
        return "-".to_owned();
    }
    let a = n.abs();
    if a >= 1_000_000.0 {
        format!("{}M", to_fixed(n / 1_000_000.0, 2))
    } else if a >= 1_000.0 {
        format!("{}k", to_fixed(n / 1_000.0, 1))
    } else {
        format!("{}", js_round(n))
    }
}

/// Dollars to the nearest cent, `$0.43`. NaN reads as `$0.00`.
pub fn fmt_usd(n: f64) -> String {
    if n.is_nan() || n == 0.0 {
        "$0.00".to_owned()
    } else if n.is_infinite() {
        format!("${}Infinity", if n < 0.0 { "-" } else { "" })
    } else {
        format!("${}", to_fixed(n, 2))
    }
}

/// `f` as a whole percent, 0..=100.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "js_round(clamp01(f) * 100) is a whole number in 0..=100"
)]
pub fn pct(f: f64) -> u8 {
    js_round(clamp01(f) * 100.0) as u8
}

/// The "load" ramp, high is BAD (context fill, rate limit): the palette token `green`, `amber`
/// or `red`. The TS returns `var(--token)`.
pub fn load_color(f: f64) -> &'static str {
    if f >= 0.9 {
        "red"
    } else if f >= 0.7 {
        "amber"
    } else {
        "green"
    }
}

/// The "good" ramp, high is GOOD (cache-hit rate): the palette token `red`, `amber` or `green`.
pub fn good_color(f: f64) -> &'static str {
    if f >= 0.66 {
        "green"
    } else if f >= 0.33 {
        "amber"
    } else {
        "red"
    }
}

/// Time from `now_ms` until `epoch_ms` as `2h 5m`, `5m` or `now`; `-` for none (or 0).
/// Despite its name it counts DOWN to a future time (see PORTING.md).
pub fn age_str(epoch_ms: Option<f64>, now_ms: f64) -> String {
    let Some(e) = epoch_ms.filter(|&e| e != 0.0 && !e.is_nan()) else {
        return "-".to_owned();
    };
    let s = js_round((e - now_ms) / 1000.0);
    if s <= 0.0 || s.is_nan() {
        return "now".to_owned();
    }
    let h = (s / 3600.0).floor();
    let m = ((s % 3600.0) / 60.0).floor();
    if h > 0.0 {
        format!("{h}h {m}m")
    } else {
        format!("{m}m")
    }
}

/// HTML-escape `&`, `<`, `>` and `"`.
pub fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // format.ts has no test file; these characterize it (the golden fixture covers the rest).
    #[test]
    fn to_fixed_rounds_exact_ties_up_like_javascript() {
        assert_eq!(to_fixed(1.25, 1), "1.3");
        assert_eq!(to_fixed(1.005, 2), "1.00"); // 1.005 is 1.00499.. in binary
        assert_eq!(to_fixed(-0.001, 2), "-0.00");
        assert_eq!(to_fixed(9.999, 2), "10.00");
    }

    #[test]
    fn fmt_num_buckets() {
        assert_eq!(fmt_num(1_234_567.0), "1.23M");
        assert_eq!(fmt_num(1250.0), "1.3k");
        assert_eq!(fmt_num(-0.5), "0");
        assert_eq!(fmt_num(f64::NAN), "-");
    }

    #[test]
    fn age_counts_down_to_a_future_time() {
        assert_eq!(age_str(None, 0.0), "-");
        assert_eq!(age_str(Some(1000.0), 5000.0), "now");
        assert_eq!(age_str(Some(7_500_000.0), 0.0), "2h 5m");
        assert_eq!(age_str(Some(300_000.0), 0.0), "5m");
    }
}
