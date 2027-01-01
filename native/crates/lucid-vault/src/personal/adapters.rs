// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The chat export adapters of `harness/personal/import_adapters.ts` (`ChatGPT`, Claude, Gemini, Grok).
//!
//! What they give is untrusted external content: they only reshape. The importer asks the scanner about every user
//! message before anything of it is remembered.

use std::cmp::Ordering;
use std::sync::LazyLock;

use regex::Regex;

use super::json::{Object, Text, Value};

/// The longest text of one message, in UTF-16 units.
const MESSAGE_MAX: usize = 32_000;
/// The items looked at to recognize a vendor.
const SNIFFED: usize = 25;

/// For an export of no known shape.
pub const UNRECOGNIZED: &str = "Unrecognized export - point to the conversations.json (ChatGPT / Claude), MyActivity.json \
(Gemini Takeout) or prod-grok-backend.json (Grok) from a data export.";

/// Whose export.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "closed set (invariant 7)")]
pub enum Vendor {
    /// `ChatGPT`.
    OpenAi,
    /// Claude.
    Anthropic,
    /// Gemini Takeout.
    Gemini,
    /// Grok.
    Grok,
}

impl Vendor {
    /// Its name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OpenAi => "openai",
            Self::Anthropic => "anthropic",
            Self::Gemini => "gemini",
            Self::Grok => "grok",
        }
    }

    /// The vendor of its name.
    pub fn parse(name: &str) -> Option<Self> {
        [Self::OpenAi, Self::Anthropic, Self::Gemini, Self::Grok]
            .into_iter()
            .find(|v| v.as_str() == name)
    }
}

/// Who wrote a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the two sides of a chat")]
pub enum Role {
    /// The user.
    User,
    /// The model.
    Assistant,
}

impl Role {
    /// Its name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Assistant => "assistant",
        }
    }
}

/// One message.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct Message {
    /// Who wrote it.
    pub role: Role,
    /// What it says; untrusted.
    pub text: Text,
}

/// One conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct Conversation {
    /// Its title; untrusted.
    pub title: Text,
    /// Its messages, in order.
    pub messages: Vec<Message>,
}

/// A parsed export.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct ParsedExport {
    /// Whose it is.
    pub vendor: Vendor,
    /// The conversations that have a message.
    pub conversations: Vec<Conversation>,
}

/// `value?.[key]`, for an object.
fn get<'a>(value: Option<&'a Value>, key: &str) -> Option<&'a Value> {
    match value {
        Some(Value::Object(o)) => o.get(key),
        _ => None,
    }
}

/// `str(value)`: the string, else `""`.
fn string(value: Option<&Value>) -> Text {
    match value {
        Some(Value::String(s)) => s.clone(),
        _ => Text::default(),
    }
}

fn array(value: Option<&Value>) -> Option<&[Value]> {
    match value {
        Some(Value::Array(items)) => Some(items),
        _ => None,
    }
}

/// The white space of JavaScript's `trim` and `\s`.
pub(super) fn is_js_space(c: char) -> bool {
    (c.is_whitespace() && c != '\u{85}') || c == '\u{FEFF}'
}

fn is_space_unit(unit: u16) -> bool {
    char::from_u32(unit.into()).is_some_and(is_js_space)
}

/// `s.trim()`.
pub(super) fn trim(text: &Text) -> Text {
    let units: Vec<u16> = text.utf16().collect();
    let start = units.iter().position(|&u| !is_space_unit(u));
    let end = units.iter().rposition(|&u| !is_space_unit(u));
    match (start, end) {
        (Some(start), Some(end)) => {
            Text::from_utf16(units.get(start..=end).unwrap_or_default().iter().copied())
        }
        _ => Text::default(),
    }
}

fn clip(text: Text) -> Text {
    if text.len_utf16() > MESSAGE_MAX {
        text.slice_utf16(0, MESSAGE_MAX)
    } else {
        text
    }
}

/// `parts.join("\n")`.
fn join(parts: &[Text]) -> Text {
    let mut units = Vec::new();
    for (n, part) in parts.iter().enumerate() {
        if n > 0 {
            units.push(u16::from(b'\n'));
        }
        units.extend(part.utf16());
    }
    Text::from_utf16(units)
}

/// The readable text of a string, of an array of strings and `{text}` or `{input_text}` parts, or of `{text}`.
fn parts_text(content: Option<&Value>) -> Text {
    match content {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(items)) => {
            let mut out = Vec::new();
            for part in items {
                match part {
                    Value::String(s) => out.push(s.clone()),
                    Value::Object(o) => {
                        let text = o
                            .get("text")
                            .filter(|v| **v != Value::Null)
                            .or_else(|| o.get("input_text"));
                        let text = string(text);
                        if !text.is_empty() {
                            out.push(text);
                        }
                    }
                    _ => {}
                }
            }
            join(&out)
        }
        Some(Value::Object(o)) => string(o.get("text")),
        _ => Text::default(),
    }
}

/// `Object.values(object)`: the members named by an array index first, by number, then the others as written.
fn values(object: &Object) -> Vec<&Value> {
    let index = |key: &Text| {
        let key = key.as_str()?;
        let n: u32 = key.parse().ok()?;
        (n != u32::MAX && n.to_string() == key).then_some(n)
    };
    let mut indexed: Vec<(u32, &Value)> = Vec::new();
    let mut named = Vec::new();
    for (key, value) in object.iter() {
        match index(key) {
            Some(n) => indexed.push((n, value)),
            None => named.push(value),
        }
    }
    indexed.sort_by_key(|(n, _)| *n);
    indexed.into_iter().map(|(_, v)| v).chain(named).collect()
}

/// `Number(value) || 0`, as far as a time stamp needs it.
fn number_or_zero(value: Option<&Value>) -> f64 {
    let n = match value {
        Some(Value::Number(n)) => *n,
        Some(Value::Bool(true)) => 1.0,
        Some(Value::String(s)) => {
            let s = trim(s).to_string_lossy().into_owned();
            let spelled = s.trim_start_matches(['+', '-']) == "Infinity";
            if spelled
                || s.bytes()
                    .all(|b| b.is_ascii_digit() || b"+-.eE".contains(&b))
            {
                s.parse().unwrap_or(0.0)
            } else {
                0.0
            }
        }
        _ => 0.0,
    };
    if n.is_nan() { 0.0 } else { n }
}

fn title(value: Option<&Value>) -> Text {
    let title = trim(&string(value));
    if title.is_empty() {
        "Untitled".into()
    } else {
        title
    }
}

fn parse_openai(data: &[Value]) -> Vec<Conversation> {
    let mut conversations = Vec::new();
    for c in data {
        let nodes = match get(Some(c), "mapping") {
            Some(Value::Object(o)) => values(o),
            Some(Value::Array(items)) => items.iter().collect(),
            _ => continue,
        };
        let mut messages: Vec<(f64, Message)> = Vec::new();
        for node in nodes {
            let m = get(Some(node), "message");
            let role = match get(get(m, "author"), "role") {
                Some(Value::String(s)) if s == "user" => Role::User,
                Some(Value::String(s)) if s == "assistant" => Role::Assistant,
                _ => continue,
            };
            let content = get(m, "content");
            let parts = get(content, "parts");
            let text = clip(trim(&parts_text(parts.or(content))));
            if text.is_empty() {
                continue;
            }
            messages.push((
                number_or_zero(get(m, "create_time")),
                Message { role, text },
            ));
        }
        messages.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(Ordering::Equal));
        if !messages.is_empty() {
            conversations.push(Conversation {
                title: title(get(Some(c), "title")),
                messages: messages.into_iter().map(|(_, m)| m).collect(),
            });
        }
    }
    conversations
}

fn parse_anthropic(data: &[Value]) -> Vec<Conversation> {
    let mut conversations = Vec::new();
    for c in data {
        let Some(chat) = array(get(Some(c), "chat_messages")) else {
            continue;
        };
        let mut messages = Vec::new();
        for m in chat {
            let role = match get(Some(m), "sender") {
                Some(Value::String(s)) if s == "human" => Role::User,
                Some(Value::String(s)) if s == "assistant" => Role::Assistant,
                _ => continue,
            };
            let mut text = trim(&string(get(Some(m), "text")));
            if text.is_empty() {
                text = trim(&parts_text(get(Some(m), "content")));
            }
            let text = clip(text);
            if text.is_empty() {
                continue;
            }
            messages.push(Message { role, text });
        }
        if !messages.is_empty() {
            conversations.push(Conversation {
                title: title(get(Some(c), "name")),
                messages,
            });
        }
    }
    conversations
}

/// `/gemini|bard/i`.
fn gemini_header(header: Option<&Value>) -> bool {
    let header = string(header).to_string_lossy().to_ascii_lowercase();
    header.contains("gemini") || header.contains("bard")
}

/// `replace(/^(prompted|asked|said|talked to gemini|talked to bard)\b[:\s-]*/i, "")`.
fn strip_prompt_verb(title: &Text) -> Text {
    let units: Vec<u16> = title.utf16().collect();
    let word = |u: u16| u8::try_from(u).is_ok_and(|b| b.is_ascii_alphanumeric() || b == b'_');
    let verb = [
        "prompted",
        "asked",
        "said",
        "talked to gemini",
        "talked to bard",
    ]
    .into_iter()
    .find(|verb| {
        let n = verb.len();
        units.get(..n).is_some_and(|head| {
            head.iter()
                .zip(verb.bytes())
                .all(|(&u, b)| u8::try_from(u).is_ok_and(|u| u.to_ascii_lowercase() == b))
        }) && !units.get(n).is_some_and(|&u| word(u))
    });
    let Some(verb) = verb else {
        return title.clone();
    };
    let rest = units
        .iter()
        .skip(verb.len())
        .copied()
        .skip_while(|&u| u == u16::from(b':') || u == u16::from(b'-') || is_space_unit(u));
    Text::from_utf16(rest)
}

fn parse_gemini(data: &[Value]) -> Vec<Conversation> {
    let mut messages = Vec::new();
    for record in data {
        if !gemini_header(get(Some(record), "header")) {
            continue;
        }
        let text = clip(trim(&strip_prompt_verb(&string(get(
            Some(record),
            "title",
        )))));
        if text.len_utf16() < 2 {
            continue;
        }
        messages.push(Message {
            role: Role::User,
            text,
        });
    }
    if messages.is_empty() {
        return Vec::new();
    }
    vec![Conversation {
        title: "Gemini activity".into(),
        messages,
    }]
}

/// Days since 1970-01-01 of a date of the proleptic Gregorian calendar.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = year - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let yoe = year.rem_euclid(400);
    let doy = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// `Date.parse` for the ISO 8601 forms. A date with a time and no offset is read as UTC (TypeScript reads local
/// time), which only matters for the order of messages.
fn date_parse(s: &str) -> Option<f64> {
    static ISO: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"^([0-9]{4})(?:-([0-9]{2})(?:-([0-9]{2}))?)?(?:[T ]([0-9]{2}):([0-9]{2})(?::([0-9]{2})(?:\.([0-9]+))?)?(?:(Z)|([+-])([0-9]{2}):?([0-9]{2}))?)?$",
        )
        .expect("the pattern is fixed")
    });
    let parts = ISO.captures(s)?;
    let number = |n: usize, absent: i64| {
        parts
            .get(n)
            .map_or(Some(absent), |m| m.as_str().parse::<i64>().ok())
    };
    let (year, month, day) = (number(1, 0)?, number(2, 1)?, number(3, 1)?);
    let (hour, minute, second) = (number(4, 0)?, number(5, 0)?, number(6, 0)?);
    let millis = parts.get(7).map_or(0, |m| {
        m.as_str()
            .bytes()
            .chain(std::iter::repeat(b'0'))
            .take(3)
            .fold(0, |a, b| a * 10 + i64::from(b - b'0'))
    });
    // Any day up to 31 is taken and runs into the next month, as JavaScriptCore does it.
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || minute > 59
        || second > 59
        || hour > 24
        || (hour == 24 && minute + second + millis != 0)
    {
        return None;
    }
    let mut offset = number(10, 0)? * 60 + number(11, 0)?;
    if parts.get(9).is_some_and(|m| m.as_str() == "-") {
        offset = -offset;
    }
    let seconds = days_from_civil(year, month, day) * 86_400 + hour * 3_600 + minute * 60 + second
        - offset * 60;
    let ms = seconds * 1_000 + millis;
    #[expect(
        clippy::as_conversions,
        clippy::cast_precision_loss,
        reason = "a four-digit year in milliseconds is far below 2^53"
    )]
    Some(ms as f64)
}

/// `grokTimeMs`: a Grok time stamp (Mongo extended JSON, ISO text, digits or a number) in milliseconds, 0 when it
/// cannot be read.
pub fn grok_time_ms(value: &Value) -> f64 {
    fn text_ms(s: &str) -> f64 {
        let s = s.trim_matches(is_js_space);
        if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) {
            return s.parse().unwrap_or(0.0);
        }
        date_parse(s).unwrap_or(0.0)
    }
    match value {
        Value::Number(n) if n.is_finite() => *n,
        Value::String(s) => text_ms(&s.to_string_lossy()),
        Value::Object(o) => match (o.get("$date"), o.get("$numberLong")) {
            (Some(date), _) => grok_time_ms(date),
            (None, Some(Value::String(s))) => text_ms(&s.to_string_lossy()),
            (None, Some(Value::Number(n))) => text_ms(&crate::js::number_text(*n)),
            _ => 0.0,
        },
        _ => 0.0,
    }
}

/// `text.replace(pattern, "$keep")` on a text that may hold half a surrogate pair.
fn replace(text: &Text, pattern: &Regex, keep: Option<usize>) -> Text {
    // The lossy form has the same length in UTF-16 units, so its offsets hold for the text.
    let lossy = text.to_string_lossy();
    if !pattern.is_match(&lossy) {
        return text.clone();
    }
    let units: Vec<u16> = text.utf16().collect();
    let mut out = Vec::with_capacity(units.len());
    let (mut byte, mut unit) = (0, 0);
    // The offset in units of a byte offset that is not before the last one asked for.
    let mut at = |to: usize| {
        unit += lossy.get(byte..to).map_or(0, |s| s.encode_utf16().count());
        byte = to;
        unit
    };
    let mut done = 0;
    for found in pattern.captures_iter(&lossy) {
        let Some(whole) = found.get(0) else { continue };
        let start = at(whole.start());
        out.extend_from_slice(units.get(done..start).unwrap_or_default());
        if let Some(group) = keep.and_then(|n| found.get(n)) {
            let (from, to) = (at(group.start()), at(group.end()));
            out.extend_from_slice(units.get(from..to).unwrap_or_default());
        }
        done = at(whole.end());
    }
    out.extend_from_slice(units.get(done..).unwrap_or_default());
    Text::from_utf16(out)
}

/// `cleanGrokText`: drops the `<grok:render>` cards and unwraps `<xaiArtifact>` to its body.
pub fn clean_grok_text(text: &Text) -> Text {
    static PATTERNS: LazyLock<[(Regex, Option<usize>); 4]> = LazyLock::new(|| {
        [
            (r"<(?i-u:grok:render)(?-u:\b)[^>]*/>", None),
            (
                r"<(?i-u:grok:render)(?-u:\b)[^>]*>(?s:.)*?</(?i-u:grok:render)>",
                None,
            ),
            (
                r"<(?i-u:xaiArtifact)(?-u:\b)[^>]*>((?s:.)*?)</(?i-u:xaiArtifact)>",
                Some(1),
            ),
            (r"</?(?i-u:xaiArtifact)(?-u:\b)[^>]*>", None),
        ]
        .map(|(pattern, keep)| (Regex::new(pattern).expect("the pattern is fixed"), keep))
    });
    let mut out = text.clone();
    for (pattern, keep) in PATTERNS.iter() {
        out = replace(&out, pattern, *keep);
    }
    // `replace(/\n{3,}/g, "\n\n")`
    let mut units = Vec::new();
    let mut breaks = 0;
    for u in out.utf16() {
        breaks = if u == u16::from(b'\n') { breaks + 1 } else { 0 };
        if breaks <= 2 {
            units.push(u);
        }
    }
    trim(&Text::from_utf16(units))
}

fn grok_role(sender: Option<&Value>) -> Option<Role> {
    match string(sender).to_string_lossy().to_lowercase().as_str() {
        "human" | "user" => Some(Role::User),
        "assistant" => Some(Role::Assistant),
        _ => None,
    }
}

fn parse_grok(data: &Value) -> Vec<Conversation> {
    let mut conversations = Vec::new();
    for c in array(get(Some(data), "conversations")).unwrap_or_default() {
        let Some(responses) = array(get(Some(c), "responses")) else {
            continue;
        };
        let mut messages: Vec<(f64, Text, Message)> = Vec::new();
        for r in responses {
            let m = get(Some(r), "response")
                .filter(|v| **v != Value::Null)
                .unwrap_or(r);
            // `sender` alone says who wrote it: `model` is set on the user's turns too.
            let Some(role) = grok_role(get(Some(m), "sender")) else {
                continue;
            };
            let text = clip(clean_grok_text(&string(get(Some(m), "message"))));
            if text.is_empty() {
                continue;
            }
            let time = get(Some(m), "create_time").map_or(0.0, grok_time_ms);
            let mut id = string(get(Some(m), "_id"));
            if id.is_empty() {
                id = string(get(Some(m), "id"));
            }
            messages.push((time, id, Message { role, text }));
        }
        // Time first, then the user's turn before the reply it prompted, then the id.
        messages.sort_by(|a, b| {
            a.0.partial_cmp(&b.0)
                .unwrap_or(Ordering::Equal)
                .then_with(|| (a.2.role != Role::User).cmp(&(b.2.role != Role::User)))
                .then_with(|| a.1.utf16().cmp(b.1.utf16()))
        });
        if messages.is_empty() {
            continue;
        }
        conversations.push(Conversation {
            title: title(get(get(Some(c), "conversation"), "title")),
            messages: messages.into_iter().map(|(_, _, m)| m).collect(),
        });
    }
    conversations
}

fn looks_like_grok(data: &Value) -> bool {
    let Value::Object(root) = data else {
        return false;
    };
    let Some(list) = array(root.get("conversations")) else {
        return false;
    };
    if list.is_empty() {
        return ["projects", "tasks", "media_posts"]
            .iter()
            .any(|key| root.get(key).is_some());
    }
    list.iter()
        .take(SNIFFED)
        .any(|c| array(get(Some(c), "responses")).is_some())
}

/// `isConversationShard`: `conversations.json` or `conversations-NNN.json`, by basename, ignoring case.
pub fn is_conversation_shard(name: &str) -> bool {
    let base = name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    base.strip_suffix(".json")
        .and_then(|s| s.strip_prefix("conversations"))
        .is_some_and(|rest| {
            rest.is_empty()
                || rest
                    .strip_prefix('-')
                    .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        })
}

/// `mergeConversationShards`: the arrays one after the other; anything else is left out.
pub fn merge_conversation_shards(shards: impl IntoIterator<Item = Value>) -> Vec<Value> {
    let mut out = Vec::new();
    for shard in shards {
        if let Value::Array(items) = shard {
            out.extend(items);
        }
    }
    out
}

/// `detectVendor`: the vendor by the shape of the export.
pub fn detect_vendor(data: &Value) -> Option<Vendor> {
    // The only export whose root is an object.
    if looks_like_grok(data) {
        return Some(Vendor::Grok);
    }
    let Value::Array(items) = data else {
        return None;
    };
    items.iter().take(SNIFFED).find_map(|item| {
        let Value::Object(o) = item else {
            return None;
        };
        if matches!(o.get("mapping"), Some(Value::Object(_) | Value::Array(_))) {
            Some(Vendor::OpenAi)
        } else if array(o.get("chat_messages")).is_some() {
            Some(Vendor::Anthropic)
        } else if gemini_header(o.get("header")) && matches!(o.get("title"), Some(Value::String(_)))
        {
            Some(Vendor::Gemini)
        } else {
            None
        }
    })
}

/// `parseExport`: the conversations of a decoded export.
///
/// # Errors
/// The message for the user when the shape does not fit.
pub fn parse_export(data: &Value, hint: Option<Vendor>) -> Result<ParsedExport, &'static str> {
    let vendor = hint.or_else(|| detect_vendor(data)).ok_or(UNRECOGNIZED)?;
    if vendor == Vendor::Grok {
        if !looks_like_grok(data) {
            return Err("A Grok export root must be an object with a conversations list.");
        }
        return Ok(ParsedExport {
            vendor,
            conversations: parse_grok(data),
        });
    }
    let Value::Array(data) = data else {
        return Err("Export root must be a JSON array.");
    };
    let conversations = match vendor {
        Vendor::OpenAi => parse_openai(data),
        Vendor::Anthropic => parse_anthropic(data),
        _ => parse_gemini(data),
    };
    Ok(ParsedExport {
        vendor,
        conversations,
    })
}
