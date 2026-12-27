// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A question as a person gets it: what will run, in separate parts, and what can be answered.

use std::fmt;

use serde_json::{Value, json};

use super::text::{Text, visible_line};

/// What an option means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "a new meaning must be handled")]
pub enum Meaning {
    /// This call.
    Once,
    /// Until the turn ends: every further command that starts only programs of this one and reaches
    /// no further. When its programs cannot be told: this very call again. For a command that is
    /// always asked about: this call.
    Turn,
    /// This program from now on, kept by [`Judge::remember`](super::Judge::remember).
    Program,
    /// Every command from now on, kept by [`Judge::remember`](super::Judge::remember).
    Everything,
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
    pub kind: String,
    /// What it means.
    pub meaning: Meaning,
}

impl Choice {
    pub(super) fn new(id: &str, name: &str, kind: &str, meaning: Meaning) -> Self {
        Self {
            id: id.into(),
            name: visible_line(name),
            kind: kind.into(),
            meaning,
        }
    }
}

/// What the rule says about a command. The command itself is shown as omp sent it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the rule builds it")]
pub struct Command {
    /// The program that can be allowed by name; None for a compound command, and for one that
    /// starts a program an option or a script names.
    pub program: Option<String>,
    /// Why it asks.
    pub reason: String,
    /// Asked every time, whatever was allowed before, and never allowed by name.
    pub always_ask: bool,
    /// Every program it starts; empty when they cannot all be told.
    pub programs: Vec<String>,
    /// How far it reaches, as a rank: a higher one changes more.
    pub reach: u8,
}

/// One argument of a call, or one variable of its environment.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Argument {
    /// Its name; empty when the arguments are no object.
    pub name: String,
    /// Its value: a text as it is, anything else as JSON.
    pub value: Text,
}

/// A question that waits for a person. Its [`Display`](fmt::Display) is the whole question as plain
/// text.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Question {
    /// Its id, never used twice, also not by another engine. Empty in the log of a request nobody
    /// was asked about.
    pub id: String,
    /// The exact name of the tool; None when omp does not say it.
    pub tool: Option<String>,
    /// omp's kind of the tool.
    pub kind: Option<String>,
    /// What the call is called: words the agent may have chosen. They do not say what runs.
    pub said: Vec<Text>,
    /// Every argument, in order; None when omp does not give them.
    pub arguments: Option<Vec<Argument>>,
    /// The folder it runs in, when the call names one.
    pub folder: Option<Text>,
    /// The variables the call sets.
    pub environment: Vec<Argument>,
    /// omp's own description.
    pub description: Option<Text>,
    /// Set when the rule judged it as a command.
    pub command: Option<Command>,
    /// What can be answered.
    pub choices: Vec<Choice>,
}

impl Question {
    /// Every text with its part and its label.
    fn texts(&self) -> impl Iterator<Item = (String, String, &Text)> {
        let list = |key: &'static str, label: &'static str, list| {
            <[Argument]>::iter(list)
                .enumerate()
                .map(move |(i, a)| (format!("{key}/{i}"), format!("{label}{}", a.name), &a.value))
        };
        let arguments = self.arguments.as_deref().unwrap_or_default();
        let said = "The agent calls it (not checked)";
        list("arguments", "Argument ", arguments)
            .chain(
                self.folder
                    .iter()
                    .map(|t| ("folder".into(), "Folder".into(), t)),
            )
            .chain(list("environment", "Variable ", &self.environment))
            .chain(
                self.description
                    .iter()
                    .map(|t| ("description".into(), "omp describes it as".into(), t)),
            )
            .chain(
                self.said
                    .iter()
                    .enumerate()
                    .map(move |(i, t)| (format!("said/{i}"), said.into(), t)),
            )
    }

    /// The text a `rest` in [`TurnEvent::to_json`](super::TurnEvent::to_json) names.
    pub fn text(&self, part: &str) -> Option<&Text> {
        self.texts()
            .find(|(key, ..)| key == part)
            .map(|(.., text)| text)
    }

    pub(super) fn to_json(&self) -> Value {
        let options: Vec<Value> = self
            .choices
            .iter()
            .map(|c| json!({ "optionId": c.id, "name": c.name, "kind": c.kind }))
            .collect();
        let list = |key: &str, list: &[Argument]| -> Vec<Value> {
            let one = |(i, a): (usize, &Argument)| {
                let mut out = a.value.to_json(&format!("{key}/{i}"));
                out["name"] = json!(a.name);
                out
            };
            list.iter().enumerate().map(one).collect()
        };
        let said = self.said.iter().enumerate();
        let mut out = json!({
            "type": "permission",
            "id": self.id,
            "tool": self.tool.as_ref().or(self.kind.as_ref()).map_or("tool", String::as_str),
            "detail": self.to_string(),
            "options": options,
            "asks": {
                "tool": self.tool,
                "kind": self.kind,
                "said": said.map(|(i, t)| t.to_json(&format!("said/{i}"))).collect::<Vec<_>>(),
                "arguments": self.arguments.as_ref().map(|a| list("arguments", a)),
                "folder": self.folder.as_ref().map(|t| t.to_json("folder")),
                "environment": list("environment", &self.environment),
                "description": self.description.as_ref().map(|t| t.to_json("description")),
            },
        });
        if let Some(command) = &self.command {
            out["exec"] = json!(true);
            out["reason"] = json!(command.reason);
            out["danger"] = json!(command.always_ask);
            if let Some(program) = &command.program {
                out["program"] = json!(visible_line(program));
            }
        }
        out
    }
}

impl fmt::Display for Question {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (&self.tool, &self.kind) {
            (Some(tool), _) => write!(f, "Tool: {tool}")?,
            (None, Some(kind)) => write!(f, "Tool: not named by omp, of the kind {kind}")?,
            (None, None) => f.write_str("Tool: not named by omp")?,
        }
        if self.arguments.is_none() {
            f.write_str("\nomp does not give the arguments")?;
        }
        for (part, label, text) in self.texts() {
            write!(f, "\n{}", text.print(&label, &part))?;
        }
        if let Some(command) = &self.command {
            if let Some(program) = &command.program {
                write!(f, "\nProgram: {}", visible_line(program))?;
            }
            write!(f, "\nAsked because: {}", visible_line(&command.reason))?;
        }
        Ok(())
    }
}
