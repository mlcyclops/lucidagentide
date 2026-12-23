// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `JSON.parse` on top of `serde_json`: the one reader for text a JavaScript program wrote.
//!
//! `serde_json` refuses three things `JSON.parse` takes:
//!
//! - an unpaired `\uD800`-`\uDFFF` escape (text cut mid-emoji). It reads here, as U+FFFD, because a Rust string
//!   cannot hold half a pair.
//! - a number past the range of a double (`1e999`), and nesting deeper than 127. Neither can be held in a
//!   `serde_json::Value`, so both are [`Error::Unheld`], apart from text that is not JSON at all.

use serde::de::{DeserializeOwned, IgnoredAny};

/// Why a text did not become a value.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// Not JSON (`JSON.parse` throws too) or, for a typed decode, JSON of another shape:
    /// [`serde_json::Error::classify`] tells which.
    #[error("not the expected JSON")]
    Invalid(#[source] serde_json::Error),
    /// Valid JSON, which `JSON.parse` takes, that cannot be held: a number past a double, or nesting past 127. A
    /// caller that would skip junk should refuse this instead: the writer meant it.
    #[error("JSON that cannot be held")]
    Unheld(#[source] serde_json::Error),
}

impl From<Error> for serde_json::Error {
    fn from(error: Error) -> Self {
        match error {
            Error::Invalid(e) | Error::Unheld(e) => e,
        }
    }
}

/// `serde_json::from_slice`, reading half emoji as `JSON.parse` does. The extra work runs only after a parse
/// failure, so a well-formed document costs nothing extra. A typed `T` still follows serde otherwise: a repeated
/// field of a struct is an error.
///
/// # Errors
///
/// [`Error::Unheld`] for JSON that cannot be held, [`Error::Invalid`] for everything else.
pub fn from_slice<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, Error> {
    serde_json::from_slice(bytes).or_else(|first| {
        let Ok(text) = std::str::from_utf8(bytes) else {
            return Err(Error::Invalid(first));
        };
        let retried = match replace_lone_surrogates(text) {
            Some(fixed) => serde_json::from_str(&fixed),
            None => Err(first),
        };
        retried.map_err(|error| {
            // `IgnoredAny` checks the grammar and holds nothing, so no number or depth is too much for it.
            if !error.is_data() && serde_json::from_str::<IgnoredAny>(text).is_ok() {
                Error::Unheld(error)
            } else {
                Error::Invalid(error)
            }
        })
    })
}

/// `JSON.parse(text)` as a value.
///
/// # Errors
///
/// As [`from_slice`].
pub fn parse(text: &str) -> Result<serde_json::Value, Error> {
    from_slice(text.as_bytes())
}

/// The code unit of a `\uXXXX` escape starting at byte `i`.
fn escaped_unit(b: &[u8], i: usize) -> Option<u16> {
    let hex = b.get(i..i + 6)?.strip_prefix(br"\u")?;
    hex.iter().try_fold(0, |unit, &c| {
        let digit = char::from(c).to_digit(16)?;
        u16::try_from(digit).ok().map(|d| unit * 16 + d)
    })
}

/// Every unpaired surrogate escape rewritten to `\ufffd`; `None` when there is none. A backslash outside a string
/// is not JSON before the rewrite or after it.
fn replace_lone_surrogates(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = String::new();
    let (mut i, mut copied) = (0, 0);
    while i < b.len() {
        if b[i] != b'\\' {
            i += 1;
            continue;
        }
        match escaped_unit(b, i) {
            Some(0xD800..=0xDBFF) if matches!(escaped_unit(b, i + 6), Some(0xDC00..=0xDFFF)) => {
                i += 12;
            }
            Some(0xD800..=0xDFFF) => {
                // Both ends of `copied..i` touch ASCII bytes, so they are character boundaries.
                out.push_str(&s[copied..i]);
                out.push_str(r"\ufffd");
                i += 6;
                copied = i;
            }
            // Two bytes cover any other escape, so the second half of `\\` cannot start a `\u`.
            _ => i += 2,
        }
    }
    (copied > 0).then(|| {
        out.push_str(&s[copied..]);
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn ok(text: &str) -> Value {
        parse(text).expect(text)
    }

    #[test]
    fn unpaired_surrogates_read_as_fffd_and_pairs_stay() {
        let v = ok(
            r#"["a\ud800b", "\udc00", "\ud83e\udd80", "\\ud800", "\ud800", "\ud800\ud83e\udd80", "\ud800\u0041", "\"\udfff"]"#,
        );
        let want = json!([
            "a\u{fffd}b",
            "\u{fffd}",
            "🦀",
            "\\ud800",
            "\u{fffd}",
            "\u{fffd}🦀",
            "\u{fffd}A",
            "\"\u{fffd}"
        ]);
        assert_eq!(v, want);
        assert_eq!(ok(r#"{"\ud800":1}"#), json!({ "\u{fffd}": 1 }));
    }

    #[test]
    fn json_that_cannot_be_held_is_its_own_case() {
        let nested = |n: usize| format!("{}{}", "[".repeat(n), "]".repeat(n));
        assert!(parse(&nested(127)).is_ok());
        for text in [
            "1e999".to_owned(),
            r#"{"done":true,"n":[-1E+400]}"#.to_owned(),
            r#"["\ud800",1e999]"#.to_owned(),
            format!("1{}", "0".repeat(400)),
            nested(128),
            nested(1_000_000),
        ] {
            let got = parse(&text);
            assert!(matches!(got, Err(Error::Unheld(_))), "{text:.40}: {got:?}");
        }
        assert_eq!(ok("1e-999"), json!(0.0));
        assert_eq!(ok(r#""1e999""#), json!("1e999"));
    }

    #[test]
    fn text_that_is_not_json_is_invalid() {
        for bad in [
            "",
            "{",
            "01e999",
            "+1e999",
            "1.e999",
            "[1e999",
            "[1e999]x",
            "{1e999:1}",
            r#"["\ud800", oops]"#,
            r#""\ud800"#,
            r"\ud800",
            "\"\\u+123\"",
            "\u{feff}1",
            "NaN",
            "Infinity",
        ] {
            let got = parse(bad);
            assert!(matches!(got, Err(Error::Invalid(_))), "{bad:?}: {got:?}");
        }
    }

    #[test]
    fn a_decimal_reads_as_the_same_double_as_in_javascript() {
        // Needs serde_json's `float_roundtrip`: without it each of these is one step off.
        for text in [
            "2.2250738585072011e-308",
            "215594516343.15417711468287542918E170",
        ] {
            assert_eq!(ok(text).as_f64(), text.parse().ok(), "{text}");
        }
    }

    #[test]
    fn a_typed_decode_reads_the_same_way() {
        let v: Vec<String> = from_slice(br#"["\udc00"]"#).expect("typed");
        assert_eq!(v, ["\u{fffd}"]);
        assert!(matches!(
            from_slice::<Vec<f64>>(b"[1e999]"),
            Err(Error::Unheld(_))
        ));
        assert!(matches!(from_slice::<Vec<u8>>(b"[\"a\"]"), Err(Error::Invalid(e)) if e.is_data()));
        assert!(matches!(
            from_slice::<Value>(b"\"\xff\""),
            Err(Error::Invalid(_))
        ));
    }
}
