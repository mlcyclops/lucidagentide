// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Minimal JSON.parse-compatible reader (std only), used for untrusted JSON input.

use std::collections::HashMap;
use std::collections::hash_map::Entry;

/// The error of a document nested past the parser's limit: valid JSON may get it, unlike every other error.
pub(crate) const TOO_DEEP: &str = "too deep";

/// The error of [`Value::parse_unique`] for an object that holds a key twice.
pub(crate) const REPEATED: &str = "a key is written twice";

/// A parsed JSON value.
#[derive(Debug, Clone, PartialEq)]
#[expect(clippy::exhaustive_enums, reason = "closed set: the JSON value kinds")]
pub enum Value {
    /// `null`.
    Null,
    /// `true` or `false`.
    Bool(bool),
    /// A number, as a JS double.
    Number(f64),
    /// A string.
    String(String),
    /// An array.
    Array(Vec<Value>),
    /// Insertion-ordered; on duplicate keys the last one wins in `get`.
    Object(Vec<(String, Value)>),
}

/// The same value as `serde_json` has it.
impl From<&Value> for serde_json::Value {
    fn from(v: &Value) -> Self {
        match v {
            Value::Null => Self::Null,
            Value::Bool(b) => Self::Bool(*b),
            // A non-finite number (`1e999`) has no JSON form: `JSON.stringify` writes null too.
            Value::Number(n) => Self::from(*n),
            Value::String(s) => Self::String(s.clone()),
            Value::Array(a) => a.iter().map(Self::from).collect(),
            Value::Object(m) => {
                Self::Object(m.iter().map(|(k, v)| (k.clone(), v.into())).collect())
            }
        }
    }
}

impl Value {
    /// Parse `s` like `JSON.parse`.
    ///
    /// # Errors
    /// Returns a message when `s` is not valid JSON.
    pub fn parse(s: &str) -> Result<Value, String> {
        Self::read(s, false)
    }

    /// [`Value::parse`] that also refuses an object with a repeated key, compared after its escapes are decoded.
    pub(crate) fn parse_unique(s: &str) -> Result<Value, String> {
        Self::read(s, true)
    }

    #[expect(clippy::fn_params_excessive_bools, reason = "one switch of the reader")]
    fn read(s: &str, unique: bool) -> Result<Value, String> {
        let mut p = P {
            c: s.chars().collect(),
            i: 0,
            unique,
        };
        p.ws();
        let v = p.value(0)?;
        p.ws();
        if p.i < p.c.len() {
            return Err(format!("unexpected character at {}", p.i));
        }
        Ok(v)
    }
    /// Look up key `k` in an object; `None` for non-objects.
    pub fn get(&self, k: &str) -> Option<&Value> {
        match self {
            Value::Object(m) => m.iter().rev().find(|(kk, _)| kk == k).map(|(_, v)| v),
            _ => None,
        }
    }
    /// The string, if this is a string.
    pub fn as_str(&self) -> Option<&str> {
        if let Value::String(s) = self {
            Some(s)
        } else {
            None
        }
    }
    /// The number, if this is a number.
    pub fn as_f64(&self) -> Option<f64> {
        if let Value::Number(n) = self {
            Some(*n)
        } else {
            None
        }
    }
    /// The boolean, if this is a boolean.
    pub fn as_bool(&self) -> Option<bool> {
        if let Value::Bool(b) = self {
            Some(*b)
        } else {
            None
        }
    }
    /// The elements, if this is an array.
    pub fn as_array(&self) -> Option<&Vec<Value>> {
        if let Value::Array(a) = self {
            Some(a)
        } else {
            None
        }
    }
    /// Whether this is an object.
    pub fn is_object(&self) -> bool {
        matches!(self, Value::Object(_))
    }
}

struct P {
    c: Vec<char>,
    i: usize,
    /// A repeated key is an error.
    unique: bool,
}

impl P {
    fn ws(&mut self) {
        while matches!(self.c.get(self.i), Some(' ' | '\t' | '\n' | '\r')) {
            self.i += 1;
        }
    }
    fn lit(&mut self, w: &str, v: Value) -> Result<Value, String> {
        for ch in w.chars() {
            if self.c.get(self.i) != Some(&ch) {
                return Err("bad literal".into());
            }
            self.i += 1;
        }
        Ok(v)
    }
    fn value(&mut self, depth: usize) -> Result<Value, String> {
        if depth > 512 {
            return Err(TOO_DEEP.into());
        }
        match self.c.get(self.i).copied() {
            Some('n') => self.lit("null", Value::Null),
            Some('t') => self.lit("true", Value::Bool(true)),
            Some('f') => self.lit("false", Value::Bool(false)),
            Some('"') => Ok(Value::String(self.string()?)),
            Some('[') => {
                self.i += 1;
                let mut a = Vec::new();
                self.ws();
                if self.c.get(self.i) == Some(&']') {
                    self.i += 1;
                    return Ok(Value::Array(a));
                }
                loop {
                    self.ws();
                    a.push(self.value(depth + 1)?);
                    self.ws();
                    match self.c.get(self.i) {
                        Some(',') => self.i += 1,
                        Some(']') => {
                            self.i += 1;
                            return Ok(Value::Array(a));
                        }
                        _ => return Err("expected , or ]".into()),
                    }
                }
            }
            Some('{') => {
                self.i += 1;
                let mut m: Vec<(String, Value)> = Vec::new();
                // Where each key sits, so a repeated one is found without walking the list.
                let mut at: HashMap<String, usize> = HashMap::new();
                self.ws();
                if self.c.get(self.i) == Some(&'}') {
                    self.i += 1;
                    return Ok(Value::Object(m));
                }
                loop {
                    self.ws();
                    if self.c.get(self.i) != Some(&'"') {
                        return Err("expected key".into());
                    }
                    let k = self.string()?;
                    self.ws();
                    if self.c.get(self.i) != Some(&':') {
                        return Err("expected :".into());
                    }
                    self.i += 1;
                    self.ws();
                    let v = self.value(depth + 1)?;
                    // JS: a repeated key keeps its first position with the last value.
                    match at.entry(k) {
                        Entry::Occupied(_) if self.unique => return Err(REPEATED.into()),
                        Entry::Occupied(e) => m[*e.get()].1 = v,
                        Entry::Vacant(e) => {
                            m.push((e.key().clone(), v));
                            e.insert(m.len() - 1);
                        }
                    }
                    self.ws();
                    match self.c.get(self.i) {
                        Some(',') => self.i += 1,
                        Some('}') => {
                            self.i += 1;
                            return Ok(Value::Object(m));
                        }
                        _ => return Err("expected , or }".into()),
                    }
                }
            }
            Some(c) if c == '-' || c.is_ascii_digit() => self.number(),
            _ => Err("unexpected token".into()),
        }
    }
    fn number(&mut self) -> Result<Value, String> {
        let st = self.i;
        if self.c[self.i] == '-' {
            self.i += 1;
        }
        let digits = |p: &mut P| {
            let s = p.i;
            while p.c.get(p.i).is_some_and(char::is_ascii_digit) {
                p.i += 1;
            }
            p.i - s
        };
        match self.c.get(self.i) {
            Some('0') => self.i += 1,
            Some(c) if c.is_ascii_digit() => {
                digits(self);
            }
            _ => return Err("bad number".into()),
        }
        if self.c.get(self.i) == Some(&'.') {
            self.i += 1;
            if digits(self) == 0 {
                return Err("bad number".into());
            }
        }
        if matches!(self.c.get(self.i), Some('e' | 'E')) {
            self.i += 1;
            if matches!(self.c.get(self.i), Some('+' | '-')) {
                self.i += 1;
            }
            if digits(self) == 0 {
                return Err("bad number".into());
            }
        }
        let t: String = self.c[st..self.i].iter().collect();
        t.parse()
            .map(Value::Number)
            .map_err(|_| "bad number".into())
    }
    fn hex4(&mut self) -> Result<u32, String> {
        let mut v = 0;
        for _ in 0..4 {
            v = v * 16
                + self
                    .c
                    .get(self.i)
                    .and_then(|c| c.to_digit(16))
                    .ok_or("bad escape")?;
            self.i += 1;
        }
        Ok(v)
    }
    fn string(&mut self) -> Result<String, String> {
        self.i += 1;
        let mut o = String::new();
        loop {
            let c = *self.c.get(self.i).ok_or("unterminated string")?;
            self.i += 1;
            match c {
                '"' => return Ok(o),
                '\\' => {
                    let e = *self.c.get(self.i).ok_or("bad escape")?;
                    self.i += 1;
                    match e {
                        '"' => o.push('"'),
                        '\\' => o.push('\\'),
                        '/' => o.push('/'),
                        'b' => o.push('\u{8}'),
                        'f' => o.push('\u{c}'),
                        'n' => o.push('\n'),
                        'r' => o.push('\r'),
                        't' => o.push('\t'),
                        'u' => {
                            let hi = self.hex4()?;
                            if (0xD800..0xDC00).contains(&hi)
                                && self.c.get(self.i) == Some(&'\\')
                                && self.c.get(self.i + 1) == Some(&'u')
                            {
                                let save = self.i;
                                self.i += 2;
                                let lo = self.hex4()?;
                                if (0xDC00..0xE000).contains(&lo) {
                                    o.push(
                                        char::from_u32(
                                            0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00),
                                        )
                                        // A valid surrogate pair always maps to a scalar; the fallback is unreachable.
                                        .unwrap_or('\u{fffd}'),
                                    );
                                    continue;
                                }
                                self.i = save;
                            }
                            // A lone surrogate cannot live in a Rust string.
                            o.push(char::from_u32(hi).unwrap_or('\u{fffd}'));
                        }
                        _ => return Err("bad escape".into()),
                    }
                }
                c if u32::from(c) < 0x20 => return Err("control char in string".into()),
                c => o.push(c),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn many_keys_parse_in_order_and_a_repeat_keeps_its_first_place() {
        // A scan per key would take 2 * 10^10 comparisons here.
        const KEYS: u32 = 200_000;
        let body: Vec<String> = (0..KEYS).map(|i| format!("\"k{i}\":{i}")).collect();
        let text = format!("{{{},\"k0\":-1}}", body.join(","));
        let Ok(Value::Object(m)) = Value::parse(&text) else {
            panic!("an object");
        };
        assert_eq!(m.len(), usize::try_from(KEYS).expect("fits"));
        assert_eq!(m[0], ("k0".to_owned(), Value::Number(-1.0)));
        assert_eq!(m[1], ("k1".to_owned(), Value::Number(1.0)));
    }
}
