// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Exact JavaScript number formatting, copied from the private helpers in
//! `lucid_ui_kit::widgets::format` (kit candidate: make those pub and drop this copy).

/// JavaScript `Math.round`: halves round toward positive infinity.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "first used by judgment.rs on a stacked branch")
)]
pub(crate) fn js_round(x: f64) -> f64 {
    let f = x.floor();
    let r = if x - f >= 0.5 { f + 1.0 } else { f };
    if r == 0.0 { 0.0 } else { r } // no "-0"
}

/// JavaScript `Number.prototype.toFixed` for |x| < 1e21: the exact binary value rounded half up
/// on its magnitude (Rust's `{:.N}` breaks exact ties to even, so 1.25 would read 1.2, not 1.3).
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "first used by steps.rs on a stacked branch")
)]
pub(crate) fn to_fixed(x: f64, digits: usize) -> String {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn to_fixed_matches_js() {
        for (x, d, want) in [
            (1.25, 1, "1.3"),
            (0.15, 1, "0.1"),
            (1.125, 2, "1.13"),
            (9.995, 2, "9.99"),
            (99.95, 1, "100.0"),
            (-1.25, 1, "-1.3"),
            (2.5, 0, "3"),
            (0.0, 2, "0.00"),
        ] {
            assert_eq!(to_fixed(x, d), want, "{x} {d}");
        }
    }

    #[test]
    fn js_round_halves_up() {
        assert_eq!(js_round(2.5), 3.0);
        assert_eq!(js_round(-2.5), -2.0);
        assert_eq!(js_round(-0.4).to_bits(), 0.0_f64.to_bits());
    }
}
