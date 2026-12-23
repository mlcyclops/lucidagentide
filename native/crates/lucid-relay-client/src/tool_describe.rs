// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/renderer/tool_describe.ts` (P-PROGRESS.1): what a tool call is doing, in plain words.
//! Best source first: the agent's intent, omp's title when it is prose, then a sentence built from the
//! tool name and its first argument.

use std::borrow::Cow;

use lucid_policy::json::Value;

use crate::answer_chips::{ChipKind, classify_tool};
use crate::support::{Redacted, is_js_space, js_trim, utf16_len, utf16_prefix};

/// Argument keys that name what a call acts on, best first.
const SUBJECT_KEYS: [&str; 7] = [
    "path",
    "file_path",
    "url",
    "command",
    "pattern",
    "query",
    "name",
];

/// One call to describe. `Debug` prints lengths only: title, intent, input and path can hold anything.
#[derive(Clone, Copy, Default)]
#[expect(clippy::exhaustive_structs, reason = "the fields of the TS argument")]
pub struct ToolCall<'a> {
    /// The tool name (the real one once tool-meta reported it).
    pub name: &'a str,
    /// The coarse ACP kind.
    pub kind: Option<&'a str>,
    /// omp's call title.
    pub title: Option<&'a str>,
    /// The agent's own intent line (`i`).
    pub intent: Option<&'a str>,
    /// The serialized arguments.
    pub input: Option<&'a str>,
    /// The file a write or edit acts on.
    pub path: Option<&'a str>,
}

impl std::fmt::Debug for ToolCall<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToolCall")
            .field("name", &self.name)
            .field("kind", &self.kind)
            .field("title", &self.title.map(Redacted))
            .field("intent", &self.intent.map(Redacted))
            .field("input", &self.input.map(Redacted))
            .field("path", &self.path.map(Redacted))
            .finish()
    }
}

/// What a call is doing. `Debug` prints the length of `doing` only.
#[derive(Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the fields of the TS type")]
pub struct ToolDescription {
    /// "Running a shell command", "Editing src/app.ts", ...
    pub doing: String,
    /// The verb phrase the compact head shows while the call is open.
    pub verb: &'static str,
    /// The line says something specific; false for the generic fallback ("Working with a tool").
    pub informative: bool,
}

impl std::fmt::Debug for ToolDescription {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToolDescription")
            .field("doing", &Redacted(&self.doing))
            .field("verb", &self.verb)
            .field("informative", &self.informative)
            .finish()
    }
}

/// `VERB_BY_KIND` and `NOUN_BY_KIND`.
fn words(kind: ChipKind) -> (&'static str, &'static str) {
    match kind {
        ChipKind::Read => ("Reading", "a file"),
        ChipKind::Search => ("Searching", "the workspace"),
        ChipKind::Edit => ("Editing", "a file"),
        ChipKind::Write => ("Writing", "a file"),
        ChipKind::Run => ("Running", "a shell command"),
        ChipKind::Fetch => ("Fetching", "a web resource"),
        ChipKind::Task => ("Delegating", "to subagents"),
        ChipKind::Other => ("Working with", "a tool"),
    }
}

/// The first meaningful line of the arguments, cut to 96 units. Arguments serialized as a JSON object give
/// their subject value; an object that does not parse (clipped) has none.
fn first_arg_line(input: &str) -> String {
    let raw = js_trim(input);
    // Held here so the subject can borrow from it.
    let object;
    let t = if raw.starts_with('{') {
        object = Value::parse(raw).ok();
        object
            .as_ref()
            .and_then(|o| {
                SUBJECT_KEYS
                    .iter()
                    .find_map(|k| o.get(k)?.as_str().map(js_trim).filter(|v| !v.is_empty()))
            })
            .map_or("", |v| v.split('\n').next().unwrap_or(v))
    } else {
        raw.split('\n')
            .map(js_trim)
            .find(|l| !l.is_empty())
            .unwrap_or("")
    };
    if utf16_len(t) > 96 {
        let cut: Cow<'_, str> = utf16_prefix(t, 95);
        format!("{cut}\u{2026}")
    } else {
        t.to_owned()
    }
}

/// `describeTool`.
#[must_use]
pub fn describe_tool(i: &ToolCall<'_>) -> ToolDescription {
    let kind = classify_tool(match i.kind {
        Some(k) if !k.is_empty() && k != "other" => k,
        _ => i.name,
    });
    let (verb, noun) = words(kind);
    let said = |doing: String| ToolDescription {
        doing,
        verb,
        informative: true,
    };
    let intent = js_trim(i.intent.unwrap_or(""));
    if !intent.is_empty() {
        return said(intent.to_owned());
    }
    let title = js_trim(i.title.unwrap_or(""));
    if !title.is_empty() && title.contains(is_js_space) {
        let lower = title.to_lowercase();
        let bare = lower == js_trim(i.name).to_lowercase()
            || lower == js_trim(i.kind.unwrap_or("")).to_lowercase();
        if !bare {
            return said(title.to_owned());
        }
    }
    let path = js_trim(i.path.unwrap_or(""));
    let subject = if path.is_empty() {
        Cow::Owned(first_arg_line(i.input.unwrap_or("")))
    } else {
        Cow::Borrowed(path)
    };
    if !subject.is_empty() {
        return said(format!("{verb} {subject}"));
    }
    ToolDescription {
        doing: format!("{verb} {noun}"),
        verb,
        informative: false,
    }
}
