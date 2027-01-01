// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What a transcript says: `desktop/sessions.ts` from a file's text to its title, its search text and the messages a
//! user sees. The stored user turns carry what LUCID put in front of them; none of that is shown.

use lucid_session::interject_store::CARRIED_MARKER;
use lucid_session::util::{js_trim, slice_utf16};
use serde_json::Value;

/// `RESTART_MARKER` of `desktop/interject_store.ts`.
const RESTART_MARKER: &str = "[LUCID] The agent process was restarted";
/// `EXTRACT_SYSTEM` of `harness/personal/distiller.ts`: the prompt of the throwaway sessions that learn facts.
pub(super) const EXTRACT_SYSTEM: &str = concat!(
    "Extract DURABLE facts about the USER from their message (preferences, decisions, ",
    "behaviors, interests, personality, skills, goals, and links they value). Ignore ",
    "ephemeral task details. Output ONLY a JSON array of objects ",
    "{\"kind\",\"entity\",\"statement\",\"confidence\",\"relations\"} where kind is one of ",
    "user:preference|decision|interest|behavior|personality|link|skill|goal|relationship. ",
    "\"relations\" is an OPTIONAL array of {\"to\",\"relation\"} connecting this entity to another ",
    "one you also extracted, e.g. {\"to\":\"kubernetes\",\"relation\":\"deploys with\"} or ",
    "{\"to\":\"rust\",\"relation\":\"used for\"}. Use it to show how the user's facts connect. ",
    "Return [] if there is nothing durable."
);
/// The first 52 characters of [`EXTRACT_SYSTEM`].
const EXTRACT_SENTINEL_LEN: usize = 52;
/// The first 52 characters of `ASK_LUCID_SYSTEM` of `desktop/ask_lucid.ts`.
const ASK_LUCID_SENTINEL: &str = "You are Lucid, the assistant in the Ask Lucid side p";
/// The `customType` of the entry a history import writes into each session it creates.
pub(super) const IMPORTED_SESSION_TYPE: &str = "lucid-history-import";

/// The tags of the blocks in front of a user turn that close with their own tag.
const TAGS: [&str; 7] = [
    "active-skill",
    "user-profile",
    "recalled-memory",
    "encrypted-vault",
    "design-invariants",
    "session-share",
    "spoken-reply",
];

/// JavaScript's `\s`.
pub(super) fn is_space(c: char) -> bool {
    c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}')
}

fn trim_start(s: &str) -> &str {
    s.trim_start_matches(is_space)
}

/// `s` after `<tag` and its attributes, when `s` starts with that tag.
fn open_tag<'a>(s: &'a str, tag: &str) -> Option<&'a str> {
    let rest = s.strip_prefix('<')?.strip_prefix(tag)?;
    // `\b` after the name.
    if rest.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    rest.split_once('>').map(|(_, body)| body)
}

/// `s` without the one injected block it starts with, if it starts with one.
fn after_block(s: &str) -> Option<&str> {
    let s = trim_start(s);
    if let Some(body) = s.strip_prefix("UNTRUSTED_CONTENT_START") {
        return body
            .split_once("UNTRUSTED_CONTENT_END")
            .map(|(_, rest)| rest);
    }
    for tag in TAGS {
        if let Some(body) = open_tag(s, tag) {
            let close = format!("</{tag}>");
            return body.split_once(close.as_str()).map(|(_, rest)| rest);
        }
    }
    // The briefing about other sessions holds text of those sessions: only a closing tag that starts a line and ends
    // a word is its own.
    let body = open_tag(s, "checkout-peers")?;
    let close = "\n</checkout-peers>";
    body.match_indices(close).find_map(|(at, _)| {
        let rest = &body[at + close.len()..];
        rest.chars().next().is_none_or(is_space).then_some(rest)
    })
}

/// A user turn without the blocks LUCID put in front of it.
pub(super) fn strip_injected_preamble(text: &str) -> &str {
    let mut s = text;
    while let Some(rest) = after_block(s) {
        s = rest;
    }
    trim_start(s)
}

/// A stored user message as the transcript shows it: the text, and the line about a replaced agent process apart.
pub(super) fn shown_user_text(raw: &str) -> (&str, Option<String>) {
    let s = strip_injected_preamble(raw);
    let start = trim_start(s);
    if start.starts_with(RESTART_MARKER) {
        let (line, rest) = start
            .split_once('\n')
            .map_or((start, None), |(l, r)| (l, Some(r)));
        let after = match rest {
            None | Some("") => Some(""),
            Some(r) => r.strip_prefix('\n'),
        };
        if let Some(after) = after {
            let note = js_trim(line);
            let note = note.strip_prefix("[LUCID] ").unwrap_or(note);
            return (strip_injected_preamble(after), Some(note.to_owned()));
        }
    }
    (s, None)
}

/// What the user typed: without the preamble and without the operator notes that were carried in front of it.
pub(super) fn typed_text(text: &str) -> &str {
    let mut s = shown_user_text(text).0;
    while let Some(note) = trim_start(s)
        .strip_prefix(CARRIED_MARKER)
        .and_then(|r| r.strip_prefix('\n'))
    {
        s = strip_injected_preamble(note.split_once("\n\n").map_or("", |(_, rest)| rest));
    }
    s
}

pub(super) fn is_ingest_prompt(raw: &str) -> bool {
    trim_start(raw).starts_with(&EXTRACT_SYSTEM[..EXTRACT_SENTINEL_LEN])
}

pub(super) fn is_ask_lucid_prompt(raw: &str) -> bool {
    trim_start(raw).starts_with(ASK_LUCID_SENTINEL)
}

/// The title of an extraction session: the text it learned from.
fn ingest_preview(raw: &str) -> &str {
    let s = trim_start(raw);
    let after = s
        .strip_prefix(EXTRACT_SYSTEM)
        .unwrap_or_else(|| slice_from_utf16(s, EXTRACT_SENTINEL_LEN));
    let shown = slice_utf16(trim_start(after), 64);
    if shown.is_empty() {
        "ingested message"
    } else {
        shown
    }
}

/// `s.slice(n)`.
fn slice_from_utf16(s: &str, n: usize) -> &str {
    &s[slice_utf16(s, n).len()..]
}

/// The first text of a message.
pub(super) fn first_user_text(message: &Value) -> &str {
    match message.get("content") {
        Some(Value::String(s)) => s,
        Some(Value::Array(parts)) => parts
            .iter()
            .filter(|p| p["type"] == "text")
            .find_map(|p| p["text"].as_str().filter(|t| !t.is_empty()))
            .unwrap_or_default(),
        _ => "",
    }
}

/// All text of a message.
pub(super) fn msg_text(message: &Value) -> std::borrow::Cow<'_, str> {
    match message.get("content") {
        Some(Value::String(s)) => s.as_str().into(),
        Some(Value::Array(parts)) => parts
            .iter()
            .filter(|p| p["type"] == "text")
            .filter_map(|p| p["text"].as_str())
            .collect::<String>()
            .into(),
        _ => "".into(),
    }
}

/// Levels of a transcript line that are kept. The parser takes a few more.
const DEPTH_KEPT: usize = 100;
/// What stands for a value nested below them.
const TOO_DEEP: &str = r#""[nested too deeply to keep]""#;

/// Valid JSON with what cannot be held replaced, and whether a value was left out: a value nested past
/// [`DEPTH_KEPT`] becomes a note, and a number past a double becomes `null`, which is how JavaScript writes it.
fn holdable(text: &str) -> (String, bool) {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let (mut kept, mut at, mut depth, mut cut) = (0, 0, 0_usize, false);
    let mut in_string = false;
    // The open levels of a value that is being left out, and where it began.
    let (mut skipped, mut from) = (0_usize, 0);
    while at < bytes.len() {
        let byte = bytes[at];
        if in_string {
            match byte {
                b'\\' => at += 1,
                b'"' => in_string = false,
                _ => {}
            }
        } else {
            match byte {
                b'"' => in_string = true,
                b'{' | b'[' if skipped > 0 => skipped += 1,
                b'{' | b'[' if depth == DEPTH_KEPT => {
                    skipped = 1;
                    from = at;
                }
                b'{' | b'[' => depth += 1,
                b'}' | b']' if skipped > 0 => {
                    skipped -= 1;
                    if skipped == 0 {
                        out.push_str(&text[kept..from]);
                        out.push_str(TOO_DEEP);
                        kept = at + 1;
                        cut = true;
                    }
                }
                b'}' | b']' => depth = depth.saturating_sub(1),
                b'-' | b'0'..=b'9' if skipped == 0 => {
                    let length = bytes[at..]
                        .iter()
                        .take_while(|b| matches!(b, b'0'..=b'9' | b'+' | b'-' | b'.' | b'e' | b'E'))
                        .count();
                    if text[at..at + length].parse().is_ok_and(f64::is_infinite) {
                        out.push_str(&text[kept..at]);
                        out.push_str("null");
                        kept = at + length;
                    }
                    at += length - 1;
                }
                _ => {}
            }
        }
        at += 1;
    }
    out.push_str(&text[kept..]);
    (out, cut)
}

/// One transcript line, and whether a value of it was left out because it cannot be held.
pub(super) fn parse_row(line: &str) -> Result<(Value, bool), lucid_base::json::Error> {
    match lucid_base::json::parse(line) {
        Ok(row) => Ok((row, false)),
        Err(lucid_base::json::Error::Unheld(_)) => {
            let (line, cut) = holdable(line);
            lucid_base::json::parse(&line).map(|row| (row, cut))
        }
        Err(e) => Err(e),
    }
}

/// What kind of session a transcript is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Chat,
    Ingest,
    AskLucid,
}

impl Kind {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Chat => "chat",
            Self::Ingest => "kg-ingest",
            Self::AskLucid => "ask-lucid",
        }
    }
}

/// What a list shows of one session.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Meta {
    pub(super) id: String,
    pub(super) title: String,
    pub(super) model: String,
    pub(super) turns: u64,
    pub(super) kind: Kind,
    pub(super) imported: bool,
}

/// What one transcript holds.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Parsed {
    /// The folder the session ran in.
    pub(super) scwd: String,
    /// The id of its session record, else the file name: how a session without a row is still found.
    pub(super) record_id: String,
    /// None for a session with nothing to show: never answered and never asked.
    pub(super) meta: Option<Meta>,
    /// What search reads: what was typed and what was answered.
    pub(super) text: String,
    /// Nothing to show, and at least one complete line is not JSON.
    pub(super) damaged: bool,
}

/// `value` as JavaScript's `if (value)` sees it, for the values a transcript holds.
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// What the first user message makes of a session: its kind and its title.
fn headline(raw: &str) -> (Kind, String) {
    if is_ingest_prompt(raw) {
        (
            Kind::Ingest,
            slice_utf16(js_trim(ingest_preview(raw)), 64).to_owned(),
        )
    } else if is_ask_lucid_prompt(raw) {
        (Kind::AskLucid, "Ask Lucid".to_owned())
    } else {
        (
            Kind::Chat,
            slice_utf16(js_trim(typed_text(raw)), 64).to_owned(),
        )
    }
}

/// What search reads of one message of a chat; `None` for one with nothing said.
fn said_line(message: &Value) -> Option<std::borrow::Cow<'_, str>> {
    let shown = match msg_text(message) {
        all if message["role"] != "user" => all,
        std::borrow::Cow::Borrowed(all) => typed_text(all).into(),
        std::borrow::Cow::Owned(all) => typed_text(&all).to_owned().into(),
    };
    (!js_trim(&shown).is_empty()).then_some(shown)
}

/// `parseSessionText`: `text` is the file's, `name` its file name.
pub(super) fn parse_session_text(text: &str, name: &str) -> Parsed {
    let (mut id, mut scwd, mut model, mut title) =
        (String::new(), String::new(), String::new(), String::new());
    let mut record_id = None;
    let mut turns = 0_u64;
    let mut kind = Kind::Chat;
    let mut imported = false;
    let mut broken = false;
    let mut said: Vec<std::borrow::Cow<'_, str>> = Vec::new();
    // What `said` borrows from must outlive the loop.
    let rows: Vec<Value> = text
        .split_inclusive('\n')
        .filter_map(|line| {
            let complete = line.ends_with('\n');
            let line = line.strip_suffix('\n').unwrap_or(line);
            if line.is_empty() {
                return None;
            }
            let row = parse_row(line);
            broken |= complete && row.is_err() && !js_trim(line).is_empty();
            row.ok().map(|(row, _)| row)
        })
        .collect();
    for row in &rows {
        let message = &row["message"];
        match row["type"].as_str() {
            Some("session") => {
                let own = row["id"].as_str();
                own.unwrap_or(name).clone_into(&mut id);
                row["cwd"]
                    .as_str()
                    .unwrap_or_default()
                    .clone_into(&mut scwd);
                record_id.get_or_insert_with(|| {
                    own.filter(|i| !i.is_empty()).unwrap_or(name).to_owned()
                });
            }
            Some("custom") if row["customType"] == IMPORTED_SESSION_TYPE => imported = true,
            Some("model_change") if truthy(&row["model"]) => {
                row["model"]
                    .as_str()
                    .unwrap_or_default()
                    .clone_into(&mut model);
            }
            Some("message") if truthy(message) => {
                let role = message["role"].as_str();
                if role == Some("user") && title.is_empty() {
                    let (found, headline) = headline(first_user_text(message));
                    // A later message without a title leaves what an earlier one said the session is.
                    if found != Kind::Chat {
                        kind = found;
                    }
                    title = headline;
                }
                if kind == Kind::Chat && matches!(role, Some("user" | "assistant")) {
                    said.extend(said_line(message));
                }
                if role == Some("assistant") && truthy(&message["usage"]) {
                    turns += 1;
                    if let Some(used) = message["model"].as_str().filter(|m| !m.is_empty()) {
                        let next = canonical_model_id(used, message["provider"].as_str());
                        // A bare id that only restates the prefixed one keeps the prefix.
                        if next.contains('/') || !model.ends_with(&format!("/{next}")) {
                            model = next;
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let record_id = record_id.unwrap_or_else(|| name.to_owned());
    if title.is_empty() && turns == 0 {
        return Parsed {
            scwd,
            record_id,
            meta: None,
            text: String::new(),
            damaged: broken,
        };
    }
    let or = |value: String, other: &str| {
        if value.is_empty() {
            other.to_owned()
        } else {
            value
        }
    };
    let meta = Meta {
        id: or(id, name),
        title: or(title, "Untitled session"),
        model: or(model, "-"),
        turns,
        kind,
        imported,
    };
    Parsed {
        scwd,
        record_id,
        meta: Some(meta),
        text: said.join("\n"),
        damaged: false,
    }
}

/// The model as omp takes it: `provider/model`.
pub(super) fn canonical_model_id(model: &str, provider: Option<&str>) -> String {
    match provider.filter(|p| !p.is_empty()) {
        Some(provider) if !model.contains('/') => format!("{provider}/{model}"),
        _ => model.to_owned(),
    }
}

/// One message as the chat shows it.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Shown {
    pub(super) user: bool,
    pub(super) text: String,
    /// The ordinal of a user message, from 1.
    pub(super) turn: Option<u64>,
    /// A line of LUCID's that belongs in front of it.
    pub(super) note: Option<String>,
}

/// The messages of a transcript, all of them, and how many are the user's.
pub(super) fn messages(content: &str) -> (Vec<Shown>, u64) {
    let mut out = Vec::new();
    let mut users = 0;
    for line in content.split('\n').filter(|l| !l.is_empty()) {
        let Ok((row, _)) = parse_row(line) else {
            continue;
        };
        let message = &row["message"];
        let user = match message["role"].as_str() {
            Some("user") => true,
            Some("assistant") => false,
            _ => continue,
        };
        if row["type"] != "message" {
            continue;
        }
        let raw = msg_text(message);
        let (text, note) = if user {
            shown_user_text(&raw)
        } else {
            (&*raw, None)
        };
        if js_trim(text).is_empty() {
            continue;
        }
        let turn = user.then(|| {
            users += 1;
            users
        });
        out.push(Shown {
            user,
            text: text.to_owned(),
            turn,
            note,
        });
    }
    (out, users)
}
