// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! JavaScript behaviour more than one ported module needs and no dependency exports.

use serde::Serializer;
use serde_json::Value;

/// Serializes a number with no `.0` on an integer and `null` when not finite, as `JSON.stringify` does.
/// Below 1e-5 and from 1e16 up the spelling differs (`5e-6` for `0.000005`); it reads back equal.
#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde `serialize_with` passes a reference"
)]
pub(crate) fn number<S: Serializer>(x: &f64, serializer: S) -> Result<S::Ok, S::Error> {
    if x.fract() == 0.0 && x.abs() <= 9_007_199_254_740_992.0 {
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            reason = "an integer no larger than 2^53 converts exactly"
        )]
        let n = *x as i64;
        serializer.serialize_i64(n)
    } else {
        serializer.serialize_f64(*x)
    }
}

/// [`number`] for an optional field; `None` is `null`.
#[expect(
    clippy::ref_option,
    reason = "serde `serialize_with` passes a reference"
)]
pub(crate) fn opt_number<S: Serializer>(x: &Option<f64>, serializer: S) -> Result<S::Ok, S::Error> {
    match x {
        Some(x) => number(x, serializer),
        None => serializer.serialize_none(),
    }
}

/// `Number.prototype.toFixed` for |x| < 1e21: the exact binary value rounded half up on its magnitude
/// (`{:.N}` breaks exact ties to even). `lucid-jobs`, `lucid-attach`, `lucid-ui-kit` and `lucid-ui` (twice)
/// hold private copies.
pub(crate) fn to_fixed(x: f64, digits: usize) -> String {
    if !x.is_finite() || x.abs() >= 1e21 {
        return lucid_session::util::js_num(x);
    }
    // 1100 places print any f64 exactly.
    let exact = format!("{:.1100}", x.abs());
    let (int, frac) = exact.split_once('.').unwrap_or((&exact, ""));
    let mut kept: Vec<u8> = int.bytes().chain(frac.bytes().take(digits)).collect();
    if frac.as_bytes().get(digits).is_some_and(|&d| d >= b'5') {
        let nines = kept.iter().rev().take_while(|&&d| d == b'9').count();
        let at = kept.len() - nines;
        kept[at..].fill(b'0');
        match at.checked_sub(1) {
            Some(i) => kept[i] += 1,
            None => kept.insert(0, b'1'),
        }
    }
    let (i, f) = kept.split_at(kept.len() - digits);
    let sign = if x < 0.0 { "-" } else { "" };
    let point = if digits == 0 { "" } else { "." };
    format!(
        "{sign}{}{point}{}",
        String::from_utf8_lossy(i),
        String::from_utf8_lossy(f)
    )
}

/// `JSON.parse`, lenient about half emoji the way it is: an unpaired `\uD800`-`\uDFFF` escape, which
/// `serde_json` rejects, reads as U+FFFD. The rewrite runs only after a failed parse.
/// `lucid-jobs` holds a private copy of the same fix-up and `lucid-api` exports one (`parse_json`); this
/// crate does not depend on `lucid-api`.
pub(crate) fn parse_json(s: &str) -> Option<Value> {
    serde_json::from_str(s)
        .ok()
        .or_else(|| serde_json::from_str(&lone_surrogates_to_fffd(s)?).ok())
}

/// Every unpaired surrogate escape rewritten to `\ufffd`; `None` when there is none.
fn lone_surrogates_to_fffd(s: &str) -> Option<String> {
    fn unit(b: &[u8], i: usize) -> Option<u16> {
        if b.get(i..i + 2)? != br"\u" {
            return None;
        }
        u16::from_str_radix(std::str::from_utf8(b.get(i + 2..i + 6)?).ok()?, 16).ok()
    }
    let b = s.as_bytes();
    let mut out = String::new();
    let (mut i, mut from) = (0, 0);
    while i < b.len() {
        if b[i] != b'\\' {
            i += 1;
            continue;
        }
        match unit(b, i) {
            Some(0xD800..=0xDBFF) if matches!(unit(b, i + 6), Some(0xDC00..=0xDFFF)) => i += 12,
            Some(0xD800..=0xDFFF) => {
                // `from..i` is between ASCII bytes, so both ends are char boundaries.
                out.push_str(&s[from..i]);
                out.push_str(r"\ufffd");
                i += 6;
                from = i;
            }
            Some(_) => i += 6,
            // Any other escape, `\\` included, is two bytes.
            None => i += 2,
        }
    }
    (from > 0).then(|| {
        out.push_str(&s[from..]);
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_print_and_round_as_javascript_does() {
        #[derive(serde::Serialize)]
        struct N(#[serde(serialize_with = "number")] f64);
        let text = |x| serde_json::to_string(&N(x)).expect("a number prints");
        assert_eq!(text(3.0), "3");
        assert_eq!(text(-0.0), "0");
        assert_eq!(text(1.5), "1.5");
        assert_eq!(text(f64::NAN), "null");
        assert_eq!(text(5e-6), "5e-6");
        assert_eq!(text(7.1e-6), "7.1e-6");
        assert_eq!(text(1e16), "1e+16");
        for (x, want) in [
            (1.005, "1.00"),
            (1.125, "1.13"),
            (9.999, "10.00"),
            (99.995, "100.00"),
            (0.0, "0.00"),
            (-1.125, "-1.13"),
            (12.0, "12.00"),
        ] {
            assert_eq!(to_fixed(x, 2), want, "{x}");
        }
        assert_eq!(to_fixed(0.5, 0), "1");
    }

    #[test]
    fn unpaired_surrogates_read_as_fffd_and_pairs_stay() {
        let v = parse_json(r#"["a\ud800b", "\udc00", "\ud83e\udd80", "\\ud800", "\ud800"]"#);
        assert_eq!(
            v,
            Some(serde_json::json!([
                "a\u{fffd}b",
                "\u{fffd}",
                "🦀",
                "\\ud800",
                "\u{fffd}"
            ]))
        );
        assert_eq!(parse_json(r#"["\ud800", oops]"#), None);
        assert_eq!(parse_json("{"), None);
        assert_eq!(
            parse_json(r#"{"a":1}"#),
            Some(serde_json::json!({ "a": 1 }))
        );
    }
}
