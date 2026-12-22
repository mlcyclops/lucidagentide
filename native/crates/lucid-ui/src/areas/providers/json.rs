// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A minimal JSON reader and string escaper for engine replies and request bodies. `lucid-ui` has
//! no serde; the providers area only needs to read `/api/auth` and write small bodies.

use std::fmt;

/// Deepest nesting accepted, so a hostile reply cannot overflow the stack.
const MAX_DEPTH: usize = 128;

/// A parsed JSON value.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Value {
    /// `null`.
    Null,
    /// `true` or `false`.
    Bool(bool),
    /// A number.
    Num(f64),
    /// A string.
    Str(String),
    /// An array.
    Arr(Vec<Value>),
    /// An object, keys in source order.
    Obj(Vec<(String, Value)>),
}

impl Value {
    /// The member `key` of an object (the last one when repeated, as `JSON.parse` keeps).
    pub fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Self::Obj(m) => m.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// The text of a string value.
    pub fn str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s),
            _ => None,
        }
    }

    /// The value of a boolean.
    pub fn bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }

    /// The items of an array.
    pub fn arr(&self) -> Option<&[Value]> {
        match self {
            Self::Arr(a) => Some(a),
            _ => None,
        }
    }

    /// JavaScript truthiness (`!!v`): false for null, false, 0, NaN and "".
    pub fn truthy(&self) -> bool {
        match self {
            Self::Null => false,
            Self::Bool(b) => *b,
            Self::Num(n) => *n != 0.0 && !n.is_nan(),
            Self::Str(s) => !s.is_empty(),
            Self::Arr(_) | Self::Obj(_) => true,
        }
    }
}

/// Why a text is not JSON. `at` is a byte offset into the input.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum JsonError {
    /// The input ended inside a value.
    UnexpectedEnd,
    /// A byte that cannot start or continue a value.
    Unexpected {
        /// Byte offset.
        at: usize,
    },
    /// A malformed string escape.
    BadEscape {
        /// Byte offset.
        at: usize,
    },
    /// A malformed number.
    BadNumber {
        /// Byte offset.
        at: usize,
    },
    /// Nested deeper than the reader accepts.
    TooDeep,
    /// Text after the value.
    Trailing {
        /// Byte offset.
        at: usize,
    },
}

impl fmt::Display for JsonError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnexpectedEnd => f.write_str("JSON ended early"),
            Self::Unexpected { at } => write!(f, "unexpected character at {at}"),
            Self::BadEscape { at } => write!(f, "bad string escape at {at}"),
            Self::BadNumber { at } => write!(f, "bad number at {at}"),
            Self::TooDeep => f.write_str("JSON nested too deep"),
            Self::Trailing { at } => write!(f, "unexpected text after the value at {at}"),
        }
    }
}

impl std::error::Error for JsonError {}

/// Parses one JSON value from `text`.
///
/// # Errors
///
/// A [`JsonError`] when `text` is not exactly one JSON value (whitespace around it is fine).
pub fn parse(text: &str) -> Result<Value, JsonError> {
    let mut p = Parser {
        s: text.as_bytes(),
        src: text,
        i: 0,
    };
    let v = p.value(0)?;
    p.ws();
    if p.i < p.s.len() {
        return Err(JsonError::Trailing { at: p.i });
    }
    Ok(v)
}

/// `s` as a quoted JSON string literal.
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if u32::from(c) < 0x20 => {
                use fmt::Write as _;
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

struct Parser<'a> {
    s: &'a [u8],
    src: &'a str,
    i: usize,
}

impl Parser<'_> {
    fn ws(&mut self) {
        while self
            .s
            .get(self.i)
            .is_some_and(|b| matches!(b, b' ' | b'\t' | b'\n' | b'\r'))
        {
            self.i += 1;
        }
    }

    fn peek(&self) -> Result<u8, JsonError> {
        self.s.get(self.i).copied().ok_or(JsonError::UnexpectedEnd)
    }

    fn lit(&mut self, word: &str, v: Value) -> Result<Value, JsonError> {
        if self.s[self.i..].starts_with(word.as_bytes()) {
            self.i += word.len();
            Ok(v)
        } else {
            Err(JsonError::Unexpected { at: self.i })
        }
    }

    fn value(&mut self, depth: usize) -> Result<Value, JsonError> {
        if depth > MAX_DEPTH {
            return Err(JsonError::TooDeep);
        }
        self.ws();
        match self.peek()? {
            b'n' => self.lit("null", Value::Null),
            b't' => self.lit("true", Value::Bool(true)),
            b'f' => self.lit("false", Value::Bool(false)),
            b'"' => self.string().map(Value::Str),
            b'[' => {
                self.i += 1;
                let mut items = Vec::new();
                self.ws();
                if self.peek()? == b']' {
                    self.i += 1;
                    return Ok(Value::Arr(items));
                }
                loop {
                    items.push(self.value(depth + 1)?);
                    self.ws();
                    match self.peek()? {
                        b',' => self.i += 1,
                        b']' => {
                            self.i += 1;
                            return Ok(Value::Arr(items));
                        }
                        _ => return Err(JsonError::Unexpected { at: self.i }),
                    }
                }
            }
            b'{' => {
                self.i += 1;
                let mut members = Vec::new();
                self.ws();
                if self.peek()? == b'}' {
                    self.i += 1;
                    return Ok(Value::Obj(members));
                }
                loop {
                    self.ws();
                    if self.peek()? != b'"' {
                        return Err(JsonError::Unexpected { at: self.i });
                    }
                    let k = self.string()?;
                    self.ws();
                    if self.peek()? != b':' {
                        return Err(JsonError::Unexpected { at: self.i });
                    }
                    self.i += 1;
                    members.push((k, self.value(depth + 1)?));
                    self.ws();
                    match self.peek()? {
                        b',' => self.i += 1,
                        b'}' => {
                            self.i += 1;
                            return Ok(Value::Obj(members));
                        }
                        _ => return Err(JsonError::Unexpected { at: self.i }),
                    }
                }
            }
            b'-' | b'0'..=b'9' => self.number(),
            _ => Err(JsonError::Unexpected { at: self.i }),
        }
    }

    fn number(&mut self) -> Result<Value, JsonError> {
        let start = self.i;
        let digits = |p: &mut Self| {
            let from = p.i;
            while p.s.get(p.i).is_some_and(u8::is_ascii_digit) {
                p.i += 1;
            }
            p.i > from
        };
        if self.s.get(self.i) == Some(&b'-') {
            self.i += 1;
        }
        let int_start = self.i;
        if !digits(self) || (self.s[int_start] == b'0' && self.i - int_start > 1) {
            return Err(JsonError::BadNumber { at: start });
        }
        if self.s.get(self.i) == Some(&b'.') {
            self.i += 1;
            if !digits(self) {
                return Err(JsonError::BadNumber { at: start });
            }
        }
        if matches!(self.s.get(self.i), Some(b'e' | b'E')) {
            self.i += 1;
            if matches!(self.s.get(self.i), Some(b'+' | b'-')) {
                self.i += 1;
            }
            if !digits(self) {
                return Err(JsonError::BadNumber { at: start });
            }
        }
        self.src[start..self.i]
            .parse()
            .map(Value::Num)
            .map_err(|_| JsonError::BadNumber { at: start })
    }

    fn hex4(&mut self) -> Result<u32, JsonError> {
        let at = self.i;
        let h = self
            .src
            .get(self.i..self.i + 4)
            .ok_or(JsonError::UnexpectedEnd)?;
        if !h.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(JsonError::BadEscape { at });
        }
        self.i += 4;
        u32::from_str_radix(h, 16).map_err(|_| JsonError::BadEscape { at })
    }

    fn string(&mut self) -> Result<String, JsonError> {
        self.i += 1; // opening quote
        let mut out = String::new();
        loop {
            let start = self.i;
            while self
                .s
                .get(self.i)
                .is_some_and(|&b| b != b'"' && b != b'\\' && b >= 0x20)
            {
                self.i += 1;
            }
            // Stops only on ASCII bytes, so `start..i` is on char boundaries.
            out.push_str(&self.src[start..self.i]);
            let b = self.peek()?;
            self.i += 1;
            match b {
                b'"' => return Ok(out),
                b'\\' => {
                    let at = self.i - 1;
                    let e = self.peek()?;
                    self.i += 1;
                    match e {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{8}'),
                        b'f' => out.push('\u{c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let hi = self.hex4()?;
                            let code = if (0xD800..0xDC00).contains(&hi)
                                && self.s[self.i..].starts_with(b"\\u")
                            {
                                let save = self.i;
                                self.i += 2;
                                let lo = self.hex4()?;
                                if (0xDC00..0xE000).contains(&lo) {
                                    0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00)
                                } else {
                                    self.i = save;
                                    hi
                                }
                            } else {
                                hi
                            };
                            // A lone surrogate becomes U+FFFD, as a lossy UTF-8 decode would.
                            out.push(char::from_u32(code).unwrap_or('\u{fffd}'));
                        }
                        _ => return Err(JsonError::BadEscape { at }),
                    }
                }
                _ => return Err(JsonError::Unexpected { at: self.i - 1 }),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nested_values() {
        let v = parse(
            r#" {"ok":true,"data":{"a":[1,-2.5e1,null,"x\"\u00b7\ud83d\ude00"],"b":false}} "#,
        )
        .expect("valid");
        assert_eq!(v.get("ok").and_then(Value::bool), Some(true));
        let a = v
            .get("data")
            .and_then(|d| d.get("a"))
            .and_then(Value::arr)
            .expect("array");
        assert_eq!(a[0], Value::Num(1.0));
        assert_eq!(a[1], Value::Num(-25.0));
        assert_eq!(a[2], Value::Null);
        assert_eq!(a[3].str(), Some("x\"\u{b7}\u{1f600}"));
        assert_eq!(v.get("missing"), None);
    }

    #[test]
    fn rejects_bad_input() {
        assert_eq!(parse(""), Err(JsonError::UnexpectedEnd));
        assert_eq!(parse("[1,]"), Err(JsonError::Unexpected { at: 3 }));
        assert_eq!(parse("01"), Err(JsonError::BadNumber { at: 0 }));
        assert_eq!(parse("\"\\q\""), Err(JsonError::BadEscape { at: 1 }));
        assert_eq!(parse("{} x"), Err(JsonError::Trailing { at: 3 }));
        assert_eq!(parse("\"abc"), Err(JsonError::UnexpectedEnd));
        assert_eq!(parse(&"[".repeat(200)), Err(JsonError::TooDeep));
    }

    #[test]
    fn escape_round_trips() {
        let s = "a\"b\\c\nd\u{1}\u{b7}";
        assert_eq!(parse(&escape(s)).expect("valid").str(), Some(s));
        assert_eq!(escape("\u{1}"), "\"\\u0001\"");
    }

    #[test]
    fn truthiness_matches_js() {
        assert!(!Value::Num(0.0).truthy());
        assert!(!Value::Str(String::new()).truthy());
        assert!(Value::Arr(vec![]).truthy());
    }
}
