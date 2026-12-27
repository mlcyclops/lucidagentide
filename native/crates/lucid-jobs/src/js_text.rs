// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Text as the TypeScript engine holds and sends it: UTF-16 code units, which a `slice` may leave with half of a
//! surrogate pair, and `JSON.stringify` of it.

use std::fmt::{self, Write as _};
use std::fs::Metadata;
use std::time::UNIX_EPOCH;

/// A JavaScript string. It may end in half of a surrogate pair after [`JsText::slice`].
#[derive(Clone, PartialEq, Eq, Default)]
pub struct JsText(Vec<u16>);

impl JsText {
    /// `s.slice(0, n)`: the first `n` UTF-16 code units of `s`, a pair cut in two included.
    pub fn slice(s: &str, n: usize) -> Self {
        Self(s.encode_utf16().take(n).collect())
    }

    /// `JSON.stringify` of the string.
    pub fn json(&self) -> String {
        let mut out = String::with_capacity(self.0.len() + 2);
        out.push('"');
        for unit in char::decode_utf16(self.0.iter().copied()) {
            match unit {
                Ok(c) => push_escaped(&mut out, c),
                // A lone surrogate is written as an escape (well-formed `JSON.stringify`).
                Err(e) => {
                    let _ = write!(out, "\\u{:04x}", e.unpaired_surrogate());
                }
            }
        }
        out.push('"');
        out
    }
}

impl From<&str> for JsText {
    fn from(s: &str) -> Self {
        Self(s.encode_utf16().collect())
    }
}

/// With a lone surrogate as U+FFFD.
impl fmt::Display for JsText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&String::from_utf16_lossy(&self.0))
    }
}

impl fmt::Debug for JsText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.json())
    }
}

/// `JSON.stringify` of a string.
pub fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        push_escaped(&mut out, c);
    }
    out.push('"');
    out
}

fn push_escaped(out: &mut String, c: char) {
    match c {
        '"' => out.push_str("\\\""),
        '\\' => out.push_str("\\\\"),
        '\u{8}' => out.push_str("\\b"),
        '\t' => out.push_str("\\t"),
        '\n' => out.push_str("\\n"),
        '\u{c}' => out.push_str("\\f"),
        '\r' => out.push_str("\\r"),
        c if c < ' ' => {
            let _ = write!(out, "\\u{:04x}", u32::from(c));
        }
        c => out.push(c),
    }
}

/// `String(n)` for a number, as `JSON.stringify` writes a finite one.
pub fn number(n: f64) -> String {
    crate::js::number_to_string(n)
}

/// `statSync(p).mtimeMs`: whole seconds widen to a Number, as Node and Bun compute it.
pub fn mtime_ms(meta: &Metadata) -> f64 {
    #[expect(
        clippy::as_conversions,
        clippy::cast_precision_loss,
        reason = "u64 seconds to f64 is the JS Number mtimeMs math"
    )]
    let ms = |d: std::time::Duration| d.as_secs() as f64 * 1e3 + f64::from(d.subsec_nanos()) / 1e6;
    match meta.modified().map(|t| t.duration_since(UNIX_EPOCH)) {
        Ok(Ok(d)) => ms(d),
        Ok(Err(e)) => -ms(e.duration()),
        Err(_) => 0.0,
    }
}

/// A JavaScript line terminator, where `^` and `$` match with the `m` flag and `.` stops.
pub(crate) fn is_line_end(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// The capture of `\s{min,}(.+)$` (flag `m`) matched at the start of `rest`, with JavaScript's backtracking.
pub(crate) fn rest_of_line(rest: &str, min: usize) -> Option<&str> {
    let ws_end = rest
        .char_indices()
        .find(|&(_, c)| !crate::js::is_ws(c))
        .map_or(rest.len(), |(i, _)| i);
    let ws = &rest[..ws_end];
    let start = if ws_end < rest.len() {
        // The greedy run is followed by a character that is not a line end.
        (ws.chars().count() >= min).then_some(ws_end)?
    } else {
        // The run reaches the end: give back characters until `.+` can start on one that is not a line end.
        ws.char_indices()
            .rev()
            .find(|&(i, c)| !is_line_end(c) && ws[..i].chars().count() >= min)
            .map(|(i, _)| i)?
    };
    let line = &rest[start..];
    Some(line.find(is_line_end).map_or(line, |end| &line[..end]))
}

/// Every place where `^` matches with the `m` flag.
pub(crate) fn line_starts(s: &str) -> impl Iterator<Item = usize> + '_ {
    std::iter::once(0).chain(
        s.char_indices()
            .filter(|&(_, c)| is_line_end(c))
            .map(|(i, c)| i + c.len_utf8()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cut_pair_is_sent_as_an_escape() {
        let cut = JsText::slice("ab\u{1F600}", 3);
        assert_eq!(cut.json(), r#""ab\ud83d""#);
        assert_eq!(JsText::slice("ab\u{1F600}", 4).json(), "\"ab\u{1F600}\"");
    }

    #[test]
    fn control_characters_are_escaped_as_json_stringify_does() {
        assert_eq!(
            quote("a\"\\\u{8}\t\n\u{c}\r\u{1}\u{1f}\u{7f}\u{2028}"),
            "\"a\\\"\\\\\\b\\t\\n\\f\\r\\u0001\\u001f\u{7f}\u{2028}\""
        );
    }

    #[test]
    fn the_rest_of_a_line_backtracks_as_javascript_does() {
        assert_eq!(rest_of_line("  x y\nz", 1), Some("x y"));
        assert_eq!(rest_of_line("\n\n t", 1), Some("t"));
        assert_eq!(rest_of_line("  ", 1), Some(" "));
        assert_eq!(rest_of_line(" \n", 1), None);
        assert_eq!(rest_of_line("x", 1), None);
        assert_eq!(rest_of_line("x", 0), Some("x"));
        assert_eq!(rest_of_line("", 0), None);
        assert_eq!(rest_of_line(" \u{2028}next", 0), Some("next"));
    }
}
