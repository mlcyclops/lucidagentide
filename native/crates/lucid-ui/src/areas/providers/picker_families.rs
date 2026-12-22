// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Model family classification and catalog curation for the model picker, a pure port of
//! `desktop/renderer/model_families.ts` (P-IDE.1, ADR-0029) and `model_favorites.ts` (P-FAV.1,
//! ADR-0165). The TypeScript regexes are hand-written matchers here (the crate has no regex
//! dependency); golden fixtures from the TypeScript pin every verdict.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::hash::BuildHasher;

/// One model the engine offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelOption {
    /// The model id (`provider/model`).
    pub value: String,
    /// The display name.
    pub name: String,
}

impl ModelOption {
    /// An option with `value` and `name`.
    pub fn new(value: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            name: name.into(),
        }
    }
}

/// A picker family section.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelFamily {
    /// Stable id (`claude`, `gpt-o`, ...).
    pub id: &'static str,
    /// The section label.
    pub label: &'static str,
    /// Kit icon name.
    pub icon: &'static str,
}

const fn fam(id: &'static str, label: &'static str, icon: &'static str) -> ModelFamily {
    ModelFamily { id, label, icon }
}

/// The families in picker order (`MODEL_FAMILIES`).
pub const MODEL_FAMILIES: [ModelFamily; 7] = [
    fam("claude", "Anthropic Claude", "spark"),
    fam("gpt-o", "OpenAI o-series", "brain"),
    fam("gpt", "OpenAI GPT", "command"),
    fam("gemini", "Google Gemini", "graph"),
    fam("grok", "xAI Grok", "eye"),
    fam("apple", "Apple on-device", "shield"),
    fam("rag", "AskSage RAG", "search"),
];
/// The catch-all family.
pub const OTHER_FAMILY: ModelFamily = fam("other", "Other models", "bolt");

/// Family order when `AskSage` is configured.
pub const ASKSAGE_FAMILY_ORDER: [&str; 7] =
    ["gpt-o", "gpt", "gemini", "claude", "grok", "rag", "other"];

/// Soft cap on favorites.
pub const MAX_FAVS: usize = 24;

// ---- tiny matcher helpers (inputs are ASCII-lowercased first) ----

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// The byte at `i`, if any.
fn at(s: &str, i: usize) -> Option<u8> {
    s.as_bytes().get(i).copied()
}

/// Start offsets of every occurrence of `pat` in `s`.
fn finds<'a>(s: &'a str, pat: &'a str) -> impl Iterator<Item = usize> + 'a {
    s.match_indices(pat).map(|(i, _)| i)
}

/// Digits starting at `i`: their end offset (== `i` when none).
fn digits_end(s: &str, i: usize) -> usize {
    let b = s.as_bytes();
    let mut j = i;
    while j < b.len() && b[j].is_ascii_digit() {
        j += 1;
    }
    j
}

/// `(?![\w.-])` at `i`.
fn ends_id(s: &str, i: usize) -> bool {
    at(s, i).is_none_or(|c| !(is_word(c) || c == b'.' || c == b'-'))
}

/// `\b` after a word char at `i`.
fn word_end(s: &str, i: usize) -> bool {
    at(s, i).is_none_or(|c| !is_word(c))
}

/// Matches `pat` at `i`, where `~` in `pat` stands for `[-.]`. Returns the end offset.
fn lit(s: &str, start: usize, pat: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut end = start;
    for want in pat.bytes() {
        let got = *bytes.get(end)?;
        let ok = if want == b'~' {
            got == b'-' || got == b'.'
        } else {
            got == want
        };
        if !ok {
            return None;
        }
        end += 1;
    }
    Some(end)
}

fn lower(v: &str) -> String {
    v.to_ascii_lowercase()
}

/// The family `value` belongs to (first match wins).
pub fn family_of(value: &str) -> ModelFamily {
    let s = lower(value);
    let gpt_o = finds(&s, "gpt-o").any(|i| at(&s, i + 5).is_some_and(|c| c.is_ascii_digit()));
    let rag = s == "rag" || s.ends_with("/rag") || s.ends_with("-rag");
    let hit = [
        s.contains("claude") || s.contains("fable"),
        gpt_o,
        s.contains("gpt"),
        s.contains("gemini"),
        s.contains("grok"),
        s.starts_with("apple/"),
        rag,
    ];
    hit.iter()
        .position(|h| *h)
        .map_or(OTHER_FAMILY, |i| MODEL_FAMILIES[i])
}

/// The provider prefix of a model id (`dgx-spark/glm` reads `dgx-spark`; bare ids read empty).
pub fn provider_prefix_of(value: &str) -> &str {
    value.split_once('/').map_or("", |(p, _)| p)
}

/// The id without its provider prefix (everything up to the first slash), lowercased.
fn bare_id(value: &str) -> String {
    lower(value.split_once('/').map_or(value, |(_, t)| t))
}

/// An ambient-credential provider's model whose LUCID owner holds no credential.
pub fn is_unconfigured_ambient_model<S: std::hash::BuildHasher>(
    value: &str,
    credentialed: &HashSet<String, S>,
) -> bool {
    let owner = match provider_prefix_of(value) {
        "amazon-bedrock" | "bedrock-mantle" => "amazon-bedrock",
        "google-vertex" => "google-vertex",
        _ => return false,
    };
    !credentialed.contains(owner)
}

/// Whether `provider`'s models may be listed where the engine runs on `platform`.
pub fn provider_allowed_on_platform(provider: &str, platform: Option<&str>) -> bool {
    provider != "apple" || platform == Some("darwin")
}

/// When a model was last run and how often.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModelUsage {
    /// Epoch ms of the last run.
    pub last_used_at: f64,
    /// Sessions that ran it.
    pub uses: u32,
}

/// Usage per model id from `(model, updatedAt)` session rows.
pub fn usage_from_sessions(sessions: &[(String, f64)]) -> HashMap<String, ModelUsage> {
    let mut out: HashMap<String, ModelUsage> = HashMap::new();
    for (m, at) in sessions {
        if m.is_empty() || m == "-" {
            continue;
        }
        out.entry(m.clone())
            .and_modify(|u| {
                u.uses += 1;
                if *at > u.last_used_at {
                    u.last_used_at = *at;
                }
            })
            .or_insert(ModelUsage {
                last_used_at: *at,
                uses: 1,
            });
    }
    out
}

/// A regional / cross-region route or an explicit non-reasoning variant.
pub fn is_special_variant_model(m: &ModelOption) -> bool {
    let id = bare_id(&m.value);
    let regional = [
        "au", "eu", "jp", "apac", "us", "us-gov", "global", "ca", "in",
    ]
    .iter()
    .any(|p| id.strip_prefix(p).is_some_and(|r| r.starts_with('.')));
    if regional || id.contains("non-reasoning") {
        return true;
    }
    let name = lower(m.name.trim_end());
    [
        "au", "eu", "jp", "apac", "us", "ca", "in", "govcloud", "global",
    ]
    .iter()
    .any(|t| name.ends_with(&format!("({t})")))
}

/// Used models first (most recent, then most used), then the rest, then special routes.
pub fn order_by_usage<S: BuildHasher>(
    models: &[ModelOption],
    usage: &HashMap<String, ModelUsage, S>,
) -> Vec<ModelOption> {
    let mut used: Vec<(&ModelOption, ModelUsage)> = Vec::new();
    let mut rest = Vec::new();
    let mut special = Vec::new();
    for m in models {
        if is_special_variant_model(m) {
            special.push(m.clone());
            continue;
        }
        let bare = m.value.split_once('/').map_or(m.value.as_str(), |(_, t)| t);
        match usage.get(&m.value).or_else(|| usage.get(bare)) {
            Some(u) => used.push((m, *u)),
            None => rest.push(m.clone()),
        }
    }
    used.sort_by(|a, b| {
        b.1.last_used_at
            .total_cmp(&a.1.last_used_at)
            .then(b.1.uses.cmp(&a.1.uses))
    });
    used.into_iter()
        .map(|(m, _)| m.clone())
        .chain(rest)
        .chain(special)
        .collect()
}

/// The slice of a local provider definition the picker reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalProviderRef {
    /// The omp provider slug.
    pub omp_provider: String,
    /// Enabled in Settings.
    pub enabled: bool,
    /// Declared model ids.
    pub models: Vec<String>,
    /// Attested as a DGX enclave host (literally `true` in the definition).
    pub enclave: bool,
}

/// The omp prefixes of enabled local providers.
pub fn local_prefix_set(providers: &[LocalProviderRef]) -> HashSet<String> {
    providers
        .iter()
        .filter(|p| p.enabled && !p.omp_provider.is_empty())
        .map(|p| p.omp_provider.clone())
        .collect()
}

/// omp's keyless local engines.
pub const IMPLICIT_LOCAL_PROVIDERS: [&str; 5] =
    ["ollama", "llama.cpp", "lm-studio", "apple", "local"];

/// A model served from the user's own machine or network.
pub fn is_local_model<S: BuildHasher>(value: &str, local_prefixes: &HashSet<String, S>) -> bool {
    let p = provider_prefix_of(value);
    !p.is_empty()
        && (IMPLICIT_LOCAL_PROVIDERS.contains(&lower(p).as_str()) || local_prefixes.contains(p))
}

/// Local-provider models and the rest, each in input order.
pub fn split_local_models<S: BuildHasher>(
    models: &[ModelOption],
    prefixes: &HashSet<String, S>,
) -> (Vec<ModelOption>, Vec<ModelOption>) {
    models
        .iter()
        .cloned()
        .partition(|m| prefixes.contains(provider_prefix_of(&m.value)))
}

/// Declared local models the engine has not reported yet (a restart loads them).
pub fn pending_local_models(
    providers: &[LocalProviderRef],
    reported: &[ModelOption],
) -> Vec<ModelOption> {
    let have: HashSet<&str> = reported.iter().map(|m| m.value.as_str()).collect();
    let mut out = Vec::new();
    for p in providers
        .iter()
        .filter(|p| p.enabled && !p.omp_provider.is_empty())
    {
        for id in &p.models {
            let full = format!("{}/{id}", p.omp_provider);
            if !have.contains(full.as_str()) {
                out.push(ModelOption::new(full, id.clone()));
            }
        }
    }
    out
}

/// A gov-gateway (`AskSage`) model.
pub fn is_gov_model(value: &str) -> bool {
    lower(value).contains("asksage")
}

/// An embedding or reranker model.
pub fn is_embedding_model(value: &str) -> bool {
    let s = lower(value);
    if s.contains("embed") || s.contains("rerank") {
        return true;
    }
    ["bge", "gte", "e5", "all-minilm", "paraphrase-multilingual"]
        .iter()
        .any(|t| {
            finds(&s, t).any(|i| {
                (i == 0 || matches!(at(&s, i - 1), Some(b'/' | b':' | b'_' | b'-')))
                    && at(&s, i + t.len()).is_none_or(|c| matches!(c, b'-' | b':' | b'.' | b'_'))
            })
        })
}

/// A non-chat model (tab completion, auto-review, embedding).
pub fn is_auxiliary_model(value: &str) -> bool {
    let s = lower(value);
    s.contains("tab_flash")
        || s.contains("tab_jump")
        || s.contains("auto-review")
        || is_embedding_model(value)
}

/// A China-origin model, hidden until acknowledged.
pub fn is_china_model(value: &str) -> bool {
    let s = lower(value);
    let plain = [
        "deepseek", "kimi", "moonshot", "minimax", "zhipu", "qwen", "ernie", "hunyuan", "doubao",
        "01-ai", "stepfun",
    ];
    if plain.iter().any(|p| s.contains(p)) {
        return true;
    }
    let seg = |i: usize, set: &[u8]| i == 0 || at(&s, i - 1).is_some_and(|c| set.contains(&c));
    let glm = finds(&s, "glm").any(|i| {
        seg(i, b"-/")
            && at(&s, i + 3).is_none_or(|c| c == b'-' || c.is_ascii_digit() || !is_word(c))
    });
    let yi = finds(&s, "yi-").any(|i| seg(i, b"-/"));
    let step = finds(&s, "step-").any(|i| {
        let j = if at(&s, i + 5) == Some(b'r') {
            i + 6
        } else {
            i + 5
        };
        seg(i, b"/") && at(&s, j).is_some_and(|c| c.is_ascii_digit())
    });
    glm || yi || step
}

/// The GPT numeric version (`gpt-5.4` reads 5.4), or `None`.
pub fn gpt_version(value: &str) -> Option<f64> {
    let s = lower(value);
    finds(&s, "gpt-").find_map(|i| {
        let a = i + 4;
        let mut e = digits_end(&s, a);
        if e == a {
            return None;
        }
        if at(&s, e) == Some(b'.') && digits_end(&s, e + 1) > e + 1 {
            e = digits_end(&s, e + 1);
        }
        s[a..e].parse().ok()
    })
}

/// A catalog entry its provider's backend rejects (`antigravity-cli/gemini-3.8-flash`).
pub fn is_rejected_by_provider(value: &str) -> bool {
    let s = lower(value);
    lit(&s, 0, "antigravity-cli/gemini-3~8-flash").is_some_and(|e| ends_id(&s, e))
}

/// A deprecated or superseded model under the moderate policy.
pub fn is_deprecated_model(value: &str) -> bool {
    if is_rejected_by_provider(value) {
        return true;
    }
    let s = lower(value);
    let dated = finds(&s, "-").any(|i| {
        let e = digits_end(&s, i + 1);
        e >= i + 9 && word_end(&s, i + 9)
    });
    let latest = finds(&s, "-latest").any(|i| word_end(&s, i + 7));
    let c3 = finds(&s, "claude-3").any(|i| word_end(&s, i + 8));
    let c4 = ["opus", "sonnet", "haiku"].iter().any(|t| {
        let p = format!("claude-{t}-4-");
        finds(&s, &p).any(|i| {
            let j = i + p.len();
            matches!(at(&s, j), Some(b'0' | b'1')) && word_end(&s, j + 1)
        })
    });
    let g2 = finds(&s, "gemini-2.0").any(|i| word_end(&s, i + 10));
    dated || latest || c3 || c4 || g2 || gpt_version(&s).is_some_and(|v| v < 5.4)
}

fn version_groups(value: &str) -> Vec<f64> {
    let tail = value.split_once('/').map_or(value, |(_, t)| t);
    tail.split(|c: char| !c.is_ascii_digit())
        .filter(|d| !d.is_empty())
        .filter_map(|d| d.parse::<f64>().ok())
        .filter(|n| *n < 100.0)
        .collect()
}

/// ICU root collation order for the ASCII punctuation ids carry (punctuation, then digits, then
/// letters), approximating `String.prototype.localeCompare`.
fn collate_key(c: char) -> (u8, u32) {
    const PUNCT: &str = "_-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$";
    if let Some(i) = PUNCT.find(c) {
        (0, u32::try_from(i).unwrap_or(0))
    } else if c.is_ascii_digit() {
        (1, u32::from(c))
    } else {
        (2, u32::from(c.to_ascii_lowercase()))
    }
}

fn locale_cmp(a: &str, b: &str) -> Ordering {
    a.chars()
        .map(collate_key)
        .cmp(b.chars().map(collate_key))
        .then_with(|| {
            // Tertiary: lowercase before uppercase.
            a.chars()
                .map(|c| c.is_ascii_uppercase())
                .cmp(b.chars().map(|c| c.is_ascii_uppercase()))
        })
}

/// Newest version first, ties alphabetical.
pub fn cmp_models_newest_first(a: &str, b: &str) -> Ordering {
    let (va, vb) = (version_groups(a), version_groups(b));
    for idx in 0..va.len().max(vb.len()) {
        let left = va.get(idx).copied().unwrap_or(-1.0);
        let right = vb.get(idx).copied().unwrap_or(-1.0);
        match right.total_cmp(&left) {
            Ordering::Equal => {}
            other => return other,
        }
    }
    locale_cmp(a, b)
}

/// Capability tier: 2 flagship, 1 balanced, 0 small or fast.
pub fn capability_tier(value: &str) -> u8 {
    let s = bare_id(value);
    let mini = finds(&s, "mini").any(|i| i == 0 || at(&s, i - 1).is_some_and(|c| !is_word(c)));
    let small = [
        "nano", "lite", "flash", "haiku", "oss", "spark", "hydrogen", "-8b", "-7b",
    ];
    if mini || small.iter().any(|t| s.contains(t)) {
        return 0;
    }
    if gpt_version(&s).is_some_and(|v| v >= 5.0) {
        return 2;
    }
    let big = [
        "opus", "pro", "max", "fable", "mythos", "ultra", "grok", "gpt-o",
    ];
    if big.iter().any(|t| s.contains(t)) {
        return 2;
    }
    let gem = finds(&s, "gemini-").any(|i| {
        let a = i + 7;
        let mut e = digits_end(&s, a);
        if e == a {
            return false;
        }
        if at(&s, e) == Some(b'.') && digits_end(&s, e + 1) > e + 1 {
            e = digits_end(&s, e + 1);
        }
        s[e..].starts_with("-argon") || s[e..].starts_with("-neon")
    });
    if gem { 2 } else { 1 }
}

/// Highest capability first, then newest, then alphabetical.
pub fn cmp_models_by_level(a: &str, b: &str) -> Ordering {
    capability_tier(b)
        .cmp(&capability_tier(a))
        .then_with(|| cmp_models_newest_first(a, b))
}

/// The highest-level non-auxiliary model `accept` admits.
pub fn top_model<'a>(
    models: &'a [ModelOption],
    accept: &dyn Fn(&str) -> bool,
) -> Option<&'a ModelOption> {
    models
        .iter()
        .filter(|m| !is_auxiliary_model(&m.value) && accept(&m.value))
        .min_by(|a, b| cmp_models_by_level(&a.value, &b.value))
}

/// What may follow a `DEFAULT_MODEL_PREFERENCE` head.
#[derive(Clone, Copy)]
enum Tail {
    /// Nothing.
    End,
    /// An optional `.N` version, then this literal.
    Ver(&'static str),
    /// An optional `.N` version, then an optional `-tier` not starting with these words.
    VerTier(&'static [&'static str]),
    /// An optional `-tier` not starting with these words.
    Tier(&'static [&'static str]),
    /// One of these Claude lines at major 5 or newer: `<line>-<major>`, an optional `[-.]<minor>`, then nothing.
    LineFrom5(&'static [&'static str]),
}

const SMALL: &[&str] = &["mini", "nano", "lite", "flash", "oss"];
const SMALL_LUNA: &[&str] = &["mini", "nano", "lite", "flash", "oss", "luna"];

/// The curated fresh-install ladder, best first (`~` is `[-.]`). A Claude entry names a line, and
/// `cmp_models_by_level` puts its newest release first, so a new release needs no edit here.
const PREFERENCE: [(&str, Tail); 12] = [
    ("claude-", Tail::LineFrom5(&["opus"])),
    ("gpt-6", Tail::Ver("-astra")),
    ("gpt-6", Tail::Ver("-sol")),
    ("gpt-6", Tail::VerTier(SMALL_LUNA)),
    ("gpt-6", Tail::Ver("-luna")),
    ("claude-", Tail::LineFrom5(&["fable", "mythos"])),
    ("claude-", Tail::LineFrom5(&["sonnet"])),
    ("gpt-5~6", Tail::Tier(SMALL)),
    ("claude-opus-4~8", Tail::End),
    ("gemini-4-neon", Tail::End),
    ("gemini-3~8-flash", Tail::End),
    ("gemini-3~1-pro", Tail::Tier(SMALL)),
];
/// Index of `GEMINI_DEFAULT` in the ladder.
const GEMINI_DEFAULT: usize = 10;

/// `<line>-<major>` with major 5 to 99 and an optional one- or two-digit minor, ending the id.
fn line_from_5(id: &str, start: usize, line: &str) -> bool {
    let Some(major) = lit(id, start, line).and_then(|dash| lit(id, dash, "-")) else {
        return false;
    };
    let major_end = digits_end(id, major);
    let from_5 = match id.as_bytes()[major..major_end] {
        [digit] => digit >= b'5',
        [tens, _] => tens != b'0',
        _ => false,
    };
    if !from_5 || ends_id(id, major_end) {
        return from_5;
    }
    let minor = major_end + 1;
    let minor_end = digits_end(id, minor);
    matches!(at(id, major_end), Some(b'-' | b'.'))
        && matches!(minor_end - minor, 1 | 2)
        && ends_id(id, minor_end)
}

fn tier_tail(s: &str, j: usize, deny: &[&str]) -> bool {
    if ends_id(s, j) {
        return true;
    }
    if at(s, j) != Some(b'-') {
        return false;
    }
    let mut e = j + 1;
    while at(s, e).is_some_and(|c| c.is_ascii_lowercase()) {
        e += 1;
    }
    e > j + 1 && ends_id(s, e) && !deny.iter().any(|d| s[j + 1..].starts_with(d))
}

fn ver(s: &str, j: usize) -> usize {
    if at(s, j) == Some(b'.') && digits_end(s, j + 1) > j + 1 {
        digits_end(s, j + 1)
    } else {
        j
    }
}

fn pref_matches(s: &str, (head, tail): (&str, Tail)) -> bool {
    (0..s.len()).any(|i| {
        let Some(j) = lit(s, i, head) else {
            return false;
        };
        match tail {
            Tail::End => ends_id(s, j),
            Tail::Ver(t) => lit(s, ver(s, j), t).is_some_and(|e| ends_id(s, e)),
            Tail::VerTier(d) => tier_tail(s, ver(s, j), d),
            Tail::Tier(d) => tier_tail(s, j, d),
            Tail::LineFrom5(lines) => lines.iter().any(|l| line_from_5(s, j, l)),
        }
    })
}

/// The model a fresh session defaults to: the first ladder entry any survivor matches, else the
/// top survivor. `None` only when nothing survives.
pub fn preferred_default_model<'a>(
    models: &'a [ModelOption],
    accept: &dyn Fn(&str) -> bool,
) -> Option<&'a ModelOption> {
    let survivors: Vec<ModelOption> = models
        .iter()
        .filter(|m| {
            let v = &m.value;
            let rag = lower(v) == "rag" || lower(v).ends_with("/rag");
            !is_auxiliary_model(v)
                && !is_deprecated_model(v)
                && !is_china_model(v)
                && !rag
                && accept(v)
        })
        .cloned()
        .collect();
    let back = |m: &ModelOption| models.iter().find(|x| x.value == m.value);
    if survivors.is_empty() {
        return None;
    }
    for (k, pat) in PREFERENCE.iter().enumerate() {
        let best = survivors
            .iter()
            .filter(|m| {
                pref_matches(&bare_id(&m.value), *pat)
                    && (capability_tier(&m.value) != 0 || k == GEMINI_DEFAULT)
            })
            .min_by(|a, b| cmp_models_by_level(&a.value, &b.value));
        if let Some(b) = best {
            return back(b);
        }
    }
    top_model(&survivors, &|_| true).and_then(back)
}

/// A pay-as-you-go API-only Claude model (Fable, Mythos).
pub fn is_api_only_model(value: &str) -> bool {
    let s = bare_id(value);
    ["claude-fable", "claude-mythos"]
        .iter()
        .any(|p| finds(&s, p).any(|i| at(&s, i + p.len()).is_none_or(|c| !c.is_ascii_lowercase())))
}

/// Gov first, then highest level.
pub fn sort_gov_first_by_level(models: &[ModelOption]) -> Vec<ModelOption> {
    let mut v = models.to_vec();
    v.sort_by(|a, b| {
        is_gov_model(&b.value)
            .cmp(&is_gov_model(&a.value))
            .then_with(|| cmp_models_by_level(&a.value, &b.value))
    });
    v
}

/// Filter by a free-text query over id and name (empty query keeps all).
pub fn filter_models(models: &[ModelOption], q: &str) -> Vec<ModelOption> {
    let ql = q.trim().to_lowercase();
    models
        .iter()
        .filter(|o| {
            ql.is_empty()
                || o.name.to_lowercase().contains(&ql)
                || o.value.to_lowercase().contains(&ql)
        })
        .cloned()
        .collect()
}

/// Bucket into non-empty families in default order, or `order` first (the rest after).
pub fn group_by_family(
    models: &[ModelOption],
    order: Option<&[&str]>,
) -> Vec<(ModelFamily, Vec<ModelOption>)> {
    let mut all: Vec<ModelFamily> = MODEL_FAMILIES.to_vec();
    all.push(OTHER_FAMILY);
    if let Some(order) = order {
        let rank = |f: &ModelFamily| order.iter().position(|o| *o == f.id);
        let (mut ranked, rest): (Vec<_>, Vec<_>) = all.into_iter().partition(|f| rank(f).is_some());
        ranked.sort_by_key(rank);
        all = ranked.into_iter().chain(rest).collect();
    }
    all.into_iter()
        .filter_map(|f| {
            let ms: Vec<ModelOption> = models
                .iter()
                .filter(|m| family_of(&m.value).id == f.id)
                .cloned()
                .collect();
            (!ms.is_empty()).then_some((f, ms))
        })
        .collect()
}

/// The provider behind a model, for a "no response from X" line.
pub fn provider_label_of(value: &str) -> &'static str {
    if is_gov_model(value) {
        return "AskSage (gov gateway)";
    }
    let v = lower(value);
    let o_series = finds(&v, "o").any(|i| {
        (i == 0 || matches!(at(&v, i - 1), Some(b'-' | b'/')))
            && at(&v, i + 1).is_some_and(|c| c.is_ascii_digit())
    });
    if v.contains("claude") || v.contains("fable") {
        "Anthropic"
    } else if v.contains("gemini") {
        "Google"
    } else if v.contains("gpt") || o_series || v.contains("openai") {
        "OpenAI"
    } else {
        "the provider"
    }
}

/// The restart hint on the no-response card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestartHint {
    /// The strong variant.
    pub strong: bool,
    /// Its text.
    pub text: &'static str,
}

/// What the no-response hint reads (`noResponseRestartHint`'s input object).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RestartInput {
    /// A cloud provider is connected.
    pub cloud_connected: bool,
    /// Its models are listed.
    pub cloud_models_listed: bool,
    /// The failed model is local.
    pub failed_is_local: bool,
}

/// The no-response restart hint for the given provider state.
pub fn no_response_restart_hint(input: RestartInput) -> RestartHint {
    let strong = input.cloud_connected && (!input.cloud_models_listed || input.failed_is_local);
    RestartHint {
        strong,
        text: if strong {
            "If you just signed in, your cloud providers may still be loading. Refresh providers below, or restart LUCID, to reload your providers and the model list, then try again."
        } else {
            "Still not responding? Restart LUCID to refresh your providers and the model list, then try again."
        },
    }
}

// ---- favorites (model_favorites.ts) ----

/// Parse the persisted favorites: a JSON array of strings, deduped, capped.
pub fn parse_favs(raw: Option<&str>) -> Vec<String> {
    let Some(v) = raw
        .filter(|r| !r.is_empty())
        .and_then(|r| serde_json::from_str::<serde_json::Value>(r).ok())
    else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    for x in v.as_array().into_iter().flatten() {
        if let Some(s) = x
            .as_str()
            .filter(|s| !s.is_empty() && !out.iter().any(|o| o == s))
        {
            out.push(s.to_owned());
        }
        if out.len() >= MAX_FAVS {
            break;
        }
    }
    out
}

/// Toggle `value`; adding past the cap drops the oldest.
pub fn toggle_fav(favs: &[String], value: &str) -> Vec<String> {
    if favs.iter().any(|f| f == value) {
        return favs.iter().filter(|f| *f != value).cloned().collect();
    }
    let mut next = favs.to_vec();
    next.push(value.to_owned());
    let drop = next.len().saturating_sub(MAX_FAVS);
    next.split_off(drop)
}

/// The starred subset, in the models' order.
pub fn starred_of(models: &[ModelOption], favs: &[String]) -> Vec<ModelOption> {
    models
        .iter()
        .filter(|m| favs.contains(&m.value))
        .cloned()
        .collect()
}

/// What a Session Share guest is offered: favorites plus the current model, or all.
pub fn offered_models(models: &[ModelOption], favs: &[String], current: &str) -> Vec<ModelOption> {
    if favs.is_empty() {
        return models.to_vec();
    }
    models
        .iter()
        .filter(|m| favs.contains(&m.value) || m.value == current)
        .cloned()
        .collect()
}

// ---- CUI lockdown routing (desktop/lockdown_route.ts) ----

/// Whether the org-managed `asksageOnly` lock is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum ManagedLock {
    /// No org-managed lock.
    #[default]
    Off,
    /// The org-managed lock is on: enclave attestations do not widen it.
    On,
}

/// A model reported under an `asksage`-prefixed provider (or a bare `asksage...` id).
pub fn is_asksage_routed(value: &str) -> bool {
    let head = value.split_once('/').map_or(value, |(p, _)| p);
    lower(head).starts_with("asksage")
}

/// The lowercased omp keys of enabled, enclave-attested local providers; empty under a managed
/// lock.
pub fn enclave_provider_set(
    providers: &[LocalProviderRef],
    managed: ManagedLock,
) -> HashSet<String> {
    if managed == ManagedLock::On {
        return HashSet::new();
    }
    providers
        .iter()
        .filter(|p| p.enabled && p.enclave && !p.omp_provider.is_empty())
        .map(|p| lower(&p.omp_provider))
        .collect()
}

/// The lockdown model predicate: `AskSage`-routed, or served by an enclave provider.
pub fn is_lockdown_routable<S: BuildHasher>(value: &str, enclave: &HashSet<String, S>) -> bool {
    if value.is_empty() {
        return false;
    }
    if is_asksage_routed(value) {
        return true;
    }
    value
        .split_once('/')
        .is_some_and(|(p, _)| !p.is_empty() && enclave.contains(&lower(p)))
}

// ---- login words of a provider route (spoke_prefs.ts LOGIN_LABEL, app.ts providerLabel) ----

/// The login words for a provider prefix, or empty when the route has no named login.
pub fn login_label(route: &str) -> &'static str {
    match route {
        "xai-oauth" => "X sign-in",
        "xai" => "API key",
        "anthropic" => "Anthropic",
        "openai-codex" => "Codex",
        "openai" => "OpenAI API key",
        "github-copilot" => "Copilot",
        "google-gemini-cli" => "Gemini sign-in",
        "google-antigravity" => "Antigravity",
        _ => "",
    }
}

/// The provider tag on a colliding row (`app.ts` `providerLabel`): the named login, else the
/// prefix with `asksage-` stripped, else empty.
pub fn provider_label(value: &str) -> String {
    let route = value.trim().split_once('/').map_or("", |(p, _)| p);
    let named = login_label(route);
    if !named.is_empty() {
        return named.to_owned();
    }
    let prefix = value.split_once('/').map_or("", |(p, _)| p);
    prefix.strip_prefix("asksage-").unwrap_or(prefix).to_owned()
}
