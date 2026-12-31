// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The portable history file of `desktop/session_transfer.ts` (`lucid-history/1`): its canonical JSON, a transcript
//! as one of its sessions, the strict check of a file that comes in, and a session of it written as a transcript.
//! Sessions are [`Value`]s, checked field by field, so that what is hashed is what was read.

use std::borrow::Cow;
use std::collections::HashSet;
use std::fmt::Write as _;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use lucid_features::ask_lucid_screen::redact_secrets;
use lucid_session::subagent_activity::date_parse;
use lucid_session::util::{js_num, js_string, js_trim, slice_utf16};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use super::text::{
    IMPORTED_SESSION_TYPE, canonical_model_id, is_ask_lucid_prompt, is_ingest_prompt, parse_row,
    shown_user_text, typed_text,
};
use crate::usage::js;

pub(super) const HISTORY_FORMAT: &str = "lucid-history/1";
/// Larger than any real project history; bigger files are refused both ways.
pub(super) const MAX_HISTORY_BYTES: usize = 64 * 1024 * 1024;
/// A tool result longer than this, in UTF-16 units, keeps its head and says how much was cut.
const MAX_TOOL_RESULT_CHARS: usize = 64 * 1024;
const MAX_IMAGE_BYTES: usize = 2 * 1024 * 1024;
const MAX_SESSION_IMAGE_BYTES: usize = 16 * 1024 * 1024;
const MAX_MARKING_CHARS: usize = 200;
/// The last millisecond of the year 9999: a later time would not be written with four digits.
const MAX_TIME: f64 = 253_402_300_799_999.0;
const EPOCH: &str = "1970-01-01T00:00:00.000Z";
/// The `api` of an imported assistant turn: that of no provider.
const IMPORTED_API: &str = "lucid-history-import";
const IMAGE_OMITTED: &str = "[image not included in this history export]";
/// Half a character (`\ud800` to `\udfff`, which `JSON.parse` takes and a Rust string cannot hold) is carried as
/// the private-use character this far above it, and written back as it was.
const HALF_BASE: u32 = 0x10_f800 - 0xd800;

// ── canonical JSON ──────────────────────────────────────────────────────────

/// How [`write`] writes.
#[derive(Debug, Clone, Copy)]
pub(super) struct Style {
    /// Keys sorted at every level.
    pub(super) sorted: bool,
    /// Every character past `~` as `\uXXXX`.
    pub(super) ascii: bool,
    pub(super) indented: bool,
}

/// What a session is hashed as.
pub(super) const CANONICAL: Style = Style {
    sorted: true,
    ascii: true,
    indented: false,
};

/// The half a marker stands for.
fn half_of(c: char) -> Option<u32> {
    (u32::from(c) >= 0x10_f800).then(|| u32::from(c) - HALF_BASE)
}

/// Writes `\uXXXX`. Writing into a string cannot fail.
fn escape(out: &mut String, unit: u32) {
    let _ = write!(out, "\\u{unit:04x}");
}

fn write_string(out: &mut String, s: &str, style: Style) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{c}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            c if c < ' ' => escape(out, u32::from(c)),
            c => {
                if let Some(half) = half_of(c) {
                    escape(out, half);
                } else if style.ascii && c >= '\u{7f}' {
                    for unit in c.encode_utf16(&mut [0; 2]) {
                        escape(out, u32::from(*unit));
                    }
                } else {
                    out.push(c);
                }
            }
        }
    }
    out.push('"');
}

/// The number a key is, when `JavaScript` lists it before the others.
fn index_key(key: &str) -> Option<u32> {
    let plain = key == "0" || !key.starts_with('0');
    let digits = !key.is_empty() && key.bytes().all(|b| b.is_ascii_digit());
    key.parse()
        .ok()
        .filter(|n| plain && digits && *n < u32::MAX)
}

/// The entries in the order `JSON.stringify` writes an object built from them.
fn ordered(map: &Map<String, Value>, style: Style) -> Vec<(&String, &Value)> {
    let mut all: Vec<_> = map.iter().collect();
    if style.sorted {
        all.sort_by(|a, b| a.0.encode_utf16().cmp(b.0.encode_utf16()));
    }
    // Stable: the other keys keep their order.
    all.sort_by_key(|(k, _)| index_key(k).map_or((true, 0), |n| (false, n)));
    all
}

fn write_value(out: &mut String, value: &Value, style: Style, depth: usize) {
    let line = |out: &mut String, depth: usize| {
        if style.indented {
            out.push('\n');
            out.extend(std::iter::repeat_n(' ', 2 * depth));
        }
    };
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => out.push_str(&js_num(n.as_f64().unwrap_or_default())),
        Value::String(s) => write_string(out, s, style),
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                line(out, depth + 1);
                write_value(out, item, style, depth + 1);
            }
            if !items.is_empty() {
                line(out, depth);
            }
            out.push(']');
        }
        Value::Object(map) => {
            out.push('{');
            for (i, (key, item)) in ordered(map, style).into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                line(out, depth + 1);
                write_string(out, key, style);
                out.push_str(if style.indented { ": " } else { ":" });
                write_value(out, item, style, depth + 1);
            }
            if !map.is_empty() {
                line(out, depth);
            }
            out.push('}');
        }
    }
}

/// `value` as JSON text.
pub(super) fn write(value: &Value, style: Style) -> String {
    let mut out = String::new();
    write_value(&mut out, value, style, 0);
    out
}

pub(super) fn sha256(text: &str) -> String {
    let mut hex = String::with_capacity(64);
    for byte in Sha256::digest(text.as_bytes()) {
        // Writing into a string cannot fail.
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

/// The code unit of the `\uXXXX` escape at byte `at`.
fn unit_at(bytes: &[u8], at: usize) -> Option<u32> {
    let hex = bytes.get(at..at + 6)?.strip_prefix(br"\u")?;
    hex.iter()
        .try_fold(0, |unit, &c| Some(unit * 16 + char::from(c).to_digit(16)?))
}

/// `text` with every escaped half character written as its marker.
fn mark_halves(text: &str) -> Cow<'_, str> {
    let bytes = text.as_bytes();
    let (mut at, mut kept, mut out) = (0, 0, String::new());
    while let Some(found) = text[at..].find('\\') {
        at += found;
        let low = |u: Option<u32>| u.is_some_and(|u| (0xdc00..0xe000).contains(&u));
        match unit_at(bytes, at) {
            Some(0xd800..0xdc00) if low(unit_at(bytes, at + 6)) => at += 12,
            Some(unit @ 0xd800..0xe000) => {
                out.push_str(&text[kept..at]);
                let marker =
                    char::from_u32(unit + HALF_BASE).unwrap_or(char::REPLACEMENT_CHARACTER);
                for pair in marker.encode_utf16(&mut [0; 2]) {
                    escape(&mut out, u32::from(*pair));
                }
                at += 6;
                kept = at;
            }
            Some(_) => at += 6,
            // Any other escape: the character after the backslash is not the start of one.
            None => at = (at + 2).min(bytes.len()),
        }
        while !text.is_char_boundary(at) {
            at += 1;
        }
    }
    if kept == 0 {
        return Cow::Borrowed(text);
    }
    out.push_str(&text[kept..]);
    Cow::Owned(out)
}

/// `JSON.parse`, half characters kept.
pub(super) fn parse(text: &str) -> Option<Value> {
    lucid_base::json::parse(&mark_halves(text)).ok()
}

/// [`parse`] for what a transcript holds: a value that cannot be held is left out alone ([`parse_row`]).
fn parse_held(text: &str) -> Option<(Value, bool)> {
    parse_row(&mark_halves(text)).ok()
}

/// A text as the scanner is handed it: a marker is a broken character to it.
pub(super) fn unmarked(text: &str) -> Cow<'_, str> {
    if text.chars().any(|c| half_of(c).is_some()) {
        Cow::Owned(
            text.chars()
                .map(|c| half_of(c).map_or(c, |_| char::REPLACEMENT_CHARACTER))
                .collect(),
        )
    } else {
        Cow::Borrowed(text)
    }
}

// ── text that leaves the machine ────────────────────────────────────────────

/// CRLF and CR become LF; every other control except tab and newline is removed.
pub(super) fn clean_text(s: &str) -> String {
    s.replace("\r\n", "\n")
        .replace('\r', "\n")
        .chars()
        .filter(|&c| c == '\t' || c == '\n' || !c.is_control())
        .collect()
}

/// The user's home folder as `~`, never inside a longer folder name (`homeScrubber`).
fn scrub_home(text: &str, home: &str) -> String {
    let home = home.trim_end_matches(['/', '\\']);
    if home.encode_utf16().count() < 3 {
        return text.to_owned();
    }
    let mut spellings = vec![
        home.to_owned(),
        home.replace('\\', "/"),
        home.replace('\\', "\\\\"),
        home.replace('/', "\\"),
    ];
    spellings.sort_by_key(|s| std::cmp::Reverse(s.len()));
    spellings.dedup();
    let fold = |s: &str| {
        // A folder there is the same one in any case.
        if cfg!(windows) {
            // The same number of bytes, so a place in one is a place in the other.
            s.to_ascii_lowercase()
        } else {
            s.to_owned()
        }
    };
    let (hay, needles) = (fold(text), spellings.iter().map(|s| fold(s)));
    let needles: Vec<String> = needles.collect();
    let mut out = String::with_capacity(text.len());
    let (mut at, mut kept) = (0, 0);
    while at < hay.len() {
        let found = needles.iter().find(|n| {
            hay.as_bytes()[at..].starts_with(n.as_bytes())
                && !hay
                    .as_bytes()
                    .get(at + n.len())
                    .is_some_and(|&b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        });
        match found {
            Some(n) => {
                out.push_str(&text[kept..at]);
                out.push('~');
                at += n.len();
                kept = at;
            }
            None => at += 1,
        }
    }
    out.push_str(&text[kept..]);
    out
}

/// What every exported text goes through: controls stripped, the home folder hidden, key-shaped values redacted.
#[derive(Debug, Clone)]
pub(super) struct Sanitizer {
    pub(super) home: String,
}

impl Sanitizer {
    pub(super) fn apply(&self, s: &str) -> String {
        redact_secrets(&scrub_home(&clean_text(s), &self.home))
    }

    fn json(&self, value: &Value) -> Value {
        match value {
            Value::String(s) => Value::String(self.apply(s)),
            Value::Array(items) => Value::Array(items.iter().map(|x| self.json(x)).collect()),
            Value::Object(map) => Value::Object(
                map.iter()
                    .map(|(k, x)| (self.apply(k), self.json(x)))
                    .collect(),
            ),
            other => other.clone(),
        }
    }
}

// ── a transcript as a session of the file ───────────────────────────────────

/// `new Date(ms).toISOString()` for a time the file can hold.
fn iso_of(ms: f64) -> Option<String> {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::as_conversions,
        reason = "in range, and a date drops the fraction"
    )]
    (ms.is_finite() && (0.0..=MAX_TIME).contains(&ms)).then(|| js::iso(ms.trunc() as i64))
}

/// `iso(v, fallback)`.
pub(super) fn iso(value: &Value, fallback: &str) -> String {
    let ms = match value {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => date_parse(s),
        _ => None,
    };
    ms.and_then(iso_of).unwrap_or_else(|| fallback.to_owned())
}

/// The decoded size of an image the file may hold.
fn image_size(mime: &str, data: &str) -> Option<usize> {
    if !["image/png", "image/jpeg", "image/webp"].contains(&mime) || !data.len().is_multiple_of(4) {
        return None;
    }
    let padding = data.len() - data.trim_end_matches('=').len();
    let body = &data.as_bytes()[..data.len() - padding];
    let base64 = |b: &u8| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/');
    if padding > 2 || !body.iter().all(base64) {
        return None;
    }
    let size = data.len() / 4 * 3 - padding;
    if !(12..=MAX_IMAGE_BYTES).contains(&size) {
        return None;
    }
    let head = STANDARD.decode(data.get(..16)?).ok()?;
    let right = match mime {
        "image/png" => head.starts_with(&[0x89, 0x50, 0x4e, 0x47]),
        "image/jpeg" => head.starts_with(&[0xff, 0xd8, 0xff]),
        _ => head.starts_with(b"RIFF") && head.get(8..12) == Some(b"WEBP"),
    };
    right.then_some(size)
}

fn text_of(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn truncated(text: String) -> String {
    let length = text.encode_utf16().count();
    if length <= MAX_TOOL_RESULT_CHARS {
        return text;
    }
    format!(
        "{}\n[truncated by the LUCID history export: {MAX_TOOL_RESULT_CHARS} of {length} characters kept]",
        slice_utf16(&text, MAX_TOOL_RESULT_CHARS)
    )
}

/// Whether a file carries the images, which the user turns on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Pictures {
    Kept,
    Left,
}

impl From<bool> for Pictures {
    fn from(include: bool) -> Self {
        if include { Self::Kept } else { Self::Left }
    }
}

/// The images of one session, up to its cap.
struct Images {
    pictures: Pictures,
    bytes: usize,
}

impl Images {
    fn part(&mut self, part: &Value) -> Value {
        let (mime, data) = (text_of(&part["mimeType"]), text_of(&part["data"]));
        let fits = image_size(mime, data).filter(|size| {
            self.pictures == Pictures::Kept && self.bytes + size <= MAX_SESSION_IMAGE_BYTES
        });
        match fits {
            Some(size) => {
                self.bytes += size;
                json!({ "type": "image", "mime": mime, "data": data })
            }
            None => json!({ "type": "omitted", "what": "image" }),
        }
    }
}

/// Whether `part` is a text block.
fn is_said(part: &Value) -> bool {
    part["type"] == "text" && part["text"].is_string()
}

/// The parts of a user turn, without the blocks LUCID put in front of its text.
fn user_parts(items: &[Value], images: &mut Images, f: &Sanitizer) -> Vec<Value> {
    let mut parts = Vec::new();
    for p in items.iter().filter(|p| p.is_object()) {
        if is_said(p) {
            let text = f.apply(shown_user_text(text_of(&p["text"])).0);
            if !js_trim(&text).is_empty() {
                parts.push(json!({ "type": "text", "text": text }));
            }
        } else if p["type"] == "image" {
            parts.push(images.part(p));
        }
    }
    parts
}

/// The parts of an assistant turn: what it said, thought and called.
fn assistant_parts(items: &[Value], f: &Sanitizer) -> Vec<Value> {
    let mut parts = Vec::new();
    for p in items.iter().filter(|p| p.is_object()) {
        let said = if is_said(p) {
            Some(("text", "text"))
        } else if p["type"] == "thinking" && p["thinking"].is_string() {
            Some(("thinking", "thinking"))
        } else {
            None
        };
        if let Some((kind, field)) = said {
            let text = f.apply(text_of(&p[field]));
            if !js_trim(&text).is_empty() {
                parts.push(json!({ "type": kind, "text": text }));
            }
        } else if p["type"] == "toolCall" {
            let args = match &p["arguments"] {
                args @ Value::Object(_) => f.json(args),
                _ => json!({}),
            };
            let style = Style {
                sorted: true,
                ascii: false,
                indented: false,
            };
            let call = clean_text(text_of(&p["id"]));
            parts.push(json!({
                "type": "tool_call",
                "id": slice_utf16(&call, 256),
                "name": f.apply(text_of(&p["name"])),
                "arguments": write(&args, style),
            }));
        }
    }
    parts
}

/// The result of a tool call, with its text joined and cut to the cap.
fn result_message(
    m: &Value,
    at: &str,
    items: &[Value],
    images: &mut Images,
    f: &Sanitizer,
) -> Value {
    let text: Vec<&str> = items
        .iter()
        .filter(|p| is_said(p))
        .map(|p| text_of(&p["text"]))
        .collect();
    let text = text.join("\n");
    let mut parts = Vec::new();
    if !text.is_empty() {
        parts.push(json!({ "type": "text", "text": truncated(f.apply(&text)) }));
    }
    for p in items.iter().filter(|p| p["type"] == "image") {
        parts.push(images.part(p));
    }
    let call = clean_text(text_of(&m["toolCallId"]));
    json!({
        "role": "tool_result",
        "at": at,
        "tool_call_id": slice_utf16(&call, 256),
        "tool_name": f.apply(text_of(&m["toolName"])),
        "is_error": m["isError"] == true,
        "parts": parts,
    })
}

/// What a transcript gives an export.
pub(super) struct Picked {
    pub(super) session: Value,
    /// An extraction or Ask Lucid session, which a project export leaves out.
    pub(super) throwaway: bool,
    /// A value of it could not be held and was replaced.
    pub(super) cut: bool,
}

/// `sessionToHistory`; `None` without a message to export. A line that is no JSON is skipped.
pub(super) fn session_of(
    content: &str,
    fallback_id: &str,
    pictures: Pictures,
    f: &Sanitizer,
) -> Option<Picked> {
    let mut header = None;
    let mut rows = Vec::new();
    let mut cut = false;
    for line in content.split('\n').filter(|l| !js_trim(l).is_empty()) {
        let Some((row @ Value::Object(_), left_out)) = parse_held(line) else {
            continue;
        };
        cut |= left_out;
        if row["type"] == "session" && header.is_none() {
            header = Some(row);
        } else {
            rows.push(row);
        }
    }
    let header = header.unwrap_or(Value::Null);
    let id = clean_text(text_of(&header["id"]));
    let id = if id.is_empty() {
        fallback_id.to_owned()
    } else {
        id
    };
    let created_at = iso(&header["timestamp"], EPOCH);
    let (mut model, mut title) = (String::new(), String::new());
    let mut first_user: Option<String> = None;
    let mut images = Images { pictures, bytes: 0 };
    let mut messages = Vec::new();
    for row in &rows {
        if row["type"] == "model_change" && !text_of(&row["model"]).is_empty() {
            text_of(&row["model"]).clone_into(&mut model);
            continue;
        }
        let m = &row["message"];
        if row["type"] != "message" || !m.is_object() {
            continue;
        }
        let at = iso(&m["timestamp"], &iso(&row["timestamp"], &created_at));
        let whole;
        let items: &[Value] = match &m["content"] {
            Value::String(text) => {
                whole = [json!({ "type": "text", "text": text })];
                &whole
            }
            Value::Array(items) => items,
            _ => &[],
        };
        match m["role"].as_str() {
            Some("user") => {
                if let Some(raw) = items.iter().find(|p| is_said(p)) {
                    let raw = text_of(&raw["text"]);
                    first_user.get_or_insert_with(|| raw.to_owned());
                    if title.is_empty() {
                        slice_utf16(js_trim(typed_text(raw)), 64).clone_into(&mut title);
                    }
                }
                let parts = user_parts(items, &mut images, f);
                if !parts.is_empty() {
                    messages.push(json!({ "role": "user", "at": at, "parts": parts }));
                }
            }
            Some("assistant") => {
                let parts = assistant_parts(items, f);
                let used = text_of(&m["model"]);
                if !used.is_empty() {
                    model = canonical_model_id(used, m["provider"].as_str());
                }
                if !parts.is_empty() {
                    messages.push(json!({ "role": "assistant", "at": at, "model": f.apply(&model), "parts": parts }));
                }
            }
            Some("toolResult") => {
                messages.push(result_message(m, &at, items, &mut images, f));
            }
            _ => {}
        }
    }
    if messages.is_empty() {
        return None;
    }
    let throwaway = first_user
        .as_deref()
        .is_some_and(|raw| is_ingest_prompt(raw) || is_ask_lucid_prompt(raw));
    let title = f.apply(&title);
    let title = if title.is_empty() {
        "Untitled session"
    } else {
        &title
    };
    let session = json!({
        "id": id,
        "title": title,
        "created_at": created_at,
        "model": f.apply(&model),
        "messages": messages,
    });
    Some(Picked {
        session,
        throwaway,
        cut,
    })
}

/// Every text of a session the scanner reads (`historyTexts`). Image data is checked by its alphabet instead.
pub(super) fn texts(session: &Value) -> Vec<Cow<'_, str>> {
    let mut out: Vec<Cow<'_, str>> = ["id", "title", "model", "created_at"]
        .map(|field| text_of(&session[field]).into())
        .to_vec();
    for m in session["messages"].as_array().into_iter().flatten() {
        out.push(text_of(&m["at"]).into());
        if m["role"] == "assistant" {
            out.push(text_of(&m["model"]).into());
        }
        if m["role"] == "tool_result" {
            out.extend([&m["tool_call_id"], &m["tool_name"]].map(|v| text_of(v).into()));
        }
        for p in m["parts"].as_array().into_iter().flatten() {
            match p["type"].as_str() {
                Some("text" | "thinking") => out.push(text_of(&p["text"]).into()),
                Some("tool_call") => {
                    out.extend(["id", "name", "arguments"].map(|f| text_of(&p[f]).into()));
                    // What the arguments say once read: an escape in them is its character there.
                    if let Some((arguments, _)) = parse_held(text_of(&p["arguments"])) {
                        decoded(&arguments, &mut out);
                    }
                }
                Some("image") => out.push(text_of(&p["mime"]).into()),
                _ => {}
            }
        }
    }
    out
}

/// Every key and string of `value`, in the order JavaScript reads them.
fn decoded<'a>(value: &Value, out: &mut Vec<Cow<'a, str>>) {
    match value {
        Value::String(s) => out.push(s.clone().into()),
        Value::Array(items) => items.iter().for_each(|v| decoded(v, out)),
        Value::Object(map) => {
            let unsorted = Style {
                sorted: false,
                ..CANONICAL
            };
            for (key, v) in ordered(map, unsorted) {
                out.push(key.clone().into());
                decoded(v, out);
            }
        }
        _ => {}
    }
}

// ── a file that comes in ────────────────────────────────────────────────────

/// Whether `value` is an object with every key of `required` and no other than those and `optional`.
fn has_exactly(value: &Value, required: &[&str], optional: &[&str]) -> bool {
    value.as_object().is_some_and(|map| {
        required.iter().all(|k| map.contains_key(*k))
            && map
                .keys()
                .all(|k| required.contains(&k.as_str()) || optional.contains(&k.as_str()))
    })
}

/// `SESSION_ID`: a portable file name.
pub(super) fn is_session_id(id: &str) -> bool {
    id.len() <= 128
        && id.starts_with(|c: char| c.is_ascii_alphanumeric())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

/// Exactly `YYYY-MM-DDTHH:MM:SS.sssZ`, and a date there is.
fn is_iso(value: &Value) -> bool {
    let shape = b"0000-00-00T00:00:00.000Z";
    value.as_str().is_some_and(|s| {
        s.len() == shape.len()
            && s.bytes().zip(shape).all(|(b, &want)| {
                if want == b'0' {
                    b.is_ascii_digit()
                } else {
                    b == want
                }
            })
            && date_parse(s).is_some()
    })
}

fn is_sha(value: &Value) -> bool {
    value
        .as_str()
        .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
}

pub(super) fn valid_marking(marking: &str) -> bool {
    marking.len() <= MAX_MARKING_CHARS && marking.bytes().all(|b| (b' '..=b'~').contains(&b))
}

/// The content kinds a file may carry, as its manifest declares them.
pub(super) fn content_allowlist(pictures: Pictures) -> Vec<&'static str> {
    let mut kinds = vec![
        "text",
        "thinking",
        "tool_call",
        "tool_result",
        "timestamp",
        "model",
    ];
    if pictures == Pictures::Kept {
        kinds.push("image");
    }
    kinds
}

fn valid_part(p: &Value, role: &str, pictures: Pictures) -> bool {
    let strings = |fields: &[&str]| fields.iter().all(|f| p[*f].is_string());
    let assistant = role == "assistant";
    match p["type"].as_str() {
        Some("text") => has_exactly(p, &["type", "text"], &[]) && strings(&["text"]),
        Some("thinking") => {
            assistant && has_exactly(p, &["type", "text"], &[]) && strings(&["text"])
        }
        Some("tool_call") => {
            assistant
                && has_exactly(p, &["type", "id", "name", "arguments"], &[])
                && strings(&["id", "name", "arguments"])
                && parse_held(text_of(&p["arguments"])).is_some_and(|(a, _)| a.is_object())
        }
        Some("image") => {
            !assistant
                && pictures == Pictures::Kept
                && has_exactly(p, &["type", "mime", "data"], &[])
                && strings(&["mime", "data"])
                && image_size(text_of(&p["mime"]), text_of(&p["data"])).is_some()
        }
        Some("omitted") => {
            !assistant && has_exactly(p, &["type", "what"], &[]) && p["what"] == "image"
        }
        _ => false,
    }
}

fn valid_message(m: &Value, pictures: Pictures) -> bool {
    let Some(parts) = m["parts"].as_array().filter(|_| is_iso(&m["at"])) else {
        return false;
    };
    let role = text_of(&m["role"]);
    let shape = match role {
        "user" => has_exactly(m, &["role", "at", "parts"], &[]),
        "assistant" => {
            has_exactly(m, &["role", "at", "model", "parts"], &[]) && m["model"].is_string()
        }
        "tool_result" => {
            has_exactly(
                m,
                &[
                    "role",
                    "at",
                    "tool_call_id",
                    "tool_name",
                    "is_error",
                    "parts",
                ],
                &[],
            ) && m["tool_call_id"].is_string()
                && m["tool_name"].is_string()
                && m["is_error"].is_boolean()
        }
        _ => false,
    };
    shape && parts.iter().all(|p| valid_part(p, role, pictures))
}

/// The manifest of a history file, apart from how it counts its sessions: whether images may follow, and its list.
fn check_manifest(raw: &Value) -> Result<(Pictures, &[Value]), String> {
    let refused = |why: &str| Err(why.to_owned());
    if !has_exactly(raw, &["format", "manifest", "sessions"], &[]) {
        return refused("not a LUCID history file");
    }
    if raw["format"] != HISTORY_FORMAT {
        let got = write(
            &Value::String(js_string(&raw["format"])),
            Style {
                sorted: false,
                ascii: false,
                indented: false,
            },
        );
        return Err(format!(
            "unsupported format {} (this LUCID reads {HISTORY_FORMAT})",
            slice_utf16(&got, 60)
        ));
    }
    let m = &raw["manifest"];
    let fields = [
        "marking",
        "created_at",
        "app",
        "app_version",
        "project",
        "scope",
        "include_images",
        "content",
        "session_count",
        "sessions",
        "payload_sha256",
    ];
    if !has_exactly(m, &fields, &[]) {
        return refused("the manifest has missing or unknown fields");
    }
    let include_images = m["include_images"].as_bool();
    if !m["marking"].as_str().is_some_and(valid_marking)
        || !is_iso(&m["created_at"])
        || !["app", "app_version", "project"]
            .iter()
            .all(|f| m[*f].is_string())
        || include_images.is_none()
    {
        return refused("the manifest has a field of the wrong type");
    }
    let include_images = include_images == Some(true);
    let scope = &m["scope"];
    if !has_exactly(scope, &["kind"], &["lane"])
        || !["project", "lane", "sessions"].contains(&text_of(&scope["kind"]))
        || scope.get("lane").is_some_and(|l| !l.is_string())
    {
        return refused("the manifest scope is malformed");
    }
    let allowed = content_allowlist(Pictures::Kept);
    let declared = m["content"].as_array().filter(|all| {
        all.iter().all(|c| allowed.contains(&js_string(c).as_str()))
            && (include_images || !all.iter().any(|c| c == "image"))
    });
    if declared.is_none() {
        return refused("the manifest declares content outside the allowlist");
    }
    if !is_sha(&m["payload_sha256"]) {
        return refused("the manifest payload hash is malformed");
    }
    let listed = m["sessions"].as_array().filter(|all| {
        all.iter().all(|e| {
            has_exactly(e, &["id", "sha256", "messages"], &[])
                && e["id"].is_string()
                && is_sha(&e["sha256"])
                && e["messages"].as_f64().is_some_and(|n| n.fract() == 0.0)
        })
    });
    let Some(listed) = listed else {
        return refused("the manifest session list is malformed");
    };
    Ok((Pictures::from(include_images), listed))
}

/// `parseHistoryFile`: nothing, or the reason `raw` is no history file. Unknown keys anywhere are refused.
pub(super) fn check_file(raw: &Value) -> Result<(), String> {
    let refused = |why: &str| Err(why.to_owned());
    let (pictures, listed) = check_manifest(raw)?;
    let m = &raw["manifest"];
    let count = m["session_count"].as_f64();
    let sessions = raw["sessions"].as_array().filter(|all| {
        let length = u32::try_from(all.len()).ok().map(f64::from);
        count.is_some() && count == length && listed.len() == all.len()
    });
    let Some(sessions) = sessions else {
        return refused("the session count does not match the manifest");
    };
    let mut seen = HashSet::new();
    for s in sessions {
        let shaped = has_exactly(s, &["id", "title", "created_at", "model", "messages"], &[])
            && s["id"].as_str().is_some_and(is_session_id)
            && s["title"].is_string()
            && is_iso(&s["created_at"])
            && s["model"].is_string();
        let Some(messages) = s["messages"].as_array().filter(|_| shaped) else {
            return refused("a session is malformed");
        };
        let id = text_of(&s["id"]);
        if !seen.insert(id) {
            return Err(format!("session {id} appears twice"));
        }
        if !messages.iter().all(|x| valid_message(x, pictures)) {
            return Err(format!("session {id} has a message outside the allowlist"));
        }
    }
    Ok(())
}

// ── a session written as a transcript ───────────────────────────────────────

/// The time of an [`is_iso`] text, in milliseconds.
pub(super) fn millis(value: &Value) -> f64 {
    value.as_str().and_then(date_parse).unwrap_or_default()
}

fn omp_content(parts: &[Value]) -> Vec<Value> {
    parts
        .iter()
        .map(|p| match p["type"].as_str() {
            Some("image") => {
                json!({ "type": "image", "data": p["data"], "mimeType": p["mime"] })
            }
            Some("omitted") => json!({ "type": "text", "text": IMAGE_OMITTED }),
            Some("tool_call") => json!({ "type": "text", "text": p["arguments"] }),
            _ => json!({ "type": "text", "text": p["text"] }),
        })
        .collect()
}

fn omp_message(m: &Value) -> Value {
    let timestamp = millis(&m["at"]);
    let parts = m["parts"].as_array().map_or(&[][..], Vec::as_slice);
    match m["role"].as_str() {
        Some("user") => {
            json!({ "role": "user", "content": omp_content(parts), "timestamp": timestamp })
        }
        Some("tool_result") => json!({
            "role": "toolResult",
            "toolCallId": m["tool_call_id"],
            "toolName": m["tool_name"],
            "content": omp_content(parts),
            "isError": m["is_error"],
            "timestamp": timestamp,
        }),
        _ => {
            let model = text_of(&m["model"]);
            let (provider, model) = match model.split_once('/') {
                Some((provider, rest)) if !provider.is_empty() => (provider, rest),
                _ => ("", model),
            };
            let content: Vec<Value> = parts
                .iter()
                .map(|p| match p["type"].as_str() {
                    Some("thinking") => json!({ "type": "thinking", "thinking": p["text"] }),
                    Some("tool_call") => json!({
                        "type": "toolCall",
                        "id": p["id"],
                        "name": p["name"],
                        "arguments": parse_held(text_of(&p["arguments"])).map_or_else(|| json!({}), |(a, _)| a),
                    }),
                    Some("text") => json!({ "type": "text", "text": p["text"] }),
                    _ => json!({ "type": "text", "text": IMAGE_OMITTED }),
                })
                .collect();
            let called = parts.iter().any(|p| p["type"] == "tool_call");
            json!({
                "role": "assistant",
                "content": content,
                "api": IMPORTED_API,
                "provider": provider,
                "model": model,
                "usage": {
                    "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "totalTokens": 0,
                    "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "total": 0 },
                },
                "stopReason": if called { "toolUse" } else { "stop" },
                "timestamp": timestamp,
            })
        }
    }
}

/// `historyToJsonl`: the session header, the provenance entry, the model, then each message, chained by ids that
/// the session and the place give.
pub(super) fn to_jsonl(session: &Value, cwd: &str, provenance: &Value) -> String {
    let id = text_of(&session["id"]);
    let mut rows = vec![json!({
        "type": "session",
        "version": 3,
        "id": id,
        "title": session["title"],
        "timestamp": session["created_at"],
        "cwd": cwd,
    })];
    let mut parent = Value::Null;
    let mut entry = |kind: &str, timestamp: &Value, field: &str, body: Value| {
        let own = sha256(&format!("{id}:{}", rows.len()));
        let own = &own[..8];
        let mut row =
            json!({ "type": kind, "id": own, "parentId": parent, "timestamp": timestamp });
        if field == "data" {
            row["customType"] = IMPORTED_SESSION_TYPE.into();
        }
        row[field] = body;
        rows.push(row);
        parent = own.into();
    };
    let created = &session["created_at"];
    entry("custom", created, "data", provenance.clone());
    if text_of(&session["model"]).contains('/') {
        entry("model_change", created, "model", session["model"].clone());
    }
    for m in session["messages"].as_array().into_iter().flatten() {
        entry("message", &m["at"], "message", omp_message(m));
    }
    let style = Style {
        sorted: false,
        ascii: false,
        indented: false,
    };
    let lines: Vec<String> = rows.iter().map(|r| write(r, style)).collect();
    format!("{}\n", lines.join("\n"))
}
