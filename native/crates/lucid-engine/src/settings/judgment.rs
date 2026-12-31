// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `/api/judgment*` and `/api/per-call-model`: which models judge, and whether a subagent may pick its own. Both are
//! given to the agent program at its start, so a change of what counts restarts it.

use lucid_policy::judgment_policy::{
    JudgeChainInput, JudgmentProvider, ResolvedJudgmentProvider, jev_active, judge_chain,
    parse_judgment_provider, resolve_judgment_provider,
};
use lucid_policy::managed_config::LoadedPolicy;
use lucid_session::util::{js_number, truthy};
use lucid_settings::change::Object;
use serde_json::{Value, json};

use super::{Asked, Routed, SettingsGroup, Stop, done, list, or, policy, text};

/// So many failures ban a local judge until the user resets that (`harness/judgment/judge_bans.ts`).
const BAN_FAILURES: f64 = 2.0;
const PROVIDER: &str = "judgmentProvider";
const FAILURES: &str = "judgeFailures";
const PER_CALL: &str = "perCallModel";

/// `JudgePlan`.
struct Plan {
    resolved: ResolvedJudgmentProvider,
    chain: Vec<String>,
    key_set: bool,
    /// The banned judges with what the ledger has of them, the oldest ban first.
    banned: Vec<Value>,
}

/// `bannedJudges(ledger)`, as the window shows them.
fn banned(values: &Object) -> Vec<Value> {
    let number = |f: &Value, key: &str| f.get(key).map_or(f64::NAN, js_number);
    let ledger = values.get(FAILURES).and_then(Value::as_object);
    let mut out: Vec<_> = ledger
        .into_iter()
        .flatten()
        .filter(|(_, f)| number(f, "failures") >= BAN_FAILURES)
        .collect();
    out.sort_by(|(_, a), (_, b)| {
        let (a, b) = (number(a, "lastAt"), number(b, "lastAt"));
        a.partial_cmp(&b).unwrap_or(std::cmp::Ordering::Equal)
    });
    let field = |f: &Value, key: &str, other: Value| {
        f.get(key)
            .filter(|v| !v.is_null())
            .cloned()
            .unwrap_or(other)
    };
    out.into_iter()
        .map(|(label, f)| {
            json!({
                "label": label,
                "failures": field(f, "failures", json!(BAN_FAILURES)),
                "lastError": field(f, "lastError", json!("")),
                "lastAt": field(f, "lastAt", json!(0)),
            })
        })
        .collect()
}

/// `judgePlan()`.
fn plan(group: &SettingsGroup, values: &Object) -> Plan {
    let locked = SettingsGroup::asksage_locked(values, &group.policy());
    let stored = values.get(PROVIDER).and_then(Value::as_str);
    let resolved = resolve_judgment_provider(stored, locked);
    let key = values
        .get("keys")
        .and_then(|keys| keys.get("TYPESAFE_API_KEY"))
        .filter(|key| !key.is_null());
    let key_set = key.map_or_else(|| group.env("TYPESAFE_API_KEY").is_some(), truthy);
    let banned = banned(values);
    let is_banned = |label: &str| banned.iter().any(|b| b["label"] == label);
    let locals = list(values, "localProviders")
        .iter()
        .filter(|p| p.get("enabled").is_some_and(truthy))
        .flat_map(|p| {
            let provider = text(p, "ompProvider").unwrap_or_default();
            let models = p.get("models").and_then(Value::as_array);
            let ids = models.into_iter().flatten().filter_map(|m| text(m, "id"));
            ids.map(move |id| format!("{provider}/{id}"))
        })
        .filter(|label| !is_banned(label))
        .collect();
    let chat_model = or(values, "lastModel", json!(""));
    let chat_model = chat_model.as_str().filter(|m| !is_banned(m));
    let chain = judge_chain(&JudgeChainInput {
        effective: resolved.effective,
        key_set,
        locals,
        chat_model: chat_model.unwrap_or_default().to_owned(),
    });
    Plan {
        resolved,
        chain,
        key_set,
        banned,
    }
}

impl Plan {
    /// `judgmentView(plan)`.
    fn view(self) -> Value {
        json!({
            "stored": self.resolved.stored.as_str(),
            "effective": self.resolved.effective.as_str(),
            "clamped": self.resolved.clamped,
            "locked": self.resolved.locked,
            "configured": jev_active(self.resolved.effective, self.key_set),
            "chain": self.chain,
            "bans": self.banned,
        })
    }
}

pub(super) fn judgment(group: &SettingsGroup, asked: &Asked<'_>) -> Routed {
    let before = plan(group, &group.values()?);
    if !asked.post() {
        return Ok(done(before.view()));
    }
    let body = asked.members()?;
    let mode = parse_judgment_provider(body.get("mode").and_then(Value::as_str));
    group.update(|values| match mode {
        JudgmentProvider::None => _ = values.shift_remove(PROVIDER),
        mode => _ = values.insert(PROVIDER.to_owned(), mode.as_str().into()),
    })?;
    let now = plan(group, &group.values()?);
    if now.chain != before.chain {
        group.agent.restart();
    }
    Ok(done(now.view()))
}

pub(super) fn reset_bans(group: &SettingsGroup, _asked: &Asked<'_>) -> Routed {
    let had = !banned(&group.values()?).is_empty();
    group.update(|values| values.shift_remove(FAILURES))?;
    if had {
        group.agent.restart();
    }
    Ok(done(plan(group, &group.values()?).view()))
}

/// `parsePerCallModelSetting(v)`.
fn per_call(value: Option<&Value>) -> &'static str {
    match value.and_then(Value::as_str) {
        Some("eval") => "eval",
        Some("on") => "on",
        _ => "off",
    }
}

/// `orgRestrictsModels(models)`: the policy's lists name parts of an id, which the agent's own list cannot, so any
/// restriction turns the choice off.
fn restricts_models(loaded: &LoadedPolicy) -> bool {
    let at = |key| policy::at(loaded.policy.config(), &["models", key]);
    let is = |key| at(key) == Some(Value::Bool(true));
    let names = |key| {
        let listed = at(key);
        let listed = listed.as_ref().and_then(Value::as_array);
        listed.is_some_and(|all| {
            all.iter()
                .filter_map(Value::as_str)
                .any(|e| !lucid_session::util::js_trim(e).is_empty())
        })
    };
    is("lock") || is("asksageOnly") || names("allowed") || names("denied")
}

/// `perCallModelView()`: the stored choice, what counts, and why that is another one.
fn per_call_view(group: &SettingsGroup) -> Result<(&'static str, &'static str, Value), Stop> {
    let values = group.values()?;
    let stored = per_call(values.get(PER_CALL));
    let loaded = group.policy();
    let clamp = if stored == "off" {
        None
    } else if SettingsGroup::asksage_locked(&values, &loaded) {
        Some("asksage-lockdown")
    } else if restricts_models(&loaded) {
        Some("org-model-policy")
    } else {
        None
    };
    let effective = if clamp.is_some() { "off" } else { stored };
    Ok((stored, effective, json!(clamp)))
}

pub(super) fn per_call_model(group: &SettingsGroup, asked: &Asked<'_>) -> Routed {
    let (mut stored, mut effective, mut clamp) = per_call_view(group)?;
    if asked.post() {
        let next = per_call(asked.members()?.get("setting"));
        group.update(|values| match next {
            "off" => _ = values.shift_remove(PER_CALL),
            next => _ = values.insert(PER_CALL.to_owned(), next.into()),
        })?;
        let before = effective;
        (stored, effective, clamp) = per_call_view(group)?;
        if effective != before {
            group.agent.restart();
        }
    }
    Ok(done(
        json!({ "stored": stored, "effective": effective, "clamp": clamp }),
    ))
}
