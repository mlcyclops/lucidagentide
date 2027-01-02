// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The tools of omp that start a program without being given a command: `isRuled()` of `harness/omp/web_targets.ts` and
//! `classifyStart()` of `desktop/exec_policy.ts`.

use super::classify::{MAX_COMMAND, UNKNOWN_PROGRAM, classify_command, risky};
use super::fatal::{Reading, SIZE};
use super::{ExecAsk, unique};
use crate::json::Value;
use crate::jsutil::{js_trim, stringify};
use crate::managed_config::RiskTier;

/// What a tool also does without starting a program: it looks, or goes on with what a person allowed. An operation that
/// is not named here is asked about, one a newer omp adds too.
fn starts_nothing(tool: &str, operation: &str) -> bool {
    let known: &[&str] = match tool {
        "debug" => &[
            "output",
            "threads",
            "stack_trace",
            "scopes",
            "variables",
            "disassemble",
            "read_memory",
            "loaded_sources",
            "modules",
            "sessions",
            "set_breakpoint",
            "remove_breakpoint",
            "set_instruction_breakpoint",
            "remove_instruction_breakpoint",
            "data_breakpoint_info",
            "set_data_breakpoint",
            "remove_data_breakpoint",
            "continue",
            "step_over",
            "step_in",
            "step_out",
            "pause",
            "terminate",
        ],
        "lsp" => &[
            "diagnostics",
            "definition",
            "type_definition",
            "implementation",
            "references",
            "hover",
            "symbols",
            "status",
            "capabilities",
            "rename",
            "rename_file",
            "reload",
        ],
        "github" => &[
            "repo_view",
            "file_read",
            "search_issues",
            "search_prs",
            "search_code",
            "search_commits",
            "search_repos",
            "run_watch",
        ],
        "gitlab" => &[
            "repo_view",
            "file_read",
            "issue_view",
            "mr_discussions",
            "search_mrs",
            "search_issues",
            "search_code",
            "search_commits",
            "search_projects",
            "pipeline_list",
            "pipeline_view",
            "pipeline_watch",
            "job_log",
        ],
        _ => &[],
    };
    known.contains(&operation)
}

/// What such a tool starts, when the call does not say it; None for any other tool.
fn starts(tool: &str) -> Option<&'static str> {
    match tool {
        "debug" | "lsp" | "security_scan" => Some(UNKNOWN_PROGRAM),
        "github" => Some("gh"),
        "gitlab" => Some("glab"),
        _ => None,
    }
}

/// Whether `tool` starts a program with `input`. A language server runs commands for a raw request and for a code action
/// that is applied, and a debugger reads a breakpoint's condition as code.
pub fn starts_a_program(tool: &str, input: Option<&Value>) -> bool {
    if starts(tool).is_none() {
        return false;
    }
    let get = |key: &str| input.and_then(|i| i.get(key));
    let operation = get("action")
        .filter(|v| !matches!(v, Value::Null))
        .or_else(|| get("op"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_lowercase();
    if tool == "lsp" && operation == "code_actions" {
        return get("apply").is_some_and(|v| !matches!(v, Value::Bool(false)));
    }
    let condition = ["condition", "hit_condition"]
        .into_iter()
        .filter_map(get)
        .any(|v| v.as_str() != Some(""));
    (tool == "debug" && condition) || !starts_nothing(tool, &operation)
}

fn quoted(word: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "_./:=@%+,-".contains(c);
    if !word.is_empty() && word.chars().all(plain) {
        word.to_owned()
    } else {
        format!("'{}'", word.replace('\'', "'\\''"))
    }
}

fn text(value: &Value) -> String {
    value
        .as_str()
        .map_or_else(|| stringify(value), str::to_owned)
}

/// The class of such a call and the text to show for it; None when it starts nothing. It always asks, unless every
/// command is allowed: no program's name stands for what it does. A program for a debugger is also rated as the command
/// it is, so what no standing answer covers there is not covered here.
pub(super) fn classify_start(tool: &str, input: Option<&Value>) -> Option<ExecAsk> {
    let what = starts(tool).filter(|_| starts_a_program(tool, input))?;
    let program = input
        .and_then(|i| i.get("program"))
        .and_then(Value::as_str)
        .filter(|p| !js_trim(p).is_empty());
    let command = program.map(|program| {
        let args = match input.and_then(|i| i.get("args")) {
            Some(Value::Array(args)) => args.as_slice(),
            _ => &[],
        };
        let words = std::iter::once(program.to_owned()).chain(args.iter().map(text));
        words.map(|w| quoted(&w)).collect::<Vec<_>>().join(" ")
    });
    let mut lines: Vec<String> = command.iter().cloned().collect();
    lines.push(format!("tool: {tool}"));
    if let Some(Value::Object(fields)) = input {
        let rest = fields
            .iter()
            .filter(|(k, _)| command.is_none() || (k != "program" && k != "args"));
        lines.extend(rest.map(|(k, v)| format!("{k}: {}", text(v))));
    }
    let shown = lines.join("\n");
    let inner = command.as_deref().map(classify_command);
    let fatal = if shown.len() > MAX_COMMAND {
        Some(SIZE.to_owned())
    } else {
        match &inner {
            Some(inner) => inner.always_prompt.then(|| inner.reason.clone()),
            None => Reading::new().code(&shown, 0).map(str::to_owned),
        }
    };
    let (tier, reason) = match fatal {
        Some(why) => (RiskTier::T4, why),
        None if command.is_none() => (RiskTier::T3, format!("{tool} can start a program")),
        None => (RiskTier::T3, format!("{tool} starts a program")),
    };
    let programs = std::iter::once(tool.to_owned())
        .chain(inner.into_iter().flat_map(|c| c.programs))
        .chain([what.to_owned()]);
    let cls = risky(tier, None, &reason, unique(programs));
    Some(ExecAsk { cls, shown })
}
