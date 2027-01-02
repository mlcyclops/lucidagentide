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
/// Prints `tools.approval` of each file as JSON, null for one that omp does not read either.
const READ: &str = "const fs = require('node:fs'); console.log(JSON.stringify(process.argv.slice(1).map((f) => { \
try { return Bun.YAML.parse(fs.readFileSync(f, 'utf8'))?.tools?.approval ?? null; } catch { return null; } })));";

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
    let files: Vec<_> = user
        .into_iter()
        .chain([project.join("settings.json"), project.join("config.yml")])
        .chain(extra)
        .collect();
    let mut approvals: Vec<Value> = Vec::new();
    if files.iter().any(|file| file.exists()) {
        let failed = || LaunchError::Rules("the rules for tools could not be read".into());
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
        approvals = serde_json::from_slice(&read.stdout).map_err(|_| failed())?;
    }
    let mut overlay = json!({ "bash": { "patterns": [] } });
    let allowed = tool_rules(&approvals);
    if !allowed.is_empty() {
        overlay["tools"] = json!({ "approval": allowed });
    }
    Ok(overlay.to_string())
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
    fn a_tool_counts_as_allowed_when_the_later_file_says_so() {
        let users = json!({ "write": "allow", "edit": "allow" });
        let projects = json!({ "write": "deny", "edit": "prompt", "lsp": " Allow" });
        assert_eq!(
            Value::Object(tool_rules(&[users, projects, json!(null)])),
            json!({ "lsp": "lucid" })
        );
    }
}
