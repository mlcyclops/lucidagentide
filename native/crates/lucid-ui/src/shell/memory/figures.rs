// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The figures of the Memory panel as text, worked out as `memoryHtml`, `ledgerSplit` and
//! `aiLocBody` (app.ts) and `spark` (dom.ts) do. A figure the engine did not send reads
//! [`UNKNOWN`], never zero.

use egui::{Pos2, Vec2, pos2};
use lucid_ui_kit::widgets::format::{fmt_num, fmt_usd, pct};
use serde_json::{Value, json};

use crate::areas::providers::picker::clean_model_name;

/// Stands for a figure the reply does not hold.
pub(super) const UNKNOWN: &str = "?";

fn or_unknown(n: Option<f64>, text: impl FnOnce(f64) -> String) -> String {
    n.map_or_else(|| UNKNOWN.to_owned(), text)
}

pub(super) fn num(v: &Value, key: &str) -> Option<f64> {
    v.get(key).and_then(Value::as_f64)
}

/// `fmtNum`.
pub(super) fn short(n: Option<f64>) -> String {
    or_unknown(n, fmt_num)
}

/// The number as JavaScript writes it into a template.
pub(super) fn plain(n: Option<f64>) -> String {
    or_unknown(n, |n| n.to_string())
}

/// `fmtUSD`.
pub(super) fn usd(n: Option<f64>) -> String {
    or_unknown(n, fmt_usd)
}

pub(super) fn percent(share: Option<f64>) -> String {
    or_unknown(share, |s| format!("{}%", pct(s)))
}

/// `part / whole`; unknown without a whole to compare with.
pub(super) fn share(part: Option<f64>, whole: Option<f64>) -> Option<f64> {
    Some(part? / whole.filter(|w| *w > 0.0)?)
}

/// `3 models`, `1 model`.
pub(super) fn counted(n: &str, word: &str) -> String {
    let plural = if n == "1" { "" } else { "s" };
    format!("{n} {word}{plural}")
}

/// `prettyModel`: the id without its `anthropic/`.
pub(in crate::shell) fn pretty_model(id: &str) -> &str {
    id.strip_prefix("anthropic/").unwrap_or(id)
}

/// How much of the full price the cache saved: `savings / (cost + savings)`.
pub(super) fn saved_share(totals: &Value) -> Option<f64> {
    let (cost, savings) = (num(totals, "cost")?, num(totals, "savings")?);
    let full = cost + savings;
    Some(if full > 0.0 { savings / full } else { 0.0 })
}

/// The last line of the ledger card, and what the local models cost when they cost anything.
pub(super) fn ledger_foot(ledger: &Value, models: usize) -> (String, Option<String>) {
    let totals = &ledger["totals"];
    let local = num(&ledger["bySource"]["local"], "cost");
    let local = match local {
        Some(cost) if cost <= 0.0 => None,
        cost => Some(format!("local {}", usd(cost))),
    };
    let tail = if local.is_some() {
        ""
    } else {
        "all provider/subscription"
    };
    let text = format!(
        "{} tokens \u{b7} {} turns \u{b7} {models} models \u{b7} {} sessions \u{b7} {tail}",
        short(num(totals, "tokens")),
        plain(num(totals, "turns")),
        plain(num(totals, "sessions")),
    );
    (text, local)
}

/// `toRow`: one model of the ledger. It is named by its id, route included, and not as in the
/// model list: there one model over two providers has one name.
pub(super) fn ledger_row(model: &Value) -> Value {
    let id = model.get("model").and_then(Value::as_str);
    let saved = match num(model, "savings") {
        Some(s) if s <= 0.0 => "-".to_owned(),
        s => usd(s),
    };
    json!({
        "model": id.map_or(UNKNOWN, |id| clean_model_name(pretty_model(id))),
        "turns": plain(num(model, "turns")),
        "tokens": short(num(&model["tokens"], "total")),
        "cost": usd(num(&model["cost"], "total")),
        "saved": saved,
        "cache": percent(num(model, "cacheHitRate")),
    })
}

/// The lines the AI wrote, as far as the reply says.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum AiLoc<'a> {
    /// Nothing recorded yet.
    Nothing,
    /// The reply does not say.
    Unknown,
    Recorded(&'a Value),
}

/// `aiLocHasData`.
pub(super) fn ai_loc(snapshot: &Value) -> AiLoc<'_> {
    match snapshot.get("aiLoc") {
        Some(Value::Null) => AiLoc::Nothing,
        Some(a) => match num(&a["totals"], "edits") {
            Some(edits) if edits > 0.0 => AiLoc::Recorded(a),
            Some(_) => AiLoc::Nothing,
            None => AiLoc::Unknown,
        },
        None => AiLoc::Unknown,
    }
}

/// `+1.2k`.
pub(super) fn added(v: &Value, key: &str) -> String {
    format!("+{}", short(num(v, key)))
}

/// `\u{2212}300`, with a real minus sign.
pub(super) fn removed(v: &Value, key: &str) -> String {
    format!("\u{2212}{}", short(num(v, key)))
}

/// A row of the per-model table, named `label`.
pub(super) fn loc_model_row(row: &Value, label: &str) -> Value {
    json!({
        "model": label,
        "added": added(row, "added"),
        "removed": removed(row, "removed"),
        "edits": short(num(row, "edits")),
    })
}

/// The folder's own name.
fn base(path: &str) -> &str {
    path.rsplit(['/', '\\'])
        .find(|part| !part.is_empty())
        .unwrap_or(path)
}

/// A row of the "by repo, identity" table, its model named `label`.
pub(super) fn loc_repo_row(row: &Value, label: &str) -> Value {
    let text = |key: &str| row.get(key).and_then(Value::as_str).unwrap_or(UNKNOWN);
    let repo = text("repo");
    let who = text("identity");
    let (who, source) = if row["identitySource"] == "workstation" {
        (format!("{who} \u{2302}"), "workstation fallback")
    } else {
        (who.to_owned(), "corporate email")
    };
    json!({
        "repo": base(repo),
        "path": repo,
        "model": label,
        "who": who,
        "source": source,
        "lines": format!("{} {}", added(row, "added"), removed(row, "removed")),
    })
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a place in a drawing 42 points high"
)]
fn narrow(n: f64) -> f32 {
    n as f32
}

/// `spark`: where each value lies in a box of `size`, scaled to their own maximum.
pub(super) fn spark_points(vals: &[f64], size: Vec2) -> Vec<Pos2> {
    let max = vals.iter().copied().fold(1.0, f64::max);
    let place = |i: usize| f32::from(u16::try_from(i).unwrap_or(u16::MAX));
    let last = place(vals.len().saturating_sub(1));
    vals.iter()
        .enumerate()
        .map(|(i, v)| {
            let x = if last > 0.0 {
                place(i) / last * size.x
            } else {
                size.x
            };
            pos2(x, size.y - 2.0 - narrow(v / max) * (size.y - 6.0))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use egui::vec2;

    use super::*;

    // The expected texts are what the functions of app.ts, format.ts and dom.ts give.
    #[test]
    fn ledger_figures_read_as_in_the_renderer() {
        let ledger = json!({
            "totals": { "sessions": 12, "turns": 1340, "tokens": 1_234_567, "cost": 1.5, "savings": 4.5 },
            "bySource": { "local": { "cost": 0, "tokens": 0 } },
        });
        assert_eq!(percent(saved_share(&ledger["totals"])), "75%");
        assert_eq!(
            ledger_foot(&ledger, 3),
            (
                "1.23M tokens \u{b7} 1340 turns \u{b7} 3 models \u{b7} 12 sessions \u{b7} all provider/subscription"
                    .to_owned(),
                None
            )
        );
        let row = json!({
            "model": "anthropic/opus \u{b7} Gov", "turns": 7, "tokens": { "total": 1250 },
            "cost": { "total": 0.434 }, "savings": 0, "cacheHitRate": 0.665,
        });
        assert_eq!(
            ledger_row(&row),
            json!({ "model": "opus", "turns": "7", "tokens": "1.3k", "cost": "$0.43", "saved": "-", "cache": "67%" })
        );
    }

    #[test]
    fn local_spend_is_named_only_when_there_is_some() {
        let ledger = json!({ "bySource": { "local": { "cost": 2.0 } } });
        let (text, local) = ledger_foot(&ledger, 1);
        assert_eq!(local.as_deref(), Some("local $2.00"));
        assert!(!text.contains("all provider"), "{text}");
    }

    #[test]
    fn a_figure_that_was_not_sent_is_unknown_not_zero() {
        let row = ledger_row(&json!({}));
        for key in ["model", "turns", "tokens", "cost", "saved", "cache"] {
            assert_eq!(row[key], UNKNOWN, "{key}");
        }
        assert_eq!(saved_share(&json!({ "cost": 1.0 })), None);
        assert_eq!(share(Some(5.0), Some(0.0)), None);
        assert_eq!(share(None, Some(10.0)), None);
        assert_eq!(ai_loc(&json!({ "aiLoc": {} })), AiLoc::Unknown);
        assert_eq!(ai_loc(&json!({})), AiLoc::Unknown);
    }

    #[test]
    fn repo_rows_show_the_folder_and_mark_a_workstation_name() {
        let row = json!({
            "repo": "C:\\work\\lucid\\", "identity": "DESK-1", "identitySource": "workstation",
            "added": 1200, "removed": 30,
        });
        let row = loc_repo_row(&row, "Opus");
        assert_eq!(row["repo"], "lucid");
        assert_eq!(row["path"], "C:\\work\\lucid\\");
        assert_eq!(row["who"], "DESK-1 \u{2302}");
        assert_eq!(row["lines"], "+1.2k \u{2212}30");
    }

    #[test]
    fn the_sparkline_spans_the_box_and_scales_to_its_maximum() {
        let size = vec2(320.0, 42.0);
        assert_eq!(
            spark_points(&[0.0, 50.0, 100.0], size),
            [pos2(0.0, 40.0), pos2(160.0, 22.0), pos2(320.0, 4.0)]
        );
        // One turn sits at the right edge.
        assert_eq!(spark_points(&[10.0], size), [pos2(320.0, 4.0)]);
        assert_eq!(spark_points(&[], size).len(), 0);
    }
}
