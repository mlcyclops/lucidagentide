// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the engine's goal routes answer (`bridge.ts`), read from `{ ok, data }` replies. A reply
//! that cannot be read is `None`, so a caller never takes it for "nothing there".

use lucid_models::model_pricing::{LedgerLike, LedgerModel, LedgerTotals, TokenCounts};
use serde_json::Value as Json;

use crate::areas::EngineError;

/// The `data` of a reply that says `ok: true`.
pub(super) fn data(reply: Result<String, EngineError>) -> Result<Json, String> {
    let body = reply.map_err(|e| match e {
        EngineError::Failed(why) => why,
        other => other.to_string(),
    })?;
    let mut v: Json = serde_json::from_str(&body)
        .map_err(|_| "the engine's reply was not readable".to_owned())?;
    if v["ok"].as_bool() != Some(true) {
        return Err(v["error"]
            .as_str()
            .unwrap_or("the engine refused it")
            .to_owned());
    }
    Ok(v["data"].take())
}

pub(super) fn text(v: &Json, key: &str) -> String {
    v[key].as_str().unwrap_or_default().to_owned()
}

fn count(v: &Json, key: &str) -> u64 {
    v[key].as_u64().unwrap_or(0)
}

/// `name`, else the model id after its provider.
pub(super) fn model_name(value: &str, name: &str) -> String {
    if name.is_empty() {
        value.rsplit('/').next().unwrap_or(value).to_owned()
    } else {
        name.to_owned()
    }
}

/// One choice of a picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Choice {
    pub(super) value: String,
    pub(super) label: String,
}

fn choices(v: &Json) -> Vec<Choice> {
    v.as_array()
        .into_iter()
        .flatten()
        .map(|o| {
            let value = text(o, "value");
            let label = model_name(&value, &text(o, "name"));
            Choice { value, label }
        })
        .collect()
}

/// The session's `model` or `thinking` control of `/api/config`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Control {
    pub(super) current: String,
    pub(super) options: Vec<Choice>,
}

pub(super) fn control(config: &Json, id: &str) -> Control {
    config
        .as_array()
        .into_iter()
        .flatten()
        .find(|c| c["id"] == id)
        .map_or_else(Control::default, |c| Control {
            current: text(c, "currentValue"),
            options: choices(&c["options"]),
        })
}

/// `/api/checker-model`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Checker {
    pub(super) selected: String,
    pub(super) recommended: String,
    pub(super) why: String,
    pub(super) options: Vec<Choice>,
}

pub(super) fn checker(v: &Json) -> Option<Checker> {
    Some(Checker {
        selected: text(v, "selected"),
        recommended: v["recommended"].as_str()?.to_owned(),
        why: text(v, "recommendedWhy"),
        options: choices(&v["options"]),
    })
}

/// The cost ledger of `/api/usage`, as far as pricing reads it.
pub(super) fn ledger(v: &Json) -> LedgerLike {
    let pair = |v: &Json| {
        v.is_object().then(|| TokenCounts {
            input: v["input"].as_f64(),
            output: v["output"].as_f64(),
        })
    };
    LedgerLike {
        models: v["models"].as_array().map(|ms| {
            ms.iter()
                .map(|m| LedgerModel {
                    model: text(m, "model"),
                    tokens: pair(&m["tokens"]),
                    cost: pair(&m["cost"]),
                })
                .collect()
        }),
        totals: v["totals"].is_object().then(|| LedgerTotals {
            cache_hit_rate: v["totals"]["cacheHitRate"].as_f64(),
        }),
    }
}

/// The cross-run record of `/api/goal/stats`.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Stats {
    pub(super) runs: u64,
    pub(super) success_rate: f64,
    pub(super) avg_iters: f64,
    pub(super) avg_ms: f64,
    pub(super) tools: u64,
    pub(super) by_type: Vec<(String, u64)>,
    pub(super) spend: f64,
    pub(super) blocker: Option<(String, u64)>,
    pub(super) summary: String,
}

pub(super) fn stats(v: &Json) -> Option<Stats> {
    let s = &v["stats"];
    let num = |k: &str| s[k].as_f64().unwrap_or(0.0);
    let mut by_type: Vec<(String, u64)> = s["toolsByType"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(k, n)| (k.clone(), n.as_u64().unwrap_or(0)))
        .collect();
    by_type.sort_by_key(|a| std::cmp::Reverse(a.1));
    by_type.truncate(4);
    Some(Stats {
        runs: s["runs"].as_u64()?,
        success_rate: num("successRate"),
        avg_iters: num("avgItersToSucceed"),
        avg_ms: num("avgDurationMs"),
        tools: count(s, "totalTools"),
        by_type,
        spend: num("totalSpendUsd"),
        blocker: s["topBlockers"]
            .get(0)
            .map(|b| (text(b, "reason"), count(b, "count"))),
        summary: text(v, "summary"),
    })
}

/// `formatLoopDur`.
pub(super) fn duration(ms: f64) -> String {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a rounded, non-negative number of seconds"
    )]
    let s = (ms / 1000.0).round().max(0.0) as u64;
    if s < 60 {
        format!("{s}s")
    } else if s < 3600 {
        format!("{}m {:02}s", s / 60, s % 60)
    } else {
        format!("{}h {:02}m", s / 3600, (s % 3600) / 60)
    }
}

/// A past After-Action Report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ReportRow {
    pub(super) rel: String,
    pub(super) goal: String,
    pub(super) outcome: String,
    pub(super) at_ms: i64,
}

pub(super) fn reports(v: &Json) -> Option<Vec<ReportRow>> {
    Some(
        v.as_array()?
            .iter()
            .map(|r| ReportRow {
                rel: text(r, "rel"),
                goal: text(r, "goal"),
                outcome: text(r, "outcome"),
                #[expect(
                    clippy::as_conversions,
                    clippy::cast_possible_truncation,
                    reason = "epoch ms"
                )]
                at_ms: r["updatedAt"].as_f64().unwrap_or(0.0) as i64,
            })
            .collect(),
    )
}

/// A stopped loop that can be resumed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Resumable {
    pub(super) rel: String,
    pub(super) goal: String,
    pub(super) condition: String,
    pub(super) command: String,
    pub(super) iterations: u64,
}

pub(super) fn resumable(v: &Json) -> Option<Vec<Resumable>> {
    Some(
        v.as_array()?
            .iter()
            .map(|r| Resumable {
                rel: text(r, "rel"),
                goal: text(r, "goal"),
                condition: text(r, "condition"),
                command: text(r, "command"),
                iterations: count(r, "iterations"),
            })
            .collect(),
    )
}

/// The Pre-Flight Audit's answer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Audit {
    pub(super) matured_goal: String,
    pub(super) criteria: String,
    pub(super) report: String,
    pub(super) path: String,
    pub(super) level: String,
    pub(super) summary: String,
    pub(super) prior: (u64, u64),
}

pub(super) fn audit(v: &Json) -> Option<Audit> {
    Some(Audit {
        matured_goal: v["maturedGoal"].as_str()?.to_owned(),
        criteria: text(v, "criteria"),
        report: text(v, "reportMd"),
        path: text(v, "reportPath"),
        level: text(&v["readiness"], "level"),
        summary: v["readiness"]["summary"].as_str()?.to_owned(),
        prior: (count(&v["prior"], "total"), count(&v["prior"], "relevant")),
    })
}

/// The branches and worktrees of `/api/goal/scopes`: `(value, label)` pairs and the default.
pub(super) fn scopes(v: &Json) -> (Vec<Choice>, String) {
    let current = text(v, "current");
    let list = |k: &str| {
        v[k].as_array()
            .into_iter()
            .flatten()
            .filter_map(Json::as_str)
    };
    let mut out = vec![Choice {
        value: "workspace".into(),
        label: "current workspace".into(),
    }];
    for b in list("branches") {
        let mark = if b == current { " (current)" } else { "" };
        out.push(Choice {
            value: format!("branch: {b}"),
            label: format!("branch: {b}{mark}"),
        });
    }
    for w in list("worktrees") {
        out.push(Choice {
            value: format!("worktree: {w}"),
            label: format!("worktree: {w}"),
        });
    }
    let picked = if current.is_empty() {
        "workspace".to_owned()
    } else {
        format!("branch: {current}")
    };
    (out, picked)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_refused_or_unreadable_reply_is_an_error_never_empty_data() {
        assert_eq!(data(Ok(r#"{"ok":true,"data":[]}"#.into())), Ok(json!([])));
        assert_eq!(
            data(Ok(r#"{"ok":false,"error":"nope"}"#.into())),
            Err("nope".into())
        );
        assert!(data(Ok("<html>".into())).is_err());
        assert!(data(Err(EngineError::NotStarted)).is_err());
    }

    #[test]
    fn durations_read_as_the_original() {
        assert_eq!(duration(800.0), "1s");
        assert_eq!(duration(192_000.0), "3m 12s");
        assert_eq!(duration(3_840_000.0), "1h 04m");
    }

    #[test]
    fn scopes_default_to_the_current_branch() {
        let (opts, picked) =
            scopes(&json!({"current":"a","branches":["a","b"],"worktrees":["/w"]}));
        assert_eq!(picked, "branch: a");
        assert_eq!(opts[1].label, "branch: a (current)");
        assert_eq!(opts[3].value, "worktree: /w");
    }
}
