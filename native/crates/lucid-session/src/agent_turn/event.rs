// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What a turn tells the window, and how it reads omp's updates.

use std::time::Duration;

use serde_json::{Map, Number, Value, json};

use super::question::Question;
use crate::ailoc_log::is_internal_uri;
use crate::tool_code::{TOOL_CODE_CAP, ToolCode, tool_code};
use crate::tool_failure::{tool_failure_command, tool_failure_detail, tool_failure_reason};
use crate::tool_input::{TOOL_INPUT_CAP, tool_input, tool_intent};
use crate::util::js_string;

/// The counts of a turn, as omp last reported them.
#[derive(Debug, Clone, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "the three fields of the update")]
pub struct Usage {
    /// Tokens in the context.
    pub used: Number,
    /// Size of the context window.
    pub size: Number,
    /// Cost so far.
    pub cost: Number,
}

/// One event of a turn, in the order they happened.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum TurnEvent {
    /// A piece of the answer.
    Token(String),
    /// A piece of thinking.
    Thinking(String),
    /// A tool call began.
    Tool {
        /// omp's id of the call.
        id: Option<String>,
        /// Its kind.
        name: String,
        /// Its title.
        detail: String,
        /// The code it writes.
        code: Option<ToolCode>,
        /// Its arguments, when it writes none.
        input: Option<String>,
        /// What the agent says it is for.
        intent: Option<String>,
    },
    /// A tool call ended.
    ToolEnded {
        /// omp's id of the call.
        id: String,
        /// Its kind.
        name: String,
        /// Whether it worked.
        ok: bool,
        /// How long it ran.
        elapsed: Duration,
    },
    /// A tool call failed or was not run.
    ToolFailed {
        /// Its kind.
        tool: String,
        /// Why.
        reason: String,
        /// The command it tried.
        command: Option<String>,
        /// The whole message.
        detail: Option<String>,
    },
    /// The counts.
    Usage(Usage),
    /// A person has to answer: [`Turns::answer`](super::Turns::answer).
    Question(Box<Question>),
    /// The question with this id is over without an answer: its time was up, omp took it back, or
    /// the turn was stopped or ended.
    QuestionGone(String),
    /// Nothing happened for a while.
    Slow {
        /// Since the last event.
        waited: Duration,
        /// The calls that are open.
        pending: Vec<String>,
    },
    /// The turn produced nothing.
    NoResponse {
        /// The model it ran on.
        model: String,
        /// omp's reason for the end.
        stop_reason: Option<String>,
        /// What failed.
        reason: Option<String>,
    },
    /// The turn is over.
    Done {
        /// The whole answer.
        text: String,
        /// The model it ran on.
        model: String,
    },
}

fn code_json(code: &ToolCode) -> Value {
    let mut out = Map::new();
    out.insert("path".into(), json!(code.path));
    for (key, value) in [
        ("content", &code.content),
        ("oldText", &code.old_text),
        ("newText", &code.new_text),
        ("patch", &code.patch),
    ] {
        if let Some(value) = value {
            out.insert(key.into(), json!(value));
        }
    }
    Value::Object(out)
}

impl TurnEvent {
    /// The event as the window's stream carries it (`ChatEvent`).
    pub fn to_json(&self) -> Value {
        let ms = |d: &Duration| u64::try_from(d.as_millis()).unwrap_or(u64::MAX);
        let mut out = match self {
            Self::Token(text) => json!({ "type": "token", "text": text }),
            Self::Thinking(text) => json!({ "type": "thinking", "text": text }),
            Self::Tool {
                id,
                name,
                detail,
                code,
                input,
                intent,
            } => json!({
                "type": "tool", "id": id, "name": name, "detail": detail,
                "code": code.as_ref().map(code_json), "input": input, "intent": intent,
            }),
            Self::ToolEnded {
                id,
                name,
                ok,
                elapsed,
            } => {
                json!({ "type": "tool-meta", "id": id, "name": name, "ok": ok, "elapsedMs": ms(elapsed) })
            }
            Self::ToolFailed {
                tool,
                reason,
                command,
                detail,
            } => json!({
                "type": "block", "tool": tool, "reason": reason, "command": command, "detail": detail,
                "severity": "low", "findings": "", "quarantined": false,
            }),
            Self::Usage(u) => {
                json!({ "type": "usage", "used": u.used, "size": u.size, "cost": u.cost })
            }
            Self::Question(question) => question.to_json(),
            Self::QuestionGone(id) => json!({ "type": "permission-gone", "id": id }),
            Self::Slow { waited, pending } => {
                json!({ "type": "slow", "waitedMs": ms(waited), "pending": pending })
            }
            Self::NoResponse {
                model,
                stop_reason,
                reason,
            } => json!({
                "type": "no-response", "model": model, "stopReason": stop_reason, "reason": reason,
            }),
            Self::Done { text, model } => {
                json!({ "type": "done", "text": text, "model": (!model.is_empty()).then_some(model) })
            }
        };
        // An absent field is absent, not null.
        if let Value::Object(fields) = &mut out {
            fields.retain(|_, v| !v.is_null());
        }
        out
    }
}

/// `String(a ?? b ?? fallback)`.
fn first_string(values: [&Value; 2], fallback: &str) -> String {
    values
        .into_iter()
        .find(|v| !v.is_null())
        .map_or_else(|| fallback.to_owned(), js_string)
}

/// A call that only coordinates background work: it gets no step of its own.
fn is_bookkeeping(input: &Value) -> bool {
    match input["op"].as_str() {
        Some("wait" | "jobs" | "inbox") => true,
        Some("cancel") => input["ids"].is_array(),
        _ => false,
    }
}

/// The step of a `tool_call` update; None for bookkeeping.
pub(super) fn tool_step(update: &Value, resolve: &dyn Fn(&str) -> String) -> Option<TurnEvent> {
    let input = &update["rawInput"];
    if is_bookkeeping(input) {
        return None;
    }
    let path = input["path"].as_str().or(input["file_path"].as_str());
    let code = if path.is_some_and(is_internal_uri) {
        None
    } else {
        tool_code(update, resolve, TOOL_CODE_CAP)
    };
    Some(TurnEvent::Tool {
        id: update["toolCallId"]
            .as_str()
            .filter(|id| !id.is_empty())
            .map(str::to_owned),
        name: first_string([&update["kind"], &update["title"]], "tool"),
        detail: first_string([&update["title"], &input["command"]], ""),
        input: if code.is_some() {
            None
        } else {
            tool_input(update, TOOL_INPUT_CAP)
        },
        code,
        intent: tool_intent(update),
    })
}

/// The kind of a call that ended.
pub(super) fn ended_name(update: &Value) -> String {
    first_string([&update["kind"], &Value::Null], "tool")
}

/// Why a call failed; None when it did not.
pub(super) fn tool_failed(update: &Value) -> Option<TurnEvent> {
    if !matches!(update["status"].as_str(), Some("failed" | "rejected")) {
        return None;
    }
    let some = |text: String| (!text.is_empty()).then_some(text);
    Some(TurnEvent::ToolFailed {
        tool: ended_name(update),
        reason: tool_failure_reason(update).reason,
        command: some(tool_failure_command(update)),
        detail: some(tool_failure_detail(update)),
    })
}

pub(super) fn usage(update: &Value) -> Usage {
    let number = |v: &Value| v.as_number().cloned().unwrap_or_else(|| 0.into());
    Usage {
        used: number(&update["used"]),
        size: number(&update["size"]),
        cost: number(&update["cost"]["amount"]),
    }
}
