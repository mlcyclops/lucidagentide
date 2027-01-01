// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/renderer/sec_review.ts` (P-SECACK.1, ADR-0170): the one definition of "active"
//! versus "reviewed" the Security panel's queues, rail badge and bulk buttons share.

use serde_json::{Map, Value};

/// Splits rows into active (never acked) and reviewed (acked), keeping order. A row without a
/// usable key stays active: a malformed row never silently vanishes.
pub fn split_reviewed<'a>(
    rows: &'a [Value],
    acks: Option<&Map<String, Value>>,
    key: &str,
) -> (Vec<&'a Value>, Vec<&'a Value>) {
    let mut active = Vec::new();
    let mut reviewed = Vec::new();
    for r in rows {
        let id = match r.get(key) {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(s)) => s.clone(),
            Some(other) => other.to_string(),
        };
        let acked = !id.is_empty()
            && acks
                .and_then(|a| a.get(&id))
                .is_some_and(|v| !v.is_null() && v != &Value::Bool(false));
        if acked {
            reviewed.push(r);
        } else {
            active.push(r);
        }
    }
    (active, reviewed)
}

/// Findings new since the "mark seen" watermark. No watermark: everything is new. A watermark
/// above the total clamps to 0.
pub fn fresh_findings(total: f64, seen: Option<f64>) -> f64 {
    let t = if total.is_finite() {
        total.max(0.0)
    } else {
        0.0
    };
    match seen {
        Some(s) if s.is_finite() => (t - s.max(0.0)).max(0.0),
        _ => t,
    }
}

/// The findings chip and badge (`app.ts:14427`, `:14484-14487`): `"<total> · <n> new"` once a
/// watermark exists, else the total.
pub fn findings_badge(total: f64, seen: Option<f64>) -> String {
    let fresh = fresh_findings(total, seen);
    match seen {
        Some(s) if s.is_finite() => format!(
            "{} \u{b7} {} new",
            super::js_num(total.max(0.0)),
            super::js_num(fresh)
        ),
        _ => super::js_num(total.max(0.0)),
    }
}
