// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/tool_input.ts`: "the command used" for a tool call that authored no code.
use crate::util::{js_trim, slice_utf16};
use serde_json::{Map, Value};

/// Default cap, in UTF-16 units, for [`tool_input`].
pub const TOOL_INPUT_CAP: usize = 4 * 1024;

const CODE_KEYS: [&str; 6] = [
    "content", "edits", "old_text", "new_text", "oldText", "newText",
];
const LEAD_KEYS: [&str; 6] = ["command", "cmd", "query", "pattern", "url", "expression"];

/// `u.rawInput ?? u.input`.
fn raw_of(u: &Value) -> &Value {
    match u.get("rawInput") {
        Some(v) if !v.is_null() => v,
        _ => u.get("input").unwrap_or(&Value::Null),
    }
}

fn truthy_obj(v: &Value) -> bool {
    v.is_object() || v.is_array()
}

/// The command used by a tool call that authored no code, capped at `cap` UTF-16 units.
pub fn tool_input(u: &Value, cap: usize) -> Option<String> {
    let raw = raw_of(u);
    if let Some(s) = raw.as_str() {
        let t = slice_utf16(js_trim(s), cap);
        return (!t.is_empty()).then(|| t.to_string());
    }
    if !truthy_obj(raw) {
        return None;
    }
    if let Some(ri) = raw.as_object() {
        for k in LEAD_KEYS {
            if let Some(v) = ri
                .get(k)
                .and_then(Value::as_str)
                .filter(|v| !js_trim(v).is_empty())
            {
                let scope = match ri.get("paths") {
                    Some(Value::Array(p)) => p
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(", "),
                    _ => ri
                        .get("path")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                };
                let s = if scope.is_empty() {
                    js_trim(v).to_string()
                } else {
                    format!("{}\n  in: {scope}", js_trim(v))
                };
                return Some(slice_utf16(&s, cap).to_string());
            }
        }
        let mut stripped = Map::new();
        for (k, v) in ri {
            if CODE_KEYS.contains(&k.as_str()) || v.is_null() || v.as_str() == Some("") {
                continue;
            }
            stripped.insert(k.clone(), v.clone());
        }
        if stripped.is_empty() {
            return None;
        }
        let s = serde_json::to_string_pretty(&Value::Object(stripped)).ok()?;
        return Some(slice_utf16(&s, cap).to_string());
    }
    // An array rawInput: Object.entries gives index keys; none are code keys, empty/null ones are dropped.
    let arr = raw.as_array()?;
    let mut stripped = Map::new();
    for (i, v) in arr.iter().enumerate() {
        if v.is_null() || v.as_str() == Some("") {
            continue;
        }
        stripped.insert(i.to_string(), v.clone());
    }
    if stripped.is_empty() {
        return None;
    }
    let s = serde_json::to_string_pretty(&Value::Object(stripped)).ok()?;
    Some(slice_utf16(&s, cap).to_string())
}

/// The trimmed `i` intent field of the tool input, capped at 160 UTF-16 units.
pub fn tool_intent(u: &Value) -> Option<String> {
    let i = raw_of(u).as_object()?.get("i")?.as_str()?;
    let t = js_trim(i);
    (!t.is_empty()).then(|| slice_utf16(t, 160).to_string())
}
