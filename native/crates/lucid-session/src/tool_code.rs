// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/tool_code.ts`: authored code carried by tool previews.
use crate::util::{is_js_ws, js_string, slice_utf16};
use serde_json::Value;

/// Default cap, in UTF-16 units, for [`tool_code`].
pub const TOOL_CODE_CAP: usize = 64 * 1024;

/// Code authored by a tool call.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct ToolCode {
    /// Resolved target path.
    pub path: String,
    /// Whole-file content for a write.
    pub content: Option<String>,
    /// Replaced text for an edit.
    pub old_text: Option<String>,
    /// Replacement text for an edit.
    pub new_text: Option<String>,
    /// Patch body for a patch-style edit.
    pub patch: Option<String>,
}

const REPLACEMENT_KEYS: [(&str, &str); 3] = [
    ("old_string", "new_string"),
    ("old_text", "new_text"),
    ("oldText", "newText"),
];

fn replacement(input: &Value) -> Option<(String, String)> {
    for (ok, nk) in REPLACEMENT_KEYS {
        let o = input.get(ok).and_then(Value::as_str);
        let n = input.get(nk).and_then(Value::as_str);
        if o.is_some() || n.is_some() {
            return Some((o.unwrap_or("").to_string(), n.unwrap_or("").to_string()));
        }
    }
    None
}

/// Case-insensitive `/\bedit\b/`.
fn has_word_edit(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    let b = lower.as_bytes();
    let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    lower
        .match_indices("edit")
        .any(|(i, _)| (i == 0 || !word(b[i - 1])) && (i + 4 >= b.len() || !word(b[i + 4])))
}

fn is_begin_patch(s: &str) -> bool {
    let rest = s.strip_prefix("*** Begin Patch");
    matches!(rest, Some(r) if r.starts_with('\n') || r.starts_with("\r\n"))
}

/// Authored code carried by a tool call preview, or `None` when it carries none.
#[expect(
    clippy::too_many_lines,
    reason = "line-for-line port of tool_code.ts; splitting obscures parity"
)]
pub fn tool_code(u: &Value, resolve_path: &dyn Fn(&str) -> String, cap: usize) -> Option<ToolCode> {
    let raw = match u.get("rawInput") {
        Some(v) if !v.is_null() => v,
        _ => u.get("input").unwrap_or(&Value::Null),
    };
    if !raw.is_object() {
        return None; // arrays have none of the keys read below
    }
    let input = raw;
    let raw_path = input
        .get("path")
        .and_then(Value::as_str)
        .or_else(|| input.get("file_path").and_then(Value::as_str))
        .unwrap_or("");
    let path = resolve_path(raw_path);
    let clip = |t: &str| slice_utf16(t, cap).to_string();
    let only_path = |path: String| ToolCode {
        path,
        ..Default::default()
    };

    if let Some(c) = input.get("content").and_then(Value::as_str) {
        return Some(ToolCode {
            path,
            content: Some(clip(c)),
            ..Default::default()
        });
    }
    if let Some((o, n)) = replacement(input) {
        return Some(ToolCode {
            path,
            old_text: Some(clip(&o)),
            new_text: Some(clip(&n)),
            ..Default::default()
        });
    }
    if let Some(Value::Array(all)) = input.get("edits") {
        let edits: Vec<&Value> = all
            .iter()
            .filter(|e| e.is_object() || e.is_array())
            .collect();
        let diff_of = |e: &Value| e.get("diff").and_then(Value::as_str).map(str::to_string);
        let op_of = |e: &Value| e.get("op").and_then(Value::as_str).map(str::to_string);
        if edits.len() == 1
            && op_of(edits[0]).as_deref() == Some("create")
            && let Some(d) = diff_of(edits[0])
        {
            return Some(ToolCode {
                path,
                content: Some(clip(&d)),
                ..Default::default()
            });
        }
        let mut patches: Vec<String> = Vec::new();
        for e in &edits {
            let Some(d) = diff_of(e) else { continue };
            if op_of(e).as_deref() != Some("create") {
                patches.push(d);
                continue;
            }
            let mut lines: Vec<&str> = d.split('\n').collect();
            if lines.last() == Some(&"") {
                lines.pop();
            }
            patches.push(
                lines
                    .iter()
                    .map(|l| format!("+{l}"))
                    .collect::<Vec<_>>()
                    .join("\n"),
            );
        }
        if !patches.is_empty() {
            return Some(ToolCode {
                path,
                patch: Some(clip(&patches.join("\n"))),
                ..Default::default()
            });
        }
        let pairs: Vec<(String, String)> = edits.iter().filter_map(|e| replacement(e)).collect();
        if !pairs.is_empty() {
            let olds: Vec<&str> = pairs.iter().map(|p| p.0.as_str()).collect();
            let news: Vec<&str> = pairs.iter().map(|p| p.1.as_str()).collect();
            return Some(ToolCode {
                path,
                old_text: Some(clip(&olds.join("\n"))),
                new_text: Some(clip(&news.join("\n"))),
                ..Default::default()
            });
        }
        if edits.iter().any(|e| {
            matches!(op_of(e).as_deref(), Some("create" | "delete" | "update"))
                || e.get("rename").is_some_and(Value::is_string)
        }) {
            return Some(only_path(path));
        }
    }
    if let Some(patch) = input.get("input").and_then(Value::as_str) {
        let kind = u.get("kind").and_then(Value::as_str);
        let title = match u.get("title") {
            None | Some(Value::Null) => String::new(),
            Some(t) => js_string(t),
        };
        let trimmed = patch.trim_end_matches(is_js_ws);
        if kind == Some("edit")
            || has_word_edit(&title)
            || (kind == Some("other")
                && is_begin_patch(patch)
                && trimmed.ends_with("*** End Patch"))
        {
            return Some(ToolCode {
                path,
                patch: Some(clip(patch)),
                ..Default::default()
            });
        }
    }
    None
}
