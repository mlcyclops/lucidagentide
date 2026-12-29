// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The request reader and string writer, matching Python's `json` as server.py uses it.
//!
//! Strings are lists of code points, not `String`: Python keeps half a surrogate pair as a character of
//! its own, and a reader that refused it would turn a scan into no scan.

use std::fmt::Write;

use crate::tables::MAX_DEPTH;

/// Python's `sys.get_int_max_str_digits()`.
const MAX_INT_DIGITS: usize = 4300;

/// What the server reads from a request. A field is `None` when absent or not a string.
#[derive(Debug, PartialEq)]
pub(crate) enum Request {
    NotObject,
    Object {
        id: Option<Vec<u32>>,
        text: Option<Vec<u32>>,
    },
}

/// Why a line is not JSON. Never holds a byte of the line.
pub(crate) type Error = &'static str;

/// Read one request line.
pub(crate) fn parse(line: &str) -> Result<Request, Error> {
    let mut p = Parser {
        line,
        pos: 0,
        in_request: false,
    };
    p.space();
    let request = if p.eat(b'{') {
        p.in_request = true;
        p.object()?
    } else {
        p.skip_value()?;
        Request::NotObject
    };
    p.space();
    if p.pos != line.len() {
        return Err("extra data");
    }
    Ok(request)
}

/// Append `s` as a JSON string, as `json.dumps(ensure_ascii=True)` writes it.
pub(crate) fn write_string(out: &mut String, s: impl IntoIterator<Item = u32>) {
    out.push('"');
    for c in s {
        match c {
            0x22 => out.push_str("\\\""),
            0x5C => out.push_str("\\\\"),
            0x08 => out.push_str("\\b"),
            0x0C => out.push_str("\\f"),
            0x0A => out.push_str("\\n"),
            0x0D => out.push_str("\\r"),
            0x09 => out.push_str("\\t"),
            0x20..=0x7E => out.push(char::from_u32(c).expect("printable ASCII")),
            0x1_0000.. => {
                let v = c - 0x1_0000;
                escape(out, 0xD800 | (v >> 10));
                escape(out, 0xDC00 | (v & 0x3FF));
            }
            _ => escape(out, c),
        }
    }
    out.push('"');
}

fn escape(out: &mut String, unit: u32) {
    write!(out, "\\u{unit:04x}").expect("writing to a String");
}

struct Parser<'a> {
    line: &'a str,
    pos: usize,
    /// Inside the request object, which counts as one open object.
    in_request: bool,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.line.as_bytes().get(self.pos).copied()
    }

    fn eat(&mut self, byte: u8) -> bool {
        let found = self.peek() == Some(byte);
        if found {
            self.pos += 1;
        }
        found
    }

    fn space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.pos += 1;
        }
    }

    /// The members of the request object, after its `{`.
    fn object(&mut self) -> Result<Request, Error> {
        let (mut id, mut text) = (None, None);
        let mut key = Vec::new();
        self.space();
        if !self.eat(b'}') {
            loop {
                key.clear();
                self.key(Some(&mut key))?;
                let field = if key.iter().copied().eq("id".bytes().map(u32::from)) {
                    Some(&mut id)
                } else if key.iter().copied().eq("text".bytes().map(u32::from)) {
                    Some(&mut text)
                } else {
                    None
                };
                match field {
                    // The last of two equal keys wins, whatever its type.
                    Some(field) if self.eat(b'"') => {
                        let mut value = Vec::new();
                        self.string(Some(&mut value))?;
                        *field = Some(value);
                    }
                    Some(field) => {
                        *field = None;
                        self.skip_value()?;
                    }
                    None => self.skip_value()?,
                }
                self.space();
                if self.eat(b'}') {
                    break;
                }
                if !self.eat(b',') {
                    return Err("expected ',' or '}'");
                }
                self.space();
            }
        }
        Ok(Request::Object { id, text })
    }

    /// A member name and its `:`, leaving the cursor on the value.
    fn key(&mut self, out: Option<&mut Vec<u32>>) -> Result<(), Error> {
        if !self.eat(b'"') {
            return Err("expected a property name");
        }
        self.string(out)?;
        self.space();
        if !self.eat(b':') {
            return Err("expected ':'");
        }
        self.space();
        Ok(())
    }

    /// Check one value and move past it. No recursion: the depth is the sender's choice.
    fn skip_value(&mut self) -> Result<(), Error> {
        // The closing byte of every object and array still open.
        let mut open: Vec<u8> = Vec::new();
        loop {
            self.space();
            let close = match self.peek() {
                Some(b'{') => Some(b'}'),
                Some(b'[') => Some(b']'),
                _ => None,
            };
            if let Some(close) = close {
                if open.len() + usize::from(self.in_request) >= MAX_DEPTH {
                    return Err("nesting too deep");
                }
                self.pos += 1;
                self.space();
                if !self.eat(close) {
                    open.push(close);
                    if close == b'}' {
                        self.key(None)?;
                    }
                    continue;
                }
            } else {
                self.scalar()?;
            }
            // A value ended: close every container that ends with it.
            loop {
                let Some(&close) = open.last() else {
                    return Ok(());
                };
                self.space();
                if self.eat(close) {
                    open.pop();
                } else if self.eat(b',') {
                    self.space();
                    if close == b'}' {
                        self.key(None)?;
                    }
                    break;
                } else {
                    return Err("expected ',' or a closing bracket");
                }
            }
        }
    }

    fn scalar(&mut self) -> Result<(), Error> {
        if self.eat(b'"') {
            return self.string(None);
        }
        for word in ["true", "false", "null", "NaN", "Infinity", "-Infinity"] {
            if self.line.as_bytes()[self.pos..].starts_with(word.as_bytes()) {
                self.pos += word.len();
                return Ok(());
            }
        }
        self.number()
    }

    fn digits(&mut self) -> usize {
        let start = self.pos;
        while self.peek().is_some_and(|b| b.is_ascii_digit()) {
            self.pos += 1;
        }
        self.pos - start
    }

    fn number(&mut self) -> Result<(), Error> {
        self.eat(b'-');
        let int_digits = if self.eat(b'0') { 1 } else { self.digits() };
        if int_digits == 0 {
            return Err("expected a value");
        }
        let mut integer = true;
        // A '.' or 'e' without digits is not part of the number; the caller then rejects it.
        let mark = self.pos;
        if self.eat(b'.') {
            if self.digits() == 0 {
                self.pos = mark;
            } else {
                integer = false;
            }
        }
        let mark = self.pos;
        if self.eat(b'e') || self.eat(b'E') {
            let _ = self.eat(b'+') || self.eat(b'-');
            if self.digits() == 0 {
                self.pos = mark;
            } else {
                integer = false;
            }
        }
        if integer && int_digits > MAX_INT_DIGITS {
            return Err("integer too long");
        }
        Ok(())
    }

    fn hex4(&self, at: usize) -> Result<u32, Error> {
        self.line
            .as_bytes()
            .get(at..at + 4)
            .and_then(|h| {
                h.iter()
                    .try_fold(0, |v, &b| Some(v * 16 + char::from(b).to_digit(16)?))
            })
            .ok_or("invalid \\u escape")
    }

    /// The rest of a string, after its opening quote.
    fn string(&mut self, mut out: Option<&mut Vec<u32>>) -> Result<(), Error> {
        let mut push = |c: u32| {
            if let Some(out) = out.as_deref_mut() {
                out.push(c);
            }
        };
        loop {
            let c = self.line[self.pos..]
                .chars()
                .next()
                .ok_or("unterminated string")?;
            self.pos += c.len_utf8();
            match c {
                '"' => return Ok(()),
                '\\' => {
                    let esc = self.peek().ok_or("unterminated string")?;
                    self.pos += 1;
                    push(match esc {
                        b'"' | b'\\' | b'/' => u32::from(esc),
                        b'b' => 0x08,
                        b'f' => 0x0C,
                        b'n' => 0x0A,
                        b'r' => 0x0D,
                        b't' => 0x09,
                        b'u' => self.unicode_escape()?,
                        _ => return Err("invalid escape"),
                    });
                }
                '\0'..='\x1F' => return Err("control character in string"),
                _ => push(u32::from(c)),
            }
        }
    }

    /// The four digits after `\u`, joined with a following low half when they are a high half.
    fn unicode_escape(&mut self) -> Result<u32, Error> {
        let unit = self.hex4(self.pos)?;
        self.pos += 4;
        if (0xD800..0xDC00).contains(&unit) && self.line.as_bytes()[self.pos..].starts_with(b"\\u")
        {
            let low = self.hex4(self.pos + 2)?;
            if (0xDC00..0xE000).contains(&low) {
                self.pos += 6;
                return Ok(0x1_0000 + ((unit - 0xD800) << 10) + (low - 0xDC00));
            }
        }
        Ok(unit)
    }
}
