// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Converge Electron `safeStorage`'s `os_crypt` key across port-keyed instances (port of `oscrypt_seed.ts`).
//!
//! Pure: JSON text in, JSON text out. A non-empty file that does not parse is never overwritten.

use serde_json::{Map, Number, Value};

use crate::js_trim;

/// Outcome of a seed or backfill attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeedResult {
    /// The caller should write `content`.
    pub changed: bool,
    /// The full Local State JSON to write, when changed.
    pub content: Option<String>,
    /// Why nothing was written, when not.
    pub reason: Option<String>,
}

fn unchanged(reason: &str) -> SeedResult {
    SeedResult {
        changed: false,
        content: None,
        reason: Some(reason.to_owned()),
    }
}

fn parse_local_state(text: &str) -> Option<Map<String, Value>> {
    let t = js_trim(text);
    if t.is_empty() {
        return None;
    }
    match serde_json::from_str::<Value>(t).ok()? {
        Value::Object(m) => Some(m),
        _ => None,
    }
}

fn os_crypt_section(state: &Map<String, Value>) -> Map<String, Value> {
    match state.get("os_crypt") {
        Some(Value::Object(m)) => m.clone(),
        _ => Map::new(),
    }
}

/// The `os_crypt.encrypted_key` of a Local State JSON text; `None` when absent or unparseable.
pub fn extract_os_crypt_key(text: &str) -> Option<String> {
    let state = parse_local_state(text)?;
    match os_crypt_section(&state).get("encrypted_key") {
        Some(Value::String(k)) if !k.is_empty() => Some(k.clone()),
        _ => None,
    }
}

/// JS array-index key (canonical uint32 below 2^32 - 1): JS orders these first, ascending.
fn index_key(k: &str) -> Option<u32> {
    if k == "0" || (!k.starts_with('0') && !k.is_empty() && k.bytes().all(|b| b.is_ascii_digit())) {
        k.parse::<u32>().ok().filter(|n| *n != u32::MAX)
    } else {
        None
    }
}

/// Rewrites a value the way `JSON.stringify` would see it: integer-valued floats as integers and
/// integer-like object keys first in ascending order.
pub(crate) fn js_shape(v: Value) -> Value {
    match v {
        Value::Array(a) => Value::Array(a.into_iter().map(js_shape).collect()),
        Value::Object(m) => {
            let mut idx: Vec<(u32, String, Value)> = Vec::new();
            let mut rest = Map::new();
            for (k, v) in m {
                let v = js_shape(v);
                match index_key(&k) {
                    Some(n) => idx.push((n, k, v)),
                    None => {
                        rest.insert(k, v);
                    }
                }
            }
            idx.sort_by_key(|(n, _, _)| *n);
            let mut out = Map::new();
            for (_, k, v) in idx {
                out.insert(k, v);
            }
            out.extend(rest);
            Value::Object(out)
        }
        Value::Number(n) if !n.is_i64() && !n.is_u64() => match n.as_f64() {
            Some(f) if f.fract() == 0.0 && f.abs() < 9e15 => {
                Value::Number(Number::from(crate::trunc_i64(f)))
            }
            _ => Value::Number(n),
        },
        other => other,
    }
}

fn with_os_crypt_key(text: &str, encrypted_key: &str) -> SeedResult {
    let t = js_trim(text);
    let base = if t.is_empty() {
        Some(Map::new())
    } else {
        parse_local_state(t)
    };
    let Some(mut base) = base else {
        return unchanged(
            "existing Local State is not a parseable JSON object; refusing to overwrite",
        );
    };
    let mut os_crypt = os_crypt_section(&base);
    if os_crypt.get("encrypted_key").and_then(Value::as_str) == Some(encrypted_key) {
        return unchanged("key already matches");
    }
    os_crypt.insert(
        "encrypted_key".into(),
        Value::String(encrypted_key.to_owned()),
    );
    base.insert("os_crypt".into(), Value::Object(os_crypt));
    let content =
        serde_json::to_string(&js_shape(Value::Object(base))).expect("a JSON value serializes");
    SeedResult {
        changed: true,
        content: Some(content),
        reason: None,
    }
}

/// Pre-ready: make a port-suffixed instance use the canonical install's key. A divergent instance key is replaced.
pub fn seed_instance_from_canonical(canonical_text: &str, instance_text: &str) -> SeedResult {
    match extract_os_crypt_key(canonical_text) {
        Some(key) => with_os_crypt_key(instance_text, &key),
        None => unchanged("canonical Local State has no os_crypt key yet"),
    }
}

/// Post-ready: adopt this instance's key as canonical when the canonical file has none.
pub fn backfill_canonical_from_instance(canonical_text: &str, instance_text: &str) -> SeedResult {
    if extract_os_crypt_key(canonical_text).is_some() {
        return unchanged("canonical already has a key");
    }
    match extract_os_crypt_key(instance_text) {
        Some(key) => with_os_crypt_key(canonical_text, &key),
        None => unchanged("instance has no os_crypt key to backfill"),
    }
}
