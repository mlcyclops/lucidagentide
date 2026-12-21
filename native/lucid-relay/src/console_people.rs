// The Admin Console's Work emails card on the organization page (contract PE-1 section 5, MeetingHubaddon
// docs/people/contract.md): an organization's admins map people's principals to their work emails and may hide the
// personal sign-in addresses. Saving writes `people` into the organization's policy as the Microsoft Intune card
// writes `intune`: the relay's check_policy and client_gate, PE-1's claim and collision checks, then a second admin
// approves and the requester's own device signs. Removing the last row removes `people`.
//
// A child module of console_meet.rs (declared there with #[path]) so the change shares the AI save's signing state.

use super::console_protect::{checks, next_policy_with};
use super::*;
use crate::meet_org_policy as op;

/// Console words (not given by the contract).
pub const PEOPLE_FIELD: &str = "people is {\"emails\": {principal: work email}, \"hide_principal\": true or false}, or null to remove it.";

/// The `people` value a request asks for: null, or an object whose `emails` is empty, removes it; any other object
/// goes as typed, for the relay's check_policy to refuse with its own sentence.
fn people_of(b: &Value) -> Result<Value, ApiError> {
    match b.get("people") {
        Some(Value::Null) => Ok(Value::Null),
        Some(Value::Object(o)) if o.get("emails").and_then(Value::as_object).is_some_and(|e| e.is_empty()) => Ok(Value::Null),
        Some(v @ Value::Object(_)) => Ok(v.clone()),
        _ => Err(invalid(PEOPLE_FIELD)),
    }
}

/// PE-1 2 and 5, beyond check_policy: PEOPLE_CLAIMED against `others` (the other orgs' current policies the relay
/// holds), then PEOPLE_COLLIDES for the first work email (in its principal's sorted order) that `known` says is
/// another person's principal.
fn people_extra(next: &Value, others: &[Obj], known: &dyn Fn(&str) -> bool, now: f64) -> Result<(), String> {
    let Some(p) = next.as_object() else { return Ok(()) };
    if let Some(words) = op::people_claimed(p, others.iter(), now) {
        return Err(words);
    }
    let Some(emails) = p.get("people").and_then(|x| x.get("emails")).and_then(Value::as_object) else { return Ok(()) };
    let mut rows: Vec<(&String, &Value)> = emails.iter().collect();
    rows.sort_unstable_by(|a, b| a.0.cmp(b.0));
    match rows.into_iter().filter_map(|(_, e)| e.as_str()).find(|e| known(e)) {
        Some(email) => Err(op::PEOPLE_COLLIDES.replace("{email}", email)),
        None => Ok(()),
    }
}

/// The relay's checks of a next policy (`checks`) and PE-1's claim and collision checks against what it holds now.
fn people_checks(relay: &Relay, org: &str) -> impl Fn(&Value) -> Result<(), String> {
    let base = checks(relay);
    let (others, directory) = {
        let mut st = relay.hub.st.lock();
        let others: Vec<Obj> = st.pc_store().map(|s| s.newest.iter().filter(|(o, _)| o.as_str() != org).map(|(_, v)| v.policy.clone()).collect()).unwrap_or_default();
        let directory: std::collections::HashSet<String> = st.directory.keys().cloned().collect();
        (others, directory)
    };
    move |p: &Value| {
        base(p)?;
        people_extra(p, &others, &|e| directory.contains(e), pj::now())
    }
}

impl MeetSection {
    /// GET meet/people/emails: each organization this admin serves with its signed policy's `seq` and `people`, the saves
    /// being signed and their results, and `needs` (PEOPLE_NEEDS while the relay's minimum app versions are below
    /// PE-1's).
    pub(super) fn people_view(relay: &Relay, call: &SectionCall) -> Result<Value, ApiError> {
        filters(call.query, &[])?;
        let who = Self::who(relay, &call.caller.email)?;
        let orgs = relay.hub.admin_organizations("", &who).map_err(from_hub)?;
        let needs = op::client_gate(Some(&json!({"people": {}})), &relay.minimums(&relay.release())).err();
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
                let saving: Vec<Value> = s.saves.iter().filter(|x| x.what == "people" && x.staged.org == id).map(|x| json!({"request": x.request, "principal": x.principal, "seq": x.staged.policy.get("seq"), "people": x.staged.policy.get("people")})).collect();
                let results: Vec<Value> = s.results.iter().filter(|r| r.get("op").and_then(Value::as_str) == Some("people") && r.get("org").and_then(Value::as_str) == Some(id.as_str())).cloned().collect();
                json!({
                    "id": id, "label": label, "policy": policy.is_object(), "seq": policy.get("seq"), "domains": policy.get("domains"),
                    "people": policy.get("people"), "saving": saving, "results": results,
                })
            })
            .collect();
        Ok(json!({"ok": true, "orgs": list, "needs": needs}))
    }

    /// POST meet/people/policy {org, people, reason}: `people` null (or no rows) removes it; checked now with the
    /// relay's check_policy and client_gate and PE-1's claim and collision checks; a second admin approves under the
    /// two-person rule, then the run asks the requester's device to sign the next policy.
    pub(super) fn people_policy(relay: &Relay, call: &SectionCall) -> Result<SectionAnswer, ApiError> {
        let org = ai_org_of(call.body)?;
        let reason = reason_of(call.body.get("reason")).map_err(invalid)?;
        Self::who(relay, &call.caller.email)?;
        let people = people_of(call.body)?;
        let current = ai_policy(relay, &org);
        let next = next_policy_with(&current, "people", &people, call.t, &people_checks(relay, &org))?;
        let params = json!({"org": org, "people": people, "reason": reason, "base": current.get("seq")});
        Ok(SectionAnswer::Second { target: org, params, detail: json!({"people": next.get("people"), "seq": next.get("seq")}) })
    }

    /// The approved change: refused when the policy moved since it was asked (or no longer passes the checks);
    /// otherwise the requester's device is asked to sign the next policy (`policy_save_start`).
    pub(super) fn people_policy_run(relay: &Relay, p: &Obj, principal: &str, t: i64) -> Result<Value, ApiError> {
        let org = pj::s(p, "org");
        let current = ai_policy(relay, &org);
        if current.get("seq").is_none() || current.get("seq") != p.get("base") {
            return Err(stale(console_ownnet::MOVED));
        }
        let next = next_policy_with(&current, "people", p.get("people").unwrap_or(&Value::Null), t, &people_checks(relay, &org))?;
        policy_save_start(relay, &org, current, next, principal, &pj::s(p, "reason"), "people", t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ISSUED: i64 = 1_796_000_000;
    const T: i64 = (ISSUED + 600) * 1000;

    fn policy() -> Value {
        json!({"v": 1, "org": "acme", "label": "Acme", "domains": ["acme.test"], "seq": 4, "issued": ISSUED, "expires": ISSUED + 30 * 86_400})
    }

    /// The relay's checks with `others` (other orgs' current policies) and the principals it knows.
    fn relay_checks(minimums: Value, others: Vec<Value>, known: &'static [&'static str]) -> impl Fn(&Value) -> Result<(), String> {
        let terms = op::SignerTerms {
            org_domains: [("acme".to_string(), vec!["acme.test".to_string()]), ("beta".to_string(), vec!["beta.test".to_string()])].into_iter().collect(),
            ..op::SignerTerms::default()
        };
        let minimums = minimums.as_object().unwrap().clone();
        let others: Vec<Obj> = others.into_iter().map(|o| o.as_object().unwrap().clone()).collect();
        move |p: &Value| {
            op::check_policy(p, &terms).map_err(|e| e.to_string())?;
            op::client_gate(Some(p), &minimums)?;
            people_extra(p, &others, &|e| known.iter().any(|k| *k == e), ISSUED as f64)
        }
    }

    fn ready() -> Value {
        json!({"hub": "0.99.8", "ios": "0.99.8", "android": "0.99.8"})
    }

    #[test]
    fn work_emails_are_a_policy_change_the_relay_checks() {
        let check = relay_checks(ready(), Vec::new(), &["ann@acme.test"]);
        let three = json!({"emails": {
            "alexander.blackwell@icloud.com": "alex@acme.test",
            "enrique.mertins@gmail.com": "enrique@acme.test",
            "nicholas.chadwick.ctr@gmail.com": "nick@acme.test"}, "hide_principal": true});
        let body = json!({"org": "acme", "people": three.clone(), "reason": "work emails"});
        let next = next_policy_with(&policy(), "people", &people_of(&body).unwrap(), T, &check).unwrap();
        assert_eq!((next["people"].clone(), next["seq"].as_i64()), (three, Some(5)));
        // removing the last row (or null) removes `people`, and never waits for the gate
        for gone in [json!({"people": null}), json!({"people": {"emails": {}, "hide_principal": true}})] {
            let off = next_policy_with(&next, "people", &people_of(&gone).unwrap(), T, &relay_checks(json!({}), Vec::new(), &[])).unwrap();
            assert!(off.get("people").is_none(), "{gone}");
        }
        for body in [json!({}), json!({"people": "x"}), json!({"people": []})] {
            assert_eq!(people_of(&body).unwrap_err().message, PEOPLE_FIELD);
        }
        // the validator's sentence, and the gate until every app reads `people`
        let e = next_policy_with(&policy(), "people", &json!({"emails": {"ann@gmail.com": "ann@beta.test"}}), T, &check).unwrap_err();
        assert_eq!((e.code, e.message), ("invalid", op::PEOPLE_EMAIL.to_string()));
        let e = next_policy_with(&policy(), "people", &json!({"emails": {"bob@beta.test": "bob@acme.test"}}), T, &check).unwrap_err();
        assert_eq!(e.message, "bob@beta.test belongs to beta");
        let early = next_policy_with(&policy(), "people", &json!({"emails": {"ann@gmail.com": "ann2@acme.test"}}), T, &relay_checks(json!({"hub": "0.99.8", "ios": "0.99.8"}), Vec::new(), &[])).unwrap_err();
        assert_eq!(early.message, op::PEOPLE_NEEDS);
    }

    #[test]
    fn a_work_email_that_is_someone_elses_sign_in_or_a_principal_another_org_lists_is_refused() {
        // PEOPLE_COLLIDES: ann@acme.test signs in on this relay
        let check = relay_checks(ready(), Vec::new(), &["ann@acme.test"]);
        let e = next_policy_with(&policy(), "people", &json!({"emails": {"ann@gmail.com": "ann@acme.test"}}), T, &check).unwrap_err();
        assert_eq!((e.code, e.message), ("invalid", "ann@acme.test is the sign-in address of another person".to_string()));
        // PEOPLE_CLAIMED: beta's current policy already lists the principal; an expired one does not count
        let beta = |expires: i64| json!({"org": "beta", "expires": expires, "people": {"emails": {"ann@gmail.com": "ann@beta.test"}}});
        let e = next_policy_with(&policy(), "people", &json!({"emails": {"ann@gmail.com": "ann2@acme.test"}}), T, &relay_checks(ready(), vec![beta(ISSUED + 100)], &[])).unwrap_err();
        assert_eq!(e.message, "ann@gmail.com already has a work email in beta's policy");
        assert!(next_policy_with(&policy(), "people", &json!({"emails": {"ann@gmail.com": "ann2@acme.test"}}), T, &relay_checks(ready(), vec![beta(ISSUED - 1)], &[])).is_ok());
    }
}
