// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/judgment_policy.ts`: judgment-backend policy.

use crate::jsutil::json_quote;
use std::io::Write;
use std::path::Path;

/// Which backend judges tool calls (closed TS union `JudgmentProvider`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
pub enum JudgmentProvider {
    /// No judge.
    None,
    /// Typesafe JEV when a key is set, else local/chat models.
    Auto,
    /// Always Typesafe JEV first.
    Typesafe,
    /// LLM judges only.
    Llm,
}

/// Every provider, in TS declaration order.
pub const JUDGMENT_PROVIDERS: [JudgmentProvider; 4] = [
    JudgmentProvider::None,
    JudgmentProvider::Auto,
    JudgmentProvider::Typesafe,
    JudgmentProvider::Llm,
];
/// Provider used when the stored value is missing or invalid.
pub const DEFAULT_JUDGMENT_PROVIDER: JudgmentProvider = JudgmentProvider::None;
/// Model selector for the Typesafe JEV judge.
pub const JEV_SELECTOR: &str = "typesafe/jev-latest";
/// Placeholder selector written when the judge chain is empty.
pub const NO_JUDGE_SELECTOR: &str = "lucid-none/none";

impl JudgmentProvider {
    /// Wire string of this provider.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Auto => "auto",
            Self::Typesafe => "typesafe",
            Self::Llm => "llm",
        }
    }
}

impl std::str::FromStr for JudgmentProvider {
    type Err = ();
    fn from_str(s: &str) -> Result<Self, ()> {
        JUDGMENT_PROVIDERS
            .into_iter()
            .find(|p| p.as_str() == s)
            .ok_or(())
    }
}

/// Untrusted value (None = non-string) to the closed set; anything else is the default.
pub fn parse_judgment_provider(v: Option<&str>) -> JudgmentProvider {
    match v.and_then(|s| s.parse().ok()) {
        Some(p) if p != JudgmentProvider::None => p,
        _ => DEFAULT_JUDGMENT_PROVIDER,
    }
}

/// Stored provider plus the effective one after the lockdown clamp.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedJudgmentProvider {
    /// Parsed stored value.
    pub stored: JudgmentProvider,
    /// Provider actually used.
    pub effective: JudgmentProvider,
    /// True when lockdown changed `stored` to `effective`.
    pub clamped: bool,
    /// Whether lockdown is on.
    pub locked: bool,
}

/// Resolves the stored provider; under lockdown any non-`None` choice becomes `Llm`.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "signature mirrors TS resolveJudgmentProvider"
)]
pub fn resolve_judgment_provider(stored: Option<&str>, locked: bool) -> ResolvedJudgmentProvider {
    let s = parse_judgment_provider(stored);
    if locked && s != JudgmentProvider::None {
        return ResolvedJudgmentProvider {
            stored: s,
            effective: JudgmentProvider::Llm,
            clamped: s != JudgmentProvider::Llm,
            locked: true,
        };
    }
    ResolvedJudgmentProvider {
        stored: s,
        effective: s,
        clamped: false,
        locked,
    }
}

/// True when the Typesafe JEV judge is in the chain.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "signature mirrors TS jevActive"
)]
pub fn jev_active(effective: JudgmentProvider, key_set: bool) -> bool {
    effective == JudgmentProvider::Typesafe || (effective == JudgmentProvider::Auto && key_set)
}

/// Inputs for [`judge_chain`].
#[derive(Debug, Clone)]
pub struct JudgeChainInput {
    /// Effective provider.
    pub effective: JudgmentProvider,
    /// Whether a Typesafe key is set.
    pub key_set: bool,
    /// Local judge model selectors, in priority order.
    pub locals: Vec<String>,
    /// Current chat model selector.
    pub chat_model: String,
}

/// Ordered, deduplicated judge model selectors.
pub fn judge_chain(i: &JudgeChainInput) -> Vec<String> {
    if i.effective == JudgmentProvider::None {
        return Vec::new();
    }
    let mut out: Vec<String> = Vec::new();
    if i.effective == JudgmentProvider::Typesafe
        || (i.effective == JudgmentProvider::Auto && i.key_set)
    {
        out.push(JEV_SELECTOR.to_string());
    }
    for l in &i.locals {
        if !l.is_empty() && !out.contains(l) {
            out.push(l.clone());
        }
    }
    if !i.chat_model.is_empty() && !out.contains(&i.chat_model) {
        out.push(i.chat_model.clone());
    }
    out
}

/// YAML overlay setting the omp `judge` role and its fallback chain.
pub fn judgment_overlay_yaml(chain: &[String]) -> String {
    let first = chain.first().map_or(NO_JUDGE_SELECTOR, String::as_str);
    let rest: Vec<String> = chain.iter().skip(1).map(|s| json_quote(s)).collect();
    format!(
        "# Written by LUCID at every omp spawn (P-JEV.5). Do not edit: Settings > Judgment owns this value.\nmodelRoles:\n  judge: {}\nretry:\n  fallbackChains:\n    judge: [{}]\n",
        json_quote(first),
        rest.join(", ")
    )
}

/// Writes [`judgment_overlay_yaml`] to `path`.
///
/// # Errors
/// Returns the I/O error if the file cannot be created or written.
pub fn write_judgment_overlay(path: &Path, chain: &[String]) -> std::io::Result<()> {
    let mut f = std::fs::File::create(path)?;
    f.write_all(judgment_overlay_yaml(chain).as_bytes())
}
