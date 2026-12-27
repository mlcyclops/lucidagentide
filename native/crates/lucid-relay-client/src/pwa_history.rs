// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/collab/pwa_history.ts` (P-REMOTE.16, ADR-0431): serialize and parse the phone's
//! on-device settled history. The caller owns the storage calls.
//!
//! Fail-closed: history is produced only when the host's posture says `cui: false`.
//!
//! `ViewItem` (`collab/pwa_view.ts`) is not ported, so an item is its JSON object.

use lucid_policy::json::Value as Js;
use serde_json::{Map, Value};

use crate::support::js_number;

/// The envelope version.
pub const HISTORY_VERSION: u32 = 1;
/// Cap on the serialized envelope, in UTF-8 bytes.
pub const HISTORY_MAX_BYTES: usize = 1024 * 1024;

/// A stored history. `Debug` prints the number of items, not the transcript.
#[derive(Clone, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "the fields of the TS result")]
pub struct History {
    /// Settled transcript items, oldest first.
    pub items: Vec<Value>,
    /// The highest settled turn the items cover.
    pub since: f64,
}

impl std::fmt::Debug for History {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("History")
            .field("items", &self.items.len())
            .field("since", &self.since)
            .finish()
    }
}

/// A settled transcript entry. Status snapshots are re-sent by the next poll, and a preview image would
/// fill the budget.
fn persistable(item: &Value, since: f64) -> bool {
    !matches!(
        item["kind"].as_str(),
        Some("preview" | "fleet-lanes" | "processes")
    ) && item["seq"]
        .as_f64()
        .is_some_and(|seq| seq.is_finite() && seq <= since)
}

/// A tool item with its code body shed, or `None` when there is nothing to shed. The path and the
/// diffstat stay.
fn shed_code(item: &Value) -> Option<Value> {
    if item["kind"] != "tool" {
        return None;
    }
    let code = item.get("code")?.as_object().filter(|c| c.len() > 1)?;
    let mut out: Map<String, Value> = item
        .as_object()?
        .iter()
        .filter(|(k, _)| *k != "code")
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let path = code.get("path").map(|p| ("path".to_owned(), p.clone()));
    out.insert("code".to_owned(), Value::Object(path.into_iter().collect()));
    Some(Value::Object(out))
}

/// Serialize the master item list, or `None` when nothing may be stored (no `cui: false` posture, no room,
/// nothing settled). The result is at most [`HISTORY_MAX_BYTES`]: code bodies are shed oldest first, then
/// the oldest items are dropped.
#[must_use]
pub fn serialize_history(
    room_id: &str,
    items: &[Value],
    since: f64,
    posture: Option<&Value>,
    saved_at_ms: i64,
) -> Option<String> {
    // A missing or malformed posture, and a host that never said, all mean "treat as CUI".
    if posture?.get("cui")? != &Value::Bool(false) {
        return None;
    }
    if room_id.is_empty() || !since.is_finite() || since <= 0.0 {
        return None;
    }
    let mut kept: Vec<(&Value, String)> = items
        .iter()
        .filter(|it| persistable(it, since))
        .map(|it| (it, it.to_string()))
        .collect();
    let head = format!(
        "{{\"v\":{HISTORY_VERSION},\"roomId\":{},\"since\":{},\"savedAt\":{saved_at_ms},\"items\":[",
        Value::from(room_id),
        js_number(since),
    );
    // Head, the items, a comma per gap and `]}`.
    let mut sum: usize = kept.iter().map(|(_, json)| json.len()).sum();
    let size = |sum: usize, len: usize| head.len() + sum + len.saturating_sub(1) + 2;
    let len = kept.len();
    for (item, json) in &mut kept {
        if size(sum, len) <= HISTORY_MAX_BYTES {
            break;
        }
        if let Some(shed) = shed_code(item) {
            sum -= json.len();
            *json = shed.to_string();
            sum += json.len();
        }
    }
    let mut start = 0;
    while start < len && size(sum, len - start) > HISTORY_MAX_BYTES {
        let end = start + (len - start).div_ceil(8);
        sum -= kept[start..end].iter().map(|(_, j)| j.len()).sum::<usize>();
        start = end;
    }
    let tail = &kept[start..];
    if tail.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(size(sum, tail.len()));
    out.push_str(&head);
    for (i, (_, json)) in tail.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(json);
    }
    out.push_str("]}");
    Some(out)
}

/// The per-kind shape check: every field the renderer reads has its type, so a corrupted entry cannot
/// break the whole transcript.
fn valid_item(item: &Js) -> bool {
    let text = |key: &str| item.get(key).and_then(Js::as_str).is_some();
    match item.get("kind").and_then(Js::as_str) {
        Some("user" | "answer" | "thinking" | "note") => text("text"),
        Some("tool") => {
            text("name")
                && text("detail")
                && item
                    .get("code")
                    .is_none_or(|c| c.get("path").and_then(Js::as_str).is_some())
        }
        Some("subagent") => {
            text("agent") && text("title") && item.get("count").and_then(Js::as_f64).is_some()
        }
        Some("block") => text("reason") && text("severity"),
        Some("lane-error") => text("message"),
        _ => false,
    }
}

/// The value as `serde_json` holds it. A non-finite number becomes `null`, as `JSON.stringify` writes it.
fn convert(value: &Js) -> Value {
    match value {
        Js::Null => Value::Null,
        Js::Bool(b) => Value::Bool(*b),
        Js::Number(n) => js_number(*n),
        Js::String(s) => Value::from(s.as_str()),
        Js::Array(a) => a.iter().map(convert).collect(),
        Js::Object(o) => Value::Object(o.iter().map(|(k, v)| (k.clone(), convert(v))).collect()),
    }
}

/// Parse a stored envelope for `room_id`. `None` for anything malformed (over [`HISTORY_MAX_BYTES`], not
/// JSON, another version or room, a bad cursor): the phone then starts empty and asks for the whole window. An entry of unknown kind, or
/// of the wrong shape, or newer than the cursor, is dropped.
#[must_use]
pub fn parse_history(raw: Option<&str>, room_id: &str) -> Option<History> {
    let raw = raw.filter(|r| !r.is_empty() && r.len() <= HISTORY_MAX_BYTES)?;
    if room_id.is_empty() {
        return None;
    }
    // `JSON.parse` rules: a lone surrogate or a huge number does not reject the whole envelope.
    let envelope = Js::parse(raw).ok()?;
    let version = envelope.get("v").and_then(Js::as_f64)?;
    if version.to_bits() != f64::from(HISTORY_VERSION).to_bits()
        || envelope.get("roomId").and_then(Js::as_str) != Some(room_id)
    {
        return None;
    }
    let entries = envelope.get("items")?.as_array()?;
    let since = envelope
        .get("since")
        .and_then(Js::as_f64)
        .filter(|s| s.is_finite() && *s > 0.0)?;
    let items = entries
        .iter()
        .filter(|it| {
            it.get("seq")
                .and_then(Js::as_f64)
                .is_some_and(|seq| seq.is_finite() && seq <= since)
                && valid_item(it)
        })
        .map(convert)
        .collect();
    Some(History { items, since })
}
