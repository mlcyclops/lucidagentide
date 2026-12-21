// The Admin Console's Mobile app protection card on the organization page (contract AP-1 sections 8, 9.2 and 9.3,
// docs/protect/contract.md in meet-mam): each organization's `protect` rules as an org policy change that a second
// admin approves under the two-person rule and the requester's own device signs (the AI save's policy step: the
// console holds no device key). The relay's own check_policy and client_gate refuse a change with their words.
//
// A child module of console_meet.rs (declared there with #[path]) so the change shares the AI save's signing state.

use super::*;
use crate::meet_org_policy as op;

/// Console words (not given by the contract).
pub const PROTECT_FIELD: &str = "protect is the rules object, or null to remove them.";

/// The next policy: `current` with `protect` set to `protect` (null removes it), `seq` one higher and `issued` now
/// (`t` in ms), checked by `check` (the relay's check_policy and client_gate, whose words refuse it). Removing the
/// rules never meets the gate (client_gate looks only at keys present).
pub fn next_policy(current: &Value, protect: &Value, t: i64, check: &dyn Fn(&Value) -> Result<(), String>) -> Result<Value, ApiError> {
    next_policy_with(current, "protect", protect, t, check)
}

/// `next_policy` for any top-level key (IN-1's `intune` as well): `value` null removes `key`.
pub fn next_policy_with(current: &Value, key: &str, value: &Value, t: i64, check: &dyn Fn(&Value) -> Result<(), String>) -> Result<Value, ApiError> {
    let before = current.as_object().ok_or_else(|| stale(console_ownnet::NO_POLICY))?;
    let mut p = before.clone();
    if value.is_null() {
        p.shift_remove(key);
    } else {
        p.insert(key.into(), value.clone());
    }
    if p == *before {
        return Err(invalid(console_ownnet::SAME));
    }
    let seq = before.get("seq").and_then(Value::as_i64).unwrap_or(0);
    p.insert("seq".into(), Value::from(seq + 1));
    p.insert("issued".into(), Value::from(t.div_euclid(1000)));
    let next = Value::Object(p);
    check(&next).map_err(invalid)?;
    Ok(next)
}

/// The relay's own checks of a next policy: check_policy under the signer policy it holds, then client_gate under
/// its minimum app versions (AP-1 2.2).
pub(super) fn checks(relay: &Relay) -> impl Fn(&Value) -> Result<(), String> {
    let terms = relay.hub.pc_signer_policy_value().as_object().and_then(|p| op::signer_terms(p).ok()).unwrap_or_default();
    let minimums = relay.minimums(&relay.release());
    move |p: &Value| {
        op::check_policy(p, &terms).map_err(|e| e.to_string())?;
        op::client_gate(Some(p), &minimums)
    }
}

impl MeetSection {
    /// GET meet/protect: each organization this admin serves with its signed policy's `seq` and `protect`, the saves
    /// being signed and their results; `needs` is the AP-1 2.2 sentence while the relay's minimum app versions are
    /// below AP-1's (null once they are not).
    pub(super) fn protect_view(relay: &Relay, call: &SectionCall) -> Result<Value, ApiError> {
        filters(call.query, &[])?;
        let who = Self::who(relay, &call.caller.email)?;
        let orgs = relay.hub.admin_organizations("", &who).map_err(from_hub)?;
        let needs = op::client_gate(Some(&json!({"protect": {}})), &relay.minimums(&relay.release())).err();
        let st = ai_state(relay);
        let s = st.lock();
        let list: Vec<Value> = orgs
            .get("organizations")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|o| o.get("id").and_then(Value::as_str).map(|id| (id.to_owned(), o.get("label").cloned().unwrap_or(Value::Null))))
            .map(|(id, label)| {
                let policy = ai_policy(relay, &id);
                let saving: Vec<Value> = s.saves.iter().filter(|x| x.what == "protect" && x.staged.org == id).map(|x| json!({"request": x.request, "principal": x.principal, "seq": x.staged.policy.get("seq"), "protect": x.staged.policy.get("protect")})).collect();
                let results: Vec<Value> = s.results.iter().filter(|r| r.get("op").and_then(Value::as_str) == Some("protect") && r.get("org").and_then(Value::as_str) == Some(id.as_str())).cloned().collect();
                json!({
                    "id": id, "label": label, "policy": policy.is_object(), "seq": policy.get("seq"),
                    "protect": policy.get("protect"), "saving": saving, "results": results,
                })
            })
            .collect();
        Ok(json!({"ok": true, "orgs": list, "needs": needs}))
    }

    /// POST meet/protect/policy {org, protect, reason}: `protect` the rules (null removes them), checked now with the
    /// relay's own check_policy and client_gate; a second admin approves under the two-person rule, then the run asks
    /// the requester's device to sign the next policy.
    pub(super) fn protect_policy(relay: &Relay, call: &SectionCall) -> Result<SectionAnswer, ApiError> {
        let org = ai_org_of(call.body)?;
        let reason = reason_of(call.body.get("reason")).map_err(invalid)?;
        Self::who(relay, &call.caller.email)?;
        let protect = call.body.get("protect").cloned().ok_or_else(|| invalid(PROTECT_FIELD))?;
        let current = ai_policy(relay, &org);
        let next = next_policy(&current, &protect, call.t, &checks(relay))?;
        let params = json!({"org": org, "protect": protect, "reason": reason, "base": current.get("seq")});
        Ok(SectionAnswer::Second { target: org, params, detail: json!({"protect": next.get("protect"), "seq": next.get("seq")}) })
    }

    /// The approved change: refused when the policy moved since it was asked (or the rules no longer pass the relay's
    /// checks); otherwise the requester's device is asked to sign the next policy (`policy_save_start`).
    pub(super) fn protect_policy_run(relay: &Relay, p: &Obj, principal: &str, t: i64) -> Result<Value, ApiError> {
        let org = pj::s(p, "org");
        let current = ai_policy(relay, &org);
        if current.get("seq").is_none() || current.get("seq") != p.get("base") {
            return Err(stale(console_ownnet::MOVED));
        }
        let next = next_policy(&current, p.get("protect").unwrap_or(&Value::Null), t, &checks(relay))?;
        policy_save_start(relay, &org, current, next, principal, &pj::s(p, "reason"), "protect", t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ISSUED: i64 = 1_796_000_000;
    const T: i64 = (ISSUED + 600) * 1000 + 123;

    fn policy() -> Value {
        json!({"v": 1, "org": "acme", "label": "Acme", "domains": ["acme.test"], "seq": 4, "issued": ISSUED, "expires": ISSUED + 30 * 86_400})
    }

    fn mins(v: Value) -> Obj {
        v.as_object().unwrap().clone()
    }

    /// The relay's checks with the acme terms and the given minimum app versions.
    fn relay_checks(minimums: Value) -> impl Fn(&Value) -> Result<(), String> {
        let terms = op::SignerTerms { org_domains: [("acme".to_string(), vec!["acme.test".to_string()])].into_iter().collect(), ..op::SignerTerms::default() };
        let minimums = mins(minimums);
        move |p: &Value| {
            op::check_policy(p, &terms).map_err(|e| e.to_string())?;
            op::client_gate(Some(p), &minimums)
        }
    }

    fn ready() -> Value {
        json!({"hub": "0.99.7.5", "ios": "0.99.7.5", "android": "0.99.7.5"})
    }

    #[test]
    fn staging_sets_or_removes_the_rules_and_raises_seq() {
        let check = relay_checks(ready());
        let rules = json!({"save": "refuse", "capture": "refuse", "lock": 5, "offline": {"block_h": 24, "wipe_d": 30}, "rooted": "block", "min_os": {"ios": "17.4"}});
        let next = next_policy(&policy(), &rules, T, &check).unwrap();
        assert_eq!((next["protect"].clone(), next["seq"].as_i64(), next["issued"].as_i64()), (rules.clone(), Some(5), Some(ISSUED + 600)));
        assert_eq!(next["expires"], policy()["expires"], "the policy's expiry is kept");
        assert_eq!(next["label"], "Acme");
        // null removes the rules; the same rules again change nothing
        let without = next_policy(&next, &Value::Null, T, &check).unwrap();
        assert!(without.get("protect").is_none());
        assert_eq!(without["seq"].as_i64(), Some(6));
        assert_eq!(next_policy(&next, &rules, T, &check).unwrap_err().message, console_ownnet::SAME);
        assert_eq!(next_policy(&policy(), &Value::Null, T, &check).unwrap_err().message, console_ownnet::SAME);
        assert_eq!(next_policy(&Value::Null, &rules, T, &check).unwrap_err().message, stale(console_ownnet::NO_POLICY).message);
    }

    #[test]
    fn bad_rules_are_refused_with_the_validator_sentence() {
        let check = relay_checks(ready());
        for (rules, words) in [
            (json!({}), op::PROTECT_SHAPE.to_string()),
            (json!("refuse"), op::PROTECT_SHAPE.to_string()),
            (json!({"save": "refuse", "paste": "refuse"}), op::PROTECT_SHAPE.to_string()),
            (json!({"save": "block"}), "protect.save must be allow or refuse".to_string()),
            (json!({"lock": 241}), op::PROTECT_LOCK.to_string()),
            (json!({"offline": {"block_h": 48, "wipe_d": 2}}), op::PROTECT_OFFLINE.to_string()),
            (json!({"rooted": "refuse"}), op::PROTECT_ROOTED.to_string()),
            (json!({"min_os": {"ios": "17.a"}}), op::PROTECT_MIN_OS.to_string()),
        ] {
            let e = next_policy(&policy(), &rules, T, &check).unwrap_err();
            assert_eq!((e.code, e.message), ("invalid", words), "{rules}");
        }
    }

    #[test]
    fn rules_wait_for_every_app_at_the_ap1_release_and_removal_never_does() {
        let rules = json!({"save": "refuse"});
        for early in [json!({}), json!({"hub": "0.99.7.5", "ios": "0.99.7.5"}), json!({"hub": "0.99.7.4", "ios": "0.99.7.5", "android": "0.99.7.5"}), json!({"hub": "0.99.7.5", "ios": "0.99.7.5", "android": "0.99.7"})] {
            let e = next_policy(&policy(), &rules, T, &relay_checks(early.clone())).unwrap_err();
            assert_eq!((e.code, e.message), ("invalid", op::PROTECT_NEEDS.to_string()), "{early}");
        }
        assert!(next_policy(&policy(), &rules, T, &relay_checks(ready())).is_ok());
        assert!(next_policy(&policy(), &rules, T, &relay_checks(json!({"hub": "1.0.0", "ios": "1.0.0", "android": "1.0.0"}))).is_ok());
        let mut with = policy();
        with["protect"] = rules;
        assert!(next_policy(&with, &Value::Null, T, &relay_checks(json!({}))).is_ok(), "removing protect never needs the gate");
    }

    #[test]
    fn the_signing_request_carries_the_next_policy_and_the_policy_it_was_built_on() {
        let current = policy();
        let next = next_policy(&current, &json!({"copy": "refuse"}), T, &relay_checks(ready())).unwrap();
        let staged = ai::Staged { id: "protect_x".into(), org: "acme".into(), by: "ann@acme.test".into(), at: T, base: (4, 0), map: Value::Null, policy: next.clone(), map_sha256: String::new(), before: current.clone() };
        let target = ai::sign_target(&staged, "ann@acme.test", ai::SignStep::Policy).unwrap();
        assert_eq!((target["op"].as_str(), target["step"].as_str(), target["principal"].as_str()), (Some("sign_org_policy"), Some("policy"), Some("ann@acme.test")));
        assert_eq!((target["policy"].clone(), target["base"].clone(), target["map_sha256"].as_str()), (next, current, Some("")));
        // a policy without an AI map is done once the relay holds a newer seq (it names no map, as the staged one)
        let held = ai::Observed { map_stored: false, policy: Some((String::new(), 5)) };
        assert_eq!(ai::after_signed(&staged, ai::SignStep::Policy, &held).unwrap(), ai::SignStep::Done);
        let old = ai::Observed { map_stored: false, policy: Some((String::new(), 4)) };
        assert!(ai::after_signed(&staged, ai::SignStep::Policy, &old).is_err());
    }
}
