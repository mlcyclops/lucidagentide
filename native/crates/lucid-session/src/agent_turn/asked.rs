// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! omp asks whether a tool may run: what it sent, what can be shown of it, and what it is told.
//!
//! Nothing here allows by default. Every way out of a question that is not a person's choice of an
//! allowing option, or the rule's, refuses. What cannot be shown is not asked, it is refused.

use std::collections::HashMap;

use serde_json::{Map, Value, json};

use super::Verdict;
use super::question::{Argument, Choice, Command, Meaning, Question, Site};
use super::text::{Text, is_blank, visible_line};
use crate::util::js_trim;

/// How omp begins its description of a call, before the tool's name.
const HEADER: &str = "Allow tool: ";
/// Characters of a long argument that are looked for in a description that omp cut.
const HEAD: usize = 200;

/// A call as omp announced it, by its id.
#[derive(Debug, Clone)]
pub(super) struct Announced {
    name: Option<String>,
    kind: Option<String>,
    title: Option<String>,
    arguments: Value,
}

/// A text with something to see in it.
fn seen(value: &Value) -> Option<String> {
    value
        .as_str()
        .filter(|s| !is_blank(s))
        .map(ToOwned::to_owned)
}

impl Announced {
    pub(super) fn read(update: &Value) -> Self {
        Self {
            name: seen(&update["name"]),
            kind: seen(&update["kind"]),
            title: seen(&update["title"]),
            arguments: raw_input(update).clone(),
        }
    }
}

fn raw_input(call: &Value) -> &Value {
    if call["rawInput"].is_null() {
        &call["input"]
    } else {
        &call["rawInput"]
    }
}

/// One of omp's options.
#[derive(Debug, Clone)]
struct Offered {
    id: String,
    kind: &'static str,
    name: String,
    meaning: Meaning,
}

impl Offered {
    /// An error for an option whose meaning is not certain. None: omp would keep the answer for
    /// later calls, so it is neither offered nor sent.
    fn read(option: &Value) -> Result<Option<Self>, &'static str> {
        let unknown = "an option without a known meaning";
        let id = option["optionId"].as_str().filter(|id| !is_blank(id));
        // The words say what the kind does.
        let (kind, meaning, name) = match option["kind"].as_str().ok_or(unknown)? {
            "allow_once" => ("allow_once", Meaning::Once, "Allow once"),
            "reject_once" => ("reject_once", Meaning::Refuse, "Reject"),
            "allow_always" | "reject_always" if id.is_some() => return Ok(None),
            _ => return Err(unknown),
        };
        Ok(Some(Self {
            id: id.ok_or(unknown)?.to_owned(),
            kind,
            name: name.to_owned(),
            meaning,
        }))
    }
}

#[derive(Debug, Clone)]
enum Shape {
    /// `session/request_permission`.
    Permission(Vec<Offered>),
    /// `elicitation/create` with one choice, by the labels that answer for this call only.
    Form(Vec<String>),
    /// `elicitation/create` that asks whether a plan may start.
    Plan,
}

/// omp's words for it.
const PLAN: &str = "Approve plan ";
const PLAN_STARTS: &str = "Approve and execute";

/// What omp sent, and so what it has to be told.
#[derive(Debug, Clone)]
pub(super) struct Asked {
    shape: Shape,
    pub(super) tool: Option<String>,
    /// Every name the request goes by, also when they differ.
    pub(super) names: Vec<String>,
    pub(super) kind: Option<String>,
    /// Whether omp announced this very call.
    pub(super) announced: bool,
    pub(super) title: Option<String>,
    /// The title came with the question, so it is omp's.
    omps_title: bool,
    pub(super) arguments: Option<Value>,
    pub(super) description: Option<String>,
    /// omp tells the call in its own words only ([`super::Request::worded`]).
    pub(super) worded: bool,
    /// [`super::Request::call`].
    pub(super) call: Option<Value>,
    /// The sub-agent whose call it is, by its name.
    pub(super) agent: Option<String>,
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

fn approves_once(label: &str) -> bool {
    matches!(label, "Approve" | "Approve Once")
}

fn repeats<T: PartialEq>(list: &[T]) -> bool {
    list.iter().enumerate().any(|(i, a)| list[..i].contains(a))
}

/// The tool omp's description names.
fn described_tool(text: &str) -> Option<String> {
    let name = text.lines().next()?.strip_prefix(HEADER)?;
    (!is_blank(name)).then(|| js_trim(name).to_owned())
}

/// Whether omp left something out of its description: `[…120ch elided…]`.
pub(super) fn is_elided(text: &str) -> bool {
    text.match_indices("ch elided…]").any(|(at, _)| {
        let before = text[..at].trim_end_matches(|c: char| c.is_ascii_digit());
        before.len() < at && before.ends_with("[…")
    })
}

/// What two renderings of one text have in common.
fn squash(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace() && !c.is_control())
        .collect()
}

/// Every text in `value`, with the name it stands under.
fn leaves<'a>(name: &'a str, value: &'a Value, out: &mut Vec<(&'a str, &'a str)>) {
    match value {
        Value::String(text) => out.push((name, text)),
        Value::Array(list) => list.iter().for_each(|v| leaves(name, v, out)),
        Value::Object(fields) => fields.iter().for_each(|(k, v)| leaves(k, v, out)),
        _ => {}
    }
}

/// Whether omp's `text` can be about a call with `arguments`: it shows one of them, and none that it
/// shows under the same label differs.
fn describes(text: &str, arguments: &Value) -> bool {
    let elided = is_elided(text);
    let all = text.contains("\nArguments:\n");
    let page = squash(text);
    let labels: Vec<String> = text
        .lines()
        .filter_map(|l| l.split_once(':'))
        .map(|(label, _)| label.trim().to_ascii_lowercase())
        .collect();
    let mut texts = Vec::new();
    leaves("", arguments, &mut texts);
    let mut found = false;
    for (name, text) in texts {
        // Words of the agent, and the one value omp words anew.
        if matches!(name, "i" | "title" | "language") || is_blank(text) {
            continue;
        }
        let plain = squash(text);
        let quoted: String = text
            .lines()
            .map(|l| squash(json!(l).to_string().trim_matches('"')))
            .collect();
        let shows = |whole: &str| {
            let head = whole.char_indices().nth(HEAD).map_or(whole.len(), |c| c.0);
            page.contains(whole) || (elided && page.contains(&whole[..head]))
        };
        if shows(&plain) || shows(&quoted) {
            found = true;
            continue;
        }
        let labeled = labels
            .iter()
            .any(|l| l == name || (l == "file" && matches!(name, "path" | "file_path")));
        if labeled || (all && !elided) {
            return false;
        }
    }
    found
}

impl Asked {
    /// The question in a request, or why it cannot be asked.
    ///
    /// omp may leave out what it said when it announced the call. A form names no call: it belongs
    /// to the one open call that it describes.
    pub(super) fn read(
        method: &str,
        params: &Value,
        announced: &HashMap<String, Announced>,
    ) -> Result<Self, String> {
        let asked = if method == "elicitation/create" {
            Self::form(params, announced)?
        } else {
            Self::permission(params, announced)?
        };
        let shows_arguments = asked.arguments.as_ref().is_some_and(|arguments| {
            asked.tool.is_some()
                || match arguments {
                    Value::Object(fields) => fields.iter().any(|(k, _)| !is_blank(k)),
                    Value::String(text) => !is_blank(text),
                    _ => true,
                }
        });
        if !shows_arguments && asked.description.is_none() && !asked.omps_title {
            return Err("omp does not say what would run".into());
        }
        if asked.arguments.is_none() && asked.description.as_deref().is_some_and(is_elided) {
            return Err("omp left out a part of what would run".into());
        }
        Ok(asked)
    }

    fn permission(params: &Value, announced: &HashMap<String, Announced>) -> Result<Self, String> {
        let call = if params["toolCall"].is_null() {
            &params["tool_call"]
        } else {
            &params["toolCall"]
        };
        let all = params["options"].as_array().map(Vec::as_slice);
        let all = all.ok_or("an option without a known meaning")?;
        if repeats(&all.iter().map(|o| &o["optionId"]).collect::<Vec<_>>()) {
            return Err("two options with one id".into());
        }
        let options: Result<Vec<Option<Offered>>, _> = all.iter().map(Offered::read).collect();
        let options: Vec<Offered> = options?.into_iter().flatten().collect();
        let known = call["toolCallId"].as_str().and_then(|id| announced.get(id));
        let description: Vec<String> = call["content"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|block| match block["content"]["text"].as_str() {
                Some(text) => text.to_owned(),
                None => block.to_string(),
            })
            .collect();
        let description = Some(description.join("\n")).filter(|d| !is_blank(d));
        let described = description.as_deref().and_then(described_tool);
        let written = described.is_some() && call["kind"] == "other";
        let worded = call["toolCallId"].is_string()
            && (written || (call["title"].is_null() && call["kind"].is_null()));
        // Every name the request goes by, as `askToolName` reads them.
        let names: Vec<String> = [
            known.and_then(|k| k.name.clone()),
            described,
            seen(&call["name"]),
            seen(&call["toolName"]),
            seen(&params["tool"]),
            seen(&params["toolName"]),
        ]
        .into_iter()
        .flatten()
        .collect();
        // Two names: neither is certain.
        let tool = names
            .first()
            .filter(|first| names.iter().all(|n| n == *first))
            .cloned();
        let title = seen(&call["title"]);
        let arguments = [Some(raw_input(call)), known.map(|k| &k.arguments)]
            .into_iter()
            .flatten()
            .find(|v| !v.is_null())
            .cloned();
        Ok(Self {
            shape: Shape::Permission(options),
            tool,
            names,
            kind: seen(&call["kind"]).or_else(|| known?.kind.clone()),
            announced: known.is_some(),
            omps_title: title.is_some(),
            title: title.or_else(|| known?.title.clone()),
            arguments,
            description,
            worded,
            call: Some(call.clone()),
            agent: params["lucidAgent"].as_str().map(str::to_owned),
        })
    }

    fn form(params: &Value, announced: &HashMap<String, Announced>) -> Result<Self, String> {
        let mut labels: Vec<String> = params["requestedSchema"]["properties"]["value"]["enum"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect();
        let message = params["message"].as_str().unwrap_or_default();
        if message.starts_with(PLAN) && labels.iter().any(|l| l == PLAN_STARTS) {
            return Ok(Self {
                shape: Shape::Plan,
                tool: Some("plan".to_owned()),
                names: Vec::new(),
                kind: None,
                announced: false,
                title: None,
                omps_title: false,
                arguments: None,
                description: Some(message.to_owned()),
                worded: false,
                call: None,
                agent: None,
            });
        }
        // Any other form is a question of its own, not an approval.
        if !labels.iter().any(|l| approves(l)) {
            return Err("a form that is no approval".into());
        }
        if repeats(&labels) {
            return Err("two options with one name".into());
        }
        // An approval that omp would keep for later calls is neither offered nor sent.
        labels.retain(|l| approves_once(l) || !approves(l));
        let description = seen(&params["message"]);
        let tool = description.as_deref().and_then(described_tool);
        let mut calls: Vec<&Announced> = Vec::new();
        if let (Some(text), Some(_)) = (&description, &tool) {
            calls = announced
                .values()
                .filter(|call| call.name == tool)
                .filter(|call| {
                    let none = call.arguments.as_object().is_none_or(Map::is_empty);
                    none || describes(text, &call.arguments)
                })
                .collect();
        }
        let call = calls
            .first()
            .filter(|first| calls.iter().all(|c| c.arguments == first.arguments));
        Ok(Self {
            shape: Shape::Form(labels),
            names: tool.iter().cloned().collect(),
            tool,
            kind: call.and_then(|c| c.kind.clone()),
            announced: call.is_some(),
            title: call.and_then(|c| c.title.clone()),
            omps_title: false,
            arguments: call.map(|c| c.arguments.clone()).filter(|a| !a.is_null()),
            description,
            worded: true,
            call: None,
            agent: None,
        })
    }

    /// Whether it asks for the start of a plan.
    pub(super) fn is_plan(&self) -> bool {
        matches!(self.shape, Shape::Plan)
    }

    /// What can be answered: this call, yes or no. omp is answered one call at a time.
    fn omps_choices(&self) -> Vec<Choice> {
        match &self.shape {
            Shape::Permission(options) => options
                .iter()
                .map(|o| Choice::new(&o.id, &o.name, o.kind, o.meaning))
                .collect(),
            Shape::Form(labels) => labels
                .iter()
                .map(|label| {
                    let (kind, meaning) = if approves_once(label) {
                        ("allow_once", Meaning::Once)
                    } else {
                        ("reject_once", Meaning::Refuse)
                    };
                    Choice::new(label, label, kind, meaning)
                })
                .collect(),
            Shape::Plan => vec![
                Choice::new("allow", "Approve and start", "allow_once", Meaning::Once),
                Choice::new("reject", "Keep planning", "reject_once", Meaning::Refuse),
            ],
        }
    }

    /// The question `verdict` puts, without an id yet.
    pub(super) fn question(&self, verdict: &Verdict) -> Question {
        let choices = match verdict {
            Verdict::AskCommand(command) => command_choices(command),
            Verdict::AskSite { site, .. } => site_choices(site),
            Verdict::AskFolder(_) => {
                let words = "Grant until revoked";
                vec![
                    Choice::new("grant:allow", words, "allow", Meaning::Folder),
                    Choice::new("grant:deny", "Deny", "reject", Meaning::Refuse),
                ]
            }
            Verdict::Ask | Verdict::Allow { .. } | Verdict::Refuse { .. } => self.omps_choices(),
        };
        let text = if matches!(verdict, Verdict::AskCommand(_)) {
            Text::of_command
        } else {
            Text::new
        };
        let argument = |name: &str, value: &Value| Argument {
            name: visible_line(name),
            value: match value {
                Value::String(value) => text(value),
                // A value in memory can always be written.
                other => text(&serde_json::to_string_pretty(other).unwrap_or_default()),
            },
        };
        let mut said: Vec<&str> = Vec::new();
        let (mut folder, mut environment) = (None, Vec::new());
        let arguments = self.arguments.as_ref().map(|arguments| {
            let Value::Object(fields) = arguments else {
                return vec![argument("", arguments)];
            };
            let mut list = Vec::with_capacity(fields.len());
            for (name, value) in fields {
                match (name.as_str(), value) {
                    ("cwd", Value::String(path)) => folder = Some(text(path)),
                    ("env", Value::Object(set)) => {
                        environment = set.iter().map(|(k, v)| argument(k, v)).collect();
                    }
                    // omp's field for what the agent says it is doing.
                    ("i", Value::String(words)) if self.announced => said.push(words),
                    _ => list.push(argument(name, value)),
                }
            }
            list
        });
        if let Some(title) = self.title.as_deref()
            && !said.contains(&title)
            && Some(title) != self.tool.as_deref()
            && !self.repeats_an_argument(title)
        {
            said.insert(0, title);
        }
        let line = |text: &Option<String>| text.as_deref().map(visible_line);
        let mut question = Question {
            tool: line(&self.tool),
            kind: line(&self.kind),
            said: said.into_iter().map(Text::new).collect(),
            arguments,
            folder,
            environment,
            description: self
                .description
                .as_deref()
                .filter(|d| !self.repeats_an_argument(d))
                .map(Text::new),
            choices,
            ..Question::about(verdict)
        };
        if question.hides_a_part_of_a_command() {
            question.choices.retain(|c| c.meaning == Meaning::Refuse);
        }
        question
    }

    /// Whether `text` is only the beginning of the command or the code, which are shown in full.
    fn repeats_an_argument(&self, text: &str) -> bool {
        let text = text.trim_end_matches('…');
        let of = |key: &str| self.arguments.as_ref()?.get(key)?.as_str();
        let command = of("command")
            .is_some_and(|line| line.starts_with(text.strip_prefix("$ ").unwrap_or(text)));
        // `[js] title`, then the code.
        let code = of("code").is_some_and(|code| {
            text.split_once('\n')
                .is_some_and(|(_, body)| !body.is_empty() && code.starts_with(body))
        });
        command || code
    }

    /// Allow this call and nothing further; None when omp offers no option for that.
    pub(super) fn allow_once(&self) -> Option<Value> {
        match &self.shape {
            Shape::Permission(options) => options
                .iter()
                .find(|o| o.meaning == Meaning::Once)
                .map(|o| selected(&o.id)),
            Shape::Form(labels) => labels
                .iter()
                .find(|l| approves_once(l))
                .map(|l| accepted(l)),
            Shape::Plan => Some(accepted(PLAN_STARTS)),
        }
    }

    /// The reply for the choice a person made.
    pub(super) fn reply(&self, question: &Question, choice: &Choice) -> Value {
        if question.has_own_choices() || self.is_plan() {
            // Those options are ours; omp hears about this call only.
            return (choice.meaning != Meaning::Refuse)
                .then(|| self.allow_once())
                .flatten()
                .unwrap_or_else(|| self.refuse(question));
        }
        match (&self.shape, choice.meaning) {
            (Shape::Permission(_), _) => selected(&choice.id),
            (Shape::Form(_), Meaning::Once) => accepted(&choice.id),
            (Shape::Form(_) | Shape::Plan, _) => declined(),
        }
    }

    /// The reply when nobody allowed it.
    pub(super) fn refuse(&self, question: &Question) -> Value {
        match &self.shape {
            Shape::Permission(options) if question.has_own_choices() => options
                .iter()
                .find(|o| o.kind == "reject_once")
                .map_or_else(cancelled, |o| selected(&o.id)),
            Shape::Permission(_) => cancelled(),
            Shape::Form(_) | Shape::Plan => declined(),
        }
    }
}

/// A command is asked about with our own options, never omp's.
fn command_choices(command: &Command) -> Vec<Choice> {
    let allow = |id, name, meaning| Choice::new(id, name, "allow", meaning);
    let mut choices = vec![
        allow(
            "exec:allow-once",
            "Allow once (this command)",
            Meaning::Once,
        ),
        allow(
            "exec:allow-turn",
            "Allow for the rest of this turn",
            Meaning::Turn,
        ),
    ];
    if !command.always_ask && command.program.is_some() {
        choices.push(allow(
            "exec:allow-program",
            "Always allow this program",
            Meaning::Program,
        ));
        choices.push(Choice::new(
            "exec:danger",
            "Always allow every command",
            "danger",
            Meaning::Everything,
        ));
    }
    choices.push(Choice::new("exec:deny", "Block", "reject", Meaning::Refuse));
    choices
}

/// `EGRESS_OPTIONS` and `EGRESS_LOCAL_OPTIONS`.
fn site_choices(site: &Site) -> Vec<Choice> {
    let deny = Choice::new("egress:deny", "Block", "reject", Meaning::Refuse);
    let once = |name| Choice::new("egress:allow-once", name, "allow", Meaning::Once);
    if site.local_file {
        return vec![once("Open once"), deny];
    }
    let always = "Always allow this site";
    let every = "Always allow every site";
    vec![
        once("Allow once"),
        Choice::new("egress:allow-site", always, "allow", Meaning::Site),
        Choice::new("egress:danger", every, "danger", Meaning::EverySite),
        deny,
    ]
}

fn selected(option: &str) -> Value {
    json!({ "outcome": { "outcome": "selected", "optionId": option } })
}

fn cancelled() -> Value {
    json!({ "outcome": { "outcome": "cancelled" } })
}

fn accepted(label: &str) -> Value {
    json!({ "action": "accept", "content": { "value": label } })
}

fn declined() -> Value {
    json!({ "action": "decline" })
}

/// The refusal of a request nobody is asked about; None for a request this client does not know.
pub(super) fn refusal(method: &str) -> Option<Value> {
    match method {
        "session/request_permission" => Some(cancelled()),
        "elicitation/create" => Some(declined()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool_of(params: &Value) -> Option<String> {
        let options = json!([{ "optionId": "o", "name": "Allow once", "kind": "allow_once" }]);
        let mut params = params.clone();
        params["options"] = options;
        Asked::read("session/request_permission", &params, &HashMap::new())
            .expect("asked")
            .tool
    }

    #[test]
    fn a_tool_name_in_the_request_itself_is_read() {
        let call = json!({ "toolCallId": "c1", "kind": "search", "rawInput": { "query": "x" } });
        let named = |name: &str, value: &str| {
            let mut call = call.clone();
            call[name] = json!(value);
            json!({ "toolCall": call })
        };
        assert_eq!(
            tool_of(&named("name", "web_search")).as_deref(),
            Some("web_search")
        );
        assert_eq!(
            tool_of(&named("toolName", "web_search")).as_deref(),
            Some("web_search")
        );
        let beside = |name: &str| json!({ "toolCall": call, name: "web_search" });
        assert_eq!(tool_of(&beside("tool")).as_deref(), Some("web_search"));
        assert_eq!(tool_of(&beside("toolName")).as_deref(), Some("web_search"));
        // Two names: neither is certain.
        let both = json!({ "toolCall": named("name", "read")["toolCall"], "tool": "web_search" });
        assert_eq!(tool_of(&both), None);
    }
}
