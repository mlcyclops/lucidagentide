// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A question as a person gets it: what will run, in separate parts, and what can be answered.

use std::fmt;

use lucid_policy::egress_policy::RememberKind;
use serde_json::{Value, json};

use super::Verdict;
use super::text::{Text, is_blank, visible_line};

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
    /// This site from now on, kept by [`Judge::remember`](super::Judge::remember).
    Site,
    /// Every site from now on, kept by [`Judge::remember`](super::Judge::remember).
    EverySite,
    /// This folder until the user takes it back, kept by [`Judge::remember`](super::Judge::remember).
    Folder,
    /// No.
    Refuse,
}

impl Meaning {
    /// Whether the answer counts for more than this turn.
    pub(super) fn stands(self) -> bool {
        match self {
            Self::Program | Self::Everything | Self::Site | Self::EverySite | Self::Folder => true,
            Self::Once | Self::Turn | Self::Refuse => false,
        }
    }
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

/// A site the agent wants to visit, or a file it wants to open in the browser.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the rule builds it")]
pub struct Site {
    /// The address as the call gives it.
    pub address: String,
    /// It is a file of this machine, so there is no site to remember.
    pub local_file: bool,
    /// What "always allow this site" keeps besides, for a name that asked about its address.
    pub remember: Option<RememberKind>,
}

/// A folder the agent wants for good.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the rule builds it")]
pub struct Folder {
    /// The folder.
    pub path: String,
    /// It may write there too.
    pub write: bool,
    /// Why, in the agent's words.
    pub reason: String,
}

impl Folder {
    /// How far the access goes.
    pub fn access(&self) -> &'static str {
        if self.write { "read-write" } else { "read" }
    }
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

/// Arguments that say what a call runs or opens, each of which a person takes for all of it when it stands alone.
const SUBJECTS: [&str; 8] = [
    "command", "cmd", "script", "code", "source", "input", "query", "url",
];
/// Those that are shown without their name.
const ALONE: [&str; 6] = ["command", "cmd", "script", "code", "query", "url"];

/// The shown part of `text`, and how much is missing.
fn shown(text: &Text) -> String {
    match text.length() - text.shown().chars().count() {
        0 => text.shown().to_owned(),
        left => format!(
            "{} … ({left} more characters, not shown here)",
            text.shown()
        ),
    }
}

/// `text` with a bar before each of its lines, so that none passes for a line of LUCID's.
fn barred(text: &str) -> String {
    format!("  | {}", text.replace('\n', "\n  | "))
}

/// `text` below its label, or beside it.
fn labelled(label: &str, text: &Text) -> String {
    let text = shown(text);
    if text.contains('\n') {
        format!("{label}:\n{}", barred(&text))
    } else {
        format!("{label}: {text}")
    }
}

/// `text` without a label. `beside`: LUCID's own lines that follow.
fn by_itself(text: &Text, beside: &[String]) -> String {
    let text = shown(text);
    let ours = |line: &str| {
        let line = line.trim_start();
        line.starts_with("folder:") || line.starts_with("variable ")
    };
    if text.contains('\n') && (!beside.is_empty() || text.lines().any(ours)) {
        barred(&text)
    } else {
        text
    }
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
    /// Set when it is about a site or a file in the browser.
    pub site: Option<Site>,
    /// Set when it is about a folder for good.
    pub grant: Option<Folder>,
    /// Whose rule would have let the call through ([`Judge::note`](super::Judge::note)).
    pub note: Option<String>,
    /// What can be answered.
    pub choices: Vec<Choice>,
}

impl Question {
    /// What `verdict` asks about, and nothing of the call yet.
    pub fn about(verdict: &Verdict) -> Self {
        let (mut command, mut site, mut grant) = (None, None, None);
        match verdict {
            Verdict::AskCommand(asked) => command = Some(asked.clone()),
            Verdict::AskSite { site: asked, .. } => site = Some(asked.clone()),
            Verdict::AskFolder(asked) => grant = Some(asked.clone()),
            Verdict::Ask | Verdict::Allow { .. } | Verdict::Refuse { .. } => {}
        }
        Self {
            id: String::new(),
            tool: None,
            kind: None,
            said: Vec::new(),
            arguments: None,
            folder: None,
            environment: Vec::new(),
            description: None,
            command,
            site,
            grant,
            note: None,
            choices: Vec::new(),
        }
    }

    /// Whether the choices are LUCID's own: omp hears of yes or no only.
    pub(super) fn has_own_choices(&self) -> bool {
        self.command.is_some() || self.site.is_some() || self.grant.is_some()
    }

    /// A command is allowed by what a person read, so one that is not shown in full can only be refused.
    pub(super) fn hides_a_part_of_a_command(&self) -> bool {
        let given = self.arguments.iter().flatten().map(|a| &a.value);
        let mut texts = given
            .chain(&self.folder)
            .chain(self.environment.iter().map(|a| &a.value))
            .chain(self.description.iter().filter(|_| self.arguments.is_none()));
        self.command.is_some() && texts.any(Text::is_cut)
    }

    /// Whether the command or the code is all that runs. In a call of any other tool it may be one part of many.
    fn is_shell(&self) -> bool {
        matches!(self.tool.as_deref(), Some("bash" | "eval"))
    }

    /// Whether the call takes something to its site. The card for a visit has room for the address only, so such a
    /// call gets the card of a tool, with every argument.
    fn sends_more(&self) -> bool {
        let tool = self.tool.as_deref().unwrap_or_default();
        let sends = matches!(tool, "" | "write" | "edit" | "ast_edit") || tool.starts_with("mcp__");
        sends && self.arguments.as_ref().is_some_and(|all| all.len() > 1)
    }

    /// What the window shows first: the command or the code of a shell, or a call's only argument, by itself when it
    /// says what runs or opens, else every argument on a line of its own (`argumentText` of
    /// `desktop/tool_approval.ts`), and what changes how it runs.
    fn detail(&self) -> String {
        let arguments = self.arguments.as_deref().unwrap_or_default();
        let mut subjects = arguments.iter().filter(|a| SUBJECTS.contains(&&*a.name));
        let alone = match (subjects.next(), subjects.next()) {
            (Some(one), None) if self.is_shell() || arguments.len() == 1 => Some(one),
            _ => None,
        }
        .filter(|a| ALONE.contains(&&*a.name) && !is_blank(a.value.whole()));
        let mut beside: Vec<String> = Vec::new();
        beside.extend(self.folder.iter().map(|f| labelled("folder", f)));
        let set = |a: &Argument| labelled(&format!("variable {}", a.name), &a.value);
        beside.extend(self.environment.iter().map(set));
        let own = || self.description.iter().chain(&self.said).next();
        let mut lines: Vec<String> = match (alone, &self.arguments) {
            (Some(subject), _) => vec![by_itself(&subject.value, &beside)],
            (None, Some(_)) => arguments
                .iter()
                .map(|a| labelled(&a.name, &a.value))
                .collect(),
            (None, None) => Vec::new(),
        };
        if lines.is_empty() {
            lines.extend(own().map(|text| by_itself(text, &beside)));
        }
        lines.append(&mut beside);
        lines.join("\n")
    }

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
            "detail": self.detail(),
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
        if let Some(site) = self.site.as_ref().filter(|_| !self.sends_more()) {
            out["egress"] = json!(true);
            out["localFile"] = json!(site.local_file);
            out["url"] = json!(visible_line(&site.address));
            out["detail"] = out["url"].clone();
        }
        if let Some(folder) = &self.grant {
            let mut detail = format!("{} access to {}", folder.access(), folder.path);
            if !folder.reason.is_empty() {
                detail = format!("{detail} - {}", folder.reason);
            }
            out["detail"] = json!(visible_line(&detail));
        }
        if let Some(command) = &self.command {
            out["tool"] = json!("exec");
            out["exec"] = json!(true);
            out["reason"] = json!(command.reason);
            out["danger"] = json!(command.always_ask);
            if let Some(program) = &command.program {
                out["program"] = json!(visible_line(program));
            }
        }
        if let Some(note) = &self.note {
            out["note"] = json!(visible_line(note));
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
        if let Some(note) = &self.note {
            write!(f, "\n{}", visible_line(note))?;
        }
        Ok(())
    }
}
