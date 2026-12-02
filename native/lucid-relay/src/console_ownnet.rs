// The Admin Console's Own network page for the Meeting Hub section (SC-1c wire contract 8.10, SC-1 section 7 and 4.5,
// P15): the organization's `own_network_chat` (2.1) and per-site `lan_scope` (2.2) as an org policy change that a
// second admin approves under the two-person rule and the requester's own device signs (the AI save's policy step:
// the console holds no device key), and the relay's view of the last outage (meet_ownnet_console.rs): devices seen on
// the own network, devices with own-network messages waiting to upload, held items by verdict, collisions and the
// own-network calls with what the relay can attribute (section 14 amendment 3).
//
// A child module of console_meet.rs (declared there with #[path]) so the change shares the AI save's signing state.

use super::*;
use crate::meet_org_policy as op;

// ── console words (not given by the contract) ─────────────────────────────────────────────────────────────────

/// Both follow "Nothing was changed: " (`stale`).
pub const NO_POLICY: &str = "this organization has no signed policy on this relay.";
pub const MOVED: &str = "the organization's policy changed since this was asked. Make the change again.";
pub const SAME: &str = "Nothing to change: the policy already says this.";
pub const LAN_SCOPE: &str = "lan_scope is an object, or null to remove it.";

/// The next policy: `current` with `own_network_chat` and `lan_scope` (absent: kept; null: removed) from `body`, `seq`
/// one higher, `issued` now (`t` in ms) and `expires` as far after it as before, checked as the relay checks a policy
/// under `terms` (its words refuse it). `sync` on a policy without the key keeps it absent (absent means `sync`, 2.1).
pub fn next_policy(current: &Value, body: &Value, terms: &op::SignerTerms, t: i64) -> Result<Value, ApiError> {
    let before = current.as_object().ok_or_else(|| stale(NO_POLICY))?;
    let mut p = before.clone();
    let chat = body.get("own_network_chat").and_then(Value::as_str).filter(|c| op::OWN_NETWORK_CHAT_VALUES.contains(c)).ok_or_else(|| invalid(op::OWN_NETWORK_CHAT_SHAPE))?;
    if chat != "sync" || p.contains_key("own_network_chat") {
        p.insert("own_network_chat".into(), Value::from(chat));
    }
    match body.get("lan_scope") {
        None => {}
        Some(Value::Null) => {
            p.shift_remove("lan_scope");
        }
        Some(v @ Value::Object(_)) => {
            p.insert("lan_scope".into(), v.clone());
        }
        Some(_) => return Err(invalid(LAN_SCOPE)),
    }
    if p == *before {
        return Err(invalid(SAME));
    }
    let int = |k: &str| before.get(k).and_then(Value::as_i64).unwrap_or(0);
    let issued = t.div_euclid(1000);
    p.insert("seq".into(), Value::from(int("seq") + 1));
    p.insert("issued".into(), Value::from(issued));
    p.insert("expires".into(), Value::from(issued + (int("expires") - int("issued"))));
    let next = Value::Object(p);
    op::check_policy(&next, terms).map_err(|e| invalid(e.to_string()))?;
    Ok(next)
}

/// The terms of the signer policy the relay holds (it verified it when it took it); empty without one.
fn terms(relay: &Relay) -> op::SignerTerms {
    relay.hub.pc_signer_policy_value().as_object().and_then(|p| op::signer_terms(p).ok()).unwrap_or_default()
}

impl MeetSection {
    /// GET meet/ownnet?org=: the organization's setting and what is being signed, and the relay's view of the last
    /// outage. Without an organization the setting is null and the relay's view still answers.
    pub(super) fn ownnet_view(relay: &Relay, call: &SectionCall) -> Result<Value, ApiError> {
        let f = filters(call.query, &["org"])?;
        let who = Self::who(relay, &call.caller.email)?;
        let orgs = relay.hub.admin_organizations("", &who).map_err(from_hub)?;
        let list: Vec<Value> = orgs.get("organizations").and_then(Value::as_array).into_iter().flatten().map(|o| json!({"id": o.get("id"), "label": o.get("label")})).collect();
        let org = f.get("org").filter(|o| !o.is_empty()).cloned().or_else(|| list.first().and_then(|o| o.get("id")).and_then(Value::as_str).map(str::to_owned));
        let mut out = relay.hub.ownnet_console(call.t);
        let setting = org.as_deref().map(|o| {
            let policy = ai_policy(relay, o);
            json!({
                "policy": policy.is_object(), "seq": policy.get("seq"),
                "own_network_chat": policy.get("own_network_chat").and_then(Value::as_str).unwrap_or("sync"),
                "explicit": policy.get("own_network_chat").is_some(), "lan_scope": policy.get("lan_scope"),
            })
        });
        let st = ai_state(relay);
        let s = st.lock();
        let mine = |o: &str| org.as_deref() == Some(o);
        let saving: Vec<Value> = s.saves.iter().filter(|x| x.what == "ownnet" && mine(&x.staged.org)).map(|x| json!({"request": x.request, "principal": x.principal, "own_network_chat": x.staged.policy.get("own_network_chat")})).collect();
        let results: Vec<Value> = s.results.iter().filter(|r| r.get("op").and_then(Value::as_str) == Some("ownnet") && r.get("org").and_then(Value::as_str).is_some_and(mine)).cloned().collect();
        out.insert("ok".into(), Value::Bool(true));
        out.insert("org".into(), org.map_or(Value::Null, Value::from));
        out.insert("orgs".into(), Value::Array(list));
        out.insert("setting".into(), setting.unwrap_or(Value::Null));
        out.insert("saving".into(), Value::Array(saving));
        out.insert("results".into(), Value::Array(results));
        Ok(Value::Object(out))
    }

    /// POST meet/ownnet/policy {org, own_network_chat, lan_scope?, reason}: the change is checked now (the relay's own
    /// policy check) and waits for a second admin under the two-person rule; the run asks the requester's device to
    /// sign it.
    pub(super) fn ownnet_policy(relay: &Relay, call: &SectionCall) -> Result<SectionAnswer, ApiError> {
        let org = ai_org_of(call.body)?;
        let reason = reason_of(call.body.get("reason")).map_err(invalid)?;
        Self::who(relay, &call.caller.email)?;
        let current = ai_policy(relay, &org);
        let next = next_policy(&current, call.body, &terms(relay), call.t)?;
        let chat = next.get("own_network_chat").and_then(Value::as_str).unwrap_or("sync").to_owned();
        let mut params = json!({"org": org, "own_network_chat": chat, "reason": reason, "base": current.get("seq")});
        if let Some(scope) = call.body.get("lan_scope") {
            params["lan_scope"] = scope.clone();
        }
        let sites = next.get("lan_scope").and_then(|l| l.get("sites")).and_then(Value::as_array).map_or(0, Vec::len);
        Ok(SectionAnswer::Second { target: org, params, detail: json!({"own_network_chat": chat, "sites": sites}) })
    }

    /// The approved change: refused when the policy moved since it was asked; otherwise the requester's device is
    /// asked to sign the next policy (a `meet.ai.sign` request at its policy step, naming the AI map the policy
    /// already names), and the change is done once the relay holds that policy.
    pub(super) fn ownnet_policy_run(relay: &Relay, p: &Obj, principal: &str, t: i64) -> Result<Value, ApiError> {
        let org = pj::s(p, "org");
        let current = ai_policy(relay, &org);
        if current.get("seq").is_none() || current.get("seq") != p.get("base") {
            return Err(stale(MOVED));
        }
        let next = next_policy(&current, &Value::Object(p.clone()), &terms(relay), t)?;
        let book = request_book(relay).ok_or_else(|| ApiError::of("state-unreadable"))?;
        let hash = ai_policy_hash(&current);
        let staged = ai::Staged {
            id: format!("on_{}", &crate::codec::sha256_hex(next.to_string().as_bytes())[..16]),
            org: org.clone(),
            by: principal.into(),
            at: t,
            base: ai_base(relay, &org),
            map: ai_map(relay, &org, &hash).unwrap_or(Value::Null),
            policy: next,
            map_sha256: hash,
        };
        let target = ai::sign_target(&staged, principal, ai::SignStep::Policy).ok_or_else(|| ApiError::of("state-unreadable"))?;
        let r = book.new_request(principal, AI_SIGN_KIND, target, &pj::s(p, "reason"), t)?;
        let id = pj::py_str(r.get("id").unwrap_or(&Value::Null));
        let st = ai_state(relay);
        let mut s = st.lock();
        s.saves.retain(|x| x.staged.org != org);
        s.saves.push(AiSave { staged, principal: principal.into(), step: ai::SignStep::Policy, request: id.clone(), what: "ownnet" });
        Ok(json!({"ok": true, "request": id, "step": "policy"}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ISSUED: i64 = 1_796_000_000;
    const T: i64 = (ISSUED + 600) * 1000 + 123;

    pub(crate) fn policy() -> Value {
        json!({"v": 1, "org": "acme", "label": "Acme", "domains": ["acme.test"], "seq": 4, "issued": ISSUED, "expires": ISSUED + 30 * 86_400})
    }

    pub(crate) fn acme_terms() -> op::SignerTerms {
        op::SignerTerms { org_domains: [("acme".to_string(), vec!["acme.test".to_string()])].into_iter().collect(), ..op::SignerTerms::default() }
    }

    #[test]
    fn the_next_policy_sets_the_choice_and_the_sites_and_is_checked() {
        let terms = acme_terms();
        let scope = json!({"networks": ["10.1.0.0/16", "10.2.0.0/16"], "ttl": 2, "sites": [{"name": "Tampa office", "networks": ["10.1.0.0/16"]}]});
        let body = json!({"own_network_chat": "calls_only", "lan_scope": scope});
        let next = next_policy(&policy(), &body, &terms, T).unwrap();
        assert_eq!((next["own_network_chat"].as_str(), next["seq"].as_i64(), next["issued"].as_i64()), (Some("calls_only"), Some(5), Some(ISSUED + 600)));
        assert_eq!(next["expires"].as_i64(), Some(ISSUED + 600 + 30 * 86_400), "the same lifetime from the new issued");
        assert_eq!(next["lan_scope"], scope);
        // sync on a policy without the key changes nothing (absent means sync)
        assert_eq!(next_policy(&policy(), &json!({"own_network_chat": "sync"}), &terms, T).unwrap_err().message, SAME);
        // null removes lan_scope; a site naming a network outside lan_scope.networks is the relay's refusal
        let without = next_policy(&next, &json!({"own_network_chat": "calls_only", "lan_scope": null}), &terms, T).unwrap();
        assert!(without.get("lan_scope").is_none());
        let bad = json!({"own_network_chat": "off", "lan_scope": {"networks": ["10.1.0.0/16"], "sites": [{"name": "Tampa office", "networks": ["10.9.0.0/16"]}]}});
        assert!(next_policy(&policy(), &bad, &terms, T).unwrap_err().message.contains("sites made of those networks"));
        assert_eq!(next_policy(&policy(), &json!({"own_network_chat": "lan"}), &terms, T).unwrap_err().message, op::OWN_NETWORK_CHAT_SHAPE);
        assert_eq!(next_policy(&policy(), &json!({"own_network_chat": "off", "lan_scope": []}), &terms, T).unwrap_err().message, LAN_SCOPE);
        assert_eq!(next_policy(&Value::Null, &json!({"own_network_chat": "off"}), &terms, T).unwrap_err().message, stale(NO_POLICY).message);
    }
}
