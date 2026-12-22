// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A small JSON value reader for the fleet routes' replies.
//!
//! ponytail: private JSON reader until lucid-ui gets `serde_json`; swap then.

use std::fmt;

/// A parsed JSON value. Object keys keep their source order.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Json {
    /// `null`.
    Null,
    /// `true` or `false`.
    Bool(bool),
    /// Any number, as `f64` (as JavaScript reads it).
    Num(f64),
    /// A string, unescaped.
    Str(String),
    /// An array.
    Arr(Vec<Json>),
    /// An object, as key and value pairs in source order.
    Obj(Vec<(String, Json)>),
}

/// Why a reply did not parse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct JsonError {
    /// Byte offset of the problem.
    pub(crate) at: usize,
    /// What was expected there.
    pub(crate) what: &'static str,
}

impl fmt::Display for JsonError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "bad JSON at byte {}: {}", self.at, self.what)
    }
}

impl std::error::Error for JsonError {}

impl Json {
    /// Parses one JSON document; trailing non-space text is an error.
    pub(crate) fn parse(src: &str) -> Result<Self, JsonError> {
        let mut p = Parser {
            s: src.as_bytes(),
            i: 0,
        };
        let v = p.value(0)?;
        p.ws();
        if p.i != p.s.len() {
            return Err(p.err("end of input"));
        }
        Ok(v)
    }

    /// The member `key` of an object; `None` for a missing key or a non-object.
    pub(crate) fn get(&self, key: &str) -> Option<&Self> {
        match self {
            // JSON.parse keeps the last of duplicate keys.
            Self::Obj(m) => m.iter().rfind(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// The string, if this is one.
    pub(crate) fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s),
            _ => None,
        }
    }

    /// The number, if this is one.
    pub(crate) fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Num(n) => Some(*n),
            _ => None,
        }
    }

    /// The bool, if this is one.
    pub(crate) fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }

    /// The items, if this is an array; empty otherwise.
    pub(crate) fn items(&self) -> &[Self] {
        match self {
            Self::Arr(a) => a,
            _ => &[],
        }
    }

    /// `get(key)` as a string, or "".
    pub(crate) fn str_of(&self, key: &str) -> &str {
        self.get(key).and_then(Self::as_str).unwrap_or("")
    }
}

/// Nesting deeper than this is refused, so a hostile reply cannot overflow the stack.
const MAX_DEPTH: usize = 128;

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}

impl Parser<'_> {
    fn err(&self, what: &'static str) -> JsonError {
        JsonError { at: self.i, what }
    }

    fn ws(&mut self) {
        while matches!(self.s.get(self.i), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.i += 1;
        }
    }

    fn eat(&mut self, lit: &str) -> bool {
        if self.s[self.i..].starts_with(lit.as_bytes()) {
            self.i += lit.len();
            true
        } else {
            false
        }
    }

    fn value(&mut self, depth: usize) -> Result<Json, JsonError> {
        if depth > MAX_DEPTH {
            return Err(self.err("less nesting"));
        }
        self.ws();
        match self.s.get(self.i) {
            Some(b'{') => self.object(depth),
            Some(b'[') => self.array(depth),
            Some(b'"') => self.string().map(Json::Str),
            Some(b't') if self.eat("true") => Ok(Json::Bool(true)),
            Some(b'f') if self.eat("false") => Ok(Json::Bool(false)),
            Some(b'n') if self.eat("null") => Ok(Json::Null),
            Some(b'-' | b'0'..=b'9') => self.number(),
            _ => Err(self.err("a value")),
        }
    }

    fn object(&mut self, depth: usize) -> Result<Json, JsonError> {
        self.i += 1;
        let mut out = Vec::new();
        self.ws();
        if self.eat("}") {
            return Ok(Json::Obj(out));
        }
        loop {
            self.ws();
            if self.s.get(self.i) != Some(&b'"') {
                return Err(self.err("a key"));
            }
            let k = self.string()?;
            self.ws();
            if !self.eat(":") {
                return Err(self.err("':'"));
            }
            let v = self.value(depth + 1)?;
            out.push((k, v));
            self.ws();
            if self.eat(",") {
                continue;
            }
            if self.eat("}") {
                return Ok(Json::Obj(out));
            }
            return Err(self.err("',' or '}'"));
        }
    }

    fn array(&mut self, depth: usize) -> Result<Json, JsonError> {
        self.i += 1;
        let mut out = Vec::new();
        self.ws();
        if self.eat("]") {
            return Ok(Json::Arr(out));
        }
        loop {
            out.push(self.value(depth + 1)?);
            self.ws();
            if self.eat(",") {
                continue;
            }
            if self.eat("]") {
                return Ok(Json::Arr(out));
            }
            return Err(self.err("',' or ']'"));
        }
    }

    fn number(&mut self) -> Result<Json, JsonError> {
        let start = self.i;
        while matches!(
            self.s.get(self.i),
            Some(b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9')
        ) {
            self.i += 1;
        }
        std::str::from_utf8(&self.s[start..self.i])
            .ok()
            .and_then(|t| t.parse::<f64>().ok())
            .map(Json::Num)
            .ok_or(JsonError {
                at: start,
                what: "a number",
            })
    }

    fn hex4(&mut self) -> Result<u32, JsonError> {
        let h = self
            .s
            .get(self.i..self.i + 4)
            .filter(|b| b.iter().all(u8::is_ascii_hexdigit))
            .and_then(|b| std::str::from_utf8(b).ok())
            .and_then(|t| u32::from_str_radix(t, 16).ok())
            .ok_or(self.err("four hex digits"))?;
        self.i += 4;
        Ok(h)
    }

    /// After a high surrogate `hi`, takes a following `\\uXXXX` low surrogate and returns it;
    /// anything else is left for the caller to read on its own.
    fn low_surrogate_after(&mut self, hi: u32) -> Option<u32> {
        if !(0xD800..0xDC00).contains(&hi) || !self.s[self.i..].starts_with(b"\\u") {
            return None;
        }
        let save = self.i;
        self.i += 2;
        match self.hex4() {
            Ok(lo) if (0xDC00..0xE000).contains(&lo) => Some(lo),
            _ => {
                self.i = save;
                None
            }
        }
    }

    fn string(&mut self) -> Result<String, JsonError> {
        self.i += 1;
        let mut out = String::new();
        loop {
            let start = self.i;
            while !matches!(self.s.get(self.i), Some(b'"' | b'\\') | None) {
                self.i += 1;
            }
            out.push_str(
                std::str::from_utf8(&self.s[start..self.i]).map_err(|_| self.err("UTF-8"))?,
            );
            match self.s.get(self.i) {
                Some(b'"') => {
                    self.i += 1;
                    return Ok(out);
                }
                Some(b'\\') => {
                    self.i += 1;
                    let c = *self.s.get(self.i).ok_or(self.err("an escape"))?;
                    self.i += 1;
                    match c {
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
                            let cp = match self.low_surrogate_after(hi) {
                                Some(lo) => 0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00),
                                None => hi,
                            };
                            // PORT-QUIRK: `JSON.parse` keeps a lone surrogate; a Rust `String`
                            // cannot hold one, so it reads as U+FFFD.
                            out.push(char::from_u32(cp).unwrap_or('\u{FFFD}'));
                        }
                        _ => return Err(self.err("a known escape")),
                    }
                }
                _ => return Err(self.err("closing '\"'")),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nested_values_in_order() {
        let v =
            Json::parse(r#" {"a":[1,-2.5e1,true,null],"b":{"c":"x"},"a2":false} "#).expect("ok");
        assert_eq!(
            v.get("a").expect("a").items(),
            [
                Json::Num(1.0),
                Json::Num(-25.0),
                Json::Bool(true),
                Json::Null
            ]
        );
        assert_eq!(v.get("b").expect("b").str_of("c"), "x");
        assert_eq!(v.get("a2").and_then(Json::as_bool), Some(false));
        let Json::Obj(m) = &v else { panic!("obj") };
        let keys: Vec<_> = m.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, ["a", "b", "a2"]);
    }

    #[test]
    fn unescapes_strings_and_surrogates() {
        let v = Json::parse(r#""a\"b\\c\n\u00e9\ud83d\ude00/""#).expect("ok");
        assert_eq!(v.as_str(), Some("a\"b\\c\n\u{e9}\u{1F600}/"));
    }

    #[test]
    fn hex_escapes_need_four_hex_digits() {
        assert!(Json::parse(r#""\u+0FF""#).is_err());
        assert!(Json::parse(r#""\u0 41""#).is_err());
        assert_eq!(Json::parse(r#""\u0041""#).expect("ok").as_str(), Some("A"));
    }

    #[test]
    fn unpaired_surrogates_read_as_replacement() {
        let v = Json::parse(r#""\ud83d\u0041|\ud83dx|\ude00""#).expect("ok");
        assert_eq!(v.as_str(), Some("\u{FFFD}A|\u{FFFD}x|\u{FFFD}"));
        let v = Json::parse(r#""\ud83d\ud83d\ude00""#).expect("ok");
        assert_eq!(v.as_str(), Some("\u{FFFD}\u{1F600}"));
    }

    #[test]
    fn rejects_bad_input() {
        for bad in [
            "",
            "{",
            "[1,]",
            "{\"a\" 1}",
            "tru",
            "\"x",
            "1 2",
            "{1:2}",
            "\"\\q\"",
        ] {
            assert!(Json::parse(bad).is_err(), "{bad:?}");
        }
        let deep = "[".repeat(MAX_DEPTH + 2);
        assert_eq!(Json::parse(&deep).map_err(|e| e.what), Err("less nesting"));
    }
}
