// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use std::io;
use std::path::Path;

pub const GEMINI_HEAVY_MODEL: &str = "google/gemini-4-argon";
pub const GEMINI_HEAVY_ROLES: [&str; 3] = ["slow", "plan", "task"];

pub struct HeavyRoleInput<'a> {
    pub chat_model: &'a str,
    pub locked: bool,
    pub allowed: &'a dyn Fn(&str) -> bool,
}

pub fn heavy_role_model(i: &HeavyRoleInput) -> Option<&'static str> {
    if i.locked || !has_google_gemini_prefix(i.chat_model) || !(i.allowed)(GEMINI_HEAVY_MODEL) {
        return None;
    }
    Some(GEMINI_HEAVY_MODEL)
}

/// \`/^google\\/gemini-/i\` (ASCII case folding, as JS does without the u flag).
fn has_google_gemini_prefix(s: &str) -> bool {
    const P: &str = "google/gemini-";
    s.len() >= P.len() && s.as_bytes()[..P.len()].eq_ignore_ascii_case(P.as_bytes())
}

pub fn model_roles_overlay_yaml(heavy: Option<&str>) -> String {
    let head = "# Written by LUCID at every omp spawn (P-MODEL.8). Do not edit: the session's chat model decides it.\n";
    let Some(heavy) = heavy.filter(|h| !h.is_empty()) else {
        return format!("{head}{{}}\n");
    };
    let quoted = serde_json::to_string(heavy).expect("string serializes");
    let roles: String = GEMINI_HEAVY_ROLES
        .iter()
        .map(|r| format!("  {r}: {quoted}\n"))
        .collect();
    let chains: String = GEMINI_HEAVY_ROLES
        .iter()
        .map(|r| format!("    {r}: [\"@default\"]\n"))
        .collect();
    format!("{head}modelRoles:\n{roles}retry:\n  fallbackChains:\n{chains}")
}

pub fn write_model_roles_overlay(path: &Path, heavy: Option<&str>) -> io::Result<()> {
    std::fs::write(path, model_roles_overlay_yaml(heavy))
}
