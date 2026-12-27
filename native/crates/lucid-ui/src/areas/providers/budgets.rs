// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Subscription budgets on a provider card (`app.ts` `providerQuotaBody`, `cachedBudgetRow`,
//! `budget_gate.ts`). The rows are omp's cached usage reports (`/api/memory` `budgets`); an
//! unknown value is written as unknown, never as zero.

use egui::Ui;
use lucid_ui_kit::look::look;
use lucid_ui_kit::parts::NoteTone;
use lucid_ui_kit::parts::form::{Span, note_with, rich};
use lucid_ui_kit::widgets::format::age_str;
use serde_json::Value;

/// One cached usage report.
#[derive(Debug, Clone, PartialEq)]
pub struct Budget {
    /// What omp calls the window, e.g. "Claude 5 Hour".
    pub label: String,
    /// Share used, 0 to 1; `None` when unreadable.
    pub used: Option<f64>,
    /// Reset time, epoch milliseconds.
    pub resets_at: Option<f64>,
    /// The report's status word.
    pub status: String,
}

/// The `budgets` of a `/api/memory` reply; `None` when the reply holds no list.
pub fn budgets_of(data: &Value) -> Option<Vec<Budget>> {
    let rows = data.get("budgets")?.as_array()?;
    Some(
        rows.iter()
            .map(|b| {
                let text = |k: &str| {
                    b.get(k)
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned()
                };
                let num = |k: &str| b.get(k).and_then(Value::as_f64);
                Budget {
                    label: text("label"),
                    used: num("used").filter(|u| (0.0..=1.0).contains(u)),
                    resets_at: num("resetsAt").filter(|t| *t > 0.0 && *t <= 8.64e15),
                    status: text("status"),
                }
            })
            .collect(),
    )
}

/// `providerBudgetRows`: the reports whose label names this provider.
pub fn rows_for<'a>(rows: &'a [Budget], provider: &str) -> Vec<&'a Budget> {
    let aliases: &[&str] = match provider {
        "anthropic" => &["claude", "anthropic"],
        "openai" => &["openai", "codex", "gpt"],
        "google" => &["google", "gemini"],
        "xai" => &["xai", "grok"],
        "github-copilot" => &["github copilot", "copilot"],
        _ => &[],
    };
    let own = [provider];
    let aliases = if aliases.is_empty() {
        &own[..]
    } else {
        aliases
    };
    rows.iter()
        .filter(|b| {
            let label = b.label.to_lowercase();
            aliases.iter().any(|a| {
                label.strip_prefix(a).is_some_and(|rest| {
                    rest.chars()
                        .next()
                        .is_none_or(|c| c.is_whitespace() || matches!(c, ':' | '/' | '-'))
                })
            })
        })
        .collect()
}

/// The three lines under a report's label (`cachedBudgetRow`).
pub fn row_lines(b: &Budget, now_ms: f64) -> [String; 3] {
    let percent = |x: f64| format!("{:.0}%", (x * 100.0).round());
    // A passed reset is not proof of a replenished allowance.
    let expired = b.resets_at.is_some_and(|t| t <= now_ms);
    let used = b.used.map_or_else(|| "unknown".to_owned(), percent);
    let remaining = b.used.filter(|_| !expired).map_or_else(
        || "unknown".to_owned(),
        |u| format!("about {}", percent(1.0 - u)),
    );
    let reset = b.resets_at.map_or_else(
        || "unknown".to_owned(),
        |t| {
            let tail = if expired {
                "passed; replenishment not confirmed".to_owned()
            } else {
                age_str(Some(t), now_ms)
            };
            format!("{} ({tail})", local_time(t))
        },
    );
    let status = if b.status.is_empty() {
        "unknown"
    } else {
        &b.status
    };
    [
        format!("Cached used: {used} \u{b7} Estimated remaining: {remaining}"),
        format!("Status: {status}"),
        format!("Reported reset: {reset}"),
    ]
}

/// `toLocaleString` in the system's zone, US order.
fn local_time(ms: f64) -> String {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "bounded by budgets_of"
    )]
    let ms = ms as i64;
    jiff::Timestamp::from_millisecond(ms).map_or_else(
        |_| "unknown".to_owned(),
        |t| {
            t.to_zoned(jiff::tz::TimeZone::system())
                .strftime("%-m/%-d/%Y, %-I:%M:%S %p")
                .to_string()
        },
    )
}

/// The reports, or that they could not be read.
pub(super) type Reports = Result<Vec<Budget>, ()>;

/// Said when a provider has no report.
pub const NO_REPORT: &str = "Subscription used, remaining, status and reset: unknown. No matching usage report is available; this does not mean zero usage or unlimited quota.";
/// Said when the reports could not be read.
pub const UNREAD: &str = "Subscription used, remaining, status and reset: unknown. The cached usage reports could not be read.";

/// `.set-note` whose lines follow each other without a gap.
fn lines_note(ui: &mut Ui, icon: &str, head: &[Span<'_>], lines: &[&str]) {
    note_with(ui, NoteTone::Plain, icon, head, |ui| {
        let note = &look(ui.ctx()).note;
        ui.add_space(-6.0);
        ui.spacing_mut().item_spacing.y = 0.0;
        for line in lines {
            rich(ui, &[Span::T(line)], note.text, note.rest.text);
        }
    });
}

/// `cachedBudgetRow`: one report.
pub(crate) fn cached_row(ui: &mut Ui, b: &Budget, now_ms: f64) {
    let lines = row_lines(b, now_ms);
    lines_note(
        ui,
        "",
        &[Span::B(&b.label)],
        &lines.each_ref().map(String::as_str),
    );
}

/// The block on a sign-in capable card. `reports` is `None` while loading.
pub(super) fn quota_body(
    ui: &mut Ui,
    provider: &str,
    (oauth_active, key_set): (bool, bool),
    reports: Option<&Reports>,
    now_ms: f64,
) {
    let mut lines = vec![if oauth_active {
        "OAuth is connected, but this does not identify your plan or guarantee remaining allowance."
    } else {
        "OAuth is not connected. Any cached report below may belong to an earlier connection."
    }];
    if key_set {
        lines.push("An API key is also configured. These subscription reports do not measure API spending or establish which credential a request used.");
    }
    lines.push("Cached reports only: the source supplies no sample timestamp or account identity. Freshness and the current account cannot be verified. Refreshing LUCID can return the same cached values; the provider's usage page is authoritative.");
    lines_note(
        ui,
        "info",
        &[
            Span::B("Subscription plan: unknown"),
            Span::T(" (not reported to LUCID)."),
        ],
        &lines,
    );
    match reports {
        None => {
            lines_note(ui, "", &[Span::T("Reading usage reports\u{2026}")], &[]);
        }
        Some(Err(())) => lines_note(ui, "", &[Span::T(UNREAD)], &[]),
        Some(Ok(rows)) => {
            let mine = rows_for(rows, provider);
            if mine.is_empty() {
                lines_note(ui, "", &[Span::T(NO_REPORT)], &[]);
            }
            for b in mine {
                cached_row(ui, b, now_ms);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_and_passed_values_never_read_as_numbers() {
        let data = serde_json::json!({ "budgets": [
            { "label": "Claude 5 Hour", "used": 0.25, "resetsAt": 10_000_000_000_000.0_f64, "status": "ok" },
            { "label": "claude-week", "used": 7, "resetsAt": null },
            { "label": "Claudette", "used": 0.1, "resetsAt": 1 },
        ] });
        let rows = budgets_of(&data).unwrap();
        let mine = rows_for(&rows, "anthropic");
        assert_eq!(mine.len(), 2, "Claudette is another provider");
        assert_eq!(
            row_lines(mine[0], 0.0)[0],
            "Cached used: 25% \u{b7} Estimated remaining: about 75%"
        );
        assert_eq!(
            row_lines(mine[1], 0.0)[0],
            "Cached used: unknown \u{b7} Estimated remaining: unknown"
        );
        assert_eq!(row_lines(mine[1], 0.0)[1], "Status: unknown");
        let past = row_lines(mine[0], 2e13);
        assert!(past[0].ends_with("remaining: unknown"));
        assert!(
            past[2].ends_with("(passed; replenishment not confirmed)"),
            "{}",
            past[2]
        );
        assert!(budgets_of(&serde_json::json!({})).is_none());
    }
}
