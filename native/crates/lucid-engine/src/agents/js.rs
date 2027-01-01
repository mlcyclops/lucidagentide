// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! JSON as JavaScript reads and writes it. Agent specs are files both engines write and digests both compute, so the
//! order of an object's keys and the text of a number have to be the same.

use std::io;

use lucid_session::util::{js_num, js_string};
use serde::Serialize as _;
use serde_json::ser::{Formatter, PrettyFormatter, Serializer};
use serde_json::{Map, Value};

/// `JSON.parse(text)`: index keys first and in number order, as a JavaScript object keeps them, and every number a
/// double.
pub(super) fn parse(bytes: &[u8]) -> Result<Value, lucid_base::json::Error> {
    // What `readFileSync(file, "utf8")` and `req.json()` make of bytes that are no UTF-8.
    let text = String::from_utf8_lossy(bytes);
    lucid_base::json::parse(&text).map(as_javascript)
}

/// The largest whole number a double holds with all below it.
const SAFE: u64 = 1 << 53;

fn index(key: &str) -> Option<u32> {
    let digits = !key.is_empty() && key.bytes().all(|b| b.is_ascii_digit());
    if !digits || (key.len() > 1 && key.starts_with('0')) {
        return None;
    }
    key.parse().ok().filter(|n| *n < u32::MAX)
}

fn as_javascript(value: Value) -> Value {
    match value {
        Value::Number(n) if !n.is_f64() && n.as_i64().is_none_or(|i| i.unsigned_abs() > SAFE) => {
            n.as_f64().map_or(Value::Null, Value::from)
        }
        Value::Array(items) => Value::Array(items.into_iter().map(as_javascript).collect()),
        Value::Object(map) => {
            let mut entries: Vec<(String, Value)> = map.into_iter().collect();
            if entries.iter().any(|(k, _)| index(k).is_some()) {
                // Stable, so the other keys keep their order.
                entries.sort_by_key(|(k, _)| index(k).map_or((1, 0), |n| (0, n)));
            }
            Value::Object(
                entries
                    .into_iter()
                    .map(|(k, v)| (k, as_javascript(v)))
                    .collect(),
            )
        }
        other => other,
    }
}

/// `JSON.stringify(value)`.
pub(super) fn compact(value: &Value) -> Vec<u8> {
    crate::usage::js::stringify(value)
}

struct Pretty(PrettyFormatter<'static>);

impl Formatter for Pretty {
    fn write_f64<W: ?Sized + io::Write>(&mut self, out: &mut W, value: f64) -> io::Result<()> {
        out.write_all(js_num(value).as_bytes())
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

/// `JSON.stringify(value, null, 2)`.
pub(super) fn pretty(value: &Value) -> String {
    let mut out = Vec::with_capacity(1024);
    value
        .serialize(&mut Serializer::with_formatter(
            &mut out,
            Pretty(PrettyFormatter::new()),
        ))
        .expect("a Value serializes into memory");
    String::from_utf8(out).expect("JSON is UTF-8")
}

/// A value as the engine writes it into a text file: pretty, with a line end.
pub(super) fn file(value: &Value) -> String {
    let mut text = pretty(value);
    text.push('\n');
    text
}

/// `canonicalJson` of `harness/agent/portable.ts`: keys in the order of `Array.prototype.sort`.
pub(super) fn canonical(value: &Value, out: &mut Vec<u8>) {
    match value {
        Value::Array(items) => {
            out.push(b'[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                canonical(item, out);
            }
            out.push(b']');
        }
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
            out.push(b'{');
            for (i, key) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                out.extend(compact(&Value::from(key.as_str())));
                out.push(b':');
                canonical(&map[key.as_str()], out);
            }
            out.push(b'}');
        }
        other => out.extend(compact(other)),
    }
}

/// `value.key` of an object; anything else has none of the names asked for here.
pub(super) fn get<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    value.as_object().and_then(|m| m.get(key))
}

/// The string at `key`.
pub(super) fn str_at<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    get(value, key).and_then(Value::as_str)
}

/// The array at `key`, empty when there is none.
pub(super) fn list<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    get(value, key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// The text of `${value.key}` when the value is truthy.
pub(super) fn text_at(value: &Value, key: &str) -> Option<String> {
    get(value, key)
        .filter(|v| crate::local::truthy(Some(v)))
        .map(js_string)
}

/// The members of an object, empty for anything else.
pub(super) fn entries(value: Option<&Value>) -> impl Iterator<Item = (&str, &Value)> {
    value
        .and_then(Value::as_object)
        .map(Map::iter)
        .into_iter()
        .flatten()
        .map(|(k, v)| (k.as_str(), v))
}
