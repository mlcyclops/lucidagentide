// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the user's and the project's rules mean in a session LUCID decides about (`desktop/bash_rules.ts`). A rule that
//! allows a command (`bash.patterns`) or a tool (`tools.approval`) keeps omp's question from LUCID, so LUCID's file,
//! which omp reads over theirs, takes the allowing away. Rules that deny or ask stay.
//!
//! omp takes the first command rule that fits, joins a list that is not empty before the lower ones, and replaces them
//! with an empty one. So without a rule that denies or asks, LUCID's list is empty: nothing of theirs is left. With
//! one, LUCID lists every denial first and then every other rule as one that asks. Nobody can be asked in a sub-agent,
//! so omp refuses it the commands that fit. The TypeScript engine's gate holds the denials itself and gives omp an
//! empty list (`docs/parity/plan.md`, "Where the Rust code differs").

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use serde_json::{Map, Value, json};

use super::folder::StartFolder;
use super::{Base, LaunchError, program, quiet};
use crate::proc::Tool;

const READING: Duration = Duration::from_secs(20);
/// Prints `[bash.patterns, tools.approval]` of each file as JSON, nulls for one that omp does not read either.
const READ: &str = "const fs = require('node:fs'); console.log(JSON.stringify(process.argv.slice(1).map((f) => { \
try { const s = Bun.YAML.parse(fs.readFileSync(f, 'utf8')); return [s?.bash?.patterns ?? null, s?.tools?.approval ?? null]; } \
catch { return [null, null]; } })));";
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
    // Lowest first, as omp 19.8.7 takes them: of the user's folder the first of `config.yml` and `config.yaml` that is
    // there (config/settings.ts `#loadExistingMainYaml`, MAIN_CONFIG_FILENAMES); of the project `settings.json` and
    // over it `config.yml` (discovery/builtin.ts `loadSettings`). `desktop/bash_rules.test.ts` asks omp itself.
    let user = [agent.join("config.yml"), agent.join("config.yaml")]
        .into_iter()
        .find(|file| file.exists());
    // Over both, the files of `PI_CONFIG_FILES`: omp puts them under LUCID's `--config` file, so a denial there that
    // the list does not repeat would be gone. `~` is the user's home to omp.
    let home = base.environment.home()?;
    let extra = base.environment.user("PI_CONFIG_FILES").unwrap_or_default();
    let extra = std::env::split_paths(extra)
        .filter(|file| !file.as_os_str().is_empty())
        .map(|file| match file.strip_prefix("~") {
            Ok(rest) => home.join(rest),
            Err(_) => workspace.join(file),
        });
    let files: Vec<_> = user
        .into_iter()
        .chain([project.join("settings.json"), project.join("config.yml")])
        .chain(extra)
        .collect();
    let mut theirs: Vec<(Value, Value)> = Vec::new();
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
        theirs = serde_json::from_slice(&read.stdout).map_err(|_| failed())?;
    }
    let (lists, approvals): (Vec<Value>, Vec<Value>) = theirs.into_iter().unzip();
    let mut overlay = json!({ "bash": { "patterns": rules_for(&lists) } });
    let allowed = tool_rules(&approvals);
    if !allowed.is_empty() {
        overlay["tools"] = json!({ "approval": allowed });
    }
    Ok(overlay.to_string())
}

/// LUCID's list for the lists of the user and of the project, in omp's order.
fn rules_for(lists: &[Value]) -> Vec<Value> {
    let all =
        |answer: Answer| -> Vec<Value> { lists.iter().flat_map(|l| restated(l, answer)).collect() };
    // A denial as its author wrote it; every other rule as one that asks.
    let mut denied = all(|said| (said == "deny").then_some("deny"));
    if denied.is_empty() && all(|said| (said == "prompt").then_some("prompt")).is_empty() {
        return Vec::new();
    }
    denied.extend(all(|said| (said != "deny").then_some("prompt")));
    denied
}

/// What a rule is to say in LUCID's list, by what it says in theirs; `None`: it is left out.
type Answer = fn(&str) -> Option<&'static str>;

/// The entries of a list that `answer` gives an answer for, with the folders they are for, each saying that answer.
fn restated(rules: &Value, answer: Answer) -> Vec<Value> {
    let entries = rules.as_array().into_iter().flatten();
    entries
        .filter_map(Value::as_object)
        .filter_map(|entry| {
            let mut kept: Map<String, Value> = entry.clone();
            let said = entry.get("approval").map(said);
            let new = said.as_deref().and_then(answer);
            let mut any = new.is_some();
            match new {
                None => {
                    kept.remove("match");
                    kept.remove("approval");
                }
                Some(new) if said.as_deref() != Some(new) => {
                    kept.insert("approval".to_owned(), new.into());
                }
                Some(_) => {}
            }
            for list in LISTS {
                if let Some(rules) = kept.get_mut(list).filter(|rules| rules.is_array()) {
                    let inner = restated(rules, answer);
                    any |= !inner.is_empty();
                    *rules = inner.into();
                }
            }
            any.then_some(Value::Object(kept))
        })
        .collect()
}

fn said(value: &Value) -> String {
    let text = value.as_str().unwrap_or_default();
    text.trim().to_ascii_lowercase()
}

/// LUCID's `tools.approval` for theirs. A tool they allow gets a value omp does not know, so its approval mode decides.
/// The later file wins, as in omp.
fn tool_rules(approvals: &[Value]) -> Map<String, Value> {
    let mut merged = Map::new();
    for theirs in approvals.iter().filter_map(Value::as_object) {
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
    fn without_a_rule_that_denies_or_asks_the_list_is_empty() {
        let allow = json!([{ "match": "touch *", "approval": "allow" }, 1, null]);
        assert_eq!(
            rules_for(&[json!(null), json!("allow"), allow]),
            Vec::<Value>::new()
        );
        let kept = json!([{ "match": "rm *", "approval": "deny" }, { "match": "x", "approval": "prompt" }]);
        assert_eq!(json!(rules_for(std::slice::from_ref(&kept))), kept);
    }

    #[test]
    fn with_one_every_denial_comes_first_and_every_other_rule_asks() {
        let users = json!([{ "match": "git push*", "approval": " Deny " }, { "match": "touch *", "approval": "allow" }]);
        let projects = json!([{ "match": "curl *", "approval": "deny" }]);
        assert_eq!(
            rules_for(&[users, projects]),
            [
                json!({ "match": "git push*", "approval": " Deny " }),
                json!({ "match": "curl *", "approval": "deny" }),
                json!({ "match": "touch *", "approval": "prompt" }),
            ]
        );
        let folders = json!([{ "paths": ["/a"], "patterns": [
            { "match": "x", "approval": "ALLOW" }, { "match": "y", "approval": "deny" } ] }]);
        assert_eq!(
            rules_for(&[folders]),
            [
                json!({ "paths": ["/a"], "patterns": [{ "match": "y", "approval": "deny" }] }),
                json!({ "paths": ["/a"], "patterns": [{ "match": "x", "approval": "prompt" }] }),
            ]
        );
    }

    #[test]
    fn a_tool_counts_as_allowed_when_the_later_file_says_so() {
        let users = json!({ "write": "allow", "edit": "allow" });
        let projects = json!({ "write": "deny", "edit": "prompt", "lsp": " Allow" });
        assert_eq!(
            Value::Object(tool_rules(&[users, projects, json!(null)])),
            json!({ "lsp": "lucid" })
        );
    }
}
