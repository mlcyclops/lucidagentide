// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/tool_failure.ts`: honest chip text for a failed or rejected tool call.
use crate::util::{collapse_ws, is_js_ws, js_trim, slice_utf16};
use serde_json::Value;

/// Chip outcome for a failed or rejected tool call.
#[derive(Debug, PartialEq)]
pub struct ToolFailure {
    /// True when the tool ran and failed, false when it never ran.
    pub did_run: bool,
    /// Human-readable reason shown on the chip.
    pub reason: String,
}

fn str_of(v: Option<&Value>) -> &str {
    v.and_then(Value::as_str).unwrap_or("")
}

fn is_record(v: &Value) -> bool {
    v.is_object() || v.is_array()
}

fn message_parts(u: &Value) -> Vec<String> {
    let mut parts = Vec::new();
    if !is_record(u) {
        return parts;
    }
    if let Some(Value::Array(content)) = u.get("content") {
        for c in content {
            if !is_record(c) {
                continue;
            }
            let nested = match c.get("content") {
                Some(n) if is_record(n) => str_of(n.get("text")),
                _ => "",
            };
            let direct = str_of(c.get("text"));
            let t = if direct.is_empty() { nested } else { direct };
            if !t.is_empty() {
                parts.push(t.to_string());
            }
        }
    }
    match u.get("rawOutput") {
        Some(Value::String(s)) => parts.push(s.clone()),
        Some(ro) if is_record(ro) => {
            if let Some(e) = ro.get("error").and_then(Value::as_str) {
                parts.push(e.to_string());
            }
        }
        _ => {}
    }
    for k in ["message", "error", "reason"] {
        let v = str_of(u.get(k));
        if !v.is_empty() {
            parts.push(v.to_string());
        }
    }
    parts
}

/// One-line failure message, whitespace collapsed, capped at 160 UTF-16 units.
pub fn tool_failure_message(u: &Value) -> String {
    let joined = message_parts(u).join(" ");
    slice_utf16(js_trim(&collapse_ws(&joined)), 160).to_string()
}

/// Multi-line failure detail, trailing whitespace trimmed per line, capped at 2000 UTF-16 units.
pub fn tool_failure_detail(u: &Value) -> String {
    let joined = message_parts(u)
        .join("\n")
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let lines: Vec<&str> = joined
        .split('\n')
        .map(|l| l.trim_end_matches(is_js_ws))
        .collect();
    slice_utf16(js_trim(&lines.join("\n")), 2000).to_string()
}

/// The command the failed tool call ran, capped at 400 UTF-16 units, or empty.
pub fn tool_failure_command(u: &Value) -> String {
    if !is_record(u) {
        return String::new();
    }
    let empty = Value::Null;
    let ri = match (u.get("rawInput"), u.get("input")) {
        (Some(r), _) if is_record(r) => r,
        (_, Some(i)) if is_record(i) => i,
        _ => &empty,
    };
    for k in ["command", "cmd", "script", "code", "source", "input"] {
        let v = js_trim(str_of(ri.get(k)));
        if !v.is_empty() {
            return slice_utf16(v, 400).to_string();
        }
    }
    let title = js_trim(str_of(u.get("title")));
    if let Some(rest) = title.strip_prefix("$ ") {
        return slice_utf16(js_trim(rest), 400).to_string();
    }
    String::new()
}

/// Whether the tool ran, plus the chip reason text.
pub fn tool_failure_reason(u: &Value) -> ToolFailure {
    let did_run = is_record(u) && u.get("status").and_then(Value::as_str) == Some("failed");
    let msg = tool_failure_message(u);
    let label = if did_run {
        "tool failed"
    } else {
        "tool did not run"
    };
    ToolFailure {
        did_run,
        reason: if msg.is_empty() {
            label.to_string()
        } else {
            format!("{label}: {msg}")
        },
    }
}
