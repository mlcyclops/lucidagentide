// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The JSON of the graph, read and written as `JSON.parse` and `JSON.stringify` do it.
//!
//! A JavaScript string can hold half a surrogate pair (a statement cut in the middle of an emoji), which neither a
//! Rust `str` nor `serde_json` can. [`Text`] keeps it, so a store that was read and written again is unchanged.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt;

/// Containers may not nest deeper than this. An export of a long conversation tree goes deep.
const DEPTH_MAX: usize = 1000;

/// A JavaScript string: UTF-16 code units, held as WTF-8 (UTF-8 that may also hold an unpaired surrogate). Equal
/// code units give equal bytes.
#[derive(Clone, Default, PartialEq, Eq, Hash)]
pub struct Text(Vec<u8>);

static EMPTY: Text = Text(Vec::new());

impl Text {
    /// The string of these UTF-16 code units (`String.fromCharCode`).
    pub fn from_utf16(units: impl IntoIterator<Item = u16>) -> Self {
        let mut text = Self::default();
        for c in char::decode_utf16(units) {
            text.push_code_point(c.map_or_else(|e| u32::from(e.unpaired_surrogate()), u32::from));
        }
        text
    }

    /// [`Text::to_string_lossy`] without a copy of a well formed text, for one that holds a secret.
    pub fn into_string(self) -> String {
        String::from_utf8(self.0).unwrap_or_else(|e| {
            let mut bytes = e.into_bytes();
            let text = Text(bytes.clone()).to_string_lossy().into_owned();
            crate::fips_crypto::wipe(&mut bytes);
            text
        })
    }

    /// The text, unless it holds an unpaired surrogate.
    pub fn as_str(&self) -> Option<&str> {
        std::str::from_utf8(&self.0).ok()
    }

    /// The text with U+FFFD for each unpaired surrogate. Its length in UTF-16 units is the same, so an offset found
    /// in it holds for [`Text::slice_utf16`].
    pub fn to_string_lossy(&self) -> Cow<'_, str> {
        self.as_str().map_or_else(
            || {
                Cow::Owned(
                    self.code_points()
                        .map(|c| char::from_u32(c).unwrap_or(char::REPLACEMENT_CHARACTER))
                        .collect(),
                )
            },
            Cow::Borrowed,
        )
    }

    /// The code points, as `for (const c of s)` walks them: an unpaired surrogate is one of its own.
    pub fn code_points(&self) -> impl Iterator<Item = u32> + '_ {
        let mut bytes = self.0.iter().copied();
        std::iter::from_fn(move || {
            let first = bytes.next()?;
            let (more, mut c) = match first {
                0..0x80 => (0, u32::from(first)),
                0x80..0xE0 => (1, u32::from(first & 0x1F)),
                0xE0..0xF0 => (2, u32::from(first & 0x0F)),
                _ => (3, u32::from(first & 0x07)),
            };
            for _ in 0..more {
                c = (c << 6) | u32::from(bytes.next().unwrap_or(0) & 0x3F);
            }
            Some(c)
        })
    }

    /// The UTF-16 code units.
    pub fn utf16(&self) -> impl Iterator<Item = u16> + '_ {
        self.code_points().flat_map(|c| {
            let [high, low] = match c.checked_sub(0x1_0000) {
                // Both halves are below 0x400.
                Some(c) => [
                    Some(0xD800 | u16::try_from(c >> 10).unwrap_or_default()),
                    Some(0xDC00 | u16::try_from(c & 0x3FF).unwrap_or_default()),
                ],
                None => [u16::try_from(c).ok(), None],
            };
            high.into_iter().chain(low)
        })
    }

    /// `s.length`.
    pub fn len_utf16(&self) -> usize {
        self.utf16().count()
    }

    /// Whether it is `""`.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// `s.slice(start, end)` for offsets that are not negative, in UTF-16 units. A cut through a surrogate pair
    /// leaves one half, as in JavaScript.
    #[must_use]
    pub fn slice_utf16(&self, start: usize, end: usize) -> Self {
        Self::from_utf16(self.utf16().take(end).skip(start))
    }

    /// `a + b + ...`: two halves that meet become one character.
    #[must_use]
    pub fn concat(parts: &[&Self]) -> Self {
        Self::from_utf16(parts.iter().flat_map(|p| p.utf16()))
    }

    /// Appends one code point, which is not the low half of a pair whose high half is last.
    fn push_code_point(&mut self, c: u32) {
        // The masks keep every byte below 0x100.
        let tail = |shift: u32| 0x80 | u8::try_from((c >> shift) & 0x3F).unwrap_or_default();
        let head = |mark: u8, shift: u32| mark | u8::try_from(c >> shift).unwrap_or_default();
        match c {
            0..0x80 => self.0.push(head(0, 0)),
            0x80..0x800 => self.0.extend([head(0xC0, 6), tail(0)]),
            0x800..0x1_0000 => self.0.extend([head(0xE0, 12), tail(6), tail(0)]),
            _ => self.0.extend([head(0xF0, 18), tail(12), tail(6), tail(0)]),
        }
    }
}

impl From<&str> for Text {
    fn from(text: &str) -> Self {
        Self(text.as_bytes().to_vec())
    }
}

impl From<String> for Text {
    fn from(text: String) -> Self {
        Self(text.into_bytes())
    }
}

impl PartialEq<str> for Text {
    fn eq(&self, other: &str) -> bool {
        self.0 == other.as_bytes()
    }
}

impl PartialEq<&str> for Text {
    fn eq(&self, other: &&str) -> bool {
        self.0 == other.as_bytes()
    }
}

impl fmt::Debug for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.to_string_lossy(), f)
    }
}

/// A JSON value.
#[derive(Debug, Clone, Default, PartialEq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "the kinds of JSON are a closed set"
)]
pub enum Value {
    /// `null`.
    #[default]
    Null,
    /// `true` or `false`.
    Bool(bool),
    /// A number. NaN and the infinities are written as `null`.
    Number(f64),
    /// A string.
    String(Text),
    /// An array.
    Array(Vec<Value>),
    /// An object.
    Object(Object),
}

impl From<bool> for Value {
    fn from(v: bool) -> Self {
        Self::Bool(v)
    }
}

impl From<f64> for Value {
    fn from(v: f64) -> Self {
        Self::Number(v)
    }
}

impl From<&str> for Value {
    fn from(v: &str) -> Self {
        Self::String(v.into())
    }
}

impl From<String> for Value {
    fn from(v: String) -> Self {
        Self::String(v.into())
    }
}

impl From<Text> for Value {
    fn from(v: Text) -> Self {
        Self::String(v)
    }
}

impl From<Object> for Value {
    fn from(v: Object) -> Self {
        Self::Object(v)
    }
}

impl Value {
    /// Appends what `JSON.stringify` gives for it.
    pub fn write(&self, out: &mut String) {
        match self {
            Self::Bool(v) => out.push_str(if *v { "true" } else { "false" }),
            Self::Number(n) if n.is_finite() => out.push_str(&crate::js::number_text(*n)),
            Self::Null | Self::Number(_) => out.push_str("null"),
            Self::String(s) => write_text(s, out),
            Self::Array(items) => write_array(items, out, Self::write),
            Self::Object(object) => object.write(out),
        }
    }
}

/// The members of an object, in the order they were written.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Object(Vec<(Text, Value)>);

impl Object {
    /// An object without members.
    pub fn new() -> Self {
        Self::default()
    }

    /// The member named `key`.
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    /// The member named `key`, when it is a string.
    pub fn opt_text(&self, key: &str) -> Option<&Text> {
        match self.get(key) {
            Some(Value::String(s)) => Some(s),
            _ => None,
        }
    }

    /// The member named `key`, or `""` when there is no such string.
    pub fn text(&self, key: &str) -> &Text {
        self.opt_text(key).unwrap_or(&EMPTY)
    }

    /// The member named `key`, when it is a number.
    pub fn number(&self, key: &str) -> Option<f64> {
        match self.get(key) {
            Some(Value::Number(n)) => Some(*n),
            _ => None,
        }
    }

    /// `object[key] = value`: a member that is there keeps its place.
    pub fn set(&mut self, key: impl Into<Text>, value: impl Into<Value>) {
        let (key, value) = (key.into(), value.into());
        match self.0.iter_mut().find(|(k, _)| *k == key) {
            Some((_, v)) => *v = value,
            None => self.0.push((key, value)),
        }
    }

    /// [`Object::set`], for building one.
    #[must_use]
    pub fn with(mut self, key: impl Into<Text>, value: impl Into<Value>) -> Self {
        self.set(key, value);
        self
    }

    /// Takes the member named `key` out; the others keep their order.
    pub fn remove(&mut self, key: &str) -> Option<Value> {
        let at = self.0.iter().position(|(k, _)| k == key)?;
        Some(self.0.remove(at).1)
    }

    /// The members in order.
    pub fn iter(&self) -> impl Iterator<Item = (&Text, &Value)> {
        self.0.iter().map(|(k, v)| (k, v))
    }

    /// Appends what `JSON.stringify` gives for it.
    pub fn write(&self, out: &mut String) {
        out.push('{');
        for (n, (key, value)) in self.0.iter().enumerate() {
            if n > 0 {
                out.push(',');
            }
            write_text(key, out);
            out.push(':');
            value.write(out);
        }
        out.push('}');
    }
}

/// `[` the items `]`.
pub(super) fn write_array<T>(items: &[T], out: &mut String, write: impl Fn(&T, &mut String)) {
    out.push('[');
    for (n, item) in items.iter().enumerate() {
        if n > 0 {
            out.push(',');
        }
        write(item, out);
    }
    out.push(']');
}

/// A string as well-formed `JSON.stringify` writes it: an unpaired surrogate is an escape.
fn write_text(text: &Text, out: &mut String) {
    out.push('"');
    for c in text.code_points() {
        match c {
            0x22 => out.push_str("\\\""),
            0x5C => out.push_str("\\\\"),
            0x08 => out.push_str("\\b"),
            0x0C => out.push_str("\\f"),
            0x0A => out.push_str("\\n"),
            0x0D => out.push_str("\\r"),
            0x09 => out.push_str("\\t"),
            _ => {
                if let Some(plain) = char::from_u32(c).filter(|_| c >= 0x20) {
                    out.push(plain);
                } else {
                    out.push_str("\\u");
                    for shift in [12, 8, 4, 0] {
                        out.extend(char::from_digit((c >> shift) & 0xF, 16));
                    }
                }
            }
        }
    }
    out.push('"');
}

/// `JSON.parse`, for UTF-8 text. `None` when it is not JSON, is not UTF-8, or nests too deep to hold.
pub fn parse(bytes: &[u8]) -> Option<Value> {
    std::str::from_utf8(bytes).ok()?;
    let mut reader = Reader { bytes, at: 0 };
    let value = reader.value(0)?;
    reader.space();
    (reader.at == bytes.len()).then_some(value)
}

/// The place in a text that is known to be UTF-8.
struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn space(&mut self) {
        while let Some(b' ' | b'\t' | b'\n' | b'\r') = self.bytes.get(self.at) {
            self.at += 1;
        }
    }

    fn next(&mut self) -> Option<u8> {
        let b = self.bytes.get(self.at).copied();
        self.at += 1;
        b
    }

    /// Takes `b` if it comes next, after any space.
    fn eat(&mut self, b: u8) -> bool {
        self.space();
        let there = self.bytes.get(self.at) == Some(&b);
        self.at += usize::from(there);
        there
    }

    fn value(&mut self, depth: usize) -> Option<Value> {
        self.space();
        match self.bytes.get(self.at)? {
            b'"' => self.string().map(Value::String),
            b'{' if depth < DEPTH_MAX => {
                self.at += 1;
                let mut members: Vec<(Text, Value)> = Vec::new();
                if !self.eat(b'}') {
                    loop {
                        self.space();
                        let key = self.string()?;
                        if !self.eat(b':') {
                            return None;
                        }
                        members.push((key, self.value(depth + 1)?));
                        if !self.eat(b',') {
                            break;
                        }
                    }
                    if !self.eat(b'}') {
                        return None;
                    }
                }
                Some(Value::Object(without_repeats(members)))
            }
            b'[' if depth < DEPTH_MAX => {
                self.at += 1;
                let mut items = Vec::new();
                if !self.eat(b']') {
                    loop {
                        items.push(self.value(depth + 1)?);
                        if !self.eat(b',') {
                            break;
                        }
                    }
                    if !self.eat(b']') {
                        return None;
                    }
                }
                Some(Value::Array(items))
            }
            b'n' => self.word("null", Value::Null),
            b't' => self.word("true", Value::Bool(true)),
            b'f' => self.word("false", Value::Bool(false)),
            _ => self.number(),
        }
    }

    fn word(&mut self, word: &str, value: Value) -> Option<Value> {
        self.bytes[self.at..].starts_with(word.as_bytes()).then(|| {
            self.at += word.len();
            value
        })
    }

    fn digits(&mut self) -> Option<()> {
        let from = self.at;
        while self.bytes.get(self.at).is_some_and(u8::is_ascii_digit) {
            self.at += 1;
        }
        (self.at > from).then_some(())
    }

    fn number(&mut self) -> Option<Value> {
        let from = self.at;
        if self.bytes.get(self.at) == Some(&b'-') {
            self.at += 1;
        }
        if self.bytes.get(self.at) == Some(&b'0') {
            self.at += 1;
        } else {
            self.digits()?;
        }
        if self.bytes.get(self.at) == Some(&b'.') {
            self.at += 1;
            self.digits()?;
        }
        if let Some(b'e' | b'E') = self.bytes.get(self.at) {
            self.at += 1;
            if let Some(b'+' | b'-') = self.bytes.get(self.at) {
                self.at += 1;
            }
            self.digits()?;
        }
        let token = std::str::from_utf8(self.bytes.get(from..self.at)?).ok()?;
        token.parse().ok().map(Value::Number)
    }

    /// The four hex digits of a `\u` escape.
    fn unit(&mut self) -> Option<u16> {
        let mut unit = 0;
        for _ in 0..4 {
            let digit = char::from(self.next()?).to_digit(16)?;
            unit = unit * 16 + u16::try_from(digit).ok()?;
        }
        Some(unit)
    }

    fn string(&mut self) -> Option<Text> {
        if self.next()? != b'"' {
            return None;
        }
        let mut text = Text::default();
        // A high half from an escape, until the next thing shows whether its low half follows.
        let mut high: Option<u16> = None;
        loop {
            let from = self.at;
            while self
                .bytes
                .get(self.at)
                .is_some_and(|&b| b >= 0x20 && b != b'"' && b != b'\\')
            {
                self.at += 1;
            }
            if self.at > from {
                if let Some(h) = high.take() {
                    text.push_code_point(h.into());
                }
                // The run ends at an ASCII byte, so it is whole characters.
                text.0.extend_from_slice(self.bytes.get(from..self.at)?);
            }
            let unit = match self.next()? {
                b'"' => break,
                b'\\' => match self.next()? {
                    b'"' => u16::from(b'"'),
                    b'\\' => u16::from(b'\\'),
                    b'/' => u16::from(b'/'),
                    b'b' => 0x08,
                    b'f' => 0x0C,
                    b'n' => 0x0A,
                    b'r' => 0x0D,
                    b't' => 0x09,
                    b'u' => self.unit()?,
                    _ => return None,
                },
                _ => return None,
            };
            match (high.take(), unit) {
                (Some(h), 0xDC00..=0xDFFF) => text.push_code_point(
                    0x1_0000 + ((u32::from(h) - 0xD800) << 10) + (u32::from(unit) - 0xDC00),
                ),
                (waiting, _) => {
                    if let Some(h) = waiting {
                        text.push_code_point(h.into());
                    }
                    if (0xD800..=0xDBFF).contains(&unit) {
                        high = Some(unit);
                    } else {
                        text.push_code_point(unit.into());
                    }
                }
            }
        }
        if let Some(h) = high {
            text.push_code_point(h.into());
        }
        Some(text)
    }
}

/// A repeated name keeps its first place and takes the last value, as `JSON.parse` does.
fn without_repeats(members: Vec<(Text, Value)>) -> Object {
    let mut seen = HashSet::with_capacity(members.len());
    if members.iter().all(|(key, _)| seen.insert(key)) {
        return Object(members);
    }
    // One pass, however many names: an export holds objects with very many.
    let mut places: HashMap<Text, usize> = HashMap::new();
    let mut out: Vec<(Text, Value)> = Vec::new();
    for (key, value) in members {
        if let Some(member) = places.get(&key).and_then(|&at| out.get_mut(at)) {
            member.1 = value;
        } else {
            places.insert(key.clone(), out.len());
            out.push((key, value));
        }
    }
    Object(out)
}
