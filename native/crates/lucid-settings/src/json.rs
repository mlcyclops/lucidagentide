// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! JSON that comes back out exactly as it went in, for a file two languages share.
//!
//! A Rust string cannot hold half of a surrogate pair, and a settings file may contain one. `parse` keeps it: half a
//! pair `\uD800 + x` becomes the two characters `U+10FFFF`, `U+E000 + x`, a real `U+10FFFF` is doubled, and `to_text`
//! turns both back. So a file goes through this program unchanged, and two different halves are never equal.

use std::fmt::Write as _;
use std::io;

use serde::Serialize as _;
use serde::de::IgnoredAny;
use serde_json::Value;
use serde_json::ser::{Formatter, PrettyFormatter};

/// Marks what a Rust string cannot hold.
const MARK: char = '\u{10FFFF}';

/// Why a text did not become a value.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum JsonError {
    /// Not JSON.
    #[error("not JSON")]
    Invalid,
    /// JSON this program cannot hold: a number past a double, or nesting deeper than 127.
    #[error("JSON with a number or a nesting this program cannot hold")]
    Unheld,
}

/// A parsed text.
#[derive(Debug)]
pub(crate) struct Parsed {
    /// The value. When a key appears twice in an object, the last one counts.
    pub value: Value,
    /// Whether half of a surrogate pair is in it.
    pub half_pair: bool,
}

/// `JSON.parse`, keeping half pairs.
pub(crate) fn parse(text: &str) -> Result<Parsed, JsonError> {
    let (marked, half_pair) = mark(text);
    let text = marked.as_deref().unwrap_or(text);
    match serde_json::from_str(text) {
        Ok(value) => Ok(Parsed { value, half_pair }),
        // `IgnoredAny` checks the grammar and holds nothing.
        Err(_) if serde_json::from_str::<IgnoredAny>(text).is_ok() => Err(JsonError::Unheld),
        Err(_) => Err(JsonError::Invalid),
    }
}

/// The code unit of a `\uXXXX` escape at the start of `bytes`.
fn escaped_unit(bytes: &[u8]) -> Option<u32> {
    bytes
        .get(..6)?
        .strip_prefix(br"\u")?
        .iter()
        .try_fold(0, |unit, &c| Some(unit * 16 + char::from(c).to_digit(16)?))
}

/// The text with [`MARK`]s, `None` when it needs none, and whether half a pair is in it. A backslash outside a string
/// is not JSON before this or after it.
fn mark(text: &str) -> (Option<String>, bool) {
    if !text.contains(r"\u") && !text.contains(MARK) {
        return (None, false);
    }
    let bytes = text.as_bytes();
    let mut out = String::new();
    let mut half_pair = false;
    let (mut at, mut copied) = (0, 0);
    while at < bytes.len() {
        // What the bytes at `at` become, and how many they are.
        let (new, len) = match bytes[at] {
            b'\\' => match escaped_unit(&bytes[at..]) {
                Some(high @ 0xD800..=0xDBFF) => match escaped_unit(&bytes[at + 6..]) {
                    Some(0xDFFF) if high == 0xDBFF => (Some([MARK, MARK]), 12),
                    Some(0xDC00..=0xDFFF) => (None, 12),
                    _ => (half(high), 6),
                },
                Some(low @ 0xDC00..=0xDFFF) => (half(low), 6),
                // Two bytes cover any other escape, so the second half of `\\` cannot start a `\u`.
                _ => (None, 2),
            },
            // The first byte of U+100000 and above; `at` is a character boundary here.
            0xF4 if text[at..].starts_with(MARK) => (Some([MARK, MARK]), 4),
            _ => (None, 1),
        };
        if let Some(new) = new {
            half_pair |= new[1] != MARK;
            out.push_str(&text[copied..at]);
            out.extend(new);
            copied = at + len;
        }
        at += len;
    }
    if copied == 0 {
        return (None, false);
    }
    out.push_str(&text[copied..]);
    (Some(out), half_pair)
}

/// The two characters that stand for the surrogate `unit`.
fn half(unit: u32) -> Option<[char; 2]> {
    Some([MARK, char::from_u32(unit - 0xD800 + 0xE000)?])
}

/// `JSON.stringify(value, null, 2)`, except that names that are whole numbers stay where they are.
pub(crate) fn to_text(value: &Value) -> String {
    write(value, JsNumbers(PrettyFormatter::new()))
}

/// `JSON.stringify(value)`, with the same exception.
pub(crate) fn to_line(value: &Value) -> String {
    write(value, JsNumbers(serde_json::ser::CompactFormatter))
}

fn write(value: &Value, formatter: impl Formatter) -> String {
    let mut out = Vec::new();
    value
        .serialize(&mut serde_json::Serializer::with_formatter(
            &mut out, formatter,
        ))
        .expect("a JSON value is written to memory");
    let text = String::from_utf8(out).expect("the serializer writes UTF-8");
    if text.contains(MARK) {
        unmark(&text)
    } else {
        text
    }
}

fn unmark(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        out.push(c);
        if c != MARK {
            continue;
        }
        match chars.peek() {
            Some(&MARK) => {
                chars.next();
            }
            Some(&x @ '\u{E000}'..='\u{E7FF}') => {
                chars.next();
                out.pop();
                let unit = u32::from(x) - 0xE000 + 0xD800;
                write!(out, r"\u{unit:04x}").expect("a string takes every text");
            }
            _ => {}
        }
    }
    out
}

/// Numbers as JavaScript writes them, everything else as the formatter inside does.
struct JsNumbers<F>(F);

/// `String(x)` of a finite number.
fn js_number(x: f64) -> String {
    let size = x.abs();
    if size == 0.0 {
        "0".to_owned()
    } else if (1e-6..1e21).contains(&size) {
        x.to_string()
    } else {
        let text = format!("{x:e}");
        if size < 1.0 {
            text
        } else {
            text.replace('e', "e+")
        }
    }
}

impl<F: Formatter> Formatter for JsNumbers<F> {
    fn write_f64<W: ?Sized + io::Write>(&mut self, out: &mut W, x: f64) -> io::Result<()> {
        out.write_all(js_number(x).as_bytes())
    }
    fn write_i64<W: ?Sized + io::Write>(&mut self, out: &mut W, x: i64) -> io::Result<()> {
        self.write_f64(out, double(&x.into()))
    }
    fn write_u64<W: ?Sized + io::Write>(&mut self, out: &mut W, x: u64) -> io::Result<()> {
        self.write_f64(out, double(&x.into()))
    }
    fn begin_array<W: ?Sized + io::Write>(&mut self, out: &mut W) -> io::Result<()> {
        self.0.begin_array(out)
    }
    fn end_array<W: ?Sized + io::Write>(&mut self, out: &mut W) -> io::Result<()> {
        self.0.end_array(out)
    }
    fn begin_array_value<W: ?Sized + io::Write>(
        &mut self,
        out: &mut W,
        first: bool,
    ) -> io::Result<()> {
        self.0.begin_array_value(out, first)
    }
    fn end_array_value<W: ?Sized + io::Write>(&mut self, out: &mut W) -> io::Result<()> {
        self.0.end_array_value(out)
    }
    fn begin_object<W: ?Sized + io::Write>(&mut self, out: &mut W) -> io::Result<()> {
        self.0.begin_object(out)
    }
    fn end_object<W: ?Sized + io::Write>(&mut self, out: &mut W) -> io::Result<()> {
        self.0.end_object(out)
    }
    fn begin_object_key<W: ?Sized + io::Write>(
        &mut self,
        out: &mut W,
        first: bool,
    ) -> io::Result<()> {
        self.0.begin_object_key(out, first)
    }
    fn begin_object_value<W: ?Sized + io::Write>(&mut self, out: &mut W) -> io::Result<()> {
        self.0.begin_object_value(out)
    }
    fn end_object_value<W: ?Sized + io::Write>(&mut self, out: &mut W) -> io::Result<()> {
        self.0.end_object_value(out)
    }
}

/// The number as an IEEE 754 double.
pub(crate) fn double(number: &serde_json::Number) -> f64 {
    number.as_f64().expect("no arbitrary precision")
}

/// Equal as the protocol means it: numbers as doubles (so `0` is `-0`), objects without the order of their keys.
pub fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        #[expect(clippy::float_cmp, reason = "the protocol compares doubles exactly")]
        (Value::Number(a), Value::Number(b)) => double(a) == double(b),
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(key, a)| b.get(key).is_some_and(|b| same(a, b)))
        }
        _ => a == b,
    }
}

/// [`same`] for values that may be missing. `null` is a value.
pub(crate) fn same_or_missing(a: Option<&Value>, b: Option<&Value>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => same(a, b),
        (None, None) => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round(text: &str) -> String {
        to_line(&parse(text).expect(text).value)
    }

    #[test]
    fn half_pairs_and_the_mark_itself_come_back_as_they_were() {
        for (text, half) in [
            (r#"{"a":"x\ud800y","\udfff":1}"#, true),
            (r#"["\udbff","\udc00\ud800"]"#, true),
            ("[\"\u{10FFFF}\u{E000}\", \"\u{10FFFF}\"]", false),
            ("[\"\u{10FFFF}\\ud801\u{10FFFF}\"]", true),
            (r#"["\\ud800","😀"]"#, false),
        ] {
            let parsed = parse(text).expect(text);
            assert_eq!(parsed.half_pair, half, "{text}");
            assert_eq!(to_line(&parsed.value), text.replace(", ", ","), "{text}");
        }
        assert_eq!(
            round(r#"["\uD83D\uDE00","\udbff\udfff"]"#),
            "[\"😀\",\"\u{10FFFF}\"]"
        );
        let value = |t: &str| parse(t).expect(t).value;
        assert!(!same(&value(r#""\ud800""#), &value(r#""\ud801""#)));
        assert!(!same(
            &value(r#""\ud800""#),
            &value("\"\u{10FFFF}\u{E000}\"")
        ));
        for bad in [
            r"\ud800",
            "\"\\ud800",
            "\u{10FFFF}",
            r#"{"a":\ud800}"#,
            "\"\\",
        ] {
            assert!(matches!(parse(bad), Err(JsonError::Invalid)), "{bad}");
        }
    }

    #[test]
    fn numbers_print_as_javascript_prints_them() {
        for (text, want) in [
            ("[1.0,2e0,-0,-0.0,0.1]", "[1,2,0,0,0.1]"),
            (
                "[9007199254740993,18446744073709551615]",
                "[9007199254740992,18446744073709552000]",
            ),
            (
                "[1e21,-1.5e300,123456789012345680000]",
                "[1e+21,-1.5e+300,123456789012345680000]",
            ),
            ("[0.000001,1.5e-7,5e-324]", "[0.000001,1.5e-7,5e-324]"),
        ] {
            assert_eq!(round(text), want);
        }
    }

    #[test]
    fn the_last_of_two_keys_counts_and_the_order_stays() {
        assert_eq!(
            round(r#"{"b":1,"a":2,"10":3,"b":4}"#),
            r#"{"b":4,"a":2,"10":3}"#
        );
    }

    #[test]
    fn json_this_program_cannot_hold_is_not_the_same_as_no_json() {
        let deep = format!("{}{}", "[".repeat(200), "]".repeat(200));
        for text in ["1e999", r#"["\ud800",-1e400]"#, &deep] {
            assert!(matches!(parse(text), Err(JsonError::Unheld)), "{text:.20}");
        }
    }

    #[test]
    fn equal_means_equal_as_doubles_and_without_the_order_of_keys() {
        let eq = |a, b| same(&parse(a).expect(a).value, &parse(b).expect(b).value);
        assert!(eq("[1,0,9007199254740993]", "[1.0,-0.0,9007199254740992]"));
        assert!(eq(r#"{"a":1,"b":[{}]}"#, r#"{"b":[{}],"a":1e0}"#));
        assert!(!eq(r#"{"a":null}"#, "{}"));
        assert!(!eq("[1,2]", "[2,1]"));
        assert!(!eq("1", "\"1\""));
        assert!(!eq("1", "1.0000000000000002"));
    }
}
