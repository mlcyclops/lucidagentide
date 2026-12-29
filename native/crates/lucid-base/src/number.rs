// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! JavaScript number formatting that Rust's formatter does not give.

/// `x.toFixed(digits)`, for `digits` in 0..=100 as JavaScript allows.
///
/// Rust's `{:.N}` rounds the exact binary value too, but breaks an exact tie to even where JavaScript takes the
/// larger magnitude: `1.25` is `"1.3"`, not `"1.2"`. A negative value that rounds to zero keeps its sign
/// (`"-0.00"`), `-0.0` has none. From `1e21` up, and for NaN and infinities, the text is `String(x)`.
pub fn to_fixed(x: f64, digits: usize) -> String {
    if x.is_nan() {
        return "NaN".to_owned();
    }
    if x.is_infinite() {
        return if x > 0.0 { "Infinity" } else { "-Infinity" }.to_owned();
    }
    let magnitude = x.abs();
    if magnitude >= 1e21 {
        return format!("{x:e}").replace('e', "e+");
    }
    // `x` sits exactly halfway between two results when `x * 2^(digits + 1)` is an odd integer; scaling by a
    // power of two loses nothing.
    let scale = i32::try_from(digits).map_or(f64::INFINITY, |d| 2f64.powi(d + 1));
    #[expect(
        clippy::float_cmp,
        reason = "the remainder is exact, and 1.0 means an odd integer"
    )]
    let tie = (magnitude * scale) % 2.0 == 1.0;
    let mut out = if tie {
        // A tie has exactly `digits + 1` decimals, the last one a 5: drop it and count up.
        let mut exact = format!("{magnitude:.*}", digits + 1);
        exact.pop();
        if digits == 0 {
            exact.pop();
        }
        count_up(exact)
    } else {
        format!("{magnitude:.digits$}")
    };
    if x < 0.0 {
        out.insert(0, '-');
    }
    out
}

/// Adds one to the last digit of a decimal numeral, carrying over the point.
fn count_up(numeral: String) -> String {
    let mut bytes = numeral.into_bytes();
    let mut carried = true;
    for byte in bytes.iter_mut().rev() {
        match *byte {
            b'.' => {}
            b'9' => *byte = b'0',
            _ => {
                *byte += 1;
                carried = false;
                break;
            }
        }
    }
    if carried {
        bytes.insert(0, b'1');
    }
    String::from_utf8(bytes).expect("ASCII digits and a point")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn to_fixed_matches_javascript() {
        for (x, digits, want) in [
            (1.25, 1, "1.3"),
            (-1.25, 1, "-1.3"),
            (0.25, 1, "0.3"),
            (0.15, 1, "0.1"),
            (1.005, 2, "1.00"), // 1.005 is 1.00499.. in binary
            (1.125, 2, "1.13"),
            (-1.125, 2, "-1.13"),
            (9.995, 2, "9.99"),
            (9.999, 2, "10.00"),
            (99.95, 1, "100.0"),
            (99.995, 2, "100.00"),
            (0.5, 0, "1"),
            (2.5, 0, "3"),
            (9.5, 0, "10"),
            (84.0, 1, "84.0"),
            (12.0, 2, "12.00"),
            (0.0, 2, "0.00"),
            (-0.0, 2, "0.00"),
            (-0.001, 2, "-0.00"),
            (-0.4, 0, "-0"),
            // A tie whose neighbouring double is already past the next step.
            (2f64.powi(50) + 0.25, 1, "1125899906842624.3"),
            (1e20, 2, "100000000000000000000.00"),
            (1e21, 2, "1e+21"),
            (-1.5e22, 2, "-1.5e+22"),
            (f64::NAN, 2, "NaN"),
            (f64::INFINITY, 1, "Infinity"),
            (f64::NEG_INFINITY, 1, "-Infinity"),
        ] {
            assert_eq!(to_fixed(x, digits), want, "{x:?} {digits}");
        }
    }
}
