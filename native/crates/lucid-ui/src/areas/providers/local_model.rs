// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The pure half of the Local Providers card (`desktop/renderer/local_providers_ui.ts` and the
//! parts of `desktop/local_providers.ts` it calls): provider defs, the add-form draft and its
//! validation, row text, the tool-output window text, the model endpoint mailbox text and the
//! hub's "Local & self-hosted" tiles. No IO.

use std::collections::HashSet;
use std::fmt::Write as _;
use std::hash::BuildHasher;

use serde_json::{Map, Value, json};

use super::local_presets::{LOCAL_MODEL_PRESETS, LocalModelDef, enrich_model_from_catalog};

/// How an endpoint authenticates (`LocalAuthKind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum AuthKind {
    /// Open.
    None,
    /// `Authorization: Bearer`.
    Bearer,
    /// A custom header.
    ApiKey,
    /// Declared, not offered in the form.
    Basic,
}

impl AuthKind {
    /// The form's choices: Basic is hidden, not yet supported.
    pub const FORM: [Self; 3] = [Self::None, Self::Bearer, Self::ApiKey];

    /// The wire value.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Bearer => "bearer",
            Self::ApiKey => "apikey",
            Self::Basic => "basic",
        }
    }

    /// The wire value read back; anything unknown is `None`, as `draftFromForm`.
    pub fn parse(s: &str) -> Self {
        match s {
            "bearer" => Self::Bearer,
            "apikey" => Self::ApiKey,
            "basic" => Self::Basic,
            _ => Self::None,
        }
    }

    /// `authLabel`.
    pub fn label(self) -> &'static str {
        match self {
            Self::None => "No auth (open, e.g. local Ollama)",
            Self::Bearer => "Bearer token",
            Self::ApiKey => "API key header",
            Self::Basic => "Basic auth",
        }
    }
}

/// A saved or drafted local provider (`LocalProviderDef`). `raw` keeps the engine's JSON so a
/// save of a stored provider sends back every field this port does not read.
#[derive(Debug, Clone, PartialEq)]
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
    /// Auth.
    pub auth_kind: AuthKind,
    /// Vault reference, never a secret.
    pub vault_ref: Option<String>,
    /// API key header name.
    pub header_name: Option<String>,
    /// Anything but `zone === "internal"`: a missing or unknown zone is external (fail closed).
    pub external: bool,
    /// DGX enclave attestation.
    pub enclave: Option<bool>,
    /// Models.
    pub models: Vec<LocalModelDef>,
    /// Enabled.
    pub enabled: bool,
    /// Epoch ms.
    pub created_at: u64,
    /// Epoch ms.
    pub updated_at: u64,
    raw: Value,
}

fn s(v: &Value, k: &str) -> String {
    v.get(k)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

impl LocalProviderDef {
    /// Reads one provider of `GET /api/local-providers`.
    pub fn from_json(v: &Value) -> Self {
        Self {
            id: s(v, "id"),
            name: s(v, "name"),
            omp_provider: s(v, "ompProvider"),
            base_url: s(v, "baseUrl"),
            auth_kind: AuthKind::parse(&s(v, "authKind")),
            vault_ref: v.get("vaultRef").and_then(Value::as_str).map(str::to_owned),
            header_name: v
                .get("headerName")
                .and_then(Value::as_str)
                .map(str::to_owned),
            // Fail closed: only a literal "internal" counts as internal.
            external: s(v, "zone") != "internal",
            enclave: v.get("enclave").and_then(Value::as_bool),
            models: v
                .get("models")
                .and_then(Value::as_array)
                .map(|a| a.iter().map(LocalModelDef::from_json).collect())
                .unwrap_or_default(),
            enabled: v.get("enabled").and_then(Value::as_bool).unwrap_or(false),
            created_at: v.get("createdAt").and_then(Value::as_u64).unwrap_or(0),
            updated_at: v.get("updatedAt").and_then(Value::as_u64).unwrap_or(0),
            raw: v.clone(),
        }
    }

    /// The JSON the engine's upsert takes: the stored JSON with every field this type knows rewritten.
    pub fn to_json(&self) -> Value {
        let mut m = match &self.raw {
            Value::Object(m) => m.clone(),
            _ => Map::new(),
        };
        m.insert("id".into(), json!(self.id));
        m.insert("name".into(), json!(self.name));
        m.insert("ompProvider".into(), json!(self.omp_provider));
        m.insert("baseUrl".into(), json!(self.base_url));
        m.insert("api".into(), json!("openai-completions"));
        m.insert("authKind".into(), json!(self.auth_kind.as_str()));
        let mut opt = |k: &str, v: Option<Value>| match v {
            Some(v) => {
                m.insert(k.into(), v);
            }
            None => {
                m.remove(k);
            }
        };
        opt("vaultRef", self.vault_ref.as_ref().map(|r| json!(r)));
        opt("headerName", self.header_name.as_ref().map(|r| json!(r)));
        opt("enclave", self.enclave.map(|b| json!(b)));
        m.insert(
            "zone".into(),
            json!(if self.external {
                "external"
            } else {
                "internal"
            }),
        );
        m.insert(
            "models".into(),
            Value::Array(self.models.iter().map(LocalModelDef::to_json).collect()),
        );
        m.insert("enabled".into(), json!(self.enabled));
        m.insert("createdAt".into(), json!(self.created_at));
        m.insert("updatedAt".into(), json!(self.updated_at));
        Value::Object(m)
    }
}

/// `slugify`: non-alphanumeric runs become `_`, trimmed; empty is `provider`.
pub fn slugify(name: &str) -> String {
    let mut out = String::new();
    for c in name.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    let t = out.trim_matches('_');
    if t.is_empty() {
        "provider".to_owned()
    } else {
        t.to_owned()
    }
}

fn base36(mut n: u64) -> String {
    let mut d = Vec::new();
    loop {
        d.push(char::from_digit(u32::try_from(n % 36).unwrap_or(0), 36).unwrap_or('0'));
        n /= 36;
        if n == 0 {
            break;
        }
    }
    d.iter().rev().collect()
}

/// `newLocalProviderId`.
pub fn new_local_provider_id(name: &str, now: u64) -> String {
    format!("lp_{}_{}", slugify(name), base36(now))
}

/// `localProviderOwnVaultRef`: the ref the card mints for a key typed for one provider.
pub fn own_vault_ref(id: &str) -> String {
    format!("lpkey_{id}")
}

/// Whether `r` is a ref the vault takes as a file name (`cred_vault.ts` `REF_RE`). A ref like
/// `key:OPENAI_API_KEY` names another provider's global key and must never be written.
pub fn is_vault_ref(r: &str) -> bool {
    (1..=120).contains(&r.len())
        && r.bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}

/// Whether `url` parses as an http(s) URL with a host (`hostFromBaseUrl` is non-null). An
/// approximation of WHATWG URL parsing: scheme, optional userinfo, host or `[v6]`, numeric port.
pub fn is_http_base_url(url: &str) -> bool {
    let t = url.trim();
    let lower = t.to_ascii_lowercase();
    let Some(rest) = lower
        .strip_prefix("http://")
        .or_else(|| lower.strip_prefix("https://"))
    else {
        return false;
    };
    let auth = rest.split(['/', '?', '#', '\\']).next().unwrap_or_default();
    let hostport = auth.rsplit_once('@').map_or(auth, |(_, h)| h);
    let (host, port) = if let Some(v6) = hostport.strip_prefix('[') {
        match v6.split_once(']') {
            Some((h, p)) => (h, p.strip_prefix(':').unwrap_or(p)),
            None => return false,
        }
    } else {
        hostport.split_once(':').unwrap_or((hostport, ""))
    };
    !host.is_empty()
        && !host.contains(|c: char| c.is_whitespace() || "<>^|%".contains(c))
        && port.chars().all(|c| c.is_ascii_digit())
        && port.parse::<u32>().map_or(port.is_empty(), |n| n <= 65_535)
}

const RESERVED_PROVIDER_IDS: [&str; 24] = [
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

fn is_slug(s: &str) -> bool {
    let mut cs = s.chars();
    cs.next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && cs.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

fn is_word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

/// `[class]{min,max}\b` starting at `start`.
fn token_at(s: &[u8], start: usize, class: fn(u8) -> bool, min: usize, max: usize) -> bool {
    let run = s[start..].iter().take_while(|c| class(**c)).count();
    (min.max(1)..=run.min(max)).any(|l| {
        let end = start + l;
        is_word(s[end - 1]) != s.get(end).is_some_and(|c| is_word(*c))
    })
}

/// `\b{prefix}[class]{min,max}\b` anywhere in `s` (`prefix` starts with a word character).
fn has_token(s: &[u8], prefix: &[u8], class: fn(u8) -> bool, min: usize, max: usize) -> bool {
    (0..s.len()).any(|i| {
        !(i > 0 && is_word(s[i - 1]))
            && s[i..].starts_with(prefix)
            && token_at(s, i + prefix.len(), class, min, max)
    })
}

type Check<'a> = dyn Fn(&[u8]) -> bool + 'a;

fn bearer(s: &[u8]) -> bool {
    (0..s.len()).any(|i| {
        if i > 0 && is_word(s[i - 1])
            || s.len() < i + 6
            || !s[i..i + 6].eq_ignore_ascii_case(b"bearer")
        {
            return false;
        }
        // JavaScript's `\s`: Unicode white space plus U+FEFF. "bearer" is ASCII, so `i + 6`
        // is a character boundary.
        let ws: usize = std::str::from_utf8(&s[i + 6..]).map_or(0, |rest| {
            rest.chars()
                .take_while(|c| c.is_whitespace() || *c == '\u{feff}')
                .map(char::len_utf8)
                .sum()
        });
        ws > 0
            && token_at(
                s,
                i + 6 + ws,
                |c| is_word(c) || c == b'.' || c == b'-',
                20,
                usize::MAX,
            )
    })
}

/// `scanForInlineSecret`: the label of the first apparent secret pasted into a declaration field.
pub fn inline_secret(def: &LocalProviderDef) -> Option<&'static str> {
    let mut fields = vec![
        def.name.as_str(),
        def.base_url.as_str(),
        def.header_name.as_deref().unwrap_or(""),
        def.omp_provider.as_str(),
    ];
    for m in &def.models {
        fields.push(&m.id);
        fields.push(m.name.as_deref().unwrap_or(""));
    }
    let up_num = |c: u8| c.is_ascii_uppercase() || c.is_ascii_digit();
    let key = |c: u8| is_word(c) || c == b'-';
    let checks: [(&str, &Check<'_>); 7] = [
        ("PEM private key", &|s| {
            s.windows(10).enumerate().any(|(i, w)| {
                w == b"-----BEGIN" && {
                    let st = i + 10;
                    let run = s[st..]
                        .iter()
                        .take_while(|c| c.is_ascii_uppercase() || **c == b' ')
                        .count();
                    (st..=st + run).any(|j| s[j..].starts_with(b"PRIVATE KEY-----"))
                }
            })
        }),
        ("AWS access key id", &|s| {
            has_token(s, b"AKIA", up_num, 16, 16)
        }),
        ("OpenAI-style key", &|s| {
            has_token(s, b"sk-", key, 16, usize::MAX)
        }),
        ("GitHub token", &|s| {
            [b"ghp_", b"gho_", b"ghu_", b"ghs_", b"ghr_"]
                .iter()
                .any(|p| has_token(s, *p, is_word_alnum, 20, usize::MAX))
        }),
        ("Slack token", &|s| {
            [b"xoxb-", b"xoxa-", b"xoxp-", b"xoxr-", b"xoxs-"]
                .iter()
                .any(|p| {
                    has_token(
                        s,
                        *p,
                        |c| c.is_ascii_alphanumeric() || c == b'-',
                        10,
                        usize::MAX,
                    )
                })
        }),
        ("Google API key", &|s| {
            has_token(s, b"AIza", key, 20, usize::MAX)
        }),
        ("bearer token", &bearer),
    ];
    checks
        .iter()
        .find(|(_, f)| fields.iter().any(|v| f(v.as_bytes())))
        .map(|(l, _)| *l)
}

fn is_word_alnum(c: u8) -> bool {
    c.is_ascii_alphanumeric()
}

/// `validateLocalProvider`, the checks a typed def can fail.
pub fn validate_local_provider(def: &LocalProviderDef) -> Vec<String> {
    let mut errs = Vec::new();
    if def.name.trim().is_empty() {
        errs.push("name is required".to_owned());
    }
    let op = &def.omp_provider;
    if !is_slug(op) {
        errs.push("provider id must be a slug (lowercase letters, digits, - or _)".to_owned());
    } else if RESERVED_PROVIDER_IDS.contains(&op.as_str()) {
        errs.push(format!(
            "provider id \"{op}\" is reserved for a built-in provider"
        ));
    } else if op.starts_with("asksage") {
        errs.push(format!("provider id \"{op}\" is reserved: ids starting with \"asksage\" mean the AskSage gov gateway"));
    }
    if !is_http_base_url(&def.base_url) {
        errs.push("base URL must be a valid http(s):// URL".to_owned());
    }
    if def.enclave == Some(true) && def.external {
        errs.push("a DGX enclave host is internal: a public-internet (external) endpoint cannot be marked as an enclave host".to_owned());
    }
    if def.models.is_empty() {
        errs.push("at least one model is required".to_owned());
    }
    let mut seen = HashSet::new();
    for m in &def.models {
        if m.id.trim().is_empty() {
            errs.push("every model needs an id".to_owned());
            continue;
        }
        if !seen.insert(m.id.as_str()) {
            errs.push(format!("duplicate model id \"{}\"", m.id));
        }
        for (k, v) in [
            ("contextWindow", m.context_window),
            ("maxTokens", m.max_tokens),
        ] {
            if v == Some(0) {
                errs.push(format!("model \"{}\" {k} must be a positive integer", m.id));
            }
        }
    }
    if let Some(leak) = inline_secret(def) {
        errs.push(format!("a {leak} looks pasted into a text field. Put the secret in the vault, not the provider fields"));
    }
    errs
}

/// omp's window for a model that declares none.
pub const DEFAULT_CONTEXT_WINDOW: u64 = 8192;
/// Below this a typed window is a typo.
pub const MIN_CONTEXT_WINDOW: u64 = 1024;
const MAX_CONTEXT_WINDOW: u64 = 100_000_000;

/// `parseContextWindowField`: `Ok(None)` for blank, `Ok(Some(n))`, or the error line.
///
/// # Errors
/// Anything but a whole number from 1024 to 100000000 (separators `,` `_` and spaces allowed).
pub fn parse_context_window_field(raw: &str) -> Result<Option<u64>, String> {
    let s: String = raw
        .chars()
        .filter(|c| !(c.is_whitespace() || *c == ',' || *c == '_'))
        .collect();
    if s.is_empty() {
        return Ok(None);
    }
    s.bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| s.parse::<u64>().ok())
        .flatten()
        .filter(|n| (MIN_CONTEXT_WINDOW..=MAX_CONTEXT_WINDOW).contains(n))
        .map(Some)
        .ok_or_else(|| format!("context window must be a whole number of tokens from {MIN_CONTEXT_WINDOW} to {MAX_CONTEXT_WINDOW}"))
}

/// `contextFieldValue`: the smallest reported window, or "" when none or under the minimum.
pub fn context_field_value(models: &[LocalModelDef]) -> String {
    models
        .iter()
        .filter_map(|m| m.context_window)
        .filter(|n| *n > 0)
        .min()
        .filter(|n| *n >= MIN_CONTEXT_WINDOW)
        .map(|n| n.to_string())
        .unwrap_or_default()
}

/// `modelsFieldValue`.
pub fn models_field_value(models: &[LocalModelDef]) -> String {
    models
        .iter()
        .map(|m| m.id.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

/// The add form's values (`LpFormInput`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "the add form's fields, built by callers"
)]
pub struct LpForm {
    /// Name.
    pub name: String,
    /// Base URL.
    pub base_url: String,
    /// Auth kind wire value.
    pub auth: String,
    /// Model ids, comma or newline separated.
    pub models: String,
    /// Context window field.
    pub context_window: String,
    /// Public-internet tick.
    pub external: bool,
    /// Enclave tick.
    pub enclave: bool,
}

/// What `draftFromForm` returns.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Draft {
    /// The def when valid.
    pub def: Option<LocalProviderDef>,
    /// Every refusal, context window first.
    pub errors: Vec<String>,
    /// The auth kind takes a key.
    pub needs_key: bool,
}

/// `draftFromForm`.
pub fn draft_from_form(inp: &LpForm, now: u64) -> Draft {
    let name = inp.name.trim().to_owned();
    let auth_kind = AuthKind::parse(&inp.auth);
    let ctx = parse_context_window_field(&inp.context_window);
    let typed = ctx.clone().ok().flatten();
    let models = inp
        .models
        .split([',', '\n'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|id| {
            enrich_model_from_catalog(&LocalModelDef {
                context_window: typed,
                ..LocalModelDef::new(id)
            })
        })
        .collect();
    let def = LocalProviderDef {
        id: new_local_provider_id(if name.is_empty() { "provider" } else { &name }, now),
        omp_provider: slugify(&name),
        name,
        base_url: inp.base_url.trim().to_owned(),
        auth_kind,
        vault_ref: None,
        header_name: None,
        external: inp.external,
        enclave: inp.enclave.then_some(true),
        models,
        enabled: true,
        created_at: now,
        updated_at: now,
        raw: Value::Null,
    };
    let mut errors: Vec<String> = ctx.err().into_iter().collect();
    errors.extend(validate_local_provider(&def));
    Draft {
        def: errors.is_empty().then_some(def),
        errors,
        needs_key: auth_kind != AuthKind::None,
    }
}

/// Pill tone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Tone {
    /// Fine.
    Ok,
    /// Needs attention.
    Warn,
}

/// `providerStatus`.
pub fn provider_status<S: BuildHasher>(
    p: &LocalProviderDef,
    vault_refs: &HashSet<String, S>,
) -> (&'static str, Tone) {
    if p.auth_kind == AuthKind::None {
        ("open \u{b7} no key", Tone::Ok)
    } else if p.vault_ref.as_ref().is_some_and(|r| vault_refs.contains(r)) {
        ("key in vault", Tone::Ok)
    } else {
        ("needs a key", Tone::Warn)
    }
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

fn head3<'a>(ids: impl Iterator<Item = &'a str>) -> String {
    ids.take(3).collect::<Vec<_>>().join(", ")
}

/// The row subline: `baseUrl · modelSummary`.
pub fn provider_subline(p: &LocalProviderDef) -> String {
    let n = p.models.len();
    let head = head3(p.models.iter().map(|m| m.id.as_str()));
    let bare = p
        .models
        .iter()
        .filter(|m| m.context_window.unwrap_or(0) == 0)
        .count();
    let mut out = format!("{} \u{b7} {n} model{}", p.base_url, plural(n));
    if !head.is_empty() {
        let _ = write!(
            out,
            " \u{b7} {head}{}",
            if n > 3 { " \u{2026}" } else { "" }
        );
    }
    if bare > 0 {
        let _ = write!(out, " \u{b7} {bare} on default 8K ctx");
    }
    out
}

/// `1,234,567`, as `toLocaleString("en-US")`.
pub fn commas(n: u64) -> String {
    let d = n.to_string();
    let mut out = String::new();
    for (i, c) in d.chars().enumerate() {
        if i > 0 && (d.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// The stored tool-output window choice (`ResultWindowSetting`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum RwSetting {
    /// Sized to the model.
    Auto,
    /// omp's default.
    Omp,
    /// A fixed size in KB.
    Kb(u64),
}

impl RwSetting {
    /// The JSON the engine stores.
    pub fn to_json(self) -> Value {
        match self {
            Self::Auto => json!("auto"),
            Self::Omp => json!("omp"),
            Self::Kb(n) => json!(n),
        }
    }
}

/// `GET /api/result-window` (`ResultWindowControlView`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ResultWindowView {
    /// Stored choice.
    pub setting: RwSetting,
    /// Current chat model.
    pub model: String,
    /// Its context window, when a local model.
    pub context_tokens: Option<u64>,
    /// Resolved `window.thresholdKb`.
    pub window_kb: Option<u64>,
}

/// `OMP_DEFAULT_THRESHOLD_KB`.
pub const OMP_DEFAULT_KB: u64 = 50;
const FIXED_KB: [u64; 5] = [2, 4, 8, 16, 32];

impl ResultWindowView {
    /// Reads the reply's `data`.
    pub fn from_json(v: &Value) -> Self {
        let setting = match v.get("setting") {
            Some(Value::String(s)) if s == "omp" => RwSetting::Omp,
            Some(Value::Number(n)) => n.as_u64().map_or(RwSetting::Auto, RwSetting::Kb),
            _ => RwSetting::Auto,
        };
        Self {
            setting,
            model: s(v, "model"),
            context_tokens: v.get("contextTokens").and_then(Value::as_u64),
            window_kb: v
                .get("window")
                .and_then(|w| w.get("thresholdKb"))
                .and_then(Value::as_u64),
        }
    }

    /// `resultWindowSummary`.
    pub fn summary(&self) -> String {
        let size = self.window_kb.map_or_else(
            || format!("{OMP_DEFAULT_KB} KB (omp's default)"),
            |kb| format!("{kb} KB"),
        );
        match (self.setting, self.context_tokens) {
            (RwSetting::Omp, _) => {
                format!("Every model gets omp's default of {OMP_DEFAULT_KB} KB.")
            }
            (RwSetting::Kb(_), _) => format!("Every model gets {size}."),
            (RwSetting::Auto, None) if self.model.is_empty() => {
                format!("No local model is selected, so the window is {size}.")
            }
            (RwSetting::Auto, None) => {
                format!(
                    "{} is not a local provider model, so it gets {size}.",
                    self.model
                )
            }
            (RwSetting::Auto, Some(t)) => format!(
                "{} has a {} token context window, so it gets {size}.",
                self.model,
                commas(t)
            ),
        }
    }

    /// The note under the select.
    pub fn note(&self) -> String {
        format!(
            "The most of one tool result the model is shown. The rest is stored as a session artifact the model can read back in pages. {} A change applies after a restart.",
            self.summary()
        )
    }

    /// The select's options; a size stored by hand is listed too.
    pub fn options(&self) -> Vec<(RwSetting, String)> {
        let mut fixed = FIXED_KB.to_vec();
        if let RwSetting::Kb(n) = self.setting
            && !fixed.contains(&n)
        {
            fixed.push(n);
        }
        fixed.sort_unstable();
        let mut out = vec![
            (RwSetting::Auto, "Automatic (sized to the model)".to_owned()),
            (RwSetting::Omp, format!("omp default ({OMP_DEFAULT_KB} KB)")),
        ];
        out.extend(fixed.into_iter().map(|kb| {
            (
                RwSetting::Kb(kb),
                format!("{kb} KB (about {} tokens)", commas(kb * 256)),
            )
        }));
        out
    }
}

/// Where an endpoint's host sits (`EndpointHostClass`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum HostClass {
    /// This machine.
    Loopback,
    /// A private network.
    Private,
    /// Link-local.
    LinkLocal,
    /// Anything else.
    Public,
}

/// What Add does for one endpoint, as the engine decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum EndpointAction {
    /// A new provider.
    Add,
    /// Update the provider it became.
    Update,
    /// Already there.
    Added,
}

/// One engine review (`ModelEndpointReview`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct EndpointReview {
    /// Endpoint id.
    pub id: String,
    /// `scheme://host[:port]`.
    pub origin: String,
    /// `host[:port]`.
    pub host: String,
    /// Host class.
    pub host_class: HostClass,
    /// Vault entry Add would send ("" for none).
    pub vault_ref: String,
    /// Why a confirm is needed.
    pub confirm: Vec<String>,
    /// The engine's decision.
    pub action: EndpointAction,
    /// The saved provider's name, for update and added.
    pub provider_name: Option<String>,
}

impl EndpointReview {
    /// Reads one review.
    pub fn from_json(v: &Value) -> Self {
        Self {
            id: s(v, "id"),
            origin: s(v, "origin"),
            host: s(v, "host"),
            host_class: match s(v, "hostClass").as_str() {
                "loopback" => HostClass::Loopback,
                "private" => HostClass::Private,
                "link-local" => HostClass::LinkLocal,
                _ => HostClass::Public,
            },
            vault_ref: s(v, "vaultRef"),
            confirm: strings(v.get("confirm")),
            action: match s(v, "action").as_str() {
                "update" => EndpointAction::Update,
                "added" => EndpointAction::Added,
                _ => EndpointAction::Add,
            },
            provider_name: v
                .get("provider")
                .and_then(|p| p.get("name"))
                .and_then(Value::as_str)
                .map(str::to_owned),
        }
    }

    /// The host pill's tip.
    pub fn host_tip(&self) -> String {
        let note = match self.host_class {
            HostClass::Loopback => "this machine",
            HostClass::Private => "a private-network address",
            HostClass::LinkLocal => "a link-local address",
            HostClass::Public => "not this machine or a private-network address",
        };
        format!("{}: {note}", self.host)
    }

    fn verb(&self) -> &'static str {
        if self.action == EndpointAction::Update {
            "Update"
        } else {
            "Add"
        }
    }

    /// The in-row confirm's text (`endpointConfirmHtml`).
    pub fn confirm_text(&self) -> String {
        let key = if self.vault_ref.is_empty() {
            " (no key)".to_owned()
        } else {
            format!(" and the key in vault entry {}", self.vault_ref)
        };
        format!(
            "{} sends this provider's requests{key} to {}. Confirm only if you know this host. LUCID asks because {}.",
            self.verb(),
            self.origin,
            self.confirm.join("; ")
        )
    }

    /// The confirm button.
    pub fn confirm_button(&self) -> String {
        format!("Confirm host and {}", self.verb().to_lowercase())
    }
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// One endpoint file (`ModelEndpointConfig`, the fields the card shows).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct EndpointCfg {
    /// Id.
    pub id: String,
    /// Label.
    pub label: String,
    /// Base URL.
    pub base_url: String,
    /// The vault entry named by a keyed auth.
    pub credential: Option<String>,
    /// `(id, contextWindow)` per model.
    pub models: Vec<(String, Option<u64>)>,
}

impl EndpointCfg {
    /// Reads one endpoint.
    pub fn from_json(v: &Value) -> Self {
        let auth = v.get("auth");
        let keyed = auth.is_some_and(|a| s(a, "kind") != "none");
        Self {
            id: s(v, "id"),
            label: s(v, "label"),
            base_url: s(v, "baseUrl"),
            credential: auth
                .filter(|_| keyed)
                .and_then(|a| a.get("credentialName"))
                .and_then(Value::as_str)
                .filter(|r| !r.is_empty())
                .map(str::to_owned),
            models: v
                .get("models")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .map(|m| (s(m, "id"), m.get("contextWindow").and_then(Value::as_u64)))
                        .collect()
                })
                .unwrap_or_default(),
        }
    }

    /// The row subline: key text · base URL · model summary.
    pub fn subline<S: BuildHasher>(&self, vault_refs: &HashSet<String, S>) -> String {
        let key = match &self.credential {
            None => "no key".to_owned(),
            Some(r) if vault_refs.contains(r) => format!("sends vault entry {r}"),
            Some(r) => format!("sends vault entry {r} (not stored yet)"),
        };
        let n = self.models.len();
        let head = head3(self.models.iter().map(|(id, _)| id.as_str()));
        let sizes: Vec<u64> = self.models.iter().filter_map(|(_, c)| *c).collect();
        let ctx = match (sizes.iter().min(), sizes.iter().max()) {
            (Some(lo), Some(hi)) if lo == hi => format!("{} token context", commas(*lo)),
            (Some(lo), Some(hi)) => format!("{} to {} token context", commas(*lo), commas(*hi)),
            _ => "context window not declared".to_owned(),
        };
        format!(
            "{key} \u{b7} {} \u{b7} {n} model{} \u{b7} {head}{} \u{b7} {ctx}",
            self.base_url,
            plural(n),
            if n > 3 { " \u{2026}" } else { "" }
        )
    }
}

/// `GET /api/model-endpoints` (`ModelEndpointListing`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct EndpointListing {
    /// Files that passed the gate.
    pub endpoints: Vec<EndpointCfg>,
    /// `(file, reason)` of skipped files.
    pub rejects: Vec<(String, String)>,
    /// Files past the scan cap.
    pub overflow: u64,
    /// The engine's reviews.
    pub reviews: Vec<EndpointReview>,
}

/// The mailbox note.
pub const MAILBOX_NOTE: &str = "Model endpoint files in ~/.omp/model_endpoints, written by the Private AI Platform or by any program on this machine. Check the host before you add one: Add puts its models in the picker and sends the key in the vault entry it names to that host.";

impl EndpointListing {
    /// Reads the reply's `data`.
    pub fn from_json(v: &Value) -> Self {
        let arr = |k: &str| {
            v.get(k)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        };
        Self {
            endpoints: arr("endpoints")
                .iter()
                .map(EndpointCfg::from_json)
                .collect(),
            rejects: arr("rejects")
                .iter()
                .map(|r| (s(r, "file"), s(r, "reason")))
                .collect(),
            overflow: v.get("overflow").and_then(Value::as_u64).unwrap_or(0),
            reviews: arr("reviews")
                .iter()
                .map(EndpointReview::from_json)
                .collect(),
        }
    }

    /// Nothing to show: the section is left out.
    pub fn is_empty(&self) -> bool {
        self.endpoints.is_empty() && self.rejects.is_empty() && self.overflow == 0
    }

    /// The rows: each endpoint the engine reviewed, with its review.
    pub fn rows(&self) -> impl Iterator<Item = (&EndpointCfg, &EndpointReview)> {
        self.endpoints
            .iter()
            .filter_map(|c| self.reviews.iter().find(|r| r.id == c.id).map(|r| (c, r)))
    }

    /// The skipped and overflow note, "" when neither.
    pub fn skipped_text(&self) -> String {
        let n = self.rejects.len();
        let rejects = (n > 0).then(|| {
            let list: Vec<String> = self
                .rejects
                .iter()
                .map(|(f, r)| format!("{f} ({r})"))
                .collect();
            format!(
                "Skipped {n} endpoint file{}: {}.",
                plural(n),
                list.join("; ")
            )
        });
        let over = (self.overflow > 0).then(|| {
            let o = self.overflow;
            format!(
                "{o} more endpoint file{} not read: LUCID reads a bounded number per scan.",
                if o == 1 { " was" } else { "s were" }
            )
        });
        rejects
            .into_iter()
            .chain(over)
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// `providerWithDiscovered`: `None` when discovery came back empty (the def is left alone), else
/// the def with the server's list, and the ids added and removed.
pub fn provider_with_discovered(
    def: &LocalProviderDef,
    discovered: &[LocalModelDef],
    now: u64,
) -> Option<(LocalProviderDef, Vec<String>, Vec<String>)> {
    if discovered.is_empty() {
        return None;
    }
    let models: Vec<LocalModelDef> = discovered.iter().map(enrich_model_from_catalog).collect();
    let mut before: Vec<&str> = Vec::new();
    for m in &def.models {
        if !before.contains(&m.id.as_str()) {
            before.push(&m.id);
        }
    }
    let added = models
        .iter()
        .filter(|m| !before.contains(&m.id.as_str()))
        .map(|m| m.id.clone())
        .collect();
    let removed = before
        .into_iter()
        .filter(|id| !models.iter().any(|m| m.id == *id))
        .map(str::to_owned)
        .collect();
    let next = LocalProviderDef {
        models,
        updated_at: now,
        ..def.clone()
    };
    Some((next, added, removed))
}

/// What a hub "Local & self-hosted" tile opens.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum LocalHubTarget {
    /// A configured provider: opens the card.
    Open(String),
    /// A preset: opens the card with the model pre-filled ([`super::local_ui::LocalScreen::apply_preset`]).
    Preset(&'static str),
    /// "Add a custom endpoint": opens the card.
    Add,
}

/// One hub tile.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct LocalHubTile {
    /// Name.
    pub label: String,
    /// Badge text.
    pub badge: String,
    /// Badge in the ok tone (configured providers).
    pub ok: bool,
    /// What a click opens.
    pub target: LocalHubTarget,
}

/// Hub section title and subtitle.
pub const LOCAL_HUB_TITLE: (&str, &str) = (
    "Local & self-hosted",
    "your hardware \u{b7} unified NGINX endpoint",
);

/// `hubLocalSectionHtml`: configured providers, then presets, then the add tile.
pub fn local_hub_tiles(providers: &[LocalProviderDef]) -> Vec<LocalHubTile> {
    let configured = providers.iter().map(|p| {
        let n = p.models.len();
        LocalHubTile {
            label: p.name.clone(),
            badge: format!("{n} model{}", plural(n)),
            ok: true,
            target: LocalHubTarget::Open(p.id.clone()),
        }
    });
    let presets = LOCAL_MODEL_PRESETS.iter().map(|m| LocalHubTile {
        label: m.name.to_owned(),
        badge: m.params.to_owned(),
        ok: false,
        target: LocalHubTarget::Preset(m.id),
    });
    configured
        .chain(presets)
        .chain(std::iter::once(LocalHubTile {
            label: "Add a custom endpoint".to_owned(),
            badge: "manual".to_owned(),
            ok: false,
            target: LocalHubTarget::Add,
        }))
        .collect()
}
