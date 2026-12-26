// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Tool-step models for the chat activity window: what a call is doing (`tool_describe.ts`), which calls
//! fold into a summary line (`tool_fold.ts`), restored-turn labels (`steps_restore.ts`), turn-recovery
//! predicates (`turn_restore.ts`) and the result-window line (`result_window_view.ts`). All pure.

use std::collections::BTreeMap;

use super::answer::{ChipKind, classify_tool};
use super::toolfail::ToolFailEntry;
use lucid_base::number::to_fixed;
use serde_json::Value as Json;

// ---------------------------------------------------------------------------------------------------------
// tool_describe.ts
// ---------------------------------------------------------------------------------------------------------

/// What a tool call is doing, in plain words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolDescription {
    /// "Running a shell command", "Editing src/app.ts", ...
    pub doing: String,
    /// The verb phrase the compact head shows while the call is open.
    pub verb: &'static str,
    /// The line says something specific; false for the generic fallback ("Working with a tool").
    pub informative: bool,
}

/// One tool call as `describe_tool` sees it. Every field but `name` is optional.
#[derive(Clone, Copy, Debug, Default)]
pub struct ToolCall<'a> {
    /// The tool name (real one once tool-meta reported it).
    pub name: &'a str,
    /// The coarse ACP kind.
    pub kind: Option<&'a str>,
    /// omp's call title.
    pub title: Option<&'a str>,
    /// The agent's own intent (`i`).
    pub intent: Option<&'a str>,
    /// The serialized arguments.
    pub input: Option<&'a str>,
    /// The path a write or edit acts on.
    pub path: Option<&'a str>,
}

fn verb_of(kind: ChipKind) -> &'static str {
    match kind {
        ChipKind::Read => "Reading",
        ChipKind::Search => "Searching",
        ChipKind::Edit => "Editing",
        ChipKind::Write => "Writing",
        ChipKind::Run => "Running",
        ChipKind::Fetch => "Fetching",
        ChipKind::Task => "Delegating",
        ChipKind::Other => "Working with",
    }
}

fn noun_of(kind: ChipKind) -> &'static str {
    match kind {
        ChipKind::Read | ChipKind::Edit | ChipKind::Write => "a file",
        ChipKind::Search => "the workspace",
        ChipKind::Run => "a shell command",
        ChipKind::Fetch => "a web resource",
        ChipKind::Task => "to subagents",
        ChipKind::Other => "a tool",
    }
}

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

/// The first `units` UTF-16 code units of `s` (JS `slice`), never splitting a char.
fn utf16_prefix(s: &str, units: usize) -> &str {
    let mut n = 0;
    for (i, c) in s.char_indices() {
        n += c.len_utf16();
        if n > units {
            return &s[..i];
        }
    }
    s
}

/// The first meaningful line of the arguments; a JSON object gives its subject value.
fn first_arg_line(input: Option<&str>) -> String {
    let raw = input.unwrap_or("").trim();
    let mut t = raw
        .split('\n')
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    let parsed = if raw.starts_with('{') {
        Some(serde_json::from_str::<Json>(raw))
    } else {
        None
    };
    if let Some(parsed) = &parsed {
        t = match parsed {
            // JS `JSON.parse` keeps the LAST of duplicate keys; serde_json does too.
            // Quirk: serde_json rejects lone surrogate escapes (`"\ud800"`) and nesting deeper
            // than 128 that `JSON.parse` accepts; such input reads as a clipped object (no subject).
            Ok(Json::Object(fields)) => SUBJECT_KEYS
                .iter()
                .find_map(|k| fields.get(*k)?.as_str().filter(|s| !s.trim().is_empty()))
                .map_or("", |v| {
                    let v = v.trim();
                    v.find('\n').map_or(v, |end| &v[..end])
                }),
            _ => "", // a clipped object is not a subject
        };
    }
    // Quirk kept: lengths count UTF-16 units like JS; a cut inside a surrogate pair drops that char.
    if t.encode_utf16().count() > 96 {
        format!("{}\u{2026}", utf16_prefix(t, 95))
    } else {
        t.to_owned()
    }
}

/// The doing line for a call: the agent's intent, then a prose title, then a sentence from the tool and
/// its first argument, then a generic sentence keyed on the kind.
#[must_use]
pub fn describe_tool(i: &ToolCall<'_>) -> ToolDescription {
    let kind = classify_tool(match i.kind {
        Some(k) if !k.is_empty() && k != "other" => k,
        _ => i.name,
    });
    let verb = verb_of(kind);
    let intent = i.intent.unwrap_or("").trim();
    if !intent.is_empty() {
        return ToolDescription {
            doing: intent.to_owned(),
            verb,
            informative: true,
        };
    }
    let title = i.title.unwrap_or("").trim();
    let lower = title.to_lowercase();
    let bare = lower == i.name.trim().to_lowercase()
        || lower == i.kind.unwrap_or("").trim().to_lowercase();
    if !title.is_empty() && !bare && title.chars().any(char::is_whitespace) {
        return ToolDescription {
            doing: title.to_owned(),
            verb,
            informative: true,
        };
    }
    let path = i.path.map(str::trim).filter(|p| !p.is_empty());
    let subject = path.map_or_else(|| first_arg_line(i.input), str::to_owned);
    if !subject.is_empty() {
        return ToolDescription {
            doing: format!("{verb} {subject}"),
            verb,
            informative: true,
        };
    }
    ToolDescription {
        doing: format!("{verb} {}", noun_of(kind)),
        verb,
        informative: false,
    }
}

// ---------------------------------------------------------------------------------------------------------
// tool_fold.ts
// ---------------------------------------------------------------------------------------------------------

/// A call shorter than this (ms) is summarized, not shown as a row.
pub const QUICK_MS: f64 = 5_000.0;

/// Where a settled call belongs in the activity window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS union")]
pub enum StepFate {
    /// Its own row.
    Row,
    /// Folded into the quick-calls summary line.
    Quick,
    /// Counted as "processing" on the fold line.
    Processing,
}

/// What `step_fate` reads about a settled call.
#[derive(Clone, Copy, Debug, Default)]
pub struct FateInput {
    /// The doing line says something specific (`ToolDescription::informative`).
    pub informative: bool,
    /// The same call (tool and arguments) already ran this turn.
    pub redundant: bool,
    /// The call's outcome; `None` while no report has arrived.
    pub ok: Option<bool>,
    /// How long the call took, when the settle report said.
    pub elapsed_ms: Option<f64>,
}

/// Where a settled call belongs: a crash, repeat or empty call is processing whatever its length; then
/// length decides between the summary and a row.
#[must_use]
pub fn step_fate(i: &FateInput) -> StepFate {
    if i.ok == Some(false) || i.redundant || !i.informative {
        return StepFate::Processing;
    }
    match i.elapsed_ms {
        Some(ms) if (0.0..QUICK_MS).contains(&ms) => StepFate::Quick,
        _ => StepFate::Row,
    }
}

fn kind_tag(k: ChipKind) -> &'static str {
    match k {
        ChipKind::Read => "read",
        ChipKind::Search => "search",
        ChipKind::Edit => "edit",
        ChipKind::Write => "write",
        ChipKind::Run => "run",
        ChipKind::Fetch => "fetch",
        ChipKind::Task => "task",
        ChipKind::Other => "other",
    }
}

/// The identity of a call for repeat detection: its kind and whitespace-folded, lowercased arguments.
/// Empty when the call carried no arguments (never called a repeat).
#[must_use]
pub fn step_key(name: &str, input: Option<&str>, intent: Option<&str>) -> String {
    let input = input.unwrap_or("").trim();
    let args = if input.is_empty() {
        intent.unwrap_or("").trim()
    } else {
        input
    };
    if args.is_empty() {
        return String::new();
    }
    let folded = args
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    format!("{}|{folded}", kind_tag(classify_tool(name)))
}

const ORDER: [ChipKind; 8] = [
    ChipKind::Read,
    ChipKind::Search,
    ChipKind::Edit,
    ChipKind::Write,
    ChipKind::Run,
    ChipKind::Fetch,
    ChipKind::Task,
    ChipKind::Other,
];

fn phrase(k: ChipKind, n: usize) -> String {
    let (one, many) = match k {
        ChipKind::Read => ("read 1 file", "read # files"),
        ChipKind::Search => ("1 search", "# searches"),
        ChipKind::Edit => ("edited 1 file", "edited # files"),
        ChipKind::Write => ("wrote 1 file", "wrote # files"),
        ChipKind::Run => ("ran 1 command", "ran # commands"),
        ChipKind::Fetch => ("fetched 1 page", "fetched # pages"),
        ChipKind::Task => ("1 delegation", "# delegations"),
        ChipKind::Other => ("1 other step", "# other steps"),
    };
    if n == 1 {
        one.to_owned()
    } else {
        many.replacen('#', &n.to_string(), 1)
    }
}

/// The fold line: quick calls by kind, then the processing count ("Read 3 files, 2 searches, ran 1
/// command, processing 2"). Only processing: "Processing (3)". Nothing: "".
#[must_use]
pub fn fold_summary<S: AsRef<str>>(quick: &[S], processing: f64) -> String {
    let mut counts = [0usize; 8];
    for name in quick {
        let k = classify_tool(name.as_ref());
        if let Some(slot) = ORDER.iter().position(|o| *o == k) {
            counts[slot] += 1;
        }
    }
    let mut bits: Vec<String> = ORDER
        .iter()
        .zip(counts)
        .filter(|(_, n)| *n > 0)
        .map(|(k, n)| phrase(*k, n))
        .collect();
    // Quirk kept: a fractional count is floored, and NaN reads as no processing.
    let p = if processing > 0.0 {
        processing.floor()
    } else {
        0.0
    };
    if bits.is_empty() {
        return if p > 0.0 {
            format!("Processing ({p})")
        } else {
            String::new()
        };
    }
    if p > 0.0 {
        bits.push(format!("processing {p}"));
    }
    let line = bits.join(", ");
    let mut chars = line.chars();
    chars
        .next()
        .map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect())
}

// ---------------------------------------------------------------------------------------------------------
// steps_restore.ts (labels only; egui renders text, so the HTML escaping concern does not exist here)
// ---------------------------------------------------------------------------------------------------------

/// One restored tool step.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RestoredTool {
    /// The tool name.
    pub name: String,
    /// Its one-line detail.
    pub detail: String,
}

/// A resumed session's restored activity for one turn (the lucid-steps sidecar).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RestoredTurn {
    /// 1-based user-message ordinal in the omp transcript.
    pub turn: u32,
    /// The thinking text, empty when none.
    pub thinking: String,
    /// The thinking was cut.
    pub thinking_truncated: bool,
    /// The tool steps.
    pub tools: Vec<RestoredTool>,
    /// The failed calls.
    pub fails: Vec<ToolFailEntry>,
}

impl RestoredTurn {
    /// Reads one group the engine sent; `None` without a turn to stand under or with nothing in it.
    fn read(v: &Json) -> Option<Self> {
        let text = |v: &Json| v.as_str().unwrap_or_default().to_owned();
        let tool = |v: &Json| match v.as_str() {
            Some(name) if !name.is_empty() => name.to_owned(),
            _ => "tool".to_owned(),
        };
        let list = |key: &str| v[key].as_array().map(Vec::as_slice).unwrap_or_default();
        let group = Self {
            turn: u32::try_from(v["turn"].as_u64()?).ok().filter(|n| *n > 0)?,
            thinking: text(&v["thinking"]),
            thinking_truncated: v["thinkingTruncated"].as_bool().unwrap_or_default(),
            // A call that cannot be read still counts as one.
            tools: list("tools")
                .iter()
                .map(|call| RestoredTool {
                    name: tool(&call["name"]),
                    detail: text(&call["detail"]),
                })
                .collect(),
            fails: list("fails")
                .iter()
                .map(|call| ToolFailEntry {
                    tool: tool(&call["tool"]),
                    reason: text(&call["reason"]),
                    command: call["command"].as_str().map(str::to_owned),
                    detail: call["detail"].as_str().map(str::to_owned),
                })
                .collect(),
        };
        let empty = group.thinking.is_empty() && group.tools.is_empty() && group.fails.is_empty();
        (!empty).then_some(group)
    }
}

/// The restored activity in the `steps` of a transcript page, by turn. What cannot be read is left out;
/// it never costs the conversation.
#[must_use]
pub fn restored_turns(steps: &Json) -> BTreeMap<u32, RestoredTurn> {
    steps
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(RestoredTurn::read)
        .map(|g| (g.turn, g))
        .collect()
}

/// The title over a restored turn's failed-call rows.
pub const RESTORED_FAILS_TITLE: &str = "Tool Call Actions \u{b7} failed";

/// The collapsed one-line label for a restored turn's tool window: "2 steps · 1 failed", "No tools used".
#[must_use]
pub fn steps_summary(g: &RestoredTurn) -> String {
    let mut bits = Vec::new();
    let n = g.tools.len();
    if n > 0 {
        bits.push(format!("{n} step{}", if n == 1 { "" } else { "s" }));
    }
    if !g.fails.is_empty() {
        bits.push(format!("{} failed", g.fails.len()));
    }
    if bits.is_empty() {
        "No tools used".to_owned()
    } else {
        bits.join(" \u{b7} ")
    }
}

/// The restored thinking block's head label, or `None` when the turn has no thinking.
#[must_use]
pub fn restored_thinking_label(g: &RestoredTurn) -> Option<String> {
    (!g.thinking.is_empty()).then(|| {
        format!(
            "Thinking \u{b7} restored{}",
            if g.thinking_truncated {
                " \u{b7} truncated"
            } else {
                ""
            }
        )
    })
}

/// The restored tool window's head label, or `None` when the turn has no tools and no failures.
#[must_use]
pub fn restored_tools_label(g: &RestoredTurn) -> Option<String> {
    (!g.tools.is_empty() || !g.fails.is_empty())
        .then(|| format!("{} \u{b7} restored", steps_summary(g)))
}

// ---------------------------------------------------------------------------------------------------------
// turn_restore.ts
// ---------------------------------------------------------------------------------------------------------

/// One transcript message used for turn recovery.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecoveryMessage {
    /// "user", "assistant", ...
    pub role: String,
    /// The message text.
    pub text: String,
    /// The turn number, when known.
    pub turn: Option<u32>,
}

/// Keeps prior context but drops the current user/partial-answer pair: everything before the latest user
/// message when its text is `prompt`, else all messages.
#[must_use]
pub fn prior_turn_context<'m>(
    messages: &'m [RecoveryMessage],
    prompt: &str,
) -> &'m [RecoveryMessage] {
    match messages.iter().rposition(|m| m.role == "user") {
        Some(i) if messages[i].text == prompt => &messages[..i],
        _ => messages,
    }
}

/// The engine's view of the current turn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TurnStatus {
    /// The turn identity.
    pub turn_id: String,
    /// The turn is still running.
    pub running: bool,
}

/// Fresh boot adopts only live work; an identified in-flight turn is adopted by identity even if it
/// finished during attachment.
#[must_use]
pub fn can_adopt_turn(status: Option<&TurnStatus>, expected_turn_id: Option<&str>) -> bool {
    // Quirk kept: an empty expected id is falsy in JS and means "no expectation".
    status.is_some_and(|s| match expected_turn_id.filter(|e| !e.is_empty()) {
        Some(e) => s.turn_id == e,
        None => s.running,
    })
}

/// The canonical answer: the supplied one when present (even empty), else the current one.
#[must_use]
pub fn canonical_turn_answer<'a>(current: &'a str, supplied: Option<&'a str>) -> &'a str {
    supplied.unwrap_or(current)
}

/// Inputs for [`should_reprobe_status`].
#[derive(Clone, Copy, Debug, Default)]
pub struct ReprobeInput {
    /// The quiet Reconnect button shows.
    pub reconnect_shown: bool,
    /// The engine answered at the previous check.
    pub engine_was_answering: bool,
    /// The engine answers now.
    pub engine_answering: bool,
}

/// May the Reconnect button heal itself: only on the silent-to-answering edge while it shows.
#[must_use]
pub fn should_reprobe_status(i: ReprobeInput) -> bool {
    i.reconnect_shown && i.engine_answering && !i.engine_was_answering
}

// ---------------------------------------------------------------------------------------------------------
// result_window_view.ts (+ humanBytes from result_window.ts)
// ---------------------------------------------------------------------------------------------------------

/// How much of one tool result the model was shown, and where the rest is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ResultSpill {
    /// Size of the whole result.
    pub stored_bytes: f64,
    /// Size of the head and tail view the model received.
    pub shown_bytes: f64,
    /// omp's session artifact id holding the whole result, when saved.
    pub artifact_id: Option<String>,
}

/// "512 B", "3.7 KB", "2.1 MB"; non-finite or negative reads "0 B".
#[must_use]
pub fn human_bytes(n: f64) -> String {
    if !n.is_finite() || n < 0.0 {
        "0 B".to_owned()
    } else if n < 1024.0 {
        format!("{} B", n.round())
    } else if n < 1024.0 * 1024.0 {
        format!("{} KB", to_fixed(n / 1024.0, 1))
    } else {
        format!("{} MB", to_fixed(n / (1024.0 * 1024.0), 1))
    }
}

/// `Output: 3.7 KB shown to the model of 2.1 MB · rest stored as artifact 0`.
#[must_use]
pub fn result_window_line(s: &ResultSpill) -> String {
    let wher = s.artifact_id.as_ref().map_or_else(
        || "rest not stored".to_owned(),
        |a| format!("rest stored as artifact {a}"),
    );
    format!(
        "Output: {} shown to the model of {} \u{b7} {wher}",
        human_bytes(s.shown_bytes),
        human_bytes(s.stored_bytes)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(i: ToolCall<'_>) -> ToolDescription {
        describe_tool(&i)
    }
    fn call(name: &str) -> ToolCall<'_> {
        ToolCall {
            name,
            ..ToolCall::default()
        }
    }

    #[test]
    fn describe_intent_wins() {
        let c = ToolCall {
            intent: Some("Running the lane tests"),
            title: Some("bun test"),
            input: Some("bun test"),
            ..call("bash")
        };
        assert_eq!(d(c).doing, "Running the lane tests");
    }

    #[test]
    fn describe_prose_title_beats_sentence() {
        assert_eq!(
            d(ToolCall {
                title: Some("Reading model role settings"),
                ..call("other")
            })
            .doing,
            "Reading model role settings"
        );
        let c = ToolCall {
            kind: Some("execute"),
            title: Some("bash"),
            input: Some("bun test desktop"),
            ..call("bash")
        };
        assert_eq!(d(c).doing, "Running bun test desktop");
        assert_eq!(
            d(ToolCall {
                title: Some("execute"),
                ..call("execute")
            })
            .doing,
            "Running a shell command"
        );
    }

    #[test]
    fn describe_sentence_from_path_or_first_line() {
        assert_eq!(
            d(ToolCall {
                path: Some("src/app.ts"),
                ..call("edit")
            })
            .doing,
            "Editing src/app.ts"
        );
        assert_eq!(
            d(ToolCall {
                input: Some("TODO\n  in: src"),
                ..call("grep")
            })
            .doing,
            "Searching TODO"
        );
        let long = "x".repeat(200);
        assert!(
            d(ToolCall {
                input: Some(&long),
                ..call("read")
            })
            .doing
            .chars()
            .count()
                < 120
        );
        let obj = "{\n  \"path\": \"desktop/turn_progress.ts\",\n  \"limit\": 40\n}";
        assert_eq!(
            d(ToolCall {
                input: Some(obj),
                ..call("read")
            })
            .doing,
            "Reading desktop/turn_progress.ts"
        );
        assert!(
            !d(ToolCall {
                input: Some("{\n  \"flag\": true"),
                ..call("other")
            })
            .informative
        );
    }

    #[test]
    fn describe_generic_fallback() {
        assert_eq!(d(call("other")).doing, "Working with a tool");
        assert!(
            !d(ToolCall {
                title: Some("tool"),
                ..call("tool")
            })
            .informative
        );
        assert!(
            d(ToolCall {
                input: Some("a.ts"),
                ..call("read")
            })
            .informative
        );
        assert_eq!(d(call("fetch")).doing, "Fetching a web resource");
        assert_eq!(d(call("task")).verb, "Delegating");
    }

    #[test]
    fn fate_quick_line() {
        let good = FateInput {
            informative: true,
            redundant: false,
            ok: Some(true),
            elapsed_ms: None,
        };
        assert_eq!(
            step_fate(&FateInput {
                elapsed_ms: Some(QUICK_MS - 1.0),
                ..good
            }),
            StepFate::Quick
        );
        assert_eq!(
            step_fate(&FateInput {
                elapsed_ms: Some(QUICK_MS),
                ..good
            }),
            StepFate::Row
        );
        assert_eq!(
            step_fate(&FateInput {
                ok: Some(false),
                elapsed_ms: Some(60_000.0),
                ..good
            }),
            StepFate::Processing
        );
        assert_eq!(
            step_fate(&FateInput {
                redundant: true,
                elapsed_ms: Some(60_000.0),
                ..good
            }),
            StepFate::Processing
        );
        assert_eq!(
            step_fate(&FateInput {
                informative: false,
                elapsed_ms: Some(60_000.0),
                ..good
            }),
            StepFate::Processing
        );
        assert_eq!(
            step_fate(&FateInput {
                ok: Some(false),
                elapsed_ms: Some(100.0),
                ..good
            }),
            StepFate::Processing
        );
        assert_eq!(
            step_fate(&FateInput {
                informative: true,
                ..FateInput::default()
            }),
            StepFate::Row
        );
        assert_eq!(
            step_fate(&FateInput {
                elapsed_ms: Some(f64::NAN),
                ..good
            }),
            StepFate::Row
        );
    }

    #[test]
    fn step_key_matches_across_whitespace() {
        assert_eq!(
            step_key("bash", Some("git  status\n"), None),
            step_key("execute", Some("git status"), None)
        );
        assert_ne!(
            step_key("read", Some("a.ts"), None),
            step_key("bash", Some("a.ts"), None)
        );
        assert_eq!(step_key("tool", Some(""), Some("")), "");
    }

    #[test]
    fn fold_summary_order_and_processing() {
        assert_eq!(
            fold_summary(&["bash", "read", "grep", "read", "grep", "read"], 2.0),
            "Read 3 files, 2 searches, ran 1 command, processing 2"
        );
        assert_eq!(fold_summary::<&str>(&[], 3.0), "Processing (3)");
        assert_eq!(fold_summary::<&str>(&[], 0.0), "");
    }

    fn turn() -> RestoredTurn {
        RestoredTurn {
            turn: 1,
            ..RestoredTurn::default()
        }
    }
    fn tool(name: &str) -> RestoredTool {
        RestoredTool {
            name: name.into(),
            detail: String::new(),
        }
    }
    fn fail() -> ToolFailEntry {
        ToolFailEntry {
            tool: "bash".into(),
            reason: "r".into(),
            command: None,
            detail: None,
        }
    }

    #[test]
    fn steps_summary_counts() {
        assert_eq!(
            steps_summary(&RestoredTurn {
                tools: vec![tool("a")],
                ..turn()
            }),
            "1 step"
        );
        let g = RestoredTurn {
            tools: vec![tool("a"), tool("b")],
            fails: vec![fail()],
            ..turn()
        };
        assert_eq!(steps_summary(&g), "2 steps \u{b7} 1 failed");
        assert_eq!(steps_summary(&turn()), "No tools used");
    }

    #[test]
    fn restored_labels() {
        let g = RestoredTurn {
            thinking: "let me plan".into(),
            ..turn()
        };
        assert_eq!(
            restored_thinking_label(&g).as_deref(),
            Some("Thinking \u{b7} restored")
        );
        assert_eq!(restored_tools_label(&g), None); // no tool window without tools
        let t = RestoredTurn {
            thinking: "x".into(),
            thinking_truncated: true,
            ..turn()
        };
        assert!(restored_thinking_label(&t).is_some_and(|l| l.contains("\u{b7} truncated")));
        let f = RestoredTurn {
            fails: vec![fail()],
            ..turn()
        };
        assert_eq!(
            restored_tools_label(&f).as_deref(),
            Some("1 failed \u{b7} restored")
        );
        assert_eq!(restored_thinking_label(&f), None);
    }

    #[test]
    fn canonical_answer() {
        assert_eq!(
            canonical_turn_answer(
                "partial answer plus a long reconnect warning",
                Some("ready")
            ),
            "ready"
        );
        assert_eq!(canonical_turn_answer("stale answer", Some("")), "");
        assert_eq!(canonical_turn_answer("answer", None), "answer");
    }

    fn live(id: &str) -> TurnStatus {
        TurnStatus {
            turn_id: id.into(),
            running: true,
        }
    }
    fn done(id: &str) -> TurnStatus {
        TurnStatus {
            turn_id: id.into(),
            running: false,
        }
    }

    #[test]
    fn adopt_turn() {
        assert!(!can_adopt_turn(None, None));
        assert!(can_adopt_turn(Some(&live("current")), None));
        assert!(!can_adopt_turn(Some(&done("old")), None));
        assert!(can_adopt_turn(Some(&done("current")), Some("current")));
        assert!(!can_adopt_turn(Some(&live("other")), Some("current")));
        assert!(!can_adopt_turn(Some(&done("other")), Some("current")));
        assert!(!can_adopt_turn(None, Some("current")));
    }

    fn m(role: &str, text: &str) -> RecoveryMessage {
        RecoveryMessage {
            role: role.into(),
            text: text.into(),
            turn: None,
        }
    }

    #[test]
    fn prior_context() {
        let msgs = [
            m("user", "earlier"),
            m("assistant", "earlier answer"),
            m("user", "continue"),
            m("assistant", "partial"),
        ];
        assert_eq!(prior_turn_context(&msgs, "continue"), &msgs[..2]);
        let msgs = [m("user", "previous"), m("assistant", "answer")];
        assert_eq!(prior_turn_context(&msgs, "new prompt"), &msgs[..]);
        let none: &[RecoveryMessage] = &[];
        assert_eq!(prior_turn_context(none, "new prompt"), none);
        let msgs = [
            m("user", "again"),
            m("assistant", "first result"),
            m("user", "again"),
            m("assistant", "partial second result"),
        ];
        assert_eq!(prior_turn_context(&msgs, "again"), &msgs[..2]);
    }

    #[test]
    fn reprobe() {
        let r = |[a, b, c]: [bool; 3]| {
            should_reprobe_status(ReprobeInput {
                reconnect_shown: a,
                engine_was_answering: b,
                engine_answering: c,
            })
        };
        assert!(r([true, false, true]));
        assert!(!r([true, false, false]));
        assert!(!r([true, true, true]));
        assert!(!r([true, true, false]));
        assert!(!r([false, false, true]));
    }

    // Golden pairs from the real TS modules: native/fixtures/lucid-ui/chat/gen_steps.ts.
    const GOLDEN: &str = include_str!("../../../../../fixtures/lucid-ui/chat/steps.json");

    fn s<'a>(j: &'a Json, k: &str) -> Option<&'a str> {
        j.get(k).and_then(Json::as_str)
    }

    #[test]
    fn golden_fixture() {
        let g = serde_json::from_str::<Json>(GOLDEN).expect("fixture parses");
        for c in g
            .get("describe")
            .and_then(Json::as_array)
            .expect("describe")
        {
            let i = c.get("in").expect("in");
            let call = ToolCall {
                name: s(i, "name").expect("name"),
                kind: s(i, "kind"),
                title: s(i, "title"),
                intent: s(i, "intent"),
                input: s(i, "input"),
                path: s(i, "path"),
            };
            let o = c.get("out").expect("out");
            let got = describe_tool(&call);
            assert_eq!(got.doing, s(o, "doing").expect("doing"), "{call:?}");
            assert_eq!(got.verb, s(o, "verb").expect("verb"));
            assert_eq!(
                Some(got.informative),
                o.get("informative").and_then(Json::as_bool)
            );
        }
        for c in g.get("stepKey").and_then(Json::as_array).expect("stepKey") {
            let got = step_key(s(c, "name").expect("name"), s(c, "input"), s(c, "intent"));
            assert_eq!(got, s(c, "out").expect("out"));
        }
        for c in g.get("fold").and_then(Json::as_array).expect("fold") {
            let quick: Vec<&str> = c
                .get("quick")
                .and_then(Json::as_array)
                .expect("quick")
                .iter()
                .filter_map(Json::as_str)
                .collect();
            let p = c
                .get("processing")
                .and_then(Json::as_f64)
                .expect("processing");
            assert_eq!(fold_summary(&quick, p), s(c, "out").expect("out"));
        }
        for c in g.get("spill").and_then(Json::as_array).expect("spill") {
            let i = c.get("in").expect("in");
            let spill = ResultSpill {
                stored_bytes: i.get("storedBytes").and_then(Json::as_f64).expect("stored"),
                shown_bytes: i.get("shownBytes").and_then(Json::as_f64).expect("shown"),
                artifact_id: s(i, "artifactId").map(str::to_owned),
            };
            assert_eq!(result_window_line(&spill), s(c, "out").expect("out"));
        }
    }

    #[test]
    fn human_bytes_rounds_like_to_fixed() {
        assert_eq!(super::to_fixed(0.15, 1), "0.1");
        // 1177.6 / 1024 is just under 1.15: JS reads "1.1", a tie-up shortcut "1.2".
        assert_eq!(human_bytes(1177.6), "1.1 KB");
        assert_eq!(human_bytes(2.25 * 1024.0 * 1024.0), "2.3 MB");
    }
}
