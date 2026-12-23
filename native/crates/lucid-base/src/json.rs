// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `JSON.parse` of text another program wrote (crate-private).

/// The value of `text`. An unpaired `\uD800`-`\uDFFF` escape, which `serde_json` refuses, reads as
/// U+FFFD, so it cannot fail the whole document.
///
/// # Errors
///
/// `text` is not JSON.
pub(crate) fn parse(text: &str) -> Result<serde_json::Value, serde_json::Error> {
    serde_json::from_str(text).or_else(|e| match replace_lone_surrogates(text) {
        Some(fixed) => serde_json::from_str(&fixed),
        None => Err(e),
    })
}

/// The code unit of a `\uXXXX` escape at byte `i`.
fn escaped_unit(s: &str, i: usize) -> Option<u16> {
    let hex = s.get(i..i + 6)?.strip_prefix("\\u")?;
    u16::from_str_radix(hex, 16).ok()
}

/// `None` when there is no unpaired surrogate escape to replace.
fn replace_lone_surrogates(s: &str) -> Option<String> {
    let mut out = String::new();
    let (mut from, mut next) = (0, 0);
    for (i, _) in s.match_indices('\\') {
        if i < next {
            continue;
        }
        next = match escaped_unit(s, i) {
            Some(0xD800..=0xDBFF) if matches!(escaped_unit(s, i + 6), Some(0xDC00..=0xDFFF)) => {
                i + 12
            }
            Some(0xD800..=0xDFFF) => {
                out.push_str(&s[from..i]);
                out.push_str("\\ufffd");
                from = i + 6;
                from
            }
            Some(_) => i + 6,
            // Any other escape is two bytes, so a `\\\\` cannot start a `\u`.
            None => i + 2,
        };
    }
    if from == 0 {
        return None;
    }
    out.push_str(&s[from..]);
    Some(out)
}
