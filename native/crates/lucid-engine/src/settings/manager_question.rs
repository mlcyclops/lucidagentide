// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `/api/secret/manager`, the dialog's question "Do you keep another secrets manager or vault?", as
//! `desktop/secret_routes.ts` over `recordSecretManager` of `secret_intake.ts`.
//!
//! The answer is written to `secret-intake.json` in the data root, and with the enterprise add-on a manager it names
//! becomes a vault destination in the settings, which is why these routes are of the group `settings`. Names and
//! settings only: a text that looks like a secret value records nothing.

use std::path::PathBuf;

use hyper::StatusCode;
use lucid_base::addon_seam::connector_status;
use lucid_base::atomic_file::write_atomic;
use lucid_base::node_path;
use lucid_skills::commands::secret_leaks;
use serde::Serialize;
use serde_json::{Value, json};

use super::vault::{fail, ok};
use super::{Answer, Asked, Object, Routed, SettingsGroup};
use crate::log::log;

/// `SECRET_MANAGER_LABELS`: the answers and what each is called.
const LABELS: [(&str, &str); 6] = [
    ("none", "No, only LUCID"),
    ("azure-kv", "Azure Key Vault"),
    ("aws-sm", "AWS Secrets Manager"),
    ("gcp-sm", "Google Secret Manager"),
    ("hashicorp-vault", "HashiCorp Vault"),
    ("other", "Another one"),
];

/// The settings of a destination the dialog may send; anything else is dropped.
const CONFIG_KEYS: [&str; 9] = [
    "vaultName",
    "cloud",
    "auth",
    "tenantId",
    "clientId",
    "region",
    "project",
    "address",
    "mount",
];

const HINT: &str = "Settings > Vault destinations (Enterprise)";

fn label(answer: &str) -> Option<&'static str> {
    LABELS
        .iter()
        .find(|(name, _)| *name == answer)
        .map(|(_, label)| *label)
}

/// `text.slice(0, max)`.
fn head(text: &str, max: usize) -> String {
    let units: Vec<u16> = text.encode_utf16().take(max).collect();
    String::from_utf16_lossy(&units)
}

/// A name without control and direction characters, its white space as single blanks.
fn clean(name: &str) -> String {
    let hidden = |c| {
        matches!(c, '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}' | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
    };
    let shown: String = name
        .chars()
        .map(|c| if hidden(c) { ' ' } else { c })
        .collect();
    let words: Vec<&str> = shown
        .split(char::is_whitespace)
        .filter(|w| !w.is_empty())
        .collect();
    head(&words.join(" "), 80)
}

fn file(group: &SettingsGroup) -> PathBuf {
    let root = group.env("LUCID_DATA_ROOT").map(PathBuf::from);
    let root = root.unwrap_or_else(|| group.home.join(".omp"));
    root.join("secret-intake.json")
}

/// The recorded answer, or `null`.
fn preference(group: &SettingsGroup) -> Value {
    let read = || -> Option<Value> {
        let text = std::fs::read(file(group)).ok()?;
        let said: Value = serde_json::from_str(&String::from_utf8_lossy(&text)).ok()?;
        let kept = said.get("secretManager")?;
        let answer = kept.get("answer")?.as_str()?;
        let label = label(answer)?;
        let name = kept.get("name").and_then(Value::as_str).unwrap_or(label);
        let at = kept.get("recordedAt").filter(|at| at.is_number());
        Some(
            json!({ "answer": answer, "name": name, "recordedAt": at.cloned().unwrap_or_else(|| 0.into()) }),
        )
    };
    read().unwrap_or(Value::Null)
}

/// What recording an answer did, in the four fields the dialog reads.
#[derive(Serialize)]
#[expect(clippy::struct_field_names, reason = "the dialog's names")]
struct Recorded {
    saved: bool,
    recorded: bool,
    enterprise: bool,
    detail: String,
}

impl Recorded {
    /// Nothing became a destination.
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "two of the four fields of the answer"
    )]
    fn unsaved(recorded: bool, enterprise: bool, detail: String) -> Self {
        Self {
            saved: false,
            recorded,
            enterprise,
            detail,
        }
    }
}

fn record(group: &SettingsGroup, body: &Object) -> Recorded {
    let installed = connector_status("kms").installed;
    let said = body.get("answer").and_then(Value::as_str);
    let Some((answer, label)) = said.and_then(|a| Some((a, label(a)?))) else {
        let why = "Unknown answer; nothing was recorded.";
        return Recorded::unsaved(false, installed, why.to_owned());
    };
    let name = clean(body.get("name").and_then(Value::as_str).unwrap_or_default());
    let name = if name.is_empty() {
        label.to_owned()
    } else {
        name
    };
    let mut config = Object::new();
    for key in CONFIG_KEYS {
        let value = body.get("config").and_then(|c| c.get(key));
        let value = value.and_then(Value::as_str).map(node_path::trim);
        if let Some(value) = value.filter(|v| !v.is_empty()) {
            config.insert(key.to_owned(), head(value, 200).into());
        }
    }
    let texts = config.values().filter_map(Value::as_str);
    if std::iter::once(name.as_str())
        .chain(texts)
        .any(|text| !secret_leaks(text).is_empty())
    {
        let why = "That looks like a secret value; only names and settings belong here. Nothing was recorded.";
        return Recorded::unsaved(false, installed, why.to_owned());
    }
    let kept = json!({ "v": 1, "secretManager": { "answer": answer, "name": name, "recordedAt": crate::usage::js::now_ms() } });
    let written = serde_json::to_string_pretty(&kept)
        .map_err(std::io::Error::other)
        .and_then(|text| {
            let file = file(group);
            file.parent().map_or(Ok(()), std::fs::create_dir_all)?;
            write_atomic(&file, format!("{text}\n").as_bytes())
        });
    let recorded = written.is_ok();
    if let Err(e) = written {
        log(format_args!("the secrets manager answer is not kept: {e}"));
    }
    let noted = if recorded {
        "Noted."
    } else {
        "Your answer could not be saved on this computer."
    };
    let stays = "the secret stays in LUCID's vault only.";
    if answer == "none" {
        let why = format!("{noted} The secret stays in LUCID's vault only.");
        return Recorded::unsaved(recorded, installed, why);
    }
    if answer == "other" {
        let why = format!("{noted} LUCID has no connector for that manager, so {stays}");
        return Recorded::unsaved(recorded, installed, why);
    }
    if !installed {
        let why = format!(
            "{noted} Copying secrets to {label} is an Enterprise feature and the LUCID Enterprise add-on is not installed, so {stays}"
        );
        return Recorded::unsaved(recorded, false, why);
    }
    let destination = json!({ "name": name, "kind": answer, "config": config });
    let saved = group
        .opened()
        .map_err(|e| e.to_string())
        .and_then(|opened| {
            let saved = opened.destinations.save(&destination);
            saved.map_err(|e| e.to_string())
        });
    match saved {
        Ok(d) => {
            let name = d["name"].as_str().unwrap_or_default();
            let why =
                format!("Saved \"{name}\" as a destination. Push and auto-backup are in {HINT}.");
            Recorded {
                saved: true,
                recorded,
                enterprise: true,
                detail: why,
            }
        }
        Err(e) => {
            let why = format!(
                "{noted} The destination was not saved ({}); finish it in {HINT}.",
                head(&e, 200)
            );
            Recorded::unsaved(recorded, true, why)
        }
    }
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "a route of the settings group has this shape"
)]
pub(super) fn manager(group: &SettingsGroup, asked: &Asked<'_>) -> Routed {
    let answer: Answer = match asked.method {
        "GET" => {
            let kms = connector_status("kms");
            let preference = preference(group);
            ok(json!({ "enterprise": kms.installed, "note": kms.note, "preference": preference }))
        }
        "POST" => {
            let body = match serde_json::from_slice(asked.body) {
                Ok(Value::Object(body)) => body,
                _ => Object::new(),
            };
            ok(json!(record(group, &body)))
        }
        _ => fail(StatusCode::METHOD_NOT_ALLOWED, "method not allowed"),
    };
    Ok(answer)
}
