// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Pure layer of the agent secret request dialog: the shapes of `desktop/secret_intake_view.ts`,
//! the text helpers of `desktop/renderer/secret_intake.ts` and the dialog's inline sentences,
//! verbatim. Nothing here ever carries a secret value: a request names what is asked and why, a
//! store answer names where it went.

use super::view::whole_chars;
use serde_json::Value;

/// How often an open dialog checks its request is still pending (`POLL_MS`), in seconds.
pub const POLL_SECS: f64 = 3.0;
/// The same while no turn runs and no request is open.
pub const REST_SECS: f64 = 15.0;

/// Shown when a request ended without the user (deadline, Stop).
pub const ENDED_TITLE: &str = "Secret request ended";
/// The ended toast's description.
pub const ENDED_DESC: &str = "The agent's request timed out or was stopped, so nothing was stored.";
/// The dialog title.
pub const TITLE: &str = "A secret is needed";
/// The manager question.
pub const MANAGER_QUESTION: &str = "Do you keep another secrets manager or vault?";
/// The note shown when the kms add-on is missing.
pub const ENTERPRISE_NOTE: &str =
    "Copying secrets to another manager is an Enterprise feature. Your answer is still remembered.";
/// The done step's text when the answer could not be recorded.
pub const ANSWER_NOT_SAVED: &str = "Your answer could not be saved; the secret itself is stored.";
/// The `how` of a store through a key file the engine read.
pub const FILE_HOW: &str = "LUCID read the file directly; it was not changed.";
/// `secretFallback`'s text when the engine answered without a path.
pub const FALLBACK_UNPREPARED: &str = "the text file could not be prepared";
/// The bridge's text for a call that never reached the engine.
pub const UNREACHABLE: &str = "the LUCID engine could not be reached";

/// One pending `request_secret` call (`SecretRequestView`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestView {
    /// Request id.
    pub id: String,
    /// Who asked, as the engine authenticated it.
    pub requester: String,
    /// What the agent calls the secret.
    pub name: String,
    /// A vault kind (`apikey`, `pem`, `json`, ...).
    pub kind: String,
    /// Why the agent needs it, in its own words.
    pub purpose: String,
    /// The env var it will be available as.
    pub env_name: Option<String>,
    /// Workspace folder name when scoped to the workspace.
    pub workspace: Option<String>,
    /// The vault ref it lands under.
    pub reference: String,
    /// An entry already exists under that ref.
    pub replaces: bool,
    /// The saved entry's label the confirmation names.
    pub replaces_label: Option<String>,
}

impl RequestView {
    /// PEM and JSON values span lines (the original's textarea).
    pub fn multiline(&self) -> bool {
        self.kind == "pem" || self.kind == "json"
    }
}

/// Where a store went (`SecretStoredView`); never the value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredView {
    /// Vault ref.
    pub reference: String,
    /// Vault kind.
    pub kind: String,
    /// Entry label.
    pub label: String,
    /// Env var name.
    pub env_name: Option<String>,
    /// UI-only last-4 hint.
    pub last4: Option<String>,
}

fn s(v: &Value, k: &str) -> String {
    v.get(k)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn opt(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_owned)
}

/// `secretPending`'s reading of `/api/secret/pending` data: entries with a string `id` and
/// `name`, others dropped; anything else is an empty list.
pub fn pending_from(data: &Value) -> Vec<RequestView> {
    let Some(list) = data.get("requests").and_then(Value::as_array) else {
        return Vec::new();
    };
    list.iter()
        .filter(|r| {
            r.get("id").is_some_and(Value::is_string) && r.get("name").is_some_and(Value::is_string)
        })
        .map(|r| RequestView {
            id: s(r, "id"),
            requester: s(r, "requester"),
            name: s(r, "name"),
            kind: s(r, "kind"),
            purpose: s(r, "purpose"),
            env_name: opt(r, "envName"),
            workspace: opt(r, "workspace"),
            reference: s(r, "ref"),
            replaces: r.get("replaces") == Some(&Value::Bool(true)),
            // It ends in the old value's `last4`.
            replaces_label: opt(r, "replacesLabel").map(|l| whole_chars(&l)),
        })
        .collect()
}

/// `isSecretStoredView`: the shape gate for a store answer's `data`.
pub fn is_stored_view(d: &Value) -> bool {
    let nullable = |k: &str| matches!(d.get(k), Some(Value::Null | Value::String(_)));
    d.is_object()
        && d.get("stored") == Some(&Value::Bool(true))
        && d.get("ref").is_some_and(Value::is_string)
        && d.get("kind").is_some_and(Value::is_string)
        && d.get("label").is_some_and(Value::is_string)
        && nullable("envName")
        && nullable("last4")
}

/// The store answer, when [`is_stored_view`] accepts it.
pub fn stored_from(d: &Value) -> Option<StoredView> {
    is_stored_view(d).then(|| StoredView {
        reference: s(d, "ref"),
        kind: s(d, "kind"),
        label: s(d, "label"),
        env_name: opt(d, "envName"),
        last4: opt(d, "last4"),
    })
}

/// `SECRET_MANAGER_LABELS` in `Object.entries` order: (answer, label).
pub const MANAGER_ANSWERS: [(&str, &str); 6] = [
    ("none", "No, only LUCID"),
    ("azure-kv", "Azure Key Vault"),
    ("aws-sm", "AWS Secrets Manager"),
    ("gcp-sm", "Google Secret Manager"),
    ("hashicorp-vault", "HashiCorp Vault"),
    ("other", "Another one"),
];

/// The Azure Key Vault cloud choices: (value, label).
pub const AZURE_CLOUDS: [(&str, &str); 2] =
    [("public", "Azure public"), ("usgov", "Azure Government")];
/// The Azure Key Vault sign-in choices: (value, label).
pub const AZURE_AUTHS: [(&str, &str); 2] = [
    ("azure-cli", "Azure CLI"),
    ("managed-identity", "Managed identity"),
];

/// `modCombo`: "\u{2318}K" on macOS, "Ctrl+K" elsewhere.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "mirrors the TypeScript signature"
)]
pub fn mod_combo(key: &str, mac: bool) -> String {
    if mac {
        format!("\u{2318}{key}")
    } else {
        format!("Ctrl+{key}")
    }
}

/// `secretHelpText`.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "mirrors the TypeScript signature"
)]
pub fn help_text(mac: bool) -> String {
    format!(
        "Copy the key ({}), click the box, then paste it ({}).",
        mod_combo("C", mac),
        mod_combo("V", mac)
    )
}

/// The help line under the field.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "mirrors the TypeScript signature"
)]
pub fn help_line(mac: bool, multiline: bool) -> String {
    if multiline {
        format!(
            "{} A key file (.pem, .json) can be picked instead.",
            help_text(mac)
        )
    } else {
        help_text(mac)
    }
}

/// `editorLabel`: the OS editor the text-file fallback opens.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "mirrors the TypeScript signature"
)]
pub fn editor_label(user_agent: &str, mac: bool) -> &'static str {
    if mac {
        "TextEdit"
    } else if user_agent.to_lowercase().contains("windows") {
        "Notepad"
    } else {
        "your text editor"
    }
}

/// `secretWhereText`: where the secret will live and who can use it.
pub fn where_text(env_name: Option<&str>, workspace: Option<&str>) -> String {
    let scope = match workspace {
        Some(w) if !w.is_empty() => format!(" for the {w} workspace only"),
        _ => String::new(),
    };
    match env_name {
        Some(e) if !e.is_empty() => format!(
            "Saved to LUCID's encrypted vault{scope}. Programs the agent runs can use it as ${e}; LUCID hides the value from the agent."
        ),
        _ => format!(
            "Saved to LUCID's encrypted vault{scope}. The agent gets only its name, never the value."
        ),
    }
}

/// `secretReplaceText`: the second confirmation a replacement needs.
pub fn replace_text(replaces_label: Option<&str>, reference: &str) -> String {
    format!("Replace my saved {}", replaces_label.unwrap_or(reference))
}

/// The header line: `"<requester> asks for <name>. In its words:"`.
pub fn asks_text(v: &RequestView) -> String {
    format!("{} asks for {}. In its words:", v.requester, v.name)
}

/// The error a replacement not yet confirmed shows.
pub fn unconfirmed_text(v: &RequestView) -> String {
    format!(
        "This replaces your saved {}. Tick \"{}\" first, or cancel.",
        v.replaces_label.as_deref().unwrap_or(&v.reference),
        replace_text(v.replaces_label.as_deref(), &v.reference)
    )
}

/// The enter step's error after a refused store.
pub fn error_text(code: &str, error: &str) -> String {
    if code == "empty" {
        "Nothing was captured. Paste it again, or use a text file instead.".into()
    } else {
        format!("{error}. You can try again, or use a text file instead.")
    }
}

/// The stored confirmation: `"<label> is in the vault as <ENV> (ends in xxxx). <how>"`.
pub fn stored_text(st: &StoredView, how: &str) -> String {
    let env = st
        .env_name
        .as_deref()
        .filter(|e| !e.is_empty())
        .map(|e| format!(" as {e}"))
        .unwrap_or_default();
    let l4 = st
        .last4
        .as_deref()
        .filter(|e| !e.is_empty())
        .map(|e| format!(" (ends in {})", whole_chars(e)))
        .unwrap_or_default();
    format!("{} is in the vault{env}{l4}. {how}", st.label)
        .trim()
        .to_owned()
}

/// The text-file fallback's wait step.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "mirrors the TypeScript signature"
)]
pub fn wait_text(editor: &str, mac: bool) -> String {
    format!(
        "{editor} opened an empty private file. Paste the key into it, save it ({}), then close the tab without keeping it (choose \"Don't save\" if asked). LUCID reads the file, overwrites it with zeros and deletes it.",
        mod_combo("S", mac)
    )
}

/// The `how` of a store through the text-file fallback.
pub fn fallback_how(editor: &str) -> String {
    format!(
        "LUCID read the text file, overwrote it with zeros and deleted it. Close the {editor} tab without keeping it."
    )
}

/// A refused text-file fallback.
pub fn fallback_refused(error: &str) -> String {
    format!("The text file was refused: {error}.")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn inline_texts() {
        let st = StoredView {
            reference: "key:x".into(),
            kind: "apikey".into(),
            label: "Fake key".into(),
            env_name: Some("FAKE_KEY".into()),
            last4: Some("WXYZ".into()),
        };
        assert_eq!(
            stored_text(&st, ""),
            "Fake key is in the vault as FAKE_KEY (ends in WXYZ)."
        );
        let bare = StoredView {
            env_name: None,
            last4: Some(String::new()),
            ..st
        };
        assert_eq!(
            stored_text(&bare, FILE_HOW),
            format!("Fake key is in the vault. {FILE_HOW}")
        );
        assert_eq!(
            error_text("refused", "the secret was not stored: x"),
            "the secret was not stored: x. You can try again, or use a text file instead."
        );
        let v = &pending_from(
            &json!({"requests":[{"id":"r1","name":"N","ref":"key:n","replaces":true}, {"id":2,"name":"bad"}]}),
        )[0];
        assert_eq!(
            unconfirmed_text(v),
            "This replaces your saved key:n. Tick \"Replace my saved key:n\" first, or cancel."
        );
        assert_eq!(pending_from(&json!(null)), []);
    }
}
