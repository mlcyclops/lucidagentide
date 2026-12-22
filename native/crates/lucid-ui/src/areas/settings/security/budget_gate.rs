// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/renderer/budget_gate.ts`: which provider governs the current model, and
//! whether the status-bar budget pill shows (API-key providers only; OAuth windows read wrong).

/// A provider-auth row (`ProviderAuthLike`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderAuth {
    /// Provider id.
    pub id: String,
    /// An API key is set.
    pub key_set: bool,
}

/// The auth groups, searched in order.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AuthGroups {
    /// Gateways.
    pub gateway: Vec<ProviderAuth>,
    /// Major providers.
    pub majors: Vec<ProviderAuth>,
    /// The rest.
    pub others: Vec<ProviderAuth>,
}

/// `\bo[0-9]` in `m`.
fn o_word_digit(m: &str) -> bool {
    let h = m.as_bytes();
    h.iter().enumerate().any(|(i, c)| {
        *c == b'o'
            && h.get(i + 1).is_some_and(u8::is_ascii_digit)
            && (i == 0 || !(h[i - 1].is_ascii_alphanumeric() || h[i - 1] == b'_'))
    })
}

/// Provider keywords for a model id.
pub fn provider_keywords(model: &str) -> Vec<String> {
    let m = model.to_lowercase();
    let kw: &[&str] = if m.contains("claude") || m.contains("anthropic") {
        &["claude", "anthropic"]
    } else if m.contains("gpt") || m.contains("openai") || o_word_digit(&m) {
        &["openai", "gpt"]
    } else if m.contains("gemini") || m.contains("google") {
        &["gemini", "google"]
    } else if m.contains("grok") || m.contains("xai") {
        &["grok", "xai"]
    } else if m.contains("deepseek") {
        &["deepseek"]
    } else {
        return vec![m.split(['-', '/']).next().unwrap_or(&m).to_owned()];
    };
    kw.iter().map(|s| (*s).to_owned()).collect()
}

/// The auth row that governs `model`: an exact provider prefix wins, then a keyword match.
pub fn provider_for_model<'a>(
    auth: Option<&'a AuthGroups>,
    model: &str,
) -> Option<&'a ProviderAuth> {
    let auth = auth?;
    let all = || auth.gateway.iter().chain(&auth.majors).chain(&auth.others);
    if let Some(slash) = model.find('/').filter(|s| *s > 0) {
        let prefix = model[..slash].to_lowercase();
        if let Some(p) = all().find(|p| p.id.to_lowercase() == prefix) {
            return Some(p);
        }
    }
    let kws = provider_keywords(model);
    all().find(|p| {
        let id = p.id.to_lowercase();
        kws.iter()
            .any(|k| id.contains(k.as_str()) || k.contains(id.as_str()))
    })
}

/// Whether the model's provider uses an API key. Unknown reads true (never hide on a guess).
pub fn provider_has_api_key(auth: Option<&AuthGroups>, model: &str) -> bool {
    auth.is_none_or(|_| provider_for_model(auth, model).is_none_or(|p| p.key_set))
}

/// The budget rows whose label names `provider_id` (an alias, alone or followed by a separator).
pub fn provider_budget_rows<'a>(labels: &[&'a str], provider_id: &str) -> Vec<&'a str> {
    let aliases: &[&str] = match provider_id {
        "anthropic" => &["claude", "anthropic"],
        "openai" => &["openai", "codex", "gpt"],
        "google" => &["google", "gemini"],
        "xai" => &["xai", "grok"],
        "github-copilot" => &["github copilot", "copilot"],
        _ => &[],
    };
    let own = [provider_id];
    let aliases = if aliases.is_empty() {
        &own[..]
    } else {
        aliases
    };
    labels
        .iter()
        .copied()
        .filter(|row| {
            let label = row.to_lowercase();
            aliases.iter().any(|a| {
                label == *a
                    || (label.starts_with(a)
                        && label[a.len()..]
                            .chars()
                            .next()
                            .is_some_and(|c| c.is_whitespace() || c == ':' || c == '/' || c == '-'))
            })
        })
        .collect()
}

/// One budget window's state.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BudgetWindow {
    /// Percent left, when known and not expired.
    pub remaining_percent: Option<f64>,
    /// A sane reset time.
    pub resets_at: Option<f64>,
    /// The reset passed (not proof of a refill).
    pub expired: bool,
}

/// A window's state at `now`.
pub fn budget_window_state(used: f64, resets_at: Option<f64>, now: f64) -> BudgetWindow {
    let resets_at = resets_at.filter(|r| r.is_finite() && *r > 0.0 && *r <= 8.64e15);
    let expired = resets_at.is_some_and(|r| r <= now);
    BudgetWindow {
        remaining_percent: (!expired && used.is_finite() && (0.0..=1.0).contains(&used))
            .then(|| super::js_round((1.0 - used) * 100.0)),
        resets_at,
        expired,
    }
}
