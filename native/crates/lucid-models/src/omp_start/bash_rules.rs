// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the user's and the project's rules mean in a session LUCID decides about (`desktop/bash_rules.ts`). A rule that
//! allows a command (`bash.patterns`) or a tool (`tools.approval`) keeps omp's question from LUCID, so LUCID's file,
//! which omp reads over theirs, takes the allowing away.
//!
//! For shell commands LUCID's list is empty, which replaces theirs, so omp asks about every command. What their rules
//! deny, LUCID's security gate refuses itself, inside omp (`harness/omp/call_gate.ts`, `ruledOut`).

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use serde_json::{Map, Value, json};

use super::folder::StartFolder;
use super::{Base, LaunchError, program, quiet};
use crate::proc::Tool;

const READING: Duration = Duration::from_secs(20);
/// Prints `bash.patterns` and `tools.approval` of each file as JSON, null for one that omp does not read either.
const READ: &str = "const fs = require('node:fs'); console.log(JSON.stringify(process.argv.slice(1).map((f) => { \
try { const s = Bun.YAML.parse(fs.readFileSync(f, 'utf8')); return { patterns: s?.bash?.patterns, approval: s?.tools?.approval }; } \
catch { return null; } })));";
/// Where an entry that is for some folders only keeps its rules.
const LISTS: [&str; 3] = ["patterns", "values", "items"];

/// The rules of the user and of the project, as the files were when the agent started.
#[derive(Debug, Clone, Default)]
pub struct TheirRules(Vec<Theirs>);

/// Those of one file, the lowest first.
#[derive(Debug, Clone)]
struct Theirs {
    project: bool,
    patterns: Value,
    approval: Value,
}

/// Their rules, and LUCID's settings file for a session in `workspace`, as text.
pub(super) fn of(
    base: &Base,
    workspace: &Path,
    folder: &StartFolder,
) -> Result<(TheirRules, String), LaunchError> {
    let agent = base.environment.agent_dir()?;
    let project = workspace.join(".omp");
    // Lowest first, as omp 19.8.7 takes them: of the user's folder the first of `config.yml` and `config.yaml` that is
    // there (config/settings.ts `#loadExistingMainYaml`, MAIN_CONFIG_FILENAMES); of the project `settings.json` and
    // over it `config.yml` (discovery/builtin.ts `loadSettings`). `desktop/bash_rules.test.ts` asks omp itself.
    let user = [agent.join("config.yml"), agent.join("config.yaml")]
        .into_iter()
        .find(|file| file.exists());
    // Over both, the files of `PI_CONFIG_FILES`: omp puts them under LUCID's `--config` file. `~` is the user's home
    // to omp.
    let home = base.environment.home()?;
    let extra = base.environment.user("PI_CONFIG_FILES").unwrap_or_default();
    let extra = std::env::split_paths(extra)
        .filter(|file| !file.as_os_str().is_empty())
        .map(|file| match file.strip_prefix("~") {
            Ok(rest) => home.join(rest),
            Err(_) => workspace.join(file),
        });
    let projects = [project.join("settings.json"), project.join("config.yml")];
    let files: Vec<_> = (user.into_iter().map(|file| (file, false)))
        .chain(projects.map(|file| (file, true)))
        .chain(extra.map(|file| (file, false)))
        .collect();
    let mut theirs = TheirRules::default();
    if files.iter().any(|(file, _)| file.exists()) {
        let failed = || LaunchError::Rules("the rules for tools could not be read".into());
        let mut command = Command::new(&base.bun);
        command
            .args(program::bun_flags(folder))
            .args(["-e", READ])
            .args(files.iter().map(|(file, _)| file));
        // Text in, text out: nothing here needs a key.
        quiet(&mut command, folder.path(), base.environment.basics());
        let read = Tool::start(&mut command, READING)
            .and_then(Tool::finish)
            .filter(|done| done.success)
            .ok_or_else(failed)?;
        let read: Vec<Value> = serde_json::from_slice(&read.stdout).map_err(|_| failed())?;
        theirs.0 = (files.iter().zip(read))
            .map(|((_, project), mut said)| Theirs {
                project: *project,
                patterns: said["patterns"].take(),
                approval: said["approval"].take(),
            })
            .collect();
    }
    let mut overlay = json!({ "bash": { "patterns": [] } });
    let allowed = tool_rules(theirs.0.iter().map(|t| &t.approval));
    if !allowed.is_empty() {
        overlay["tools"] = json!({ "approval": allowed });
    }
    Ok((theirs, overlay.to_string()))
}

/// The `match` of an entry of `rules`, or of a list in it, that allows and that `of` finds to fit.
fn allowing<'a>(rules: &'a Value, of: &dyn Fn(&str) -> bool) -> Option<&'a str> {
    rules.as_array()?.iter().find_map(|rule| {
        let allows = rule["match"]
            .as_str()
            .filter(|_| said(&rule["approval"]) == "allow")
            .filter(|m| of(m));
        allows.or_else(|| LISTS.iter().find_map(|list| allowing(&rule[*list], of)))
    })
}

/// Whether a rule's `match` fits: anchored, `*` for any run of characters. The pieces between the stars are looked for
/// from left to right, as omp does.
fn fits(rule: &str, text: &str) -> bool {
    let mut pieces = rule.trim().split('*');
    let first = pieces.next().unwrap_or_default();
    let Some(last) = pieces.next_back() else {
        return text == first;
    };
    let between = text.strip_prefix(first).and_then(|t| t.strip_suffix(last));
    between.is_some_and(|mut left| {
        pieces.all(|piece| {
            left.split_once(piece)
                .map(|(_, rest)| left = rest)
                .is_some()
        })
    })
}

impl TheirRules {
    /// One line for a card: the rule that would have let a call of `tool` through unasked, when there is one. `command`
    /// is that of a shell (`setAside`).
    pub fn set_aside(&self, tool: &str, command: Option<&str>) -> Option<String> {
        const WHY: &str = "does not apply here: LUCID decides what runs, so that it can still ask.";
        let whose = |t: &Theirs| if t.project { "The project's" } else { "Your" };
        if let Some(command) = command {
            let split = command.replace("&&", ";").replace("||", ";");
            let parts: Vec<&str> = std::iter::once(command)
                .chain(split.split([';', '|', '\n']))
                .map(str::trim)
                .collect();
            let of = |rule: &str| parts.iter().any(|part| fits(rule, part));
            for theirs in &self.0 {
                if let Some(rule) = allowing(&theirs.patterns, &of) {
                    let rule: String = rule.chars().take(80).collect();
                    let whose = whose(theirs);
                    return Some(format!("{whose} rule that allows \"{rule}\" {WHY}"));
                }
            }
        }
        // The later file wins, as in omp.
        let last = (self.0.iter().rev()).find(|t| t.approval.get(tool).is_some())?;
        (said(&last.approval[tool]) == "allow")
            .then(|| format!("{} setting that allows {tool} {WHY}", whose(last)))
    }
}

fn said(value: &Value) -> String {
    let text = value.as_str().unwrap_or_default();
    text.trim().to_ascii_lowercase()
}

/// LUCID's `tools.approval` for theirs. A tool they allow gets a value omp does not know, so its approval mode decides.
/// The later file wins, as in omp.
fn tool_rules<'a>(approvals: impl Iterator<Item = &'a Value>) -> Map<String, Value> {
    let mut merged = Map::new();
    for theirs in approvals.filter_map(Value::as_object) {
        merged.extend(theirs.clone());
    }
    merged.retain(|_, value| said(value) == "allow");
    merged
        .values_mut()
        .for_each(|value| *value = "lucid".into());
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tool_counts_as_allowed_when_the_later_file_says_so() {
        let users = json!({ "write": "allow", "edit": "allow" });
        let projects = json!({ "write": "deny", "edit": "prompt", "lsp": " Allow" });
        assert_eq!(
            Value::Object(tool_rules([users, projects, json!(null)].iter())),
            json!({ "lsp": "lucid" })
        );
    }

    /// The cases of `desktop/bash_rules.test.ts`.
    #[test]
    fn a_card_says_whose_rule_was_set_aside() {
        let allow = |rule: &str| json!({ "match": rule, "approval": "Allow" });
        let theirs = TheirRules(vec![
            Theirs {
                project: false,
                patterns: json!([{ "match": "ls*", "approval": "deny" }, { "path": "/x", "values": [allow("echo *")] }]),
                approval: json!({ "write": "allow", "lsp": "allow" }),
            },
            Theirs {
                project: true,
                patterns: json!([allow("git * --stat*")]),
                approval: json!({ "write": "prompt", "edit": "allow" }),
            },
        ]);
        for (tool, command, starts) in [
            (
                "bash",
                Some("cd x && echo a"),
                "Your rule that allows \"echo *\" does not",
            ),
            (
                "bash",
                Some("git diff --stat HEAD"),
                "The project's rule that allows \"git * --stat*\"",
            ),
            ("edit", None, "The project's setting that allows edit"),
            ("lsp", None, "Your setting that allows lsp"),
        ] {
            let said = theirs.set_aside(tool, command).unwrap_or_default();
            assert!(said.starts_with(starts), "{said}");
        }
        for (tool, command) in [("bash", Some("ls -a")), ("write", None), ("eval", None)] {
            assert_eq!(theirs.set_aside(tool, command), None, "{tool}");
        }
    }

    #[test]
    fn a_rule_fits_as_in_typescript() {
        for (rule, text, is) in [
            ("ls", "ls", true),
            ("ls", "ls -a", false),
            (" ls* ", "ls", true),
            ("*", "", true),
            ("a*a", "a", false),
            ("a*b*b", "ab", false),
            ("a*b*c", "a-b-b-c", true),
            ("*x*", "a", false),
            ("a**b", "ab", true),
        ] {
            assert_eq!(fits(rule, text), is, "{rule} on {text}");
        }
    }
}
