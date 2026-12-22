// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use std::fmt::Write as _;
use std::io;
use std::path::Path;

/// Model the heavy roles move to when the chat model is a Google Gemini.
pub const GEMINI_HEAVY_MODEL: &str = "google/gemini-4-argon";
/// omp model roles that use [`GEMINI_HEAVY_MODEL`].
pub const GEMINI_HEAVY_ROLES: [&str; 3] = ["slow", "plan", "task"];

/// Inputs to [`heavy_role_model`].
pub struct HeavyRoleInput<'a> {
    /// The session's chat model id.
    pub chat_model: &'a str,
    /// True when the model choice is locked by policy.
    pub locked: bool,
    /// Whether a model id is allowed.
    pub allowed: &'a dyn Fn(&str) -> bool,
}

impl std::fmt::Debug for HeavyRoleInput<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HeavyRoleInput")
            .field("chat_model", &self.chat_model)
            .field("locked", &self.locked)
            .finish_non_exhaustive()
    }
}

/// [`GEMINI_HEAVY_MODEL`] for an unlocked `google/gemini-*` chat model when it is allowed, else `None`.
pub fn heavy_role_model(i: &HeavyRoleInput<'_>) -> Option<&'static str> {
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

/// The omp config overlay YAML: `{}` without a heavy model, else the heavy roles plus their `@default` fallback chains.
///
/// # Panics
///
/// Never: JSON-encoding a string cannot fail.
pub fn model_roles_overlay_yaml(heavy: Option<&str>) -> String {
    let head = "# Written by LUCID at every omp spawn (P-MODEL.8). Do not edit: the session's chat model decides it.\n";
    let Some(heavy) = heavy.filter(|h| !h.is_empty()) else {
        return format!("{head}{{}}\n");
    };
    let quoted = serde_json::to_string(heavy).expect("string serializes");
    let mut roles = String::new();
    let mut chains = String::new();
    for r in GEMINI_HEAVY_ROLES {
        // Writing to a String cannot fail.
        writeln!(roles, "  {r}: {quoted}").expect("writing to a String cannot fail");
        writeln!(chains, "    {r}: [\"@default\"]").expect("writing to a String cannot fail");
    }
    format!("{head}modelRoles:\n{roles}retry:\n  fallbackChains:\n{chains}")
}

/// Writes [`model_roles_overlay_yaml`] to `path`.
///
/// # Errors
///
/// Any I/O error from writing the file.
pub fn write_model_roles_overlay(path: &Path, heavy: Option<&str>) -> io::Result<()> {
    std::fs::write(path, model_roles_overlay_yaml(heavy))
}
