// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Parse a /goal checker reply into a verdict (port of `desktop/goal_verdict.ts`). Fail-closed.

use crate::js;
use serde_json::Value;

/// What the checker decided: finished or not, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoalVerdict {
    /// True only when the checker said the goal is met.
    pub done: bool,
    /// Checker's explanation, cut to 240 UTF-16 code units.
    pub reason: String,
}

/// JS `s.slice(0, 240)`: 240 UTF-16 code units. A surrogate pair split by the cut is dropped whole
/// (JS would keep a lone surrogate, which Rust strings cannot hold).
fn slice240(s: &str) -> String {
    let mut units = 0;
    let mut out = String::new();
    for c in s.chars() {
        units += c.len_utf16();
        if units > 240 {
            break;
        }
        out.push(c);
    }
    out
}

/// First match of `/\{[^{}]*"done"[\s\S]*?\}/`.
fn find_json(s: &str) -> Option<&str> {
    let b = s.as_bytes();
    for (i, _) in s.match_indices('{') {
        let run_end = b[i + 1..]
            .iter()
            .position(|&c| c == b'{' || c == b'}')
            .map_or(b.len(), |p| i + 1 + p);
        if !s[i + 1..run_end].contains("\"done\"") {
            continue;
        }
        let p = s[run_end..].find('}')?;
        return Some(&s[i..=run_end + p]);
    }
    None
}

/// JS `String(v)` for a parsed JSON value.
fn js_string(v: &Value) -> String {
    match v {
        Value::Null => String::new(), // callers use `?? ""`; also Array#join maps null to ""
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => js::number_to_string(n.as_f64().unwrap_or(f64::NAN)),
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(js_string).collect::<Vec<_>>().join(","),
        Value::Object(_) => "[object Object]".into(),
    }
}

/// Replace `\uXXXX` escapes of unpaired surrogates with `\ufffd`. JS `JSON.parse` accepts them,
/// `serde_json` does not; without this a cut emoji in `reason` drops a `"done": false` verdict.
fn fix_lone_surrogates(s: &str) -> String {
    fn esc(b: &[u8], i: usize) -> Option<u16> {
        let h = b.get(i..i + 6)?;
        if h[0] != b'\\' || h[1] != b'u' {
            return None;
        }
        u16::from_str_radix(std::str::from_utf8(&h[2..]).ok()?, 16).ok()
    }
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    let mut last = 0;
    while i < b.len() {
        if b[i] != b'\\' {
            i += 1;
            continue;
        }
        match esc(b, i) {
            Some(0xD800..=0xDBFF) if matches!(esc(b, i + 6), Some(0xDC00..=0xDFFF)) => i += 12,
            Some(0xD800..=0xDFFF) => {
                out.push_str(&s[last..i]);
                out.push_str("\\ufffd");
                i += 6;
                last = i;
            }
            _ => i += 2,
        }
    }
    out.push_str(&s[last..]);
    out
}

/// Whole-word (`\b`, ASCII word chars) occurrence of `word` in `t`.
fn has_word(t: &str, word: &str) -> bool {
    let w = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
    t.match_indices(word)
        .any(|(i, m)| !w(t[..i].chars().next_back()) && !w(t[i + m.len()..].chars().next()))
}

/// Parse a checker reply: JSON `{"done": ...}` first, then a keyword heuristic. Unparseable or empty output is not done.
pub fn parse_goal_verdict(out: &str) -> GoalVerdict {
    if let Some(m) = find_json(out)
        && let Ok(Value::Object(o)) = serde_json::from_str::<Value>(m)
            .or_else(|_| serde_json::from_str::<Value>(&fix_lone_surrogates(m)))
    {
        return GoalVerdict {
            done: o.get("done") == Some(&Value::Bool(true)),
            reason: slice240(&o.get("reason").map(js_string).unwrap_or_default()),
        };
    }
    let t = out.to_lowercase();
    if js::trim(&t).is_empty() {
        return GoalVerdict {
            done: false,
            reason: "checker returned nothing (treated as not done)".into(),
        };
    }
    let positive = [
        "passed",
        "success",
        "succeeded",
        "exit code 0",
        "all tests pass",
    ]
    .iter()
    .any(|w| has_word(&t, w));
    let negative = ["not done", "fail", "failed", "error", "still"]
        .iter()
        .any(|w| has_word(&t, w))
        || ('1'..='9').any(|d| has_word(&t, &format!("exit code {d}")));
    GoalVerdict {
        done: positive && !negative,
        reason: slice240(js::trim(out)),
    }
}
