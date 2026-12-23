// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! JavaScript behaviour more than one ported module needs and no dependency exports.

use serde_json::Value;

/// `JSON.parse`, lenient about half emoji the way it is: an unpaired `\uD800`-`\uDFFF` escape, which
/// `serde_json` rejects, reads as U+FFFD. The rewrite runs only after a failed parse.
/// `lucid-api` and `lucid-jobs` hold private copies of the same fix-up; neither is a dependency that
/// exports it.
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
