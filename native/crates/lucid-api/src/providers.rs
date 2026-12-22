// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `providers` route family of `bridge.ts`: model providers, accounts, sign-ins, usage, modes, the store
//! sign-in custody, `AskSage` and headroom. See `PORTING.md` for the methods it covers.
//!
//! Unless a method says otherwise, `Ok(None)` is an answer without `data` (a refusal included: `post` in
//! `bridge.ts` drops the engine's words).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::time::Duration;

use serde::de::{DeserializeOwned, Deserializer};
use serde::ser::Serializer;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{ApiError, Client};

// ---------------------------------------------------------------------------------------------------------------
// Tool-result window and per-call model
// ---------------------------------------------------------------------------------------------------------------

/// What the user chose for the tool-result window (`result_window.ts`). On the wire `"auto"`, `"omp"` or a number.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum ResultWindowSetting {
    /// Size the window to the model.
    Auto,
    /// Leave omp's default.
    Omp,
    /// A fixed threshold in KB.
    Kb(f64),
}

impl Serialize for ResultWindowSetting {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match *self {
            Self::Auto => s.serialize_str("auto"),
            Self::Omp => s.serialize_str("omp"),
            Self::Kb(kb) => s.serialize_f64(kb),
        }
    }
}

impl<'de> Deserialize<'de> for ResultWindowSetting {
    /// Anything unrecognized reads as [`ResultWindowSetting::Auto`], as `parseResultWindowSetting` does.
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        Ok(match (v.as_str(), v.as_f64()) {
            (Some("omp"), _) => Self::Omp,
            (_, Some(kb)) => Self::Kb(kb),
            _ => Self::Auto,
        })
    }
}

/// The omp spill settings LUCID writes, sizes in KB.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ResultWindow {
    /// Spill threshold.
    pub threshold_kb: f64,
    /// Head kept.
    pub head_kb: f64,
    /// Tail kept.
    pub tail_kb: f64,
    /// Tail line budget.
    pub tail_lines: f64,
}

/// The stored tool-result window choice and what it resolves to for the chat model.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ResultWindowView {
    /// The stored choice.
    pub setting: ResultWindowSetting,
    /// The chat model.
    pub model: String,
    /// Its context window, when LUCID knows it.
    pub context_tokens: Option<u64>,
    /// The resolved window, `None` for omp's default.
    pub window: Option<ResultWindow>,
}

/// Whether a subagent call may pick its model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum PerCallModelSetting {
    /// Never.
    Off,
    /// In evals only.
    Eval,
    /// Always.
    On,
    /// A value this client does not know. Sending it fails with [`ApiError::Decode`] before any request.
    #[serde(other, rename = "\0unknown")]
    Unknown,
}

/// The per-call model choice, stored and effective (`per_call_model.ts`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct PerCallModelView {
    /// The user's choice.
    pub stored: PerCallModelSetting,
    /// What omp is told at the next spawn.
    pub effective: PerCallModelSetting,
    /// Why the effective value differs (`asksage-lockdown`, `org-model-policy`).
    pub clamp: Option<String>,
}

// ---------------------------------------------------------------------------------------------------------------
// Local providers and model endpoints
// ---------------------------------------------------------------------------------------------------------------

/// Wire-shape overrides for a self-hosted reasoning model (omp's `compat`, a closed subset).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct LocalModelCompat {
    /// How "think" is put on the wire.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thinking_format: Option<String>,
    /// Assistant field carrying chain-of-thought.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_content_field: Option<String>,
    /// The endpoint accepts `reasoning_effort`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub supports_reasoning_effort: Option<bool>,
}

/// One model of a local provider.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct LocalModelDef {
    /// The model id the endpoint expects.
    pub id: String,
    /// Display label.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Context window in tokens.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u64>,
    /// Max output tokens.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u64>,
    /// The model emits reasoning.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<bool>,
    /// Accepts image input.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vision: Option<bool>,
    /// OpenAI-style tool calling.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub supports_tools: Option<bool>,
    /// Wire-shape overrides.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compat: Option<LocalModelCompat>,
}

impl LocalModelDef {
    /// A model `id` with every option left to the engine's defaults.
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            ..Self::default()
        }
    }
}

/// A self-hosted or custom OpenAI-compatible provider. Holds no secret, only a vault reference.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct LocalProviderDef {
    /// Stable LUCID id.
    pub id: String,
    /// Human label.
    pub name: String,
    /// The omp provider key.
    pub omp_provider: String,
    /// OpenAI-compatible base URL.
    pub base_url: String,
    /// Wire API (`openai-completions`).
    pub api: String,
    /// `none`, `bearer`, `apikey` or `basic`.
    pub auth_kind: String,
    /// Opaque vault reference, never the secret.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vault_ref: Option<String>,
    /// Header name for `apikey`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub header_name: Option<String>,
    /// Whitelist zone, `internal` or `external`.
    pub zone: String,
    /// Attested enclave host (CUI lockdown).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enclave: Option<bool>,
    /// The models it serves.
    pub models: Vec<LocalModelDef>,
    /// In use.
    pub enabled: bool,
    /// Creation time, epoch milliseconds.
    pub created_at: f64,
    /// Last change, epoch milliseconds.
    pub updated_at: f64,
}

impl LocalProviderDef {
    /// An empty definition; set the fields you mean to send (the engine validates fail-closed).
    pub fn new() -> Self {
        Self::default()
    }
}

/// What `localProviderUpsert` answers: the saved id, or why it was not saved.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct LocalProviderSaved {
    /// Saved.
    pub saved: Option<bool>,
    /// The provider's id.
    pub id: Option<String>,
    /// Why not.
    pub errors: Option<Vec<String>>,
}

/// `localProviderDelete`'s answer.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct LocalProviderDeleted {
    /// Always true from the engine.
    pub deleted: bool,
}

/// `localProviderEnable`'s answer.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct LocalProviderEnabled {
    /// Always true from the engine.
    pub ok: bool,
}

/// The reachability probe of a base URL.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct LocalProviderProbe {
    /// The host answered.
    pub reachable: bool,
    /// Its HTTP status.
    pub status: Option<u16>,
    /// It asked for credentials.
    pub authed: Option<bool>,
    /// Why not.
    pub error: Option<String>,
}

/// What an endpoint says it serves.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct LocalProviderDiscovery {
    /// The host answered.
    pub reachable: bool,
    /// Its HTTP status.
    pub status: Option<u16>,
    /// It needs a key.
    pub auth_required: Option<bool>,
    /// The models it listed.
    pub models: Option<Vec<LocalModelDef>>,
    /// Entries the engine dropped.
    pub dropped: Option<u64>,
    /// Why no list.
    pub error: Option<String>,
}

/// How a handed-off endpoint authenticates. Holds a vault name, never a value.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ModelEndpointAuth {
    /// `none`, `bearer` or `apikey`.
    pub kind: String,
    /// Vault name of the key.
    pub credential_name: Option<String>,
    /// Header for `apikey`.
    pub header_name: Option<String>,
}

/// Tunnel recipe. Informational only, never executed.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct ModelEndpointTransport {
    /// `direct`, `ssh-forward` or `https-proxy`.
    pub kind: String,
    /// The command shown to the user.
    pub command: Option<String>,
    /// A note.
    pub note: Option<String>,
}

/// One model of a handed-off endpoint.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ModelEndpointModel {
    /// Model id.
    pub id: String,
    /// Display label.
    pub name: Option<String>,
    /// Declared context window.
    pub context_window: Option<u64>,
    /// Emits reasoning.
    pub reasoning: Option<bool>,
    /// Supports tools.
    pub supports_tools: Option<bool>,
    /// Wire-shape overrides.
    pub compat: Option<LocalModelCompat>,
}

/// One `lucid-model-endpoint` mailbox file that passed the engine's gate.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ModelEndpointConfig {
    /// Stable slug.
    pub id: String,
    /// Label.
    pub label: String,
    /// `vllm`, `llama.cpp` or `unknown`.
    pub engine: String,
    /// OpenAI-compatible base URL.
    pub base_url: String,
    /// `internal` or `external`.
    pub zone: String,
    /// Authentication.
    pub auth: ModelEndpointAuth,
    /// Models.
    pub models: Vec<ModelEndpointModel>,
    /// How to reach it.
    pub transport: Option<ModelEndpointTransport>,
    /// Export time.
    pub exported_at: Option<f64>,
    /// Writing tool, shown and never trusted.
    pub source: Option<String>,
}

/// A mailbox file that was skipped.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct ModelEndpointReject {
    /// File name.
    pub file: String,
    /// Why.
    pub reason: String,
}

/// The saved provider an endpoint matches.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct ModelEndpointProviderRef {
    /// Provider id.
    pub id: String,
    /// Provider name.
    pub name: String,
}

/// What Add would do for one listed endpoint.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ModelEndpointReview {
    /// Endpoint id.
    pub id: String,
    /// `scheme://host[:port]`, what a confirm names.
    pub origin: String,
    /// `host[:port]`.
    pub host: String,
    /// `loopback`, `private`, `link-local` or `public`.
    pub host_class: String,
    /// Vault entry Add would send there, empty for none.
    pub vault_ref: String,
    /// Why Add needs a confirm; empty when it does not.
    pub confirm: Vec<String>,
    /// `add`, `update` or `added`.
    pub action: String,
    /// The matching saved provider.
    pub provider: Option<ModelEndpointProviderRef>,
}

/// `GET /api/model-endpoints`: the scan and the engine's review of each endpoint.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct ModelEndpointListing {
    /// Files that passed.
    pub endpoints: Vec<ModelEndpointConfig>,
    /// Files that did not.
    pub rejects: Vec<ModelEndpointReject>,
    /// Files left unread.
    pub overflow: u64,
    /// One review per endpoint.
    pub reviews: Vec<ModelEndpointReview>,
}

/// The origin and vault entry the user saw and confirmed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelEndpointConfirm<'a> {
    /// The origin.
    pub origin: &'a str,
    /// The vault entry, empty for none.
    pub vault_ref: &'a str,
}

/// The provider an Add saved.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ModelEndpointSaved {
    /// Provider id.
    pub id: String,
    /// Provider name.
    pub name: String,
    /// Its vault entry.
    pub vault_ref: Option<String>,
}

/// `modelEndpointAdd`'s answer.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct ModelEndpointAddReply {
    /// `saved`, `updated`, `added` or `confirm` (nothing saved).
    pub status: Option<String>,
    /// What the engine saw.
    pub review: Option<ModelEndpointReview>,
    /// The saved provider.
    pub provider: Option<ModelEndpointSaved>,
    /// Why not.
    pub errors: Option<Vec<String>>,
}

// ---------------------------------------------------------------------------------------------------------------
// Accounts, budget and usage
// ---------------------------------------------------------------------------------------------------------------

/// One account of a provider as the UI shows it. Never carries a secret.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct AccountView {
    /// `key:<uuid>` or `oauth:<identity>`.
    pub id: String,
    /// Display name.
    pub name: String,
    /// `key` or `oauth`.
    pub kind: String,
    /// In use.
    pub active: bool,
    /// OAuth identity.
    pub identity: Option<String>,
    /// Last four characters of the key.
    pub key_last4: Option<String>,
    /// Parked by LUCID.
    pub parked: Option<bool>,
    /// Can be removed.
    pub removable: bool,
}

/// Provider id to its accounts.
pub type AccountsSnapshot = BTreeMap<String, Vec<AccountView>>;

/// The account a [`SwitchOffer`] proposes.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct SwitchTarget {
    /// Account id.
    pub id: String,
    /// Account name.
    pub name: String,
    /// `key` or `oauth`.
    pub kind: String,
}

/// The other account to offer after a usage limit.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SwitchOffer {
    /// Provider.
    pub provider_id: String,
    /// The active account's name.
    pub from: Option<String>,
    /// The one to switch to.
    pub to: SwitchTarget,
}

/// One rate-limit budget line omp recorded (`/api/budget`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Budget {
    /// Label.
    pub label: String,
    /// Used fraction.
    pub used: Option<f64>,
    /// Provider's status word.
    pub status: Option<String>,
    /// Reset, epoch milliseconds.
    pub resets_at: Option<f64>,
}

/// A live rate-limit reading probed from an API-key provider.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ProbedLimit {
    /// Provider.
    pub provider: String,
    /// Label.
    pub label: String,
    /// Used fraction, 0 to 1.
    pub used: f64,
    /// Tokens left.
    pub remaining: f64,
    /// Token limit.
    pub limit: f64,
    /// Reset, epoch milliseconds.
    pub resets_at: Option<f64>,
}

/// `GET /api/ratelimits`: the opt-in and the probed limits (empty when off).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct RateLimits {
    /// The probe is on.
    pub enabled: bool,
    /// Readings.
    pub limits: Vec<ProbedLimit>,
}

/// One window of a provider's usage meter.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct UsageWindowView {
    /// Window id.
    pub id: String,
    /// Label.
    pub label: String,
    /// Whole percent, `None` when not reported.
    pub percent: Option<f64>,
    /// Reset, epoch milliseconds.
    pub resets_at: Option<f64>,
    /// The reset time has passed.
    pub expired: bool,
    /// `ok`, `warn`, `limit` or `unknown`.
    pub level: String,
    /// Limit.
    pub limit: Option<f64>,
    /// Remaining.
    pub remaining: Option<f64>,
}

/// One provider on the usage meter.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct UsageProviderView {
    /// Row key.
    pub key: String,
    /// Provider.
    pub provider: String,
    /// Display name.
    pub name: String,
    /// `subscription` or `api-key`.
    pub auth: String,
    /// Model of the reading.
    pub model: Option<String>,
    /// When read, epoch milliseconds.
    pub observed_at: f64,
    /// Age.
    pub age_ms: f64,
    /// Too old to trust.
    pub stale: bool,
    /// Worst level.
    pub level: String,
    /// The window that binds first.
    pub peak: Option<UsageWindowView>,
    /// All windows.
    pub windows: Vec<UsageWindowView>,
}

/// The status-bar usage meter (`/api/usage/limits`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct UsageMeterView {
    /// Providers.
    pub providers: Vec<UsageProviderView>,
    /// Worst level.
    pub level: String,
}

/// Token counts or their cost, split the same way.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct UsageSplit {
    /// Input.
    pub input: f64,
    /// Output.
    pub output: f64,
    /// Cache reads.
    pub cache_read: f64,
    /// Cache writes.
    pub cache_write: f64,
    /// Sum.
    pub total: f64,
}

/// One model's usage.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ModelUsage {
    /// Model.
    pub model: String,
    /// Provider.
    pub provider: String,
    /// `subscription` or `local`.
    pub source: String,
    /// Sessions.
    pub sessions: u64,
    /// Turns.
    pub turns: u64,
    /// Tokens.
    pub tokens: UsageSplit,
    /// Cost.
    pub cost: UsageSplit,
    /// Estimated cache savings.
    pub savings: f64,
    /// Cache hit rate.
    pub cache_hit_rate: f64,
}

/// Ledger-wide totals.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct UsageTotals {
    /// Sessions.
    pub sessions: u64,
    /// Turns.
    pub turns: u64,
    /// Tokens.
    pub tokens: f64,
    /// Cost.
    pub cost: f64,
    /// Savings.
    pub savings: f64,
    /// Cache hit rate.
    pub cache_hit_rate: f64,
}

/// Cost and tokens of one billing source.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct SourceUsage {
    /// Cost.
    pub cost: f64,
    /// Tokens.
    pub tokens: f64,
}

/// Usage by billing source.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct UsageBySource {
    /// Subscription.
    pub subscription: SourceUsage,
    /// Local.
    pub local: SourceUsage,
}

/// The cross-model usage and cost ledger (`/api/usage`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct UsageLedger {
    /// Per model.
    pub models: Vec<ModelUsage>,
    /// Totals.
    pub totals: UsageTotals,
    /// By source.
    pub by_source: UsageBySource,
    /// Session files read.
    pub files: u64,
    /// Some were left out.
    pub truncated: bool,
    /// ISO time.
    pub generated_at: String,
}

// ---------------------------------------------------------------------------------------------------------------
// Models, config and modes
// ---------------------------------------------------------------------------------------------------------------

/// One selectable model.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct ModelOption {
    /// `provider/model`.
    pub value: String,
    /// Label.
    pub name: Option<String>,
    /// Description.
    pub description: Option<String>,
}

/// The goal checker-model picker state.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct CheckerModelInfo {
    /// The user's choice, empty for auto.
    pub selected: String,
    /// The recommendation.
    pub recommended: String,
    /// Why.
    pub recommended_why: String,
    /// The maker's model.
    pub current: String,
    /// Choices.
    pub options: Vec<ModelOption>,
}

/// One choice of a [`ConfigOption`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct ConfigChoice {
    /// Value.
    pub value: String,
    /// Label.
    pub name: String,
}

/// One omp session config option (model, mode, thinking).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[serde(default)]
#[non_exhaustive]
pub struct ConfigOption {
    /// Option id.
    pub id: String,
    /// Label.
    pub name: String,
    /// Category.
    pub category: String,
    /// Control type.
    #[serde(rename = "type")]
    pub kind: String,
    /// Current value.
    pub current_value: String,
    /// Choices.
    pub options: Vec<ConfigChoice>,
}

/// The list the picker paints when the engine gives no config (`FALLBACK_CONFIG`).
pub fn fallback_config() -> Vec<ConfigOption> {
    let option = |id: &str, name: &str, category: &str, current: &str, choices: &[(&str, &str)]| {
        ConfigOption {
            id: id.to_owned(),
            name: name.to_owned(),
            category: category.to_owned(),
            kind: "select".to_owned(),
            current_value: current.to_owned(),
            options: choices
                .iter()
                .map(|&(value, name)| ConfigChoice {
                    value: value.to_owned(),
                    name: name.to_owned(),
                })
                .collect(),
        }
    };
    vec![
        option(
            "model",
            "Model",
            "model",
            "anthropic/claude-opus-5-5",
            &[
                ("anthropic/claude-opus-5-5", "Claude Opus 5.5"),
                ("anthropic/claude-opus-5", "Claude Opus 5"),
                ("anthropic/claude-sonnet-4-6", "Claude Sonnet 4.6"),
                ("anthropic/claude-haiku-4-5", "Claude Haiku 4.5"),
            ],
        ),
        option(
            "mode",
            "Mode",
            "mode",
            "default",
            &[("default", "Default"), ("plan", "Plan")],
        ),
        option(
            "thinking",
            "Thinking",
            "thought_level",
            "high",
            &[
                ("off", "Off"),
                ("auto", "Auto"),
                ("low", "Low"),
                ("medium", "Medium"),
                ("high", "High"),
                ("xhigh", "X-High"),
            ],
        ),
    ]
}

/// One ACP session mode.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct ModeOption {
    /// Mode id.
    pub id: String,
    /// Label.
    pub name: String,
    /// Description.
    pub description: Option<String>,
}

/// The session modes and the active one.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ModeState {
    /// Modes omp offers.
    pub available: Vec<ModeOption>,
    /// Active omp mode.
    pub current: String,
    /// The composer's control (not sent by `setMode`).
    pub ui: Option<UiMode>,
    /// `auto` or `ask` (not sent by `setMode`).
    pub permission_mode: Option<String>,
}

/// The composer's Plan/Ask/Agent/Creator control.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum UiMode {
    /// Agent.
    Agent,
    /// Creator builds only.
    Creator,
    /// Ask before each tool.
    Ask,
    /// Plan.
    Plan,
    /// A mode this client does not know. Sending it fails with [`ApiError::Decode`] before any request.
    #[serde(other, rename = "\0unknown")]
    Unknown,
}

/// What the network indicator shows.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct NetView {
    /// `checking`, `online`, `slow`, `unstable` or `offline`.
    pub state: String,
    /// Host probed, display only.
    pub target: String,
    /// Last round trip.
    pub last_ms: Option<f64>,
    /// Median round trip.
    pub median_ms: Option<f64>,
    /// Jitter.
    pub jitter_ms: Option<f64>,
    /// Share of failed probes, 0 to 1.
    pub loss: f64,
    /// Probes counted.
    pub samples: u64,
    /// Safe to resend a held prompt.
    pub stable: bool,
    /// Last success, epoch milliseconds.
    pub last_ok_at: Option<f64>,
    /// Last probe, epoch milliseconds.
    pub checked_at: Option<f64>,
    /// Oldest-first round trips, `None` for a failed probe.
    #[serde(default)]
    pub history: Vec<Option<f64>>,
}

// ---------------------------------------------------------------------------------------------------------------
// Store sign-in custody
// ---------------------------------------------------------------------------------------------------------------

/// The store sign-in as the UI holds it: no refresh token. `Debug` redacts the tokens.
#[derive(Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct AuthView {
    /// Short-lived ID token.
    pub id_token: String,
    /// Email.
    pub email: Option<String>,
    /// Expiry.
    pub expires_at: f64,
    /// A refresh token is held by the engine.
    pub renewable: bool,
    /// Drive token.
    pub drive_token: Option<String>,
    /// Drive token expiry.
    pub drive_expires_at: Option<f64>,
}

impl std::fmt::Debug for AuthView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuthView")
            .field("expires_at", &self.expires_at)
            .field("renewable", &self.renewable)
            .finish_non_exhaustive()
    }
}

/// The record handed to the engine's custody. `Debug` redacts the tokens.
#[derive(Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct TokenRecord {
    /// ID token.
    pub id_token: String,
    /// Email.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    /// Expiry.
    pub expires_at: f64,
    /// Refresh token; goes in and never comes back.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    /// Drive token.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drive_token: Option<String>,
    /// Drive token expiry.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drive_expires_at: Option<f64>,
}

impl TokenRecord {
    /// A record of the two required fields.
    pub fn new(id_token: impl Into<String>, expires_at: f64) -> Self {
        Self {
            id_token: id_token.into(),
            expires_at,
            ..Self::default()
        }
    }
}

impl std::fmt::Debug for TokenRecord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TokenRecord")
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

/// The custody's answer to a renewal.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct RenewReply {
    /// `ok`, `signed-out` or `unavailable`.
    pub status: String,
    /// The view after it, `None` when signed out.
    pub view: Option<AuthView>,
}

/// A change to the world receipts.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ReceiptsPatch {
    /// World id to purchase time.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub set: Option<BTreeMap<String, f64>>,
    /// World ids to forget.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drop: Option<Vec<String>>,
}

// ---------------------------------------------------------------------------------------------------------------
// Session mode and provider sign-in
// ---------------------------------------------------------------------------------------------------------------

/// Per chat-session CUI or Search.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum SessionModeKind {
    /// CUI.
    Cui,
    /// Search.
    Search,
    /// A mode this client does not know. Sending it fails with [`ApiError::Decode`] before any request.
    #[serde(other, rename = "\0unknown")]
    Unknown,
}

/// A session and its mode.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct SessionMode {
    /// Session id, empty when there is none.
    pub id: String,
    /// Its mode.
    pub mode: SessionModeKind,
}

/// One extra field of a provider card.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct ProviderFieldOption {
    /// Value.
    pub value: String,
    /// Label.
    pub label: String,
}

/// A provider card's extra setting. Secret fields report only `last4`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct ProviderFieldAuth {
    /// Env var.
    pub env: String,
    /// Label.
    pub label: String,
    /// Placeholder.
    pub placeholder: Option<String>,
    /// Secret.
    pub secret: Option<bool>,
    /// Closed choices.
    pub options: Option<Vec<ProviderFieldOption>>,
    /// Set.
    pub set: bool,
    /// Value of a non-secret field.
    pub value: Option<String>,
    /// Last four of a secret.
    pub last4: Option<String>,
}

/// The words of a risk-gated sign-in card.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct SignInCopy {
    /// Button.
    pub button: String,
    /// Title.
    pub title: String,
    /// Acceptance box.
    pub accept: String,
    /// Proceed.
    pub proceed: String,
    /// Starting.
    pub starting: String,
    /// Paste step.
    pub paste: String,
    /// Waiting.
    pub waiting: String,
}

/// Why the last OAuth attempt died.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct OauthError {
    /// Message.
    pub message: String,
    /// When, epoch milliseconds.
    pub at: f64,
}

/// A sign-in that used to work and is gone.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct Relogin {
    /// `expired` or `missing`.
    pub reason: String,
    /// Detail.
    pub detail: Option<String>,
}

/// One provider card.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
#[expect(
    clippy::struct_excessive_bools,
    reason = "mirrors the engine's ProviderAuth wire shape field for field"
)]
pub struct ProviderAuth {
    /// Provider id.
    pub id: String,
    /// Name.
    pub name: String,
    /// Key env var, empty for none.
    pub env: String,
    /// OAuth broker id.
    pub oauth_id: String,
    /// Can sign in.
    pub can_oauth: bool,
    /// Device-code broker for the same account.
    pub device_oauth_id: Option<String>,
    /// Needs explicit risk acceptance.
    #[serde(default)]
    pub risk_gated: bool,
    /// The gated card's words.
    pub sign_in_copy: Option<SignInCopy>,
    /// Signed in.
    pub oauth_active: bool,
    /// As whom.
    pub oauth_identity: Option<String>,
    /// A key is set.
    pub key_set: bool,
    /// Its last four.
    pub key_last4: Option<String>,
    /// Extra fields.
    pub fields: Option<Vec<ProviderFieldAuth>>,
    /// The last failed sign-in.
    pub oauth_error: Option<OauthError>,
    /// A lost sign-in.
    pub relogin: Option<Relogin>,
    /// The model in use when it was lost.
    pub restore_model: Option<String>,
}

/// Where saved keys live.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct KeyVaultStatus {
    /// `dpapi`, `keychain`, `libsecret` or `plaintext-file`.
    pub custody: String,
    /// `ok`, `unavailable` or `unreadable`.
    pub state: String,
    /// Detail.
    pub detail: Option<String>,
}

/// Every provider card.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct AuthStatus {
    /// Gateways.
    pub gateway: Vec<ProviderAuth>,
    /// Major vendors.
    pub majors: Vec<ProviderAuth>,
    /// The rest.
    pub others: Vec<ProviderAuth>,
    /// Key custody.
    pub vault: Option<KeyVaultStatus>,
    /// The previous engine version, when it differs.
    pub upgraded_from: Option<String>,
}

/// A started OAuth broker.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct OauthStart {
    /// Started.
    pub started: bool,
    /// Sign-in URL.
    pub url: String,
    /// Broker output.
    pub output: String,
    /// Device code.
    pub code: Option<String>,
}

/// The account-risk warning of a gated sign-in.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct OauthLoginWarning {
    /// Acceptance is required.
    pub required: bool,
    /// The text.
    pub warning: String,
    /// `omp`, `fallback`, `none` or `lucid`.
    pub source: String,
}

/// Whether a pasted code reached the broker.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct OauthCodeReply {
    /// Sent.
    pub sent: bool,
    /// Why not.
    pub reason: Option<String>,
}

// ---------------------------------------------------------------------------------------------------------------
// AskSage and headroom
// ---------------------------------------------------------------------------------------------------------------

/// The `AskSage` gateway settings.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct AsksageConfig {
    /// A key is set.
    pub configured: bool,
    /// Base URL.
    pub base: String,
    /// Lockdown: `AskSage` only.
    pub only: bool,
    /// Monthly token limit.
    pub limit: f64,
    /// Datasets.
    pub datasets: Vec<String>,
    /// Query model.
    pub query_model: String,
    /// Persona.
    pub persona: String,
}

/// A change to the `AskSage` settings; only the fields set are sent.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AsksageUpdate {
    /// Base URL.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    /// `AskSage` only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub only: Option<bool>,
    /// Monthly token limit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<f64>,
    /// Datasets.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub datasets: Option<Vec<String>>,
    /// Query model.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub query_model: Option<String>,
    /// Persona.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub persona: Option<String>,
}

/// Monthly `AskSage` token use.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct AsksageTokens {
    /// Used.
    pub used: f64,
    /// Left, when the gateway says.
    pub remaining: Option<f64>,
    /// Limit.
    pub limit: f64,
}

/// One `AskSage` persona. The engine also sends its prompt text, which the client does not read.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct AsksagePersona {
    /// Id.
    pub id: String,
    /// Description.
    pub description: String,
}

/// The scan of a persona's text.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct PersonaScan {
    /// Passed.
    pub ok: bool,
    /// Why not.
    pub reason: Option<String>,
    /// Findings count.
    pub findings: u64,
}

/// What applying or clearing a persona did.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct PersonaApplied {
    /// Applied.
    pub applied: Option<bool>,
    /// Cleared.
    pub cleared: Option<bool>,
    /// The scan.
    pub scan: Option<PersonaScan>,
}

/// The token-compression proxy.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct HeadroomStatus {
    /// Installed.
    pub installed: bool,
    /// Version.
    pub version: Option<String>,
    /// Running.
    pub running: bool,
    /// Opted in.
    pub enabled: bool,
    /// Port.
    pub port: u16,
    /// URL.
    pub url: String,
    /// How to install.
    pub install_hint: String,
}

// ---------------------------------------------------------------------------------------------------------------
// Methods
// ---------------------------------------------------------------------------------------------------------------

/// JavaScript's `encodeURIComponent`.
fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(char::from(b));
        } else {
            // Writing to a String cannot fail.
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

impl Client {
    /// `post(path, body) !== null`: the engine answered with data.
    async fn accepted(&self, path: &str, body: &impl Serialize) -> Result<bool, ApiError> {
        Ok(self.post_data::<Value>(path, body).await?.is_some())
    }

    /// `data[key]` of a `getData`, `None` when `data` has no such key.
    async fn market_field<T: DeserializeOwned>(
        &self,
        path: &str,
        key: &str,
    ) -> Result<Option<T>, ApiError> {
        let Some(mut data) = self.get_data::<Value>(path).await? else {
            return Ok(None);
        };
        data.get_mut(key)
            .map(|v| serde_json::from_value(v.take()).map_err(ApiError::Decode))
            .transpose()
    }

    /// The stored tool-result window choice (`resultWindow`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn result_window(&self) -> Result<Option<ResultWindowView>, ApiError> {
        self.get_data("/api/result-window").await
    }

    /// Store a tool-result window choice (`setResultWindow`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn set_result_window(
        &self,
        setting: ResultWindowSetting,
    ) -> Result<Option<ResultWindowView>, ApiError> {
        self.post_data("/api/result-window", &json!({ "setting": setting }))
            .await
    }

    /// The local providers (`localProvidersList`).
    ///
    /// # Errors
    ///
    /// [`ApiError::Refused`] when the engine answers without data ("local providers unavailable"), else as
    /// [`Client::get_data`].
    pub async fn local_providers_list(&self) -> Result<Vec<LocalProviderDef>, ApiError> {
        #[derive(Deserialize)]
        struct Data {
            providers: Option<Vec<LocalProviderDef>>,
        }
        self.get_data::<Data>("/api/local-providers")
            .await?
            .map(|d| d.providers.unwrap_or_default())
            .ok_or_else(|| ApiError::Refused("local providers unavailable".to_owned()))
    }

    /// Add or update a provider (`localProviderUpsert`). A refusal carries its reasons in `errors`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn local_provider_upsert(
        &self,
        provider: &LocalProviderDef,
    ) -> Result<Option<LocalProviderSaved>, ApiError> {
        self.post_data("/api/local-providers", &json!({ "provider": provider }))
            .await
    }

    /// Remove a provider (`localProviderDelete`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn local_provider_delete(
        &self,
        id: &str,
    ) -> Result<Option<LocalProviderDeleted>, ApiError> {
        self.post_data("/api/local-providers/delete", &json!({ "id": id }))
            .await
    }

    /// Enable or disable a provider (`localProviderEnable`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "the bool is the wire field of the bridge method"
    )]
    pub async fn local_provider_enable(
        &self,
        id: &str,
        enabled: bool,
    ) -> Result<Option<LocalProviderEnabled>, ApiError> {
        self.post_data(
            "/api/local-providers/enable",
            &json!({ "id": id, "enabled": enabled }),
        )
        .await
    }

    /// Probe a base URL, no key sent (`localProviderTest`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn local_provider_test(
        &self,
        base_url: &str,
    ) -> Result<Option<LocalProviderProbe>, ApiError> {
        self.post_data("/api/local-providers/test", &json!({ "baseUrl": base_url }))
            .await
    }

    /// Ask an endpoint what it serves (`localProviderDiscover`): `id` for a saved provider, `base_url` for the add
    /// form. No key is ever sent.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn local_provider_discover(
        &self,
        base_url: Option<&str>,
        id: Option<&str>,
    ) -> Result<Option<LocalProviderDiscovery>, ApiError> {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Body<'a> {
            #[serde(skip_serializing_if = "Option::is_none")]
            base_url: Option<&'a str>,
            #[serde(skip_serializing_if = "Option::is_none")]
            id: Option<&'a str>,
        }
        self.post_data("/api/local-providers/discover", &Body { base_url, id })
            .await
    }

    /// The model-endpoint mailbox (`modelEndpoints`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn model_endpoints(&self) -> Result<Option<ModelEndpointListing>, ApiError> {
        self.get_data("/api/model-endpoints").await
    }

    /// Add the provider an endpoint file describes (`modelEndpointAdd`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn model_endpoint_add(
        &self,
        id: &str,
        confirm: Option<ModelEndpointConfirm<'_>>,
    ) -> Result<Option<ModelEndpointAddReply>, ApiError> {
        let mut body = json!({ "id": id });
        if let Some(c) = confirm {
            body["confirmOrigin"] = c.origin.into();
            body["confirmVaultRef"] = c.vault_ref.into();
        }
        self.post_data("/api/model-endpoints/add", &body).await
    }

    /// The per-call model choice (`perCallModel`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn per_call_model(&self) -> Result<Option<PerCallModelView>, ApiError> {
        self.get_data("/api/per-call-model").await
    }

    /// Store the per-call model choice (`setPerCallModel`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn set_per_call_model(
        &self,
        setting: PerCallModelSetting,
    ) -> Result<Option<PerCallModelView>, ApiError> {
        self.post_data("/api/per-call-model", &json!({ "setting": setting }))
            .await
    }

    /// Every provider's accounts (`accounts`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn accounts(&self) -> Result<Option<AccountsSnapshot>, ApiError> {
        self.get_data("/api/accounts").await
    }

    /// Store a named key account (`accountAdd`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn account_add(
        &self,
        provider_id: &str,
        name: &str,
        key: &str,
    ) -> Result<Option<AccountsSnapshot>, ApiError> {
        self.post_data(
            "/api/accounts/add",
            &json!({ "providerId": provider_id, "name": name, "key": key }),
        )
        .await
    }

    /// Rename an account (`accountRename`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn account_rename(
        &self,
        provider_id: &str,
        account_id: &str,
        name: &str,
    ) -> Result<Option<AccountsSnapshot>, ApiError> {
        self.post_data(
            "/api/accounts/rename",
            &json!({ "providerId": provider_id, "accountId": account_id, "name": name }),
        )
        .await
    }

    /// Remove an account (`accountRemove`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn account_remove(
        &self,
        provider_id: &str,
        account_id: &str,
    ) -> Result<Option<AccountsSnapshot>, ApiError> {
        self.post_data(
            "/api/accounts/remove",
            &json!({ "providerId": provider_id, "accountId": account_id }),
        )
        .await
    }

    /// Switch to an account (`accountSwitch`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn account_switch(
        &self,
        provider_id: &str,
        account_id: &str,
    ) -> Result<Option<AccountsSnapshot>, ApiError> {
        self.post_data(
            "/api/accounts/switch",
            &json!({ "providerId": provider_id, "accountId": account_id }),
        )
        .await
    }

    /// The account to offer after a usage limit, if there is one (`accountAfterLimit`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn account_after_limit(
        &self,
        provider_id: &str,
    ) -> Result<Option<SwitchOffer>, ApiError> {
        self.post_data(
            "/api/accounts/after-limit",
            &json!({ "providerId": provider_id }),
        )
        .await
    }

    /// omp's recorded rate-limit budget (`budget`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn budget(&self) -> Result<Option<Vec<Budget>>, ApiError> {
        self.get_data("/api/budget").await
    }

    /// Probed API-key limits; `force` skips the engine's cache (`rateLimits`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "the bool is the wire field of the bridge method"
    )]
    pub async fn rate_limits(&self, force: bool) -> Result<Option<RateLimits>, ApiError> {
        self.get_data(if force {
            "/api/ratelimits?force=1"
        } else {
            "/api/ratelimits"
        })
        .await
    }

    /// Turn the rate-limit probe on or off (`setRateLimitProbe`). The answer's body is not read: it is the whole
    /// settings object, which `bridge.ts` types as `unknown`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "the bool is the wire field of the bridge method"
    )]
    pub async fn set_rate_limit_probe(&self, enabled: bool) -> Result<(), ApiError> {
        self.post_data::<serde::de::IgnoredAny>("/api/ratelimits", &json!({ "enabled": enabled }))
            .await
            .map(drop)
    }

    /// The usage meter (`usageLimits`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn usage_limits(&self) -> Result<Option<UsageMeterView>, ApiError> {
        self.get_data("/api/usage/limits").await
    }

    /// The usage ledger (`usage`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn usage(&self) -> Result<Option<UsageLedger>, ApiError> {
        self.get_data("/api/usage").await
    }

    /// The checker-model state (`checkerModel`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn checker_model(&self) -> Result<Option<CheckerModelInfo>, ApiError> {
        self.get_data("/api/checker-model").await
    }

    /// Choose the checker model, empty for auto (`setCheckerModel`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn set_checker_model(
        &self,
        value: &str,
    ) -> Result<Option<CheckerModelInfo>, ApiError> {
        self.post_data("/api/checker-model", &json!({ "value": value }))
            .await
    }

    /// The session config (`config`); [`fallback_config`] when the engine answers without data. `bridge.ts` also
    /// falls back on a failed call: `.unwrap_or_else(|_| fallback_config())`.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn config(&self) -> Result<Vec<ConfigOption>, ApiError> {
        Ok(self
            .get_data("/api/config")
            .await?
            .unwrap_or_else(fallback_config))
    }

    /// Restart omp and read the config again (`refreshConfig`). Fallback as [`Client::config`].
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn refresh_config(&self) -> Result<Vec<ConfigOption>, ApiError> {
        Ok(self
            .post_data("/api/config/refresh", &json!({}))
            .await?
            .unwrap_or_else(fallback_config))
    }

    /// Set one config option (`setConfig`). Fallback as [`Client::config`].
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn set_config(&self, id: &str, value: &str) -> Result<Vec<ConfigOption>, ApiError> {
        Ok(self
            .post_data("/api/setConfig", &json!({ "configId": id, "value": value }))
            .await?
            .unwrap_or_else(fallback_config))
    }

    /// The user's chosen model, empty when none (`chosenModel`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn chosen_model(&self) -> Result<String, ApiError> {
        Ok(self
            .get_data("/api/model/chosen")
            .await?
            .unwrap_or_default())
    }

    /// Persist the chosen model, empty clears (`setChosenModel`). Returns the stored value.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn set_chosen_model(&self, value: &str) -> Result<Option<String>, ApiError> {
        self.post_data("/api/model/chosen", &json!({ "value": value }))
            .await
    }

    /// The model the composer last ran on, empty when none (`lastModel`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn last_model(&self) -> Result<String, ApiError> {
        Ok(self.get_data("/api/model/last").await?.unwrap_or_default())
    }

    /// The session modes (`modes`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn modes(&self) -> Result<Option<ModeState>, ApiError> {
        self.get_data("/api/modes").await
    }

    /// Switch the omp session mode (`setMode`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn set_mode(&self, mode_id: &str) -> Result<Option<ModeState>, ApiError> {
        self.post_data("/api/modes", &json!({ "modeId": mode_id }))
            .await
    }

    /// Set the composer's control (`setUiMode`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn set_ui_mode(&self, ui_mode: UiMode) -> Result<Option<ModeState>, ApiError> {
        self.post_data("/api/uimode", &json!({ "uiMode": ui_mode }))
            .await
    }

    /// The network indicator for `model`, bounded to 8 s; the status is not checked (`netStatus`).
    ///
    /// # Errors
    ///
    /// [`ApiError::Timeout`], else as [`Client::get_data`].
    pub async fn net_status(&self, model: &str) -> Result<Option<NetView>, ApiError> {
        let res = self
            .get(&format!("/api/net-status?model={}", encode(model)))
            .timeout(Duration::from_secs(8))
            .send()
            .await
            .map_err(ApiError::from_reqwest)?;
        Self::read_data(res).await
    }

    /// The store sign-in (`marketAuthGet`). `None`: no usable answer; `Some(None)`: signed out.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn market_auth_get(&self) -> Result<Option<Option<AuthView>>, ApiError> {
        self.market_field("/api/market/auth", "view").await
    }

    /// Hand the sign-in to the engine's custody (`marketAuthPut`). False when it was refused.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn market_auth_put(&self, record: &TokenRecord) -> Result<bool, ApiError> {
        self.accepted("/api/market/auth", &json!({ "record": record }))
            .await
    }

    /// Forget the sign-in (`marketAuthClear`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn market_auth_clear(&self) -> Result<bool, ApiError> {
        self.accepted("/api/market/auth/clear", &json!({})).await
    }

    /// Renew the sign-in when it has less than `skew_ms` left (`marketAuthRenew`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn market_auth_renew(
        &self,
        api_key: &str,
        skew_ms: u64,
    ) -> Result<Option<RenewReply>, ApiError> {
        self.post_data(
            "/api/market/auth/renew",
            &json!({ "apiKey": api_key, "skewMs": skew_ms }),
        )
        .await
    }

    /// The world receipts, world id to time (`marketReceipts`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn market_receipts(&self) -> Result<Option<BTreeMap<String, f64>>, ApiError> {
        self.market_field("/api/market/receipts", "receipts").await
    }

    /// Change the world receipts (`marketReceiptsPut`). False when it was refused.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn market_receipts_put(&self, patch: &ReceiptsPatch) -> Result<bool, ApiError> {
        self.accepted("/api/market/receipts", patch).await
    }

    /// A session's mode, the active session's when `id` is absent or empty (`sessionMode`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn session_mode(&self, id: Option<&str>) -> Result<Option<SessionMode>, ApiError> {
        match id.filter(|i| !i.is_empty()) {
            Some(id) => {
                self.get_data(&format!("/api/session-mode?id={}", encode(id)))
                    .await
            }
            None => self.get_data("/api/session-mode").await,
        }
    }

    /// Set a session's mode (`setSessionMode`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn set_session_mode(
        &self,
        mode: SessionModeKind,
        id: Option<&str>,
    ) -> Result<Option<SessionMode>, ApiError> {
        let mut body = json!({ "mode": mode });
        if let Some(id) = id.filter(|i| !i.is_empty()) {
            body["id"] = id.into();
        }
        self.post_data("/api/session-mode", &body).await
    }

    /// Every provider card (`auth`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn auth(&self) -> Result<Option<AuthStatus>, ApiError> {
        self.get_data("/api/auth").await
    }

    /// Save an API key under `env` (`saveKey`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn save_key(&self, env: &str, key: &str) -> Result<Option<AuthStatus>, ApiError> {
        self.post_data("/api/auth/key", &json!({ "env": env, "key": key }))
            .await
    }

    /// Start a provider sign-in (`oauthLogin`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn oauth_login(
        &self,
        oauth_id: &str,
        prompt_answer: Option<&str>,
    ) -> Result<Option<OauthStart>, ApiError> {
        let mut body = json!({ "oauthId": oauth_id });
        if let Some(a) = prompt_answer {
            body["promptAnswer"] = a.into();
        }
        self.post_data("/api/auth/oauth", &body).await
    }

    /// The warning a gated sign-in asks the user to accept (`oauthLoginWarning`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn oauth_login_warning(
        &self,
        oauth_id: &str,
    ) -> Result<Option<OauthLoginWarning>, ApiError> {
        self.get_data(&format!(
            "/api/auth/login-warning?oauthId={}",
            encode(oauth_id)
        ))
        .await
    }

    /// Start a gated sign-in after the user accepted the warning (`oauthLoginAccepted`). Never call it without that
    /// acceptance.
    ///
    /// # Errors
    ///
    /// As [`Client::post_reply`]: [`ApiError::Refused`] carries the engine's words.
    pub async fn oauth_login_accepted(&self, oauth_id: &str) -> Result<OauthStart, ApiError> {
        self.post_reply(
            "/api/auth/oauth",
            &json!({ "oauthId": oauth_id, "acceptRisk": true }),
        )
        .await
    }

    /// Sign out of one provider (`oauthLogout`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn oauth_logout(&self, oauth_id: &str) -> Result<Option<AuthStatus>, ApiError> {
        self.post_data("/api/auth/logout", &json!({ "oauthId": oauth_id }))
            .await
    }

    /// Sign out of every provider; API keys stay (`oauthLogoutAll`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn oauth_logout_all(&self) -> Result<Option<AuthStatus>, ApiError> {
        self.post_data("/api/auth/logout-all", &json!({})).await
    }

    /// Send the code the user pasted to the running broker (`oauthCode`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn oauth_code(
        &self,
        oauth_id: &str,
        code: &str,
    ) -> Result<Option<OauthCodeReply>, ApiError> {
        self.post_data(
            "/api/auth/oauth-code",
            &json!({ "oauthId": oauth_id, "code": code }),
        )
        .await
    }

    /// Tell the engine the displaced model was handled (`reloginRestored`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn relogin_restored(&self, oauth_id: &str) -> Result<Option<bool>, ApiError> {
        self.post_data(
            "/api/auth/relogin-restored",
            &json!({ "oauthId": oauth_id }),
        )
        .await
    }

    /// The `AskSage` settings (`asksage`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn asksage(&self) -> Result<Option<AsksageConfig>, ApiError> {
        self.get_data("/api/asksage").await
    }

    /// Change the `AskSage` settings (`saveAsksage`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn save_asksage(
        &self,
        update: &AsksageUpdate,
    ) -> Result<Option<AsksageConfig>, ApiError> {
        self.post_data("/api/asksage", update).await
    }

    /// Monthly token use, `None` when the gateway is not configured or unreachable (`asksageTokens`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn asksage_tokens(&self) -> Result<Option<AsksageTokens>, ApiError> {
        self.get_data("/api/asksage/tokens").await
    }

    /// The datasets (`asksageDatasets`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn asksage_datasets(&self) -> Result<Option<Vec<String>>, ApiError> {
        self.get_data("/api/asksage/datasets").await
    }

    /// The personas (`asksagePersonas`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn asksage_personas(&self) -> Result<Option<Vec<AsksagePersona>>, ApiError> {
        self.get_data("/api/asksage/personas").await
    }

    /// Apply a persona, or clear it when `id` is absent or empty (`applyPersona`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn apply_persona(
        &self,
        id: Option<&str>,
    ) -> Result<Option<PersonaApplied>, ApiError> {
        let body = match id.filter(|i| !i.is_empty()) {
            Some(id) => json!({ "id": id }),
            None => json!({ "clear": true }),
        };
        self.post_data("/api/asksage/persona", &body).await
    }

    /// The token-compression proxy's state (`headroom`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn headroom(&self) -> Result<Option<HeadroomStatus>, ApiError> {
        self.get_data("/api/headroom").await
    }

    /// Turn the proxy on or off (`setHeadroom`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "the bool is the wire field of the bridge method"
    )]
    pub async fn set_headroom(&self, enabled: bool) -> Result<Option<HeadroomStatus>, ApiError> {
        self.post_data("/api/headroom", &json!({ "enabled": enabled }))
            .await
    }
}
