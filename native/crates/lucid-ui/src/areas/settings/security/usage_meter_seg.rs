// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The pure wording of `desktop/renderer/usage_meter_seg.ts` (P-USAGE.1, ADR-0790): the usage
//! segment's level and auth words and the popover headline. The figures themselves come from
//! `desktop/usage_meter.ts`, which is not part of this port.

/// A provider's level (`UsageLevel`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum UsageLevel {
    /// Below 80%.
    Ok,
    /// Near the limit.
    Warn,
    /// At the limit.
    Limit,
    /// Not reported.
    Unknown,
}

/// The level in words.
pub fn level_text(l: UsageLevel) -> &'static str {
    match l {
        UsageLevel::Ok => "Below 80%",
        UsageLevel::Warn => "Near limit",
        UsageLevel::Limit => "At limit",
        UsageLevel::Unknown => "Not reported",
    }
}

/// The auth kind in words (`subscription` or `api-key`).
pub fn auth_text(auth: &str) -> &'static str {
    if auth == "api-key" {
        "API key"
    } else {
        "Subscription"
    }
}

/// A provider as the headline sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageProvider {
    /// Display name.
    pub name: String,
    /// Level.
    pub level: UsageLevel,
    /// The judging window, "5-hour 82%", when reported.
    pub peak: Option<(String, u32)>,
}

/// "5-hour 82%" or "not reported".
pub fn peak_words(p: &UsageProvider) -> String {
    p.peak.as_ref().map_or_else(
        || "not reported".to_owned(),
        |(l, pct)| format!("{l} {pct}%"),
    )
}

/// One sentence on the worst provider.
pub fn headline(providers: &[UsageProvider], level: UsageLevel) -> String {
    let Some(worst) = providers
        .iter()
        .find(|p| p.level == level)
        .or_else(|| providers.first())
    else {
        return "No provider has reported usage yet.".to_owned();
    };
    match level {
        UsageLevel::Limit => format!(
            "{} reports a limit reached ({}). New turns on it may wait until the reset.",
            worst.name,
            peak_words(worst)
        ),
        UsageLevel::Warn => format!("{} is near its limit ({}).", worst.name, peak_words(worst)),
        UsageLevel::Ok => "Every reported window is below 80%.".to_owned(),
        UsageLevel::Unknown => {
            "No current figure is reported. A window whose reset passed may have refilled."
                .to_owned()
        }
    }
}
