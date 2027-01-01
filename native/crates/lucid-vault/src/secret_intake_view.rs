// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Shapes shared by the engine and renderer for the agent-triggered secret dialog (port of `secret_intake_view.ts`).
//!
//! Nothing here carries a secret value.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One pending `request_secret` call, as the dialog shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretRequestView {
    /// Request id.
    pub id: String,
    /// Label of the authenticated caller.
    pub requester: String,
    /// What the agent calls the secret.
    pub name: String,
    /// A vault kind (apikey, token, pem, json, ...).
    pub kind: String,
    /// Why the agent needs it.
    pub purpose: String,
    /// Env var it will be available as.
    pub env_name: Option<String>,
    /// Workspace folder name when scoped to the workspace.
    pub workspace: Option<String>,
    /// The vault ref it lands under.
    #[serde(rename = "ref")]
    pub ref_: String,
    /// An entry already exists under that ref and will be replaced.
    pub replaces: bool,
    /// The saved entry's label the confirmation names.
    pub replaces_label: Option<String>,
    /// Creation time (ms since epoch).
    pub created_at: i64,
    /// Expiry time (ms since epoch).
    pub expires_at: i64,
}

/// What `request_secret` returns to the agent: never a value.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirroring a fixed TS string union"
)]
pub enum SecretIntakeResult {
    /// Stored under `ref_`.
    Stored {
        /// Vault ref.
        ref_: String,
        /// Env var name, if any.
        env_name: Option<String>,
    },
    /// Not stored.
    NotStored {
        /// Why.
        reason: String,
    },
}

/// What the dialog learns after a store: where it went, never the value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretStoredView {
    /// Vault ref.
    #[serde(rename = "ref")]
    pub ref_: String,
    /// Vault kind.
    pub kind: String,
    /// Entry label.
    pub label: String,
    /// Env var name.
    pub env_name: Option<String>,
    /// UI-only last-4 hint.
    pub last4: Option<String>,
}

/// A dialog call's answer: stored metadata, or the engine's refusal.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirroring a fixed TS string union"
)]
pub enum SecretCallResult {
    /// Stored.
    Ok(SecretStoredView),
    /// Refused; `code` is one of not-found, empty, refused, file, fallback, unreachable.
    Err {
        /// Human message.
        error: String,
        /// Machine code.
        code: String,
    },
}

/// Shape gate for a store answer on the wire (`data` of a 200 reply).
pub fn is_secret_stored_view(d: &Value) -> bool {
    let string = |k: &str| d.get(k).is_some_and(Value::is_string);
    let nullable = |k: &str| d.get(k).is_some_and(|v| v.is_null() || v.is_string());
    d.get("stored") == Some(&Value::Bool(true))
        && string("ref")
        && string("kind")
        && string("label")
        && nullable("envName")
        && nullable("last4")
}

/// Contract C destination kinds the "another secrets manager?" question offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirroring a fixed TS string union"
)]
pub enum SecretManagerKind {
    /// Azure Key Vault.
    #[serde(rename = "azure-kv")]
    AzureKv,
    /// AWS Secrets Manager.
    #[serde(rename = "aws-sm")]
    AwsSm,
    /// Google Secret Manager.
    #[serde(rename = "gcp-sm")]
    GcpSm,
    /// `HashiCorp` Vault.
    #[serde(rename = "hashicorp-vault")]
    HashicorpVault,
}

/// The Contract C kinds, in wire order.
pub const SECRET_MANAGER_KINDS: [SecretManagerKind; 4] = [
    SecretManagerKind::AzureKv,
    SecretManagerKind::AwsSm,
    SecretManagerKind::GcpSm,
    SecretManagerKind::HashicorpVault,
];

/// The user's answer: none, a Contract C kind, or a manager LUCID has no connector for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirroring a fixed TS string union"
)]
pub enum SecretManagerAnswer {
    /// Only LUCID.
    None,
    /// Another, unsupported manager.
    Other,
    /// A Contract C kind.
    Kind(SecretManagerKind),
}

/// The dialog label for an answer.
pub fn secret_manager_label(answer: SecretManagerAnswer) -> &'static str {
    match answer {
        SecretManagerAnswer::None => "No, only LUCID",
        SecretManagerAnswer::Kind(SecretManagerKind::AzureKv) => "Azure Key Vault",
        SecretManagerAnswer::Kind(SecretManagerKind::AwsSm) => "AWS Secrets Manager",
        SecretManagerAnswer::Kind(SecretManagerKind::GcpSm) => "Google Secret Manager",
        SecretManagerAnswer::Kind(SecretManagerKind::HashicorpVault) => "HashiCorp Vault",
        SecretManagerAnswer::Other => "Another one",
    }
}

/// The engine's report on the "another secrets manager?" answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretManagerOutcome {
    /// A Contract C destination entry was written.
    pub saved: bool,
    /// The preference was recorded locally.
    pub recorded: bool,
    /// The enterprise add-on's kms connector is installed.
    pub enterprise: bool,
    /// One sentence for the dialog.
    pub detail: String,
}
