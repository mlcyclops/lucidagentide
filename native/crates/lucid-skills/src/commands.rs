// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The user's "/" commands (ports of `harness/commands/{spec,file_store,builtins}.ts` and
//! `desktop/user_commands.ts`, P-CMD.1, ADR-0146): validated, checked for secrets, scanned, and only then
//! written to `<workspace>/.omp/commands/<name>.json`.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{SystemTime, UNIX_EPOCH};

use lucid_policy::json::Value;
use lucid_session::util::{js_sort_desc_by, js_trim, len_utf16};
use regex::Regex;
use serde::ser::SerializeMap as _;
use serde::{Serialize, Serializer};

use crate::gov::TrustLabel;
use crate::host::{Block, GateDecision, SkillsHost};
use crate::import::{WS, replace_file};
use crate::lock::Locks;
use crate::real_file;
use crate::registry_install::real_folder;
use crate::skill_publish::LOCK_WAIT;

const MAX_BODY_UNITS: usize = 8000;
const MAX_DESCRIPTION_UNITS: usize = 200;
/// The largest command file read.
const MAX_FILE_BYTES: u64 = 1024 * 1024;
const RESERVED: [&str; 16] = [
    "agent", "command", "commands", "skill", "skills", "goal", "loop", "task", "help", "new",
    "clear", "stop", "cancel", "reset", "undo", "redo",
];

/// A named prompt template (`UserCommand`).
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct UserCommand {
    /// The token without "/", and the file name.
    pub name: String,
    /// The autocomplete hint.
    pub description: String,
    /// The template or instruction.
    pub body: String,
    /// `send` or `skill`.
    pub mode: &'static str,
    /// 1.
    pub spec_version: u8,
    /// Epoch ms.
    pub created_at: f64,
    /// Epoch ms.
    pub updated_at: f64,
    /// One LUCID ships, which `builtins.ts` writes with `body` last.
    shipped: bool,
}

/// An epoch time, as `JSON.stringify` writes a number.
#[derive(Serialize)]
struct Millis(#[serde(serialize_with = "crate::values::number")] f64);

/// The keys in the order the TypeScript has them.
impl Serialize for UserCommand {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(7))?;
        map.serialize_entry("name", &self.name)?;
        map.serialize_entry("description", &self.description)?;
        if !self.shipped {
            map.serialize_entry("body", &self.body)?;
        }
        map.serialize_entry("mode", self.mode)?;
        map.serialize_entry("spec_version", &self.spec_version)?;
        map.serialize_entry("created_at", &Millis(self.created_at))?;
        map.serialize_entry("updated_at", &Millis(self.updated_at))?;
        if self.shipped {
            map.serialize_entry("body", &self.body)?;
        }
        map.end()
    }
}

/// `^[a-z][a-z0-9-]{0,31}$`.
#[must_use]
pub fn is_command_name(name: &str) -> bool {
    name.len() <= 32
        && name.starts_with(|c: char| c.is_ascii_lowercase())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| {
            #[expect(
                clippy::as_conversions,
                clippy::cast_precision_loss,
                reason = "milliseconds far below 2^53"
            )]
            let ms = d.as_millis() as f64;
            ms
        })
}

/// The command in `input`.
///
/// # Errors
/// Everything wrong with it, in words for the user.
pub fn validate_user_command(input: Option<&Value>) -> Result<UserCommand, Vec<String>> {
    let Some(c @ (Value::Object(_) | Value::Array(_))) = input else {
        return Err(vec!["command must be an object".into()]);
    };
    let mut errors: Vec<String> = Vec::new();
    let name = c
        .get("name")
        .and_then(Value::as_str)
        .map_or_else(String::new, |n| {
            js_trim(n).trim_start_matches('/').to_lowercase()
        });
    if !is_command_name(&name) {
        errors.push("name must be a lowercase token: a letter then letters/digits/hyphens, 1\u{2013}32 chars (no spaces, no leading '/')".into());
    } else if RESERVED.contains(&name.as_str()) {
        errors.push(format!(
            "name \"{name}\" is reserved by a built-in command, choose another"
        ));
    }
    let body = c
        .get("body")
        .and_then(Value::as_str)
        .filter(|b| !js_trim(b).is_empty());
    match body {
        None => errors.push("body must be a non-empty string (the prompt the command runs)".into()),
        Some(b) if len_utf16(b) > MAX_BODY_UNITS => {
            errors.push(format!("body must be \u{2264} {MAX_BODY_UNITS} characters"));
        }
        Some(_) => {}
    }
    match c.get("description") {
        Some(Value::String(d)) if len_utf16(d) > MAX_DESCRIPTION_UNITS => errors.push(format!(
            "description must be \u{2264} {MAX_DESCRIPTION_UNITS} characters"
        )),
        None | Some(Value::String(_)) => {}
        Some(_) => errors.push("description must be a string when present".into()),
    }
    let mode = match c.get("mode") {
        None | Some(Value::Null) => Some("send"),
        Some(Value::String(m)) if m == "send" => Some("send"),
        Some(Value::String(m)) if m == "skill" => Some("skill"),
        Some(_) => None,
    };
    if mode.is_none() {
        errors.push("mode must be one of: send, skill".into());
    }
    if c.get("spec_version")
        .is_some_and(|v| *v != Value::Number(1.0))
    {
        errors.push("spec_version must be 1".into());
    }
    let time = |key: &str, errors: &mut Vec<String>| match c.get(key) {
        None => None,
        Some(Value::Number(n)) => Some(*n),
        Some(_) => {
            errors.push(format!("{key} must be a number (epoch ms) when present"));
            None
        }
    };
    let created_at = time("created_at", &mut errors);
    let updated_at = time("updated_at", &mut errors);
    let (Some(body), Some(mode), true) = (body, mode, errors.is_empty()) else {
        return Err(errors);
    };
    let now = now_ms();
    Ok(UserCommand {
        name,
        description: c
            .get("description")
            .and_then(Value::as_str)
            .map_or_else(String::new, |d| js_trim(d).to_owned()),
        body: body.to_owned(),
        mode,
        spec_version: 1,
        created_at: created_at.unwrap_or(now),
        updated_at: updated_at.unwrap_or(now),
        shipped: false,
    })
}

fn folder(workspace: &Path) -> PathBuf {
    workspace.join(".omp").join("commands")
}

/// The valid stored commands, newest first; a bad file is skipped.
fn stored(workspace: &Path) -> Vec<UserCommand> {
    let Ok(entries) = fs::read_dir(folder(workspace)) else {
        return Vec::new();
    };
    let mut commands: Vec<UserCommand> = entries
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().ends_with(".json"))
        .filter_map(|e| {
            let file = real_file::open(&e.path()).ok()?;
            let bytes = real_file::read_capped(file, MAX_FILE_BYTES).ok()?;
            let value = Value::parse(&String::from_utf8_lossy(&bytes)).ok()?;
            validate_user_command(Some(&value)).ok()
        })
        .collect();
    js_sort_desc_by(&mut commands, |c| c.updated_at);
    commands
}

/// The commands LUCID ships.
fn builtins() -> Vec<UserCommand> {
    let value = Value::parse(include_str!("builtin_commands.json")).ok();
    value
        .as_ref()
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|c| validate_user_command(Some(c)).ok())
        .map(|command| UserCommand {
            shipped: true,
            ..command
        })
        .collect()
}

/// The user's commands, newest first, then the shipped ones whose names they have not taken.
#[must_use]
pub fn list_user_commands(workspace: &Path) -> Vec<UserCommand> {
    let mut commands = stored(workspace);
    let shipped: Vec<UserCommand> = builtins()
        .into_iter()
        .filter(|b| !commands.iter().any(|c| c.name == b.name))
        .collect();
    commands.extend(shipped);
    commands
}

/// Deletes a command file. False when the name is not one or there is no such file.
#[must_use]
pub fn delete_user_command(name: &str, workspace: &Path, locks: &Locks) -> bool {
    if !is_command_name(name) {
        return false;
    }
    let Ok(_lock) = locks.writer(&workspace.join(".omp"), LOCK_WAIT) else {
        return false;
    };
    fs::remove_file(folder(workspace).join(format!("{name}.json"))).is_ok()
}

fn save(workspace: &Path, locks: &Locks, command: &UserCommand) -> io::Result<()> {
    fs::create_dir_all(workspace)?;
    let workspace = real_file::real_path(workspace)?;
    let folder = real_folder(&workspace, &[".omp", "commands"])
        .map_err(|_| io::Error::other("the workspace's .omp/commands is not a real folder"))?;
    let _lock = locks.writer(&workspace.join(".omp"), LOCK_WAIT)?;
    let json = serde_json::to_vec_pretty(command)?;
    replace_file(&folder.join(format!("{}.json", command.name)), &json)
}

/// A detector of secret values: its label and pattern. Group 1, when there is one, is the value and must be
/// at least 8 UTF-16 units.
fn detectors() -> &'static [(&'static str, Regex)] {
    static DETECTORS: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| {
        let not_ws = WS.trim_start_matches('[').trim_end_matches(']');
        [
            ("PEM private key", r"-----BEGIN (?:RSA |EC |OPENSSH |DSA |PGP )?PRIVATE KEY-----".to_owned()),
            ("AWS access key id", r"(?-u:\b)AKIA[0-9A-Z]{16}(?-u:\b)".to_owned()),
            ("OpenAI/Anthropic-style key", r"(?-u:\b)sk-[A-Za-z0-9_-]{20,}(?-u:\b)".to_owned()),
            ("GitHub token", r"(?-u:\b)gh[pousr]_[A-Za-z0-9]{20,}(?-u:\b)".to_owned()),
            ("Slack token", r"(?-u:\b)xox[baprs]-[A-Za-z0-9-]{10,}(?-u:\b)".to_owned()),
            ("Google API key", r"(?-u:\b)AIza[0-9A-Za-z_-]{20,}(?-u:\b)".to_owned()),
            ("bearer token", format!(r"(?-u:\b)(?i:bearer){WS}+[A-Za-z0-9._-]{{20,}}(?-u:\b)")),
            (
                "inline credential assignment",
                format!(
                    r#"(?-u:\b)(?i:pass(?:word|wd)?|secret|api[_-]?key|api[_-]?token|access[_-]?token|client[_-]?secret|auth[_-]?token)(?-u:\b){WS}*[:=]{WS}*["']?([^{not_ws}"'{{}}<>]+)"#
                ),
            ),
        ]
        .into_iter()
        // A pattern that did not compile would pass secrets: a test compiles all eight.
        .filter_map(|(label, pattern)| Some((label, Regex::new(&pattern).ok()?)))
        .collect()
    });
    &DETECTORS
}

/// The labels of the detectors that find a secret value in `text`.
#[must_use]
pub fn secret_leaks(text: &str) -> Vec<&'static str> {
    detectors()
        .iter()
        .filter(|(_, pattern)| {
            let mut from = 0;
            while let Some(found) = pattern.captures_at(text, from) {
                if found.get(1).is_none_or(|v| len_utf16(v.as_str()) >= 8) {
                    return true;
                }
                // As `{8,}` there: after a short value, go on one character behind the start of its match.
                let start = found.get_match().start();
                from = start + text[start..].chars().next().map_or(1, char::len_utf8);
            }
            false
        })
        .map(|(label, _)| *label)
        .collect()
}

fn rejected(host: &dyn SkillsHost, name: &str, reason: &str) {
    host.emit("command_rejected", &[("name", name), ("reason", reason)]);
}

/// The secret check and the gate over a valid draft: the gate's decision, or the refusal to answer with.
fn checked(command: &UserCommand, host: &dyn SkillsHost) -> Result<GateDecision, Box<Created>> {
    let name = command.name.as_str();
    let result = Created {
        name: Some(name.to_owned()),
        ..Created::default()
    };
    let record = |severity, findings: String, reason: String| {
        host.record_block(&Block {
            tool: "slash_command_create",
            severity,
            findings,
            reason,
        });
    };
    let leaks: Vec<&str> = [
        ("name", &command.name),
        ("description", &command.description),
        ("body", &command.body),
    ]
    .into_iter()
    .flat_map(|(at, text)| secret_leaks(text).into_iter().map(move |_| at))
    .collect();
    if !leaks.is_empty() {
        let at = leaks.join(", ");
        record(
            "high",
            leaks.len().to_string(),
            format!("/{name} blocked: embeds a secret in {at}"),
        );
        rejected(host, name, "embedded-secret");
        return Err(Box::new(Created {
            blocked: Some(true),
            reason: Some(format!(
                "embeds a secret in {at}. Keep credentials in the vault, not a command body"
            )),
            ..result
        }));
    }
    let text = format!(
        "{}\n{}\n{}",
        command.name, command.description, command.body
    );
    let decision = match host.scan(&text) {
        Ok(decision) => decision,
        Err(why) => {
            record(
                "high",
                "scanner-unavailable".into(),
                format!("/{name} blocked: scanner unavailable"),
            );
            rejected(host, name, "scanner-unavailable");
            return Err(Box::new(Created {
                blocked: Some(true),
                reason: Some(format!("scanner unavailable: {why}")),
                ..result
            }));
        }
    };
    if decision.block {
        let severity = if decision.trust == TrustLabel::Quarantined {
            "high"
        } else {
            "medium"
        };
        record(
            severity,
            decision.findings.to_string(),
            format!("/{name} blocked: {}", decision.reason),
        );
        rejected(host, name, &decision.reason);
        return Err(Box::new(Created {
            blocked: Some(true),
            reason: Some(decision.reason),
            trust_label: Some(decision.trust),
            findings: Some(decision.findings),
            ..result
        }));
    }
    Ok(decision)
}

/// How creating a command went (`CommandCreateResult`).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Created {
    /// Saved.
    pub ok: bool,
    /// Its name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The saved command.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<UserCommand>,
    /// What is wrong with the draft.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub errors: Option<Vec<String>>,
    /// Refused.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocked: Option<bool>,
    /// Why.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The scan's label.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trust_label: Option<TrustLabel>,
    /// Scan findings.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub findings: Option<u64>,
}

/// Validates, checks for secrets, scans and saves a drafted command.
#[must_use]
pub fn create_user_command(
    draft: Option<&Value>,
    workspace: &Path,
    locks: &Locks,
    host: &dyn SkillsHost,
) -> Created {
    let command = match validate_user_command(draft) {
        Ok(command) => command,
        Err(errors) => {
            rejected(host, "", "invalid");
            return Created {
                reason: errors.first().cloned(),
                errors: Some(errors),
                ..Created::default()
            };
        }
    };
    let name = command.name.clone();
    let decision = match checked(&command, host) {
        Ok(decision) => decision,
        Err(refused) => return *refused,
    };
    if let Err(e) = save(workspace, locks, &command) {
        return Created {
            name: Some(name),
            reason: Some(format!("write failed: {e}")),
            ..Created::default()
        };
    }
    host.emit(
        "command_created",
        &[("name", &name), ("mode", command.mode)],
    );
    Created {
        ok: true,
        name: Some(name),
        command: Some(command),
        trust_label: Some(decision.trust),
        findings: Some(decision.findings),
        ..Created::default()
    }
}

#[cfg(test)]
mod tests {
    use super::{builtins, detectors, secret_leaks};

    #[test]
    fn every_detector_compiles_and_the_shipped_commands_read() {
        assert_eq!(detectors().len(), 8);
        let names: Vec<String> = builtins().into_iter().map(|c| c.name).collect();
        assert_eq!(names, ["licensing", "providers"]);
    }

    #[test]
    fn secret_values_are_found_and_names_and_prose_are_not() {
        for leak in [
            "-----BEGIN OPENSSH PRIVATE KEY-----",
            "key AKIAABCDEFGHIJKLMNOP here",
            "sk-abcdefghijklmnopqrstuvwx",
            "ghp_abcdefghijklmnopqrstuv",
            "xoxb-1234567890-abc",
            "AIzaSyA1234567890abcdefghij",
            "Authorization: BEARER abcdefghijklmnopqrstuvwxyz",
            "Password = 'hunter2secret'",
            "api_key:abc123def456",
            "password: x, client_secret=0123456789",
            "api_key: secret: value12value12",
            "secret: pass: value12value12",
            "secret=pass=\"value12value12\"",
            "a\u{17f}ecret: pass: value12value12",
        ] {
            assert!(!secret_leaks(leak).is_empty(), "{leak}");
        }
        for clean in [
            "use SALESFORCE_API_TOKEN from the vault",
            "the password: {{ask}}",
            "password: short",
            "mypassword=abcdefgh123",
            "rotate the api key every week",
        ] {
            assert!(secret_leaks(clean).is_empty(), "{clean}");
        }
    }
}
