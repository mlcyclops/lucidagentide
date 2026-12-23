// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! omp asks whether a tool may run: what is asked, what may be answered, and what omp is told.
//!
//! Nothing here allows by default. Every way out of a question that is not a person's choice of an
//! allowing option, or the rule's, refuses.

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::tool_input::{TOOL_INPUT_CAP, tool_input};
use crate::util::js_string;

/// What an option means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "a new meaning must be handled")]
pub enum Meaning {
    /// This call.
    Once,
    /// Every further call of this program, or of commands without one, until the turn ends.
    Turn,
    /// This program from now on, kept by [`Judge::remember`](super::Judge::remember).
    Program,
    /// Every command from now on, kept by [`Judge::remember`](super::Judge::remember).
    Everything,
    /// omp allows this and keeps it itself.
    OmpKeeps,
    /// No.
    Refuse,
}

/// One answer a person can give.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Choice {
    /// What [`Turns::answer`](super::Turns::answer) takes.
    pub id: String,
    /// The words on the button.
    pub name: String,
    /// The kind the window styles it by.
    pub kind: Option<String>,
    /// What it means.
    pub meaning: Meaning,
}

/// A command, as the rule describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the rule builds it")]
pub struct Command {
    /// The command line.
    pub line: String,
    /// The program that can be allowed by name; None for a compound command.
    pub program: Option<String>,
    /// Why it asks.
    pub reason: String,
    /// Asked every time, whatever was allowed before, and never allowed by name.
    pub always_ask: bool,
}

/// A question that waits for a person.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Question {
    /// Its id, never used twice.
    pub id: String,
    /// The kind of tool.
    pub tool: String,
    /// What it wants to do.
    pub detail: String,
    /// Set for a command.
    pub command: Option<Command>,
    /// What can be answered.
    pub choices: Vec<Choice>,
}

impl Question {
    pub(super) fn to_json(&self) -> Value {
        let options: Vec<Value> = self
            .choices
            .iter()
            .map(|c| {
                let mut option = json!({ "optionId": c.id, "name": c.name });
                if let Some(kind) = &c.kind {
                    option["kind"] = json!(kind);
                }
                option
            })
            .collect();
        let mut out = json!({
            "type": "permission", "id": self.id, "tool": self.tool, "detail": self.detail, "options": options,
        });
        if let Some(command) = &self.command {
            out["exec"] = json!(true);
            out["reason"] = json!(command.reason);
            out["danger"] = json!(command.always_ask);
            if let Some(program) = &command.program {
                out["program"] = json!(program);
            }
        }
        out
    }
}

/// What omp sent, and so what it has to be told.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Asked {
    /// `session/request_permission`.
    Permission {
        tool_call: Value,
        /// Id and kind of each of omp's options, with its name.
        options: Vec<[Option<String>; 3]>,
    },
    /// `elicitation/create` with one choice.
    Form {
        message: String,
        labels: Vec<String>,
    },
}

fn choice(id: &str, name: &str, kind: &str, meaning: Meaning) -> Choice {
    Choice {
        id: id.into(),
        name: name.into(),
        kind: Some(kind.into()),
        meaning,
    }
}

/// A command is asked about with our own options, never omp's.
fn command_question(id: String, command: Command) -> Question {
    let mut choices = vec![
        choice(
            "exec:allow-once",
            "Allow once (this command)",
            "allow",
            Meaning::Once,
        ),
        choice(
            "exec:allow-turn",
            "Allow for the rest of this turn",
            "allow",
            Meaning::Turn,
        ),
        choice("exec:deny", "Block", "reject", Meaning::Refuse),
    ];
    if !command.always_ask && command.program.is_some() {
        choices.splice(
            2..2,
            [
                choice(
                    "exec:allow-program",
                    "Always allow this program",
                    "allow",
                    Meaning::Program,
                ),
                choice(
                    "exec:danger",
                    "Always allow every command",
                    "danger",
                    Meaning::Everything,
                ),
            ],
        );
    }
    Question {
        id,
        tool: "exec".into(),
        detail: command.line.clone(),
        command: Some(command),
        choices,
    }
}

fn is_blank(value: &Value) -> bool {
    value.is_null() || value.as_str().is_some_and(|s| s.trim().is_empty())
}

/// omp's labels that approve. Whole words, as in `elicitationApproval`; a label that also refuses
/// is no approval.
fn approves(label: &str) -> bool {
    let mut words = label
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .map(str::to_ascii_lowercase);
    let first = words.find(|w| !w.is_empty()).unwrap_or_default();
    // omp's own labels begin with the word, `Always` before it when it is kept.
    let word = if first == "always" {
        words.next().unwrap_or_default()
    } else {
        first
    };
    matches!(
        word.as_str(),
        "approve" | "allow" | "yes" | "proceed" | "accept"
    )
}

impl Asked {
    /// None: nothing that can be answered, so it is refused.
    pub(super) fn read(method: &str, params: &Value) -> Option<Self> {
        match method {
            "session/request_permission" => {
                let tool_call = if params["toolCall"].is_null() {
                    &params["tool_call"]
                } else {
                    &params["toolCall"]
                };
                let text = |v: &Value| (!v.is_null()).then(|| js_string(v));
                let options = params["options"].as_array().map(|options| {
                    let read =
                        |o: &Value| [text(&o["optionId"]), text(&o["kind"]), text(&o["name"])];
                    options.iter().map(read).collect()
                });
                Some(Self::Permission {
                    tool_call: tool_call.clone(),
                    options: options.unwrap_or_default(),
                })
            }
            "elicitation/create" => {
                let labels: Vec<String> = params["requestedSchema"]["properties"]["value"]["enum"]
                    .as_array()?
                    .iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect();
                // Any other form is a question of its own, not an approval.
                labels.iter().any(|l| approves(l)).then(|| Self::Form {
                    message: params["message"].as_str().unwrap_or_default().to_owned(),
                    labels,
                })
            }
            _ => None,
        }
    }

    /// omp may leave out what kind of call it asks about; it said so when it announced the call.
    pub(super) fn describe(&mut self, announced: &HashMap<String, [Value; 2]>) {
        let Self::Permission { tool_call, .. } = self else {
            return;
        };
        let known = tool_call["toolCallId"]
            .as_str()
            .and_then(|id| announced.get(id));
        let (Some(known), Some(call)) = (known, tool_call.as_object_mut()) else {
            return;
        };
        for (key, value) in ["kind", "title"].into_iter().zip(known) {
            if call.get(key).is_none_or(is_blank) && !is_blank(value) {
                call.insert(key.to_owned(), value.clone());
            }
        }
    }

    /// The question for a person.
    pub(super) fn question(&self, id: String, command: Option<Command>) -> Question {
        if let Some(command) = command {
            return command_question(id, command);
        }
        match self {
            Self::Permission { tool_call, options } => {
                let of = |v: [&Value; 2], or: &str| {
                    v.into_iter()
                        .find(|v| !v.is_null())
                        .map_or_else(|| or.to_owned(), js_string)
                };
                Question {
                    id,
                    tool: of([&tool_call["kind"], &tool_call["title"]], "tool"),
                    detail: [&tool_call["title"], &tool_call["rawInput"]["command"]]
                        .into_iter()
                        .find(|v| !is_blank(v))
                        .map(js_string)
                        // Nobody can answer a blank question.
                        .or_else(|| tool_input(tool_call, TOOL_INPUT_CAP))
                        .unwrap_or_else(|| "a tool call omp does not describe".into()),
                    command: None,
                    choices: options
                        .iter()
                        .filter_map(|[id, kind, name]| {
                            let id = id.clone().filter(|id| !id.is_empty())?;
                            Some(Choice {
                                name: name.clone().unwrap_or_else(|| id.clone()),
                                meaning: match kind.as_deref() {
                                    Some("allow_once") => Meaning::Once,
                                    Some("allow_always") => Meaning::OmpKeeps,
                                    _ => Meaning::Refuse,
                                },
                                kind: kind.clone(),
                                id,
                            })
                        })
                        .collect(),
                }
            }
            Self::Form { message, labels } => Question {
                id,
                tool: "tool".into(),
                detail: message.clone(),
                command: None,
                choices: labels
                    .iter()
                    .map(|label| {
                        let (kind, meaning) = match label.as_str() {
                            "Approve" | "Approve Once" => ("allow_once", Meaning::Once),
                            l if approves(l) => ("allow_always", Meaning::OmpKeeps),
                            _ => ("reject_once", Meaning::Refuse),
                        };
                        choice(label, label, kind, meaning)
                    })
                    .collect(),
            },
        }
    }

    /// omp's option for `kind`, by its exact kind.
    fn option(&self, wanted: &str) -> Option<&str> {
        match self {
            Self::Permission { options, .. } => options
                .iter()
                .find(|[_, kind, _]| kind.as_deref() == Some(wanted))
                .and_then(|[id, _, _]| id.as_deref()),
            Self::Form { .. } => None,
        }
    }

    /// Allow this call and nothing further. A refusal when omp offers no option for that.
    pub(super) fn allow_once(&self) -> Value {
        match self {
            Self::Permission { .. } => self.option("allow_once").map_or_else(cancelled, selected),
            Self::Form { labels, .. } => labels
                .iter()
                .find(|l| matches!(l.as_str(), "Approve" | "Approve Once"))
                .map_or_else(declined, |l| accepted(l)),
        }
    }

    /// The reply for the choice a person made.
    pub(super) fn reply(&self, question: &Question, choice: &Choice) -> Value {
        let command = question.command.is_some();
        match (self, choice.meaning) {
            // The options of a command are ours; omp hears about this call only.
            (Self::Permission { .. }, Meaning::Refuse) if command => self.refuse(question),
            (Self::Permission { .. }, _) if command => self.allow_once(),
            (Self::Permission { .. }, _) => selected(&choice.id),
            (Self::Form { .. }, Meaning::Refuse) => declined(),
            (Self::Form { .. }, _) if command => self.allow_once(),
            (Self::Form { .. }, _) => accepted(&choice.id),
        }
    }

    /// The reply when nobody allowed it.
    pub(super) fn refuse(&self, question: &Question) -> Value {
        match self {
            Self::Permission { .. } if question.command.is_some() => {
                self.option("reject_once").map_or_else(cancelled, selected)
            }
            Self::Permission { .. } => cancelled(),
            Self::Form { .. } => declined(),
        }
    }
}

fn selected(option: &str) -> Value {
    json!({ "outcome": { "outcome": "selected", "optionId": option } })
}

pub(super) fn cancelled() -> Value {
    json!({ "outcome": { "outcome": "cancelled" } })
}

fn accepted(label: &str) -> Value {
    json!({ "action": "accept", "content": { "value": label } })
}

pub(super) fn declined() -> Value {
    json!({ "action": "decline" })
}
