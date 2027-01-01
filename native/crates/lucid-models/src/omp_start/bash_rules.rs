// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! omp's rules for shell commands (`bash.patterns`) in a session LUCID decides about. omp takes the
//! first rule that fits. LUCID's settings file comes first, with every rule of the user and of the
//! project that denies a command, then "ask" for the rest. The question goes to LUCID, so a rule
//! that allows a command does not take it past LUCID's own. Nobody can be asked in a sub-agent, so
//! omp would refuse its commands: without a rule that allows, LUCID adds none, and the gate decides.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use serde_json::{Map, Value, json};

use super::folder::StartFolder;
use super::{Base, LaunchError, program, quiet};
use crate::proc::Tool;

const READING: Duration = Duration::from_secs(20);
/// Prints `bash.patterns` of each file as JSON, null for one that omp does not read either.
const READ: &str = "const fs = require('node:fs'); console.log(JSON.stringify(process.argv.slice(1).map((f) => { \
try { return Bun.YAML.parse(fs.readFileSync(f, 'utf8'))?.bash?.patterns ?? null; } catch { return null; } })));";
/// Where an entry that is for some folders only keeps its rules.
const LISTS: [&str; 3] = ["patterns", "values", "items"];

/// LUCID's settings file for a session in `workspace`, as text.
pub(super) fn of(
    base: &Base,
    workspace: &Path,
    folder: &StartFolder,
) -> Result<String, LaunchError> {
    let agent = base.environment.agent_dir()?;
    let project = workspace.join(".omp");
    // The user's first, as in omp.
    let files = [
        agent.join("config.yml"),
        agent.join("config.yaml"),
        project.join("config.yml"),
        project.join("settings.json"),
    ];
    let mut denied = Vec::new();
    if files.iter().any(|file| file.exists()) {
        let failed = || LaunchError::Rules("the rules for shell commands could not be read".into());
        let mut command = Command::new(&base.bun);
        command
            .args(program::bun_flags(folder))
            .args(["-e", READ])
            .args(&files);
        // Text in, text out: nothing here needs a key.
        quiet(&mut command, folder.path(), base.environment.basics());
        let read = Tool::start(&mut command, READING)
            .and_then(Tool::finish)
            .filter(|done| done.success)
            .ok_or_else(failed)?;
        let lists: Vec<Value> = serde_json::from_slice(&read.stdout).map_err(|_| failed())?;
        if lists.iter().any(allowing) {
            denied = lists.iter().flat_map(denying).collect();
            denied.push(json!({ "match": "*", "approval": "prompt" }));
        }
    }
    Ok(json!({ "bash": { "patterns": denied } }).to_string())
}

/// Whether a list has a rule that neither denies nor asks.
fn allowing(rules: &Value) -> bool {
    let entries = rules.as_array().into_iter().flatten();
    entries.filter_map(Value::as_object).any(|entry| {
        let other = |said: &Value| {
            let said = said.as_str().unwrap_or_default().trim();
            !(said.eq_ignore_ascii_case("deny") || said.eq_ignore_ascii_case("prompt"))
        };
        entry.get("approval").is_some_and(other)
            || LISTS
                .iter()
                .any(|list| entry.get(*list).is_some_and(allowing))
    })
}

/// The entries of a list of rules that deny, with the folders they are for.
fn denying(rules: &Value) -> Vec<Value> {
    let entries = rules.as_array().into_iter().flatten();
    let deny = |entry: &Map<String, Value>| {
        let said = entry.get("approval").and_then(Value::as_str);
        said.is_some_and(|said| said.trim().eq_ignore_ascii_case("deny"))
    };
    entries
        .filter_map(Value::as_object)
        .filter_map(|entry| {
            let mut kept = entry.clone();
            let mut any = deny(entry);
            if !any {
                kept.remove("match");
                kept.remove("approval");
            }
            for list in LISTS {
                if let Some(rules) = kept.get_mut(list).filter(|rules| rules.is_array()) {
                    let inner = denying(rules);
                    any |= !inner.is_empty();
                    *rules = inner.into();
                }
            }
            any.then_some(Value::Object(kept))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rule_that_allows_is_found_wherever_it_stands() {
        let rule = |approval: &str| json!([{ "match": "x", "approval": approval }]);
        for yes in [
            rule(" Allow"),
            rule("sometimes"),
            json!([{ "paths": ["/a"], "values": rule("allow") }]),
        ] {
            assert!(allowing(&yes), "{yes}");
        }
        for no in [
            rule("deny"),
            rule(" Prompt "),
            json!("allow"),
            json!([1, null]),
        ] {
            assert!(!allowing(&no), "{no}");
        }
    }

    #[test]
    fn only_rules_that_deny_are_kept_with_their_folders() {
        let rules = json!([
            { "match": "ls *", "approval": "allow" },
            { "match": "rm *", "approval": " Deny " },
            { "paths": ["/a"], "patterns": [
                { "match": "x", "approval": "allow" }, { "match": "y", "approval": "deny" } ] },
            { "paths": ["/b"], "values": [{ "match": "x", "approval": "allow" }] },
            { "match": "z", "approval": "prompt" },
            "deny", 1, null,
        ]);
        assert_eq!(
            denying(&rules),
            [
                json!({ "match": "rm *", "approval": " Deny " }),
                json!({ "paths": ["/a"], "patterns": [{ "match": "y", "approval": "deny" }] }),
            ]
        );
        for none in [json!(null), json!("deny"), json!({ "approval": "deny" })] {
            assert!(denying(&none).is_empty(), "{none}");
        }
    }
}
