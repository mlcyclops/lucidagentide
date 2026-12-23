// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Model family classification, catalog curation and the fresh-install default (port of
//! `desktop/renderer/model_families.ts`).
//!
//! The TS regexes are matched by hand (std only). A `/i` regex without the `u` flag folds ASCII
//! only, so those checks use `fold`; code that calls `toLowerCase()` uses `js_lower`. `\b`,
//! `\w` and `\d` are ASCII.

use std::borrow::{Borrow, Cow};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, Hash};

use crate::jsnode::{is_js_space, js_trim};

/// One model the engine offers (TS `ModelOption`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelOption {
    /// The model id (`provider/model`, or a bare id).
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

/// Anything that carries a model id (TS `{ value: string }`), so a caller with a richer option
/// type ranks it in place.
pub trait ModelValue {
    /// The model id.
    fn model_value(&self) -> &str;
}

impl ModelValue for ModelOption {
    fn model_value(&self) -> &str {
        &self.value
    }
}

/// A picker family section (TS `ModelFamily`; the match rules live in [`family_of`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "plain record mirrored from the TS interface"
)]
pub struct ModelFamily {
    /// Stable id (`claude`, `gpt-o`, ...).
    pub id: &'static str,
    /// The section label.
    pub label: &'static str,
    /// Icon name.
    pub icon: &'static str,
}

const fn fam(id: &'static str, label: &'static str, icon: &'static str) -> ModelFamily {
    ModelFamily { id, label, icon }
}

/// The families in match and picker order. o-series is matched before the general GPT bucket.
pub const MODEL_FAMILIES: [ModelFamily; 7] = [
    fam("claude", "Anthropic Claude", "spark"),
    fam("gpt-o", "OpenAI o-series", "brain"),
    fam("gpt", "OpenAI GPT", "command"),
    fam("gemini", "Google Gemini", "graph"),
    fam("grok", "xAI Grok", "eye"),
    fam("apple", "Apple on-device", "shield"),
    fam("rag", "AskSage RAG", "search"),
];

/// The catch-all for anything unmatched.
pub const OTHER_FAMILY: ModelFamily = fam("other", "Other models", "bolt");

/// Family order when the `AskSage` gov gateway is configured.
pub const ASKSAGE_FAMILY_ORDER: [&str; 7] =
    ["gpt-o", "gpt", "gemini", "claude", "grok", "rag", "other"];

// ---- matcher helpers ----

/// ASCII case folding: what a `/i` regex without the `u` flag does to ASCII patterns.
fn fold(s: &str) -> Cow<'_, str> {
    if s.bytes().any(|b| b.is_ascii_uppercase()) {
        Cow::Owned(s.to_ascii_lowercase())
    } else {
        Cow::Borrowed(s)
    }
}

/// JS `toLowerCase()` (full Unicode), borrowing when nothing can change.
fn js_lower(s: &str) -> Cow<'_, str> {
    if s.bytes().all(|b| b.is_ascii() && !b.is_ascii_uppercase()) {
        Cow::Borrowed(s)
    } else {
        Cow::Owned(s.to_lowercase())
    }
}

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn byte(s: &str, i: usize) -> Option<u8> {
    s.as_bytes().get(i).copied()
}

/// Whether `pat` starts at byte `i`.
fn has_at(s: &str, i: usize, pat: &str) -> bool {
    s.as_bytes()
        .get(i..)
        .is_some_and(|rest| rest.starts_with(pat.as_bytes()))
}

/// Start offsets of `pat` in `s`; no pattern used here can overlap itself.
fn finds<'a>(s: &'a str, pat: &'a str) -> impl Iterator<Item = usize> + 'a {
    s.match_indices(pat).map(|(i, _)| i)
}

/// The end of the ASCII digit run starting at `i` (`i` when there is none).
fn digits_end(s: &str, i: usize) -> usize {
    let mut j = i;
    while byte(s, j).is_some_and(|b| b.is_ascii_digit()) {
        j += 1;
    }
    j
}

/// The end of an optional `\.\d+` at `j`.
fn minor_end(s: &str, j: usize) -> usize {
    if byte(s, j) == Some(b'.') && digits_end(s, j + 1) > j + 1 {
        digits_end(s, j + 1)
    } else {
        j
    }
}

/// `(?![\w.-])` at `i`.
fn ends_id(s: &str, i: usize) -> bool {
    byte(s, i).is_none_or(|c| !(is_word(c) || c == b'.' || c == b'-'))
}

/// `\b` or end of input at `i`, after a word character.
fn word_end(s: &str, i: usize) -> bool {
    byte(s, i).is_none_or(|c| !is_word(c))
}

/// Matches `pat` at `start`, where `~` in `pat` stands for `[-.]`; returns the end offset.
fn lit(s: &str, start: usize, pat: &str) -> Option<usize> {
    let mut end = start;
    for want in pat.bytes() {
        let got = byte(s, end)?;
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

// ---- classification ----

/// The family `value` belongs to (first match wins).
pub fn family_of(value: &str) -> ModelFamily {
    let s = fold(value);
    let s = s.as_ref();
    let rules: [fn(&str) -> bool; 7] = [
        |s| s.contains("claude") || s.contains("fable"),
        |s| finds(s, "gpt-o").any(|i| byte(s, i + 5).is_some_and(|c| c.is_ascii_digit())),
        |s| s.contains("gpt"),
        |s| s.contains("gemini"),
        |s| s.contains("grok"),
        |s| s.starts_with("apple/"),
        |s| s == "rag" || s.ends_with("/rag") || s.ends_with("-rag"),
    ];
    MODEL_FAMILIES
        .iter()
        .zip(rules)
        .find_map(|(f, matches)| matches(s).then_some(*f))
        .unwrap_or(OTHER_FAMILY)
}

// ---- local and ambient providers ----

/// The slice of a local provider definition the picker reads (TS `LocalProviderRef`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "plain record mirrored from the TS interface"
)]
pub struct LocalProviderRef {
    /// The omp provider slug.
    pub omp_provider: String,
    /// Enabled in Settings.
    pub enabled: bool,
    /// Declared model ids.
    pub models: Vec<String>,
}

/// The provider prefix of a model id (`dgx-spark/glm` reads `dgx-spark`; bare ids read empty).
pub fn provider_prefix_of(value: &str) -> &str {
    value.split_once('/').map_or("", |(prefix, _)| prefix)
}

/// The id without its provider prefix, or the whole id.
fn after_prefix(value: &str) -> &str {
    value.split_once('/').map_or(value, |(_, rest)| rest)
}

/// The id without its provider prefix, lowercased (TS `bareId`).
fn bare_id(value: &str) -> Cow<'_, str> {
    js_lower(after_prefix(value))
}

/// Whether `value` comes from an ambient-credential provider whose LUCID descriptor holds no
/// credential.
pub fn is_unconfigured_ambient_model<K, S>(value: &str, credentialed: &HashSet<K, S>) -> bool
where
    K: Borrow<str> + Hash + Eq,
    S: BuildHasher,
{
    let owner = match provider_prefix_of(value) {
        "amazon-bedrock" | "bedrock-mantle" => "amazon-bedrock",
        "google-vertex" => "google-vertex",
        _ => return false,
    };
    !credentialed.contains(owner)
}

/// Whether models of omp provider `provider` may be listed where the engine runs on `platform`
/// (its `process.platform`; `None` when not known yet). `apple` is darwin only.
pub fn provider_allowed_on_platform(provider: &str, platform: Option<&str>) -> bool {
    provider != "apple" || platform == Some("darwin")
}

/// The omp prefixes of the enabled local providers.
pub fn local_prefix_set(providers: &[LocalProviderRef]) -> HashSet<&str> {
    providers
        .iter()
        .filter(|p| p.enabled && !p.omp_provider.is_empty())
        .map(|p| p.omp_provider.as_str())
        .collect()
}

/// omp's keyless local engines, probed with no LUCID configuration.
pub const IMPLICIT_LOCAL_PROVIDERS: [&str; 5] =
    ["ollama", "llama.cpp", "lm-studio", "apple", "local"];

/// A model served from the user's own machine or network.
pub fn is_local_model<K, S>(value: &str, local_prefixes: &HashSet<K, S>) -> bool
where
    K: Borrow<str> + Hash + Eq,
    S: BuildHasher,
{
    let prefix = provider_prefix_of(value);
    !prefix.is_empty()
        && (IMPLICIT_LOCAL_PROVIDERS.contains(&js_lower(prefix).as_ref())
            || local_prefixes.contains(prefix))
}

/// Local-provider models and the rest, each in input order.
pub fn split_local_models<'a, K, S>(
    models: &'a [ModelOption],
    prefixes: &HashSet<K, S>,
) -> (Vec<&'a ModelOption>, Vec<&'a ModelOption>)
where
    K: Borrow<str> + Hash + Eq,
    S: BuildHasher,
{
    models
        .iter()
        .partition(|m| prefixes.contains(provider_prefix_of(&m.value)))
}

/// Models the enabled local providers declare but omp has not reported yet.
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
                out.push(ModelOption::new(full, id.as_str()));
            }
        }
    }
    out
}

// ---- usage order ----

/// When a model was last run and how many sessions ran it.
#[derive(Debug, Clone, Copy, PartialEq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "plain record mirrored from the TS interface"
)]
pub struct ModelUsage {
    /// Epoch ms of the last run.
    pub last_used_at: f64,
    /// Sessions that ran it.
    pub uses: u32,
}

/// Usage per model id, from `(model, updatedAt)` session rows. Empty and `-` models are skipped.
pub fn usage_from_sessions<'a>(
    sessions: impl IntoIterator<Item = (&'a str, f64)>,
) -> HashMap<String, ModelUsage> {
    let mut out: HashMap<String, ModelUsage> = HashMap::new();
    for (model, updated_at) in sessions {
        if model.is_empty() || model == "-" {
            continue;
        }
        if let Some(u) = out.get_mut(model) {
            u.uses = u.uses.saturating_add(1);
            if updated_at > u.last_used_at {
                u.last_used_at = updated_at;
            }
        } else {
            out.insert(
                model.to_owned(),
                ModelUsage {
                    last_used_at: updated_at,
                    uses: 1,
                },
            );
        }
    }
    out
}

/// A regional or cross-region route, or an explicit non-reasoning variant.
pub fn is_special_variant_model(m: &ModelOption) -> bool {
    const REGIONS: [&str; 9] = [
        "au", "eu", "jp", "apac", "us", "us-gov", "global", "ca", "in",
    ];
    const TAGS: [&str; 9] = [
        "(au)",
        "(eu)",
        "(jp)",
        "(apac)",
        "(us)",
        "(ca)",
        "(in)",
        "(govcloud)",
        "(global)",
    ];
    let id = bare_id(&m.value);
    if REGIONS
        .iter()
        .any(|r| id.strip_prefix(r).is_some_and(|rest| rest.starts_with('.')))
        || id.contains("non-reasoning")
    {
        return true;
    }
    let name = fold(m.name.trim_end_matches(is_js_space));
    TAGS.iter().any(|t| name.ends_with(t))
}

/// Models already run come first (most recent, then most used), then the rest in their given
/// order, then the special-case routes, used or not.
pub fn order_by_usage<'a, S: BuildHasher>(
    models: &'a [ModelOption],
    usage: &HashMap<String, ModelUsage, S>,
) -> Vec<&'a ModelOption> {
    let mut used: Vec<(&ModelOption, ModelUsage)> = Vec::new();
    let mut rest = Vec::new();
    let mut special = Vec::new();
    for m in models {
        if is_special_variant_model(m) {
            special.push(m);
            continue;
        }
        // Older session rows record the bare id.
        match usage
            .get(&m.value)
            .or_else(|| usage.get(after_prefix(&m.value)))
        {
            Some(u) => used.push((m, *u)),
            None => rest.push(m),
        }
    }
    used.sort_by(|a, b| {
        b.1.last_used_at
            .total_cmp(&a.1.last_used_at)
            .then_with(|| b.1.uses.cmp(&a.1.uses))
    });
    used.into_iter()
        .map(|(m, _)| m)
        .chain(rest)
        .chain(special)
        .collect()
}

// ---- curation ----

/// A gov-gateway (`AskSage`) model.
pub fn is_gov_model(value: &str) -> bool {
    fold(value).contains("asksage")
}

/// An embedding or reranker model: it cannot answer a chat turn.
pub fn is_embedding_model(value: &str) -> bool {
    let s = fold(value);
    let s = s.as_ref();
    s.contains("embed")
        || s.contains("rerank")
        || ["bge", "gte", "e5", "all-minilm", "paraphrase-multilingual"]
            .iter()
            .any(|t| {
                finds(s, t).any(|i| {
                    (i == 0 || matches!(byte(s, i - 1), Some(b'/' | b':' | b'_' | b'-')))
                        && byte(s, i + t.len())
                            .is_none_or(|c| matches!(c, b'-' | b':' | b'.' | b'_'))
                })
            })
}

/// A non-chat model (tab completion, auto-review, embedding, reranker).
pub fn is_auxiliary_model(value: &str) -> bool {
    let s = fold(value);
    s.contains("tab_flash")
        || s.contains("tab_jump")
        || s.contains("auto-review")
        || is_embedding_model(&s)
}

/// A China-origin model, hidden until acknowledged in Settings.
pub fn is_china_model(value: &str) -> bool {
    const PLAIN: [&str; 11] = [
        "deepseek", "kimi", "moonshot", "minimax", "zhipu", "qwen", "ernie", "hunyuan", "doubao",
        "01-ai", "stepfun",
    ];
    let s = fold(value);
    let s = s.as_ref();
    if PLAIN.iter().any(|p| s.contains(p)) {
        return true;
    }
    let starts_segment = |i: usize| i == 0 || matches!(byte(s, i - 1), Some(b'-' | b'/'));
    let glm = finds(s, "glm").any(|i| {
        starts_segment(i)
            && byte(s, i + 3).is_none_or(|c| c == b'-' || c.is_ascii_digit() || !is_word(c))
    });
    let yi = finds(s, "yi-").any(starts_segment);
    let step = finds(s, "step-").any(|i| {
        let digit = i + 5 + usize::from(byte(s, i + 5) == Some(b'r'));
        (i == 0 || byte(s, i - 1) == Some(b'/'))
            && byte(s, digit).is_some_and(|c| c.is_ascii_digit())
    });
    glm || yi || step
}

/// The GPT numeric version (`gpt-5.4` reads 5.4), or `None` for non-versioned ids.
pub fn gpt_version(value: &str) -> Option<f64> {
    let s = fold(value);
    let s = s.as_ref();
    finds(s, "gpt-").find_map(|i| {
        let start = i + 4;
        let end = digits_end(s, start);
        if end == start {
            return None;
        }
        s.get(start..minor_end(s, end))?.parse().ok()
    })
}

/// A catalog entry its provider's backend rejects (`antigravity-cli/gemini-3.8-flash`).
pub fn is_rejected_by_provider(value: &str) -> bool {
    let s = fold(value);
    lit(&s, 0, "antigravity-cli/gemini-3~8-flash").is_some_and(|end| ends_id(&s, end))
}

/// A deprecated or superseded model under the moderate policy.
pub fn is_deprecated_model(value: &str) -> bool {
    if is_rejected_by_provider(value) {
        return true;
    }
    let s = js_lower(value);
    let s = s.as_ref();
    let dated = finds(s, "-").any(|i| digits_end(s, i + 1) >= i + 9 && word_end(s, i + 9));
    let latest = finds(s, "-latest").any(|i| word_end(s, i + 7));
    let claude_3 = finds(s, "claude-3").any(|i| word_end(s, i + 8));
    let claude_4_01 = ["claude-opus-4-", "claude-sonnet-4-", "claude-haiku-4-"]
        .iter()
        .any(|p| {
            finds(s, p).any(|i| {
                let j = i + p.len();
                matches!(byte(s, j), Some(b'0' | b'1')) && word_end(s, j + 1)
            })
        });
    let gemini_2_0 = finds(s, "gemini-2.0").any(|i| word_end(s, i + 10));
    dated
        || latest
        || claude_3
        || claude_4_01
        || gemini_2_0
        || gpt_version(s).is_some_and(|v| v < 5.4)
}

// ---- ranking ----

/// The numbers below 100 in the id after its provider prefix (dates and parameter counts drop).
fn version_groups(value: &str) -> impl Iterator<Item = i16> + '_ {
    after_prefix(value)
        .split(|c: char| !c.is_ascii_digit())
        .filter(|run| !run.is_empty())
        .filter_map(|run| {
            let digits = run.trim_start_matches('0');
            match digits.len() {
                0 => Some(0),
                1 | 2 => digits.parse().ok(),
                _ => None,
            }
        })
}

/// ICU root collation order for ASCII: whitespace and punctuation, then digits, then letters.
/// Characters outside ASCII sort after them by code point.
fn primary_key(c: char) -> (u8, u32) {
    const PUNCTUATION: &str = "\t\n\u{b}\u{c}\r _-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$";
    if let Some(rank) = PUNCTUATION.chars().position(|p| p == c) {
        (0, u32::try_from(rank).unwrap_or(u32::MAX))
    } else if c.is_ascii_digit() {
        (1, u32::from(c))
    } else {
        (2, u32::from(c.to_ascii_lowercase()))
    }
}

/// `String.prototype.localeCompare` for model ids: the whole string by letter, then lowercase
/// before uppercase.
fn locale_cmp(a: &str, b: &str) -> Ordering {
    a.chars()
        .map(primary_key)
        .cmp(b.chars().map(primary_key))
        .then_with(|| {
            a.chars()
                .map(|c| c.is_ascii_uppercase())
                .cmp(b.chars().map(|c| c.is_ascii_uppercase()))
        })
}

/// Newest version first, ties alphabetical.
pub fn cmp_models_newest_first(a: &str, b: &str) -> Ordering {
    let (mut va, mut vb) = (version_groups(a), version_groups(b));
    loop {
        let (x, y) = (va.next(), vb.next());
        if x.is_none() && y.is_none() {
            return locale_cmp(a, b);
        }
        match y.unwrap_or(-1).cmp(&x.unwrap_or(-1)) {
            Ordering::Equal => {}
            other => return other,
        }
    }
}

/// Capability tier from the id: 2 flagship, 1 balanced, 0 small or fast.
pub fn capability_tier(value: &str) -> u8 {
    const SMALL: [&str; 9] = [
        "nano", "lite", "flash", "haiku", "oss", "spark", "hydrogen", "-8b", "-7b",
    ];
    const FLAGSHIP: [&str; 8] = [
        "opus", "pro", "max", "fable", "mythos", "ultra", "grok", "gpt-o",
    ];
    let s = bare_id(value);
    let s = s.as_ref();
    let mini = finds(s, "mini").any(|i| i == 0 || byte(s, i - 1).is_some_and(|c| !is_word(c)));
    if mini || SMALL.iter().any(|t| s.contains(t)) {
        return 0;
    }
    if gpt_version(s).is_some_and(|v| v >= 5.0) || FLAGSHIP.iter().any(|t| s.contains(t)) {
        return 2;
    }
    let gemini_flagship = finds(s, "gemini-").any(|i| {
        let start = i + 7;
        let end = digits_end(s, start);
        if end == start {
            return false;
        }
        let end = minor_end(s, end);
        has_at(s, end, "-argon") || has_at(s, end, "-neon")
    });
    if gemini_flagship { 2 } else { 1 }
}

/// Highest capability first, then newest version, then alphabetical.
pub fn cmp_models_by_level(a: &str, b: &str) -> Ordering {
    capability_tier(b)
        .cmp(&capability_tier(a))
        .then_with(|| cmp_models_newest_first(a, b))
}

/// The highest-level non-auxiliary model `accept` admits.
pub fn top_model<T: ModelValue>(models: &[T], accept: impl Fn(&str) -> bool) -> Option<&T> {
    models
        .iter()
        .filter(|m| !is_auxiliary_model(m.model_value()) && accept(m.model_value()))
        .min_by(|a, b| cmp_models_by_level(a.model_value(), b.model_value()))
}

// ---- the curated fresh-install default ----

/// What may follow the head of a [`Preference`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tail {
    /// The id stops here.
    End,
    /// An optional `.N` version, then this literal, then the end.
    Version(&'static str),
    /// An optional `.N` version, an optional `-tier` not starting with these words, the end.
    VersionTier(&'static [&'static str]),
    /// An optional `-tier` not starting with these words, the end.
    Tier(&'static [&'static str]),
}

const SMALL_TIERS: &[&str] = &["mini", "nano", "lite", "flash", "oss"];
const SMALL_AND_LUNA: &[&str] = &["mini", "nano", "lite", "flash", "oss", "luna"];

/// One entry of [`DEFAULT_MODEL_PREFERENCE`] (a TS regex).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Preference {
    head: &'static str,
    tail: Tail,
}

const fn pref(head: &'static str, tail: Tail) -> Preference {
    Preference { head, tail }
}

/// The end of a `-tier` suffix test: nothing more, or `-letters` not starting with a denied word.
fn tier_tail(s: &str, j: usize, deny: &[&str]) -> bool {
    if ends_id(s, j) {
        return true;
    }
    if byte(s, j) != Some(b'-') {
        return false;
    }
    let mut end = j + 1;
    while byte(s, end).is_some_and(|c| c.is_ascii_lowercase()) {
        end += 1;
    }
    end > j + 1 && ends_id(s, end) && !deny.iter().any(|d| has_at(s, j + 1, d))
}

impl Preference {
    /// Whether the entry matches anywhere in `bare_id` (provider stripped, lowercased).
    pub fn matches(&self, bare_id: &str) -> bool {
        let s = bare_id;
        (0..s.len()).any(|i| {
            let Some(j) = lit(s, i, self.head) else {
                return false;
            };
            match self.tail {
                Tail::End => ends_id(s, j),
                Tail::Version(t) => lit(s, minor_end(s, j), t).is_some_and(|end| ends_id(s, end)),
                Tail::VersionTier(deny) => tier_tail(s, minor_end(s, j), deny),
                Tail::Tier(deny) => tier_tail(s, j, deny),
            }
        })
    }
}

/// The one deliberate small-tier default, the Google fallback behind Gemini 4 Neon.
pub const GEMINI_DEFAULT: Preference = pref("gemini-3~8-flash", Tail::End);

/// The ids a fresh install deliberately opens on, best first (`~` is `[-.]`).
pub const DEFAULT_MODEL_PREFERENCE: [Preference; 16] = [
    pref("claude-opus-5~5", Tail::End),
    pref("claude-opus-5", Tail::End),
    pref("gpt-6", Tail::Version("-astra")),
    pref("gpt-6", Tail::Version("-sol")),
    pref("gpt-6", Tail::VersionTier(SMALL_AND_LUNA)),
    pref("gpt-6", Tail::Version("-luna")),
    pref("claude-fable-5~2", Tail::End),
    pref("claude-mythos-5~2", Tail::End),
    pref("claude-fable-5", Tail::End),
    pref("claude-sonnet-5~5", Tail::End),
    pref("claude-sonnet-5", Tail::End),
    pref("gpt-5~6", Tail::Tier(SMALL_TIERS)),
    pref("claude-opus-4~8", Tail::End),
    pref("gemini-4-neon", Tail::End),
    GEMINI_DEFAULT,
    pref("gemini-3~1-pro", Tail::Tier(SMALL_TIERS)),
];

/// The model a fresh session defaults to: the best match of the first
/// [`DEFAULT_MODEL_PREFERENCE`] entry any survivor matches, else the top survivor. Auxiliary,
/// deprecated, China-origin and RAG models never survive. `None` only when nothing survives.
pub fn preferred_default_model<T: ModelValue>(
    models: &[T],
    accept: impl Fn(&str) -> bool,
) -> Option<&T> {
    let survivors: Vec<(&T, Cow<'_, str>)> = models
        .iter()
        .filter(|m| {
            let value = m.model_value();
            let folded = fold(value);
            let barred = folded == "rag"
                || folded.ends_with("/rag")
                || is_auxiliary_model(value)
                || is_deprecated_model(value)
                || is_china_model(value);
            !barred && accept(value)
        })
        .map(|m| (m, bare_id(m.model_value())))
        .collect();
    let level = |a: &&(&T, Cow<'_, str>), b: &&(&T, Cow<'_, str>)| {
        cmp_models_by_level(a.0.model_value(), b.0.model_value())
    };
    DEFAULT_MODEL_PREFERENCE
        .iter()
        .find_map(|pat| {
            survivors
                .iter()
                .filter(|(m, bare)| {
                    pat.matches(bare)
                        && (*pat == GEMINI_DEFAULT || capability_tier(m.model_value()) != 0)
                })
                .min_by(level)
        })
        .or_else(|| survivors.iter().min_by(level))
        .map(|(m, _)| *m)
}

/// A pay-as-you-go API-credit model (the Fable and Mythos families).
pub fn is_api_only_model(value: &str) -> bool {
    let s = bare_id(value);
    let s = s.as_ref();
    ["claude-fable", "claude-mythos"]
        .iter()
        .any(|p| finds(s, p).any(|i| byte(s, i + p.len()).is_none_or(|c| !c.is_ascii_lowercase())))
}

/// Gov models first, each group highest level first.
pub fn sort_gov_first_by_level(models: &[ModelOption]) -> Vec<&ModelOption> {
    let mut out: Vec<&ModelOption> = models.iter().collect();
    out.sort_by(|a, b| {
        is_gov_model(&b.value)
            .cmp(&is_gov_model(&a.value))
            .then_with(|| cmp_models_by_level(&a.value, &b.value))
    });
    out
}

/// The models whose id or name contains `query`, ignoring case (a blank query keeps all).
pub fn filter_models<'a>(models: &'a [ModelOption], query: &str) -> Vec<&'a ModelOption> {
    let q = js_lower(js_trim(query));
    models
        .iter()
        .filter(|m| {
            q.is_empty()
                || js_lower(&m.name).contains(q.as_ref())
                || js_lower(&m.value).contains(q.as_ref())
        })
        .collect()
}

/// The non-empty families with their models in input order. Families named in `order` come
/// first in that order; the rest keep their default position.
pub fn group_by_family<'a>(
    models: &'a [ModelOption],
    order: Option<&[&str]>,
) -> Vec<(ModelFamily, Vec<&'a ModelOption>)> {
    let mut groups: Vec<(ModelFamily, Vec<&ModelOption>)> = MODEL_FAMILIES
        .into_iter()
        .chain([OTHER_FAMILY])
        .map(|f| (f, Vec::new()))
        .collect();
    for m in models {
        let id = family_of(&m.value).id;
        if let Some((_, members)) = groups.iter_mut().find(|(f, _)| f.id == id) {
            members.push(m);
        }
    }
    groups.retain(|(_, members)| !members.is_empty());
    if let Some(order) = order {
        // Stable: unlisted families share the last rank and keep their default order.
        groups.sort_by_key(|(f, _)| {
            order
                .iter()
                .position(|id| *id == f.id)
                .unwrap_or(order.len())
        });
    }
    groups
}

// ---- the "no response" card ----

/// A label for the provider behind a model id.
pub fn provider_label_of(value: &str) -> &'static str {
    if is_gov_model(value) {
        return "AskSage (gov gateway)";
    }
    let v = js_lower(value);
    let v = v.as_ref();
    let o_series = finds(v, "o").any(|i| {
        (i == 0 || matches!(byte(v, i - 1), Some(b'-' | b'/')))
            && byte(v, i + 1).is_some_and(|c| c.is_ascii_digit())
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

/// What the restart hint reads (the input object of `noResponseRestartHint`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "plain record mirrored from the TS object"
)]
pub struct RestartInput {
    /// A cloud provider is connected.
    pub cloud_connected: bool,
    /// Its models are listed.
    pub cloud_models_listed: bool,
    /// The failed model is local.
    pub failed_is_local: bool,
}

/// The restart hint on the "no response" card (TS `RestartHint`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "plain record mirrored from the TS interface"
)]
pub struct RestartHint {
    /// Refreshing providers is the likeliest fix.
    pub strong: bool,
    /// The card text.
    pub text: &'static str,
}

/// The restart hint for the given provider state.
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

/// Fallbacks for a model that returned nothing (TS `FallbackRecs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "plain record mirrored from the TS interface"
)]
pub struct FallbackRecs<'a> {
    /// The highest-level sibling in the failed model's family.
    pub same_family: Option<&'a ModelOption>,
    /// The best model of another family, Claude first.
    pub other_provider: Option<&'a ModelOption>,
}

/// Recommends fallbacks for `failed` from the accessible `models`, matching its gov routing.
/// A non-deprecated candidate is preferred; a deprecated one is offered only when alone.
pub fn recommend_fallbacks<'a>(failed: &str, models: &'a [ModelOption]) -> FallbackRecs<'a> {
    let family = family_of(failed).id;
    let gov = is_gov_model(failed);
    let pool = models.iter().filter(|m| {
        m.value != failed && is_gov_model(&m.value) == gov && !is_auxiliary_model(&m.value)
    });
    let (mut same, mut cross): (Vec<&ModelOption>, Vec<&ModelOption>) =
        pool.partition(|m| family_of(&m.value).id == family);
    let not_claude = |m: &ModelOption| family_of(&m.value).id != "claude";
    same.sort_by(|a, b| cmp_models_by_level(&a.value, &b.value));
    cross.sort_by(|a, b| {
        not_claude(a)
            .cmp(&not_claude(b))
            .then_with(|| cmp_models_by_level(&a.value, &b.value))
    });
    let fresh = |list: &[&'a ModelOption]| {
        list.iter()
            .find(|m| !is_deprecated_model(&m.value))
            .or_else(|| list.first())
            .copied()
    };
    FallbackRecs {
        same_family: fresh(&same),
        other_provider: fresh(&cross),
    }
}
