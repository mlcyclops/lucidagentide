// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use crate::js;
use regex::Regex;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;
use url::Url;

const THINKING_FORMATS: [&str; 5] = ["openai", "openrouter", "zai", "qwen", "qwen-chat-template"];
const REASONING_CONTENT_FIELDS: [&str; 3] = ["reasoning_content", "reasoning", "reasoning_text"];
const MAX_DISCOVERED_MODELS: usize = 100;
const MAX_MODEL_ID_LEN: usize = 200;

static IPV4_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[0-9]{1,3}(\.[0-9]{1,3}){3}$").expect("static pattern"));

/// `(?-u:\b)` is JS's ASCII `\b`; the whitespace class is JS's `\s` spelled out.
static INLINE_SECRET_RES: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| {
    let ws = r"[\t\n\x0B\f\r \x{a0}\x{1680}\x{2000}-\x{200a}\x{2028}\x{2029}\x{202f}\x{205f}\x{3000}\x{feff}]";
    [
        (
            "PEM private key",
            r"-----BEGIN[A-Z ]*PRIVATE KEY-----".to_string(),
        ),
        (
            "AWS access key id",
            r"(?-u:\b)AKIA[0-9A-Z]{16}(?-u:\b)".into(),
        ),
        (
            "OpenAI-style key",
            r"(?-u:\b)sk-[A-Za-z0-9_-]{16,}(?-u:\b)".into(),
        ),
        (
            "GitHub token",
            r"(?-u:\b)gh[pousr]_[A-Za-z0-9]{20,}(?-u:\b)".into(),
        ),
        (
            "Slack token",
            r"(?-u:\b)xox[baprs]-[A-Za-z0-9-]{10,}(?-u:\b)".into(),
        ),
        (
            "Google API key",
            r"(?-u:\b)AIza[0-9A-Za-z_-]{20,}(?-u:\b)".into(),
        ),
        (
            "bearer token",
            format!(r"(?-u:\b)(?i-u:bearer){ws}+[A-Za-z0-9._-]{{20,}}(?-u:\b)"),
        ),
    ]
    .into_iter()
    .map(|(l, re)| (l, Regex::new(&re).expect("static pattern")))
    .collect()
});

/// JS `/[\p{C}]/u`: any control, format, surrogate, private-use or unassigned code point.
fn has_other_char(s: &str) -> bool {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\p{C}").expect("static pattern"));
    RE.is_match(s)
}

fn positive_int(v: Option<&Value>) -> Option<f64> {
    let n = v?.as_f64()?;
    (n.fract() == 0.0 && n > 0.0 && n <= 100_000_000.0).then_some(n)
}

/// `new URL(url.trim())` restricted to http(s).
fn parse_http_url(url: &str) -> Option<Url> {
    let u = Url::parse(js::trim(url)).ok()?;
    matches!(u.scheme(), "http" | "https").then_some(u)
}

/// `/^[a-z0-9][a-z0-9_-]*$/`
fn is_slug(s: &str) -> bool {
    let mut b = s.bytes();
    b.next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && b.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_' || c == b'-')
}

/// `Math.floor(now).toString(36)` (exact for |n| < 2^53).
fn to_base36(n: f64) -> String {
    if n.is_nan() {
        return "NaN".into();
    }
    if n.is_infinite() {
        return if n > 0.0 {
            "Infinity".into()
        } else {
            "-Infinity".into()
        };
    }
    let neg = n < 0.0;
    // `n` is finite and already floored, so the integer part is exact; magnitudes past u128::MAX saturate,
    // which only affects values far outside the documented |n| < 2^53 range.
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "no lossless f64 to integer conversion in std; abs() makes it non-negative and saturation is the intended edge"
    )]
    let mut v = n.abs() as u128;
    let mut digits = Vec::new();
    while v > 0 {
        let d = u32::try_from(v % 36).expect("remainder < 36 fits u32");
        digits.push(char::from_digit(d, 36).expect("digit < 36"));
        v /= 36;
    }
    if digits.is_empty() {
        digits.push('0');
    }
    if neg {
        digits.push('-');
    }
    digits.iter().rev().collect()
}

/// `def.ompProvider || def.id`
fn label_of(def: &LocalProviderDef) -> String {
    if def.omp_provider.is_empty() {
        def.id.clone()
    } else {
        def.omp_provider.clone()
    }
}

/// TS keeps `providers` in a plain object, so `providers["constructor"]` is truthy (Object.prototype) before
/// anything is inserted: a provider with that id is always skipped as a duplicate. Kept (PORTING.md).
fn is_taken(providers: &BTreeMap<String, OmpProviderEntry>, id: &str) -> bool {
    providers.contains_key(id) || id == "constructor"
}

/// The custom header a secret goes under for `apikey` auth, or None (secret goes in `apiKey` / `Authorization`).
fn custom_header_name(kind: LocalAuthKind, header_name: Option<&str>) -> Option<&str> {
    let h = js::trim(header_name?);
    (kind == LocalAuthKind::Apikey && !h.is_empty() && h.to_lowercase() != "authorization")
        .then_some(h)
}

fn custom_header(def: &LocalProviderDef) -> Option<&str> {
    custom_header_name(def.auth_kind, def.header_name.as_deref())
}

fn to_model_entry(m: &LocalModelDef) -> OmpModelEntry {
    let name = m
        .name
        .as_deref()
        .map(js::trim)
        .filter(|n| !n.is_empty())
        .unwrap_or(&m.id);
    OmpModelEntry {
        id: m.id.clone(),
        name: name.to_string(),
        reasoning: m.reasoning == Some(true),
        input: if m.vision == Some(true) {
            vec!["text", "image"]
        } else {
            vec!["text"]
        },
        supports_tools: m.supports_tools.unwrap_or(true),
        cost: OmpCost {
            input: 0.0,
            output: 0.0,
            cache_read: 0.0,
            cache_write: 0.0,
        },
        context_window: m.context_window.unwrap_or(8192.0),
        max_tokens: m.max_tokens.unwrap_or(4096.0),
        compat: sanitize_model_compat(m.compat.as_ref()),
    }
}

fn base_entry(def: &LocalProviderDef) -> OmpProviderEntry {
    OmpProviderEntry {
        base_url: js::trim(&def.base_url).to_string(),
        api: def.api,
        auth: None,
        api_key: None,
        headers: None,
        models: def.models.iter().map(to_model_entry).collect(),
    }
}

/// Wire protocol a local provider speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirrored from the TS union; tests destructure it irrefutably"
)]
pub enum LocalProviderApi {
    /// "openai-completions"
    OpenaiCompletions,
}
/// Every supported [`LocalProviderApi`].
pub const LOCAL_PROVIDER_APIS: [LocalProviderApi; 1] = [LocalProviderApi::OpenaiCompletions];

/// How a local provider authenticates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirrored from the TS union; tests match it exhaustively"
)]
pub enum LocalAuthKind {
    /// "none": open endpoint, no credential.
    None,
    /// "bearer": secret sent as `Authorization: Bearer`.
    Bearer,
    /// "apikey": secret sent as `apiKey` or a custom header.
    Apikey,
    /// "basic": HTTP basic auth (not yet supported by the overlay).
    Basic,
}
/// Every [`LocalAuthKind`], in TS order.
pub const LOCAL_AUTH_KINDS: [LocalAuthKind; 4] = [
    LocalAuthKind::None,
    LocalAuthKind::Bearer,
    LocalAuthKind::Apikey,
    LocalAuthKind::Basic,
];

/// Network zone of a provider endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirrored from the TS union; tests match it exhaustively"
)]
pub enum Zone {
    /// Private network.
    Internal,
    /// Public internet.
    External,
}

/// Provider ids that belong to built-in providers and cannot be reused.
pub const RESERVED_PROVIDER_IDS: [&str; 24] = [
    "anthropic",
    "openai",
    "openai-codex",
    "google",
    "gemini",
    "azure",
    "azure-openai",
    "xai",
    "grok",
    "perplexity",
    "groq",
    "cerebras",
    "mistral",
    "openrouter",
    "deepseek",
    "moonshot",
    "kimi",
    "zai",
    "minimax",
    "asksage",
    "elevenlabs",
    "typesafe",
    "ollama-cloud",
    "vertex",
];

/// String-typed on purpose: `sanitize_model_compat` drops values outside omp's enum.
/// `supports_reasoning_effort` is bool: a non-boolean is unrepresentable (PORTING.md).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LocalModelCompat {
    /// omp `thinkingFormat`.
    pub thinking_format: Option<String>,
    /// omp `reasoningContentField`.
    pub reasoning_content_field: Option<String>,
    /// omp `supportsReasoningEffort`.
    pub supports_reasoning_effort: Option<bool>,
}

/// Keeps only compat values omp accepts; None when nothing survives.
pub fn sanitize_model_compat(c: Option<&LocalModelCompat>) -> Option<LocalModelCompat> {
    let c = c?;
    let out = LocalModelCompat {
        thinking_format: c
            .thinking_format
            .clone()
            .filter(|v| THINKING_FORMATS.contains(&v.as_str())),
        reasoning_content_field: c
            .reasoning_content_field
            .clone()
            .filter(|v| REASONING_CONTENT_FIELDS.contains(&v.as_str())),
        supports_reasoning_effort: c.supports_reasoning_effort,
    };
    (out != LocalModelCompat::default()).then_some(out)
}

/// Numbers are f64 (JS numbers) so validation of 0, negatives and fractions is reachable.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LocalModelDef {
    /// Model id sent to the endpoint.
    pub id: String,
    /// Display name.
    pub name: Option<String>,
    /// Context window in tokens.
    pub context_window: Option<f64>,
    /// Max output tokens.
    pub max_tokens: Option<f64>,
    /// Model supports reasoning.
    pub reasoning: Option<bool>,
    /// Model accepts images.
    pub vision: Option<bool>,
    /// Model supports tool calls.
    pub supports_tools: Option<bool>,
    /// omp compat overrides.
    pub compat: Option<LocalModelCompat>,
}

/// A user-defined local (OpenAI-compatible) provider.
#[derive(Debug, Clone, PartialEq)]
pub struct LocalProviderDef {
    /// Stable LUCID id.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Provider id registered with omp.
    pub omp_provider: String,
    /// Endpoint base URL.
    pub base_url: String,
    /// Wire protocol.
    pub api: LocalProviderApi,
    /// Authentication kind.
    pub auth_kind: LocalAuthKind,
    /// Vault entry holding the secret.
    pub vault_ref: Option<String>,
    /// Custom header for `apikey` auth.
    pub header_name: Option<String>,
    /// Network zone.
    pub zone: Zone,
    /// Marked as a DGX enclave host.
    pub enclave: Option<bool>,
    /// Models offered.
    pub models: Vec<LocalModelDef>,
    /// Provider is enabled.
    pub enabled: bool,
    /// Creation time, JS epoch ms.
    pub created_at: f64,
    /// Last update time, JS epoch ms.
    pub updated_at: f64,
}

impl LocalModelCompat {
    /// The fields of `v` that are what they should be.
    pub fn from_json(v: &Value) -> Self {
        let text = |key| v.get(key).and_then(Value::as_str).map(str::to_owned);
        Self {
            thinking_format: text("thinkingFormat"),
            reasoning_content_field: text("reasoningContentField"),
            supports_reasoning_effort: v.get("supportsReasoningEffort").and_then(Value::as_bool),
        }
    }

    /// The JSON of the settings file; what is not set is left out.
    pub fn to_json(&self) -> Value {
        let mut out = serde_json::Map::new();
        if let Some(format) = &self.thinking_format {
            out.insert("thinkingFormat".into(), format.as_str().into());
        }
        if let Some(field) = &self.reasoning_content_field {
            out.insert("reasoningContentField".into(), field.as_str().into());
        }
        if let Some(effort) = self.supports_reasoning_effort {
            out.insert("supportsReasoningEffort".into(), effort.into());
        }
        out.into()
    }
}

impl LocalProviderDef {
    /// A provider as the settings file has it. A field that does not fit reads as if it were not there; `None`
    /// without an id.
    pub fn from_json(v: &Value) -> Option<Self> {
        let text = |of: &Value, key: &str| of.get(key).and_then(Value::as_str).map(str::to_owned);
        let number = |of: &Value, key: &str| of.get(key).and_then(Value::as_f64);
        let model = |m: &Value| {
            let flag = |key: &str| m.get(key).and_then(Value::as_bool);
            Some(LocalModelDef {
                id: text(m, "id")?,
                name: text(m, "name"),
                context_window: number(m, "contextWindow"),
                max_tokens: number(m, "maxTokens"),
                reasoning: flag("reasoning"),
                vision: flag("vision"),
                supports_tools: flag("supportsTools"),
                compat: m.get("compat").map(LocalModelCompat::from_json),
            })
        };
        let models = v.get("models").and_then(Value::as_array);
        Some(Self {
            id: text(v, "id")?,
            name: text(v, "name").unwrap_or_default(),
            omp_provider: text(v, "ompProvider").unwrap_or_default(),
            base_url: text(v, "baseUrl").unwrap_or_default(),
            api: LocalProviderApi::OpenaiCompletions,
            auth_kind: match v.get("authKind").and_then(Value::as_str) {
                Some("bearer") => LocalAuthKind::Bearer,
                Some("apikey") => LocalAuthKind::Apikey,
                Some("basic") => LocalAuthKind::Basic,
                _ => LocalAuthKind::None,
            },
            vault_ref: text(v, "vaultRef"),
            header_name: text(v, "headerName"),
            zone: match v.get("zone").and_then(Value::as_str) {
                Some("internal") => Zone::Internal,
                _ => Zone::External,
            },
            enclave: v.get("enclave").and_then(Value::as_bool),
            models: models.into_iter().flatten().filter_map(model).collect(),
            enabled: v.get("enabled") == Some(&Value::Bool(true)),
            created_at: number(v, "createdAt").unwrap_or_default(),
            updated_at: number(v, "updatedAt").unwrap_or_default(),
        })
    }
}

/// Lowercase ASCII alphanumeric runs joined by `_`; "provider" when empty.
pub fn slugify(s: &str) -> String {
    let mut out = String::new();
    let mut gap = false;
    for c in s.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            if gap && !out.is_empty() {
                out.push('_');
            }
            gap = false;
            out.push(c);
        } else {
            gap = true;
        }
    }
    if out.is_empty() {
        "provider".into()
    } else {
        out
    }
}

/// `now`: JS number; floor then base 36.
pub fn new_local_provider_id(name: &str, now: f64) -> String {
    format!("lp_{}_{}", slugify(name), to_base36(now.floor()))
}

/// `<base_url>/models` for a valid http(s) base URL.
pub fn provider_models_url(base_url: &str) -> Option<String> {
    host_from_base_url(base_url)?;
    Some(format!(
        "{}/models",
        js::trim(base_url).trim_end_matches('/')
    ))
}

/// Largest discovery response body accepted, in bytes.
pub const MAX_DISCOVERY_BYTES: usize = 1_000_000;

/// Models parsed from a `/models` response.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DiscoveryResult {
    /// Usable models, deduplicated and capped.
    pub models: Vec<LocalModelDef>,
    /// Entries dropped as unusable, duplicate or over the cap.
    pub dropped: usize,
}

/// Body is an untrusted JSON value (TS `unknown`).
pub fn parse_discovered_models(body: &Value) -> DiscoveryResult {
    let Some(data) = body.get("data").and_then(Value::as_array) else {
        return DiscoveryResult::default();
    };
    let mut models: Vec<LocalModelDef> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut dropped = 0;
    for raw in data {
        let id = raw.get("id").and_then(Value::as_str).map_or("", js::trim);
        let unusable = id.is_empty()
            || js::len16(id) > MAX_MODEL_ID_LEN
            || id.contains(',')
            || has_other_char(id)
            || seen.contains(id);
        if unusable || models.len() >= MAX_DISCOVERED_MODELS {
            dropped += 1;
            continue;
        }
        seen.insert(id.to_string());
        let ctx = positive_int(raw.get("max_model_len"))
            .or_else(|| positive_int(raw.get("context_length")));
        models.push(LocalModelDef {
            id: id.to_string(),
            context_window: ctx,
            ..Default::default()
        });
    }
    DiscoveryResult { models, dropped }
}

/// Host part of a base URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostInfo {
    /// Lowercased host.
    pub host: String,
    /// Explicit port, or empty.
    pub port: String,
    /// Host is an IPv4 or IPv6 literal.
    pub is_ip: bool,
}

/// Host of an http(s) base URL, or None when invalid.
pub fn host_from_base_url(url: &str) -> Option<HostInfo> {
    let u = parse_http_url(url)?;
    let host = u.host_str()?.to_lowercase();
    if host.is_empty() {
        return None;
    }
    let is_ip = IPV4_RE.is_match(&host) || host.contains(':');
    Some(HostInfo {
        host,
        port: u.port().map_or(String::new(), |p| p.to_string()),
        is_ip,
    })
}

/// Label of the first inline-secret pattern found in the text fields of a [`LocalProviderDef`]
/// (`name`, `base_url`, `header_name`, `omp_provider`, model ids and names).
pub fn scan_for_inline_secret(def: &LocalProviderDef) -> Option<&'static str> {
    let mut fields: Vec<&str> = vec![
        &def.name,
        &def.base_url,
        def.header_name.as_deref().unwrap_or(""),
        &def.omp_provider,
    ];
    for m in &def.models {
        fields.push(&m.id);
        fields.push(m.name.as_deref().unwrap_or(""));
    }
    fields.iter().find_map(|f| {
        INLINE_SECRET_RES
            .iter()
            .find(|(_, re)| re.is_match(f))
            .map(|(label, _)| *label)
    })
}

/// Validation errors for a provider definition; empty when valid.
pub fn validate_local_provider(def: &LocalProviderDef) -> Vec<String> {
    let mut errs: Vec<String> = Vec::new();
    if js::trim(&def.name).is_empty() {
        errs.push("name is required".into());
    }
    let id = def.omp_provider.as_str();
    if !is_slug(id) {
        errs.push("provider id must be a slug (lowercase letters, digits, - or _)".into());
    } else if RESERVED_PROVIDER_IDS.contains(&id) {
        errs.push(format!(
            "provider id \"{id}\" is reserved for a built-in provider"
        ));
    } else if id.starts_with("asksage") {
        errs.push(format!("provider id \"{id}\" is reserved: ids starting with \"asksage\" mean the AskSage gov gateway"));
    }
    if host_from_base_url(&def.base_url).is_none() {
        errs.push("base URL must be a valid http(s):// URL".into());
    }
    if def.enclave == Some(true) && def.zone == Zone::External {
        errs.push("a DGX enclave host is internal: a public-internet (external) endpoint cannot be marked as an enclave host".into());
    }
    if def.models.is_empty() {
        errs.push("at least one model is required".into());
    }
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for m in &def.models {
        if js::trim(&m.id).is_empty() {
            errs.push("every model needs an id".into());
            continue;
        }
        if !seen.insert(m.id.as_str()) {
            errs.push(format!("duplicate model id \"{}\"", m.id));
        }
        for (k, v) in [
            ("contextWindow", m.context_window),
            ("maxTokens", m.max_tokens),
        ] {
            if v.is_some_and(|v| !(v.is_finite() && v.fract() == 0.0) || v <= 0.0) {
                errs.push(format!("model \"{}\" {k} must be a positive integer", m.id));
            }
        }
    }
    if let Some(leak) = scan_for_inline_secret(def) {
        errs.push(format!("a {leak} looks pasted into a text field. Put the secret in the vault, not the provider fields"));
    }
    errs
}

/// Serialized origin of an http(s) URL.
pub fn base_url_origin(url: &str) -> Option<String> {
    let u = parse_http_url(url)?;
    Some(u.origin().ascii_serialization())
}

/// Vault ref a provider owns for its own secret.
pub fn local_provider_own_vault_ref(id: &str) -> String {
    format!("lpkey_{id}")
}

/// `vault_has(ref)`: Some(true/false), or None when the vault is unreadable.
pub fn vault_binding_reasons(
    def: &LocalProviderDef,
    providers: &[LocalProviderDef],
    vault_has: &dyn Fn(&str) -> Option<bool>,
) -> Vec<String> {
    let Some(vault_ref) = def.vault_ref.as_deref().filter(|r| !r.is_empty()) else {
        return vec![];
    };
    let origin = base_url_origin(&def.base_url);
    let prior = providers.iter().find(|p| p.id == def.id);
    let prior_origin = prior.and_then(|p| base_url_origin(&p.base_url));
    let same_entry = prior.is_some_and(|p| p.vault_ref.as_deref() == Some(vault_ref));
    if same_entry && prior_origin == origin {
        return vec![];
    }
    // Its own key needs no confirm, except to go along to another host than the one it was stored for.
    if vault_ref == local_provider_own_vault_ref(&def.id) && !same_entry {
        return vec![];
    }
    let mut reasons = Vec::new();
    if let Some(p) = prior
        && let Some(pref) = p.vault_ref.as_deref().filter(|r| !r.is_empty())
    {
        reasons.push(format!(
            "{} sent vault entry {pref} to {}; this save sends vault entry {vault_ref} to {}",
            p.name,
            prior_origin.as_deref().unwrap_or("its host"),
            origin.as_deref().unwrap_or("a new host")
        ));
    }
    match vault_has(vault_ref) {
        Some(false) => {}
        Some(true) => reasons.push(format!("the vault already holds {vault_ref}")),
        None => reasons.push(format!("the vault could not be read to check {vault_ref}")),
    }
    for p in providers {
        if p.id == def.id || p.vault_ref.as_deref() != Some(vault_ref) {
            continue;
        }
        let other = base_url_origin(&p.base_url);
        if other != origin {
            reasons.push(format!(
                "{vault_ref} is already sent to {} by {}",
                other.as_deref().unwrap_or("another host"),
                p.name
            ));
        }
    }
    reasons
}

/// A save that needs the user to confirm a host before it receives a vault entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostConfirmRequired {
    /// Origin that would receive the secret.
    pub origin: String,
    /// Vault entry involved; empty prints as "(none)".
    pub vault_ref: String,
    /// Why confirmation is needed.
    pub reasons: Vec<String>,
}

impl HostConfirmRequired {
    /// Builds the error from borrowed parts.
    pub fn new(origin: &str, vault_ref: &str, reasons: Vec<String>) -> Self {
        HostConfirmRequired {
            origin: origin.to_string(),
            vault_ref: vault_ref.to_string(),
            reasons,
        }
    }
}

/// message == TS `Error.message`: `confirm <origin> before it receives vault entry <ref or "(none)">: <reasons joined "; ">`
impl std::fmt::Display for HostConfirmRequired {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let vault_ref = if self.vault_ref.is_empty() {
            "(none)"
        } else {
            &self.vault_ref
        };
        write!(
            f,
            "confirm {} before it receives vault entry {vault_ref}: {}",
            self.origin,
            self.reasons.join("; ")
        )
    }
}
impl std::error::Error for HostConfirmRequired {}

/// Whether a provider can run, and why not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Runnable {
    /// Provider can run.
    pub ok: bool,
    /// First blocking reason when not ok.
    pub reason: Option<String>,
}

/// Checks enabled, valid and credentialed.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "signature ported from TS providerRunnable(def, hasSecret) and used by tests"
)]
pub fn provider_runnable(def: &LocalProviderDef, has_secret: bool) -> Runnable {
    if !def.enabled {
        return Runnable {
            ok: false,
            reason: Some("disabled".into()),
        };
    }
    if let Some(e) = validate_local_provider(def).into_iter().next() {
        return Runnable {
            ok: false,
            reason: Some(e),
        };
    }
    if def.auth_kind != LocalAuthKind::None && !has_secret {
        return Runnable {
            ok: false,
            reason: Some("needs a credential in the vault".into()),
        };
    }
    Runnable {
        ok: true,
        reason: None,
    }
}

/// omp model cost table.
#[derive(Debug, Clone, PartialEq)]
pub struct OmpCost {
    /// Input cost.
    pub input: f64,
    /// Output cost.
    pub output: f64,
    /// Cache read cost.
    pub cache_read: f64,
    /// Cache write cost.
    pub cache_write: f64,
}

/// One model in an omp provider config.
#[derive(Debug, Clone, PartialEq)]
pub struct OmpModelEntry {
    /// Model id.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Supports reasoning.
    pub reasoning: bool,
    /// "text" and optionally "image"
    pub input: Vec<&'static str>,
    /// Supports tool calls.
    pub supports_tools: bool,
    /// Cost table.
    pub cost: OmpCost,
    /// Context window in tokens.
    pub context_window: f64,
    /// Max output tokens.
    pub max_tokens: f64,
    /// Compat overrides.
    pub compat: Option<LocalModelCompat>,
}

/// One provider in an omp config overlay.
#[derive(Clone, PartialEq)]
pub struct OmpProviderEntry {
    /// Endpoint base URL.
    pub base_url: String,
    /// Wire protocol.
    pub api: LocalProviderApi,
    /// Some("none") for an open endpoint
    pub auth: Option<&'static str>,
    /// API key, or env var name in the runtime overlay.
    pub api_key: Option<String>,
    /// Custom headers.
    pub headers: Option<BTreeMap<String, String>>,
    /// Models offered.
    pub models: Vec<OmpModelEntry>,
}

/// A JS number in JSON: an integral value prints without a fraction, a non-finite one as null.
fn json_number(n: f64) -> Value {
    if n.fract() == 0.0
        && let Ok(i) = format!("{n:.0}").parse::<i64>()
    {
        return Value::from(i);
    }
    Value::from(n)
}

impl OmpCost {
    fn to_json(&self) -> Value {
        object([
            ("input", Some(json_number(self.input))),
            ("output", Some(json_number(self.output))),
            ("cacheRead", Some(json_number(self.cache_read))),
            ("cacheWrite", Some(json_number(self.cache_write))),
        ])
    }
}

impl OmpModelEntry {
    fn to_json(&self) -> Value {
        let compat = self.compat.as_ref().map(|c| {
            object([
                ("thinkingFormat", c.thinking_format.clone().map(Value::from)),
                (
                    "reasoningContentField",
                    c.reasoning_content_field.clone().map(Value::from),
                ),
                (
                    "supportsReasoningEffort",
                    c.supports_reasoning_effort.map(Value::from),
                ),
            ])
        });
        object([
            ("id", Some(Value::from(self.id.as_str()))),
            ("name", Some(Value::from(self.name.as_str()))),
            ("reasoning", Some(Value::from(self.reasoning))),
            ("input", Some(Value::from(self.input.clone()))),
            ("supportsTools", Some(Value::from(self.supports_tools))),
            ("cost", Some(self.cost.to_json())),
            ("contextWindow", Some(json_number(self.context_window))),
            ("maxTokens", Some(json_number(self.max_tokens))),
            ("compat", compat),
        ])
    }
}

/// An object of the present fields, in the order given.
fn object<const N: usize>(fields: [(&str, Option<Value>); N]) -> Value {
    Value::Object(
        fields
            .into_iter()
            .filter_map(|(k, v)| Some((k.to_owned(), v?)))
            .collect(),
    )
}

impl OmpProviderEntry {
    /// The entry as omp reads it, keys in the TS order. In the config overlay it CARRIES THE
    /// SECRET: never log it.
    pub fn to_json(&self) -> Value {
        let LocalProviderApi::OpenaiCompletions = self.api;
        let headers = self.headers.as_ref().map(|h| {
            Value::Object(
                h.iter()
                    .map(|(k, v)| (k.clone(), Value::from(v.as_str())))
                    .collect(),
            )
        });
        object([
            ("baseUrl", Some(Value::from(self.base_url.as_str()))),
            ("api", Some(Value::from("openai-completions"))),
            (
                "models",
                Some(self.models.iter().map(OmpModelEntry::to_json).collect()),
            ),
            ("auth", self.auth.map(Value::from)),
            ("apiKey", self.api_key.as_deref().map(Value::from)),
            ("headers", headers),
        ])
    }
}

/// Keeps the secret out of logs: the key and every header value print as `<redacted>`.
impl std::fmt::Debug for OmpProviderEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        const HIDDEN: &str = "<redacted>";
        let headers: Option<BTreeMap<&str, &str>> = self
            .headers
            .as_ref()
            .map(|h| h.keys().map(|k| (k.as_str(), HIDDEN)).collect());
        f.debug_struct("OmpProviderEntry")
            .field("base_url", &self.base_url)
            .field("api", &self.api)
            .field("auth", &self.auth)
            .field("api_key", &self.api_key.as_ref().map(|_| HIDDEN))
            .field("headers", &headers)
            .field("models", &self.models)
            .finish()
    }
}

/// `providers` keyed by provider id; `BTreeMap` order == sorted keys (TS object insertion order is kept in `included`).
#[derive(Debug, Clone, PartialEq)]
pub struct OmpConfigOverlay {
    /// Providers by omp id.
    pub providers: BTreeMap<String, OmpProviderEntry>,
}

/// omp provider entry with the secret inlined.
pub fn to_omp_provider_entry(def: &LocalProviderDef, secret: Option<&str>) -> OmpProviderEntry {
    let mut entry = base_entry(def);
    if def.auth_kind == LocalAuthKind::None {
        entry.auth = Some("none");
    } else if let Some(secret) = secret.filter(|s| !s.is_empty()) {
        match custom_header(def) {
            Some(h) => entry.headers = Some(BTreeMap::from([(h.to_string(), secret.to_string())])),
            None => entry.api_key = Some(secret.to_string()),
        }
    }
    entry
}

/// A provider left out of an overlay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    /// Provider label.
    pub id: String,
    /// Why it was skipped.
    pub reason: String,
}

/// Config overlay plus what was included and skipped.
#[derive(Debug, Clone, PartialEq)]
pub struct OverlayResult {
    /// The overlay.
    pub overlay: OmpConfigOverlay,
    /// Included omp ids, in input order.
    pub included: Vec<String>,
    /// Skipped providers.
    pub skipped: Vec<Skipped>,
}

/// omp config overlay with secrets inlined via `secret_for(vault_ref)`.
pub fn to_omp_config_overlay(
    defs: &[LocalProviderDef],
    secret_for: &dyn Fn(&str) -> Option<String>,
) -> OverlayResult {
    let mut providers = BTreeMap::new();
    let mut included = Vec::new();
    let mut skipped = Vec::new();
    for def in defs {
        let label = label_of(def);
        if def.auth_kind == LocalAuthKind::Basic {
            skipped.push(Skipped {
                id: label,
                reason: "basic auth is not yet supported".into(),
            });
            continue;
        }
        let secret = match (&def.vault_ref, def.auth_kind) {
            (Some(r), k) if k != LocalAuthKind::None && !r.is_empty() => {
                secret_for(r).filter(|s| !s.is_empty())
            }
            _ => None,
        };
        let run = provider_runnable(def, secret.is_some());
        if !run.ok {
            skipped.push(Skipped {
                id: label,
                reason: run.reason.unwrap_or_else(|| "not runnable".into()),
            });
            continue;
        }
        if is_taken(&providers, &def.omp_provider) {
            skipped.push(Skipped {
                id: def.omp_provider.clone(),
                reason: "duplicate provider id".into(),
            });
            continue;
        }
        providers.insert(
            def.omp_provider.clone(),
            to_omp_provider_entry(def, secret.as_deref()),
        );
        included.push(def.omp_provider.clone());
    }
    OverlayResult {
        overlay: OmpConfigOverlay { providers },
        included,
        skipped,
    }
}

/// Env var name carrying a provider's secret at runtime.
pub fn provider_env_var(omp_provider: &str, id: &str) -> String {
    let name = if omp_provider.is_empty() {
        id
    } else {
        omp_provider
    };
    let mut out = String::new();
    let mut in_run = false;
    for c in name.to_uppercase().chars() {
        if c.is_ascii_uppercase() || c.is_ascii_digit() {
            out.push(c);
            in_run = false;
        } else if !in_run {
            out.push('_');
            in_run = true;
        }
    }
    format!("LUCID_LP_{out}_KEY")
}

/// Header map keys: "authorization" (lowercase) or the custom header name.
pub fn discovery_headers(
    auth_kind: LocalAuthKind,
    header_name: Option<&str>,
    secret: Option<&str>,
) -> BTreeMap<String, String> {
    let Some(secret) = secret.filter(|s| !s.is_empty()) else {
        return BTreeMap::new();
    };
    if auth_kind == LocalAuthKind::None {
        return BTreeMap::new();
    }
    match custom_header_name(auth_kind, header_name) {
        Some(h) => BTreeMap::from([(h.to_string(), secret.to_string())]),
        None => BTreeMap::from([("authorization".to_string(), format!("Bearer {secret}"))]),
    }
}

/// Runtime overlay: secrets referenced by env var, plus the env var to vault ref map.
#[derive(Debug, Clone, PartialEq)]
pub struct RuntimeOverlayResult {
    /// The overlay.
    pub overlay: OmpConfigOverlay,
    /// Env var name to vault ref.
    pub env: BTreeMap<String, String>,
    /// Included omp ids, in input order.
    pub included: Vec<String>,
    /// Skipped providers.
    pub skipped: Vec<Skipped>,
}

/// omp overlay that names secrets by env var instead of inlining them.
pub fn to_omp_runtime_overlay(
    defs: &[LocalProviderDef],
    available_refs: &BTreeSet<String>,
) -> RuntimeOverlayResult {
    let mut providers = BTreeMap::new();
    let mut env = BTreeMap::new();
    let mut included = Vec::new();
    let mut skipped = Vec::new();
    for def in defs {
        let label = label_of(def);
        if !def.enabled {
            skipped.push(Skipped {
                id: label,
                reason: "disabled".into(),
            });
            continue;
        }
        if let Some(e) = validate_local_provider(def).into_iter().next() {
            skipped.push(Skipped {
                id: label,
                reason: e,
            });
            continue;
        }
        if def.auth_kind == LocalAuthKind::Basic {
            skipped.push(Skipped {
                id: label,
                reason: "basic auth is not yet supported".into(),
            });
            continue;
        }
        if is_taken(&providers, &def.omp_provider) {
            skipped.push(Skipped {
                id: def.omp_provider.clone(),
                reason: "duplicate provider id".into(),
            });
            continue;
        }
        if def.auth_kind == LocalAuthKind::None {
            providers.insert(def.omp_provider.clone(), to_omp_provider_entry(def, None));
        } else {
            let Some(vault_ref) = def
                .vault_ref
                .as_deref()
                .filter(|r| !r.is_empty() && available_refs.contains(*r))
            else {
                skipped.push(Skipped {
                    id: label,
                    reason: "needs a credential in the vault".into(),
                });
                continue;
            };
            let env_var = provider_env_var(&def.omp_provider, &def.id);
            let mut entry = base_entry(def);
            match custom_header(def) {
                Some(h) => entry.headers = Some(BTreeMap::from([(h.to_string(), env_var.clone())])),
                None => entry.api_key = Some(env_var.clone()),
            }
            providers.insert(def.omp_provider.clone(), entry);
            env.insert(env_var, vault_ref.to_string());
        }
        included.push(def.omp_provider.clone());
    }
    RuntimeOverlayResult {
        overlay: OmpConfigOverlay { providers },
        env,
        included,
        skipped,
    }
}

/// Kind of egress allow rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirrored from the TS union; tests match it exhaustively"
)]
pub enum EgressKind {
    /// Host name.
    Domain,
    /// IP literal.
    Ip,
}

/// Egress rule a provider needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EgressProposal {
    /// Rule kind.
    pub kind: EgressKind,
    /// Host pattern.
    pub pattern: String,
    /// Network zone.
    pub zone: Zone,
    /// Vault ref sent there, if authenticated.
    pub vault_ref: Option<String>,
    /// Authentication kind.
    pub auth_kind: LocalAuthKind,
}

/// Egress rule for a provider's host, or None for an invalid base URL.
pub fn egress_proposal(def: &LocalProviderDef) -> Option<EgressProposal> {
    let h = host_from_base_url(&def.base_url)?;
    Some(EgressProposal {
        kind: if h.is_ip {
            EgressKind::Ip
        } else {
            EgressKind::Domain
        },
        pattern: h.host,
        zone: def.zone,
        vault_ref: if def.auth_kind == LocalAuthKind::None {
            None
        } else {
            def.vault_ref.clone()
        },
        auth_kind: def.auth_kind,
    })
}
