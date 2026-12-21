// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalProviderApi {
    /// "openai-completions"
    OpenaiCompletions,
}
pub const LOCAL_PROVIDER_APIS: [LocalProviderApi; 1] = [LocalProviderApi::OpenaiCompletions];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalAuthKind {
    None,
    Bearer,
    Apikey,
    Basic,
}
pub const LOCAL_AUTH_KINDS: [LocalAuthKind; 4] = [
    LocalAuthKind::None,
    LocalAuthKind::Bearer,
    LocalAuthKind::Apikey,
    LocalAuthKind::Basic,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zone {
    Internal,
    External,
}

pub const RESERVED_PROVIDER_IDS: [&str; 24] = [
    "anthropic", "openai", "openai-codex", "google", "gemini", "azure", "azure-openai", "xai", "grok",
    "perplexity", "groq", "cerebras", "mistral", "openrouter", "deepseek", "moonshot", "kimi", "zai",
    "minimax", "asksage", "elevenlabs", "typesafe", "ollama-cloud", "vertex",
];

/// String-typed on purpose: sanitize_model_compat drops values outside omp's enum (TS passes `as never` junk).
/// `supports_reasoning_effort` is bool: a non-boolean is unrepresentable (PORTING.md).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LocalModelCompat {
    pub thinking_format: Option<String>,
    pub reasoning_content_field: Option<String>,
    pub supports_reasoning_effort: Option<bool>,
}

pub fn sanitize_model_compat(c: Option<&LocalModelCompat>) -> Option<LocalModelCompat> {
    todo!()
}

/// Numbers are f64 (JS numbers) so validation of 0, negatives and fractions is reachable.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LocalModelDef {
    pub id: String,
    pub name: Option<String>,
    pub context_window: Option<f64>,
    pub max_tokens: Option<f64>,
    pub reasoning: Option<bool>,
    pub vision: Option<bool>,
    pub supports_tools: Option<bool>,
    pub compat: Option<LocalModelCompat>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LocalProviderDef {
    pub id: String,
    pub name: String,
    pub omp_provider: String,
    pub base_url: String,
    pub api: LocalProviderApi,
    pub auth_kind: LocalAuthKind,
    pub vault_ref: Option<String>,
    pub header_name: Option<String>,
    pub zone: Zone,
    pub enclave: Option<bool>,
    pub models: Vec<LocalModelDef>,
    pub enabled: bool,
    pub created_at: f64,
    pub updated_at: f64,
}

pub fn slugify(s: &str) -> String {
    todo!()
}

/// `now`: JS number; floor then base 36.
pub fn new_local_provider_id(name: &str, now: f64) -> String {
    todo!()
}

pub fn provider_models_url(base_url: &str) -> Option<String> {
    todo!()
}

pub const MAX_DISCOVERY_BYTES: usize = 1_000_000;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct DiscoveryResult {
    pub models: Vec<LocalModelDef>,
    pub dropped: usize,
}

/// Body is an untrusted JSON value (TS `unknown`).
pub fn parse_discovered_models(body: &Value) -> DiscoveryResult {
    todo!()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostInfo {
    pub host: String,
    pub port: String,
    pub is_ip: bool,
}

pub fn host_from_base_url(url: &str) -> Option<HostInfo> {
    todo!()
}

/// Fields of LocalProviderDef that scan_for_inline_secret reads.
pub fn scan_for_inline_secret(def: &LocalProviderDef) -> Option<&'static str> {
    todo!()
}

pub fn validate_local_provider(def: &LocalProviderDef) -> Vec<String> {
    todo!()
}

pub fn base_url_origin(url: &str) -> Option<String> {
    todo!()
}

pub fn local_provider_own_vault_ref(id: &str) -> String {
    todo!()
}

/// `vault_has(ref)`: Some(true/false), or None when the vault is unreadable.
pub fn vault_binding_reasons(def: &LocalProviderDef, providers: &[LocalProviderDef], vault_has: &dyn Fn(&str) -> Option<bool>) -> Vec<String> {
    todo!()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostConfirmRequired {
    pub origin: String,
    pub vault_ref: String,
    pub reasons: Vec<String>,
}

impl HostConfirmRequired {
    pub fn new(origin: &str, vault_ref: &str, reasons: Vec<String>) -> Self {
        todo!()
    }
}

/// message == TS `Error.message`: `confirm <origin> before it receives vault entry <ref or "(none)">: <reasons joined "; ">`
impl std::fmt::Display for HostConfirmRequired {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        todo!()
    }
}
impl std::error::Error for HostConfirmRequired {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Runnable {
    pub ok: bool,
    pub reason: Option<String>,
}

pub fn provider_runnable(def: &LocalProviderDef, has_secret: bool) -> Runnable {
    todo!()
}

#[derive(Debug, Clone, PartialEq)]
pub struct OmpCost {
    pub input: f64,
    pub output: f64,
    pub cache_read: f64,
    pub cache_write: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OmpModelEntry {
    pub id: String,
    pub name: String,
    pub reasoning: bool,
    /// "text" and optionally "image"
    pub input: Vec<&'static str>,
    pub supports_tools: bool,
    pub cost: OmpCost,
    pub context_window: f64,
    pub max_tokens: f64,
    pub compat: Option<LocalModelCompat>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OmpProviderEntry {
    pub base_url: String,
    pub api: LocalProviderApi,
    /// Some("none") for an open endpoint
    pub auth: Option<&'static str>,
    pub api_key: Option<String>,
    pub headers: Option<BTreeMap<String, String>>,
    pub models: Vec<OmpModelEntry>,
}

/// `providers` keyed by provider id; BTreeMap order == sorted keys (TS object insertion order is kept in `included`).
#[derive(Debug, Clone, PartialEq)]
pub struct OmpConfigOverlay {
    pub providers: BTreeMap<String, OmpProviderEntry>,
}

pub fn to_omp_provider_entry(def: &LocalProviderDef, secret: Option<&str>) -> OmpProviderEntry {
    todo!()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    pub id: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OverlayResult {
    pub overlay: OmpConfigOverlay,
    pub included: Vec<String>,
    pub skipped: Vec<Skipped>,
}

pub fn to_omp_config_overlay(defs: &[LocalProviderDef], secret_for: &dyn Fn(&str) -> Option<String>) -> OverlayResult {
    todo!()
}

pub fn provider_env_var(omp_provider: &str, id: &str) -> String {
    todo!()
}

/// Header map keys: "authorization" (lowercase) or the custom header name.
pub fn discovery_headers(auth_kind: LocalAuthKind, header_name: Option<&str>, secret: Option<&str>) -> BTreeMap<String, String> {
    todo!()
}

#[derive(Debug, Clone, PartialEq)]
pub struct RuntimeOverlayResult {
    pub overlay: OmpConfigOverlay,
    pub env: BTreeMap<String, String>,
    pub included: Vec<String>,
    pub skipped: Vec<Skipped>,
}

pub fn to_omp_runtime_overlay(defs: &[LocalProviderDef], available_refs: &BTreeSet<String>) -> RuntimeOverlayResult {
    todo!()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EgressKind {
    Domain,
    Ip,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EgressProposal {
    pub kind: EgressKind,
    pub pattern: String,
    pub zone: Zone,
    pub vault_ref: Option<String>,
    pub auth_kind: LocalAuthKind,
}

pub fn egress_proposal(def: &LocalProviderDef) -> Option<EgressProposal> {
    todo!()
}
