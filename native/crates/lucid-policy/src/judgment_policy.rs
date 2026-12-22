// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of desktop/judgment_policy.ts: judgment-backend policy.

use crate::jsutil::json_quote;
use std::io::Write;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JudgmentProvider {
    None,
    Auto,
    Typesafe,
    Llm,
}

pub const JUDGMENT_PROVIDERS: [JudgmentProvider; 4] = [
    JudgmentProvider::None,
    JudgmentProvider::Auto,
    JudgmentProvider::Typesafe,
    JudgmentProvider::Llm,
];
pub const DEFAULT_JUDGMENT_PROVIDER: JudgmentProvider = JudgmentProvider::None;
pub const JEV_SELECTOR: &str = "typesafe/jev-latest";
pub const NO_JUDGE_SELECTOR: &str = "lucid-none/none";

impl JudgmentProvider {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedJudgmentProvider {
    pub stored: JudgmentProvider,
    pub effective: JudgmentProvider,
    pub clamped: bool,
    pub locked: bool,
}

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

pub fn jev_active(effective: JudgmentProvider, key_set: bool) -> bool {
    effective == JudgmentProvider::Typesafe || (effective == JudgmentProvider::Auto && key_set)
}

#[derive(Debug, Clone)]
pub struct JudgeChainInput {
    pub effective: JudgmentProvider,
    pub key_set: bool,
    pub locals: Vec<String>,
    pub chat_model: String,
}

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

pub fn judgment_overlay_yaml(chain: &[String]) -> String {
    let first = chain
        .first()
        .map(String::as_str)
        .unwrap_or(NO_JUDGE_SELECTOR);
    let rest: Vec<String> = chain.iter().skip(1).map(|s| json_quote(s)).collect();
    format!(
        "# Written by LUCID at every omp spawn (P-JEV.5). Do not edit: Settings > Judgment owns this value.\nmodelRoles:\n  judge: {}\nretry:\n  fallbackChains:\n    judge: [{}]\n",
        json_quote(first),
        rest.join(", ")
    )
}

pub fn write_judgment_overlay(path: &Path, chain: &[String]) -> std::io::Result<()> {
    let mut f = std::fs::File::create(path)?;
    f.write_all(judgment_overlay_yaml(chain).as_bytes())
}
