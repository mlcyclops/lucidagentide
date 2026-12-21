// The Admin Console's Microsoft Intune card on the organization page (contract IN-1 section 9,
// MeetingHubaddon docs/protect/contract-in1.md): the organization's own admin sets up Intune for the iPhone app with
// nothing asked of TECHLEAD 187. The console looks up the Entra tenant from a Microsoft domain, gives the one-time
// admin consent link for Lucid's app registration, and writes `intune` into the organization's policy as the Mobile
// app protection card writes `protect`: a second admin approves, the requester's own device signs.
//
// A child module of console_meet.rs (declared there with #[path]) so the change shares the AI save's signing state.

use super::console_protect::{checks, next_policy_with};
use super::*;
use crate::meet_org_policy as op;

/// IN-1 2: the multi-tenant Entra app registration every organization approves once, and the iPhone app's bundle ID
/// its Intune admin targets with an app protection policy.
pub const CLIENT_ID: &str = "2d5e090e-3e33-4cc6-9da5-1f964b4898ae";
pub const BUNDLE_ID: &str = "com.lucid.LucidMeet";
/// Where Entra lands after the consent: Microsoft's own blank page (registered on the app), so no host of ours is
/// involved.
pub const CONSENT_RETURN: &str = "https://login.microsoftonline.com/common/oauth2/nativeclient";

/// Console words (not given by the contract).
pub const INTUNE_FIELD: &str = "tenant is the Entra tenant ID, or null to turn Microsoft Intune off.";
pub const INTUNE_DOMAIN: &str = "Type the organization's Microsoft domain, like contoso.com or contoso.onmicrosoft.com.";
pub const INTUNE_UNKNOWN: &str = "Microsoft does not know that domain. Check it, or paste the tenant ID from the Microsoft Entra admin center.";
pub const INTUNE_UNREACHABLE: &str = "Microsoft could not be reached to look up the tenant. Try again, or paste the tenant ID from the Microsoft Entra admin center.";

/// The one-time admin consent link for `tenant` (a checked tenant ID).
pub fn consent_url(tenant: &str) -> String {
    format!("https://login.microsoftonline.com/{tenant}/adminconsent?client_id={CLIENT_ID}&redirect_uri={}", pct(CONSENT_RETURN))
}

fn pct(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// A Microsoft domain an admin may look up: a lowercase DNS name with at least one dot (trimmed, lowercased, one
/// trailing dot dropped); None otherwise.
pub fn lookup_domain(raw: &str) -> Option<String> {
    let d = raw.trim().trim_end_matches('.').to_ascii_lowercase();
    let labels: Vec<&str> = d.split('.').collect();
    let ok = d.len() <= 253
        && labels.len() >= 2
        && labels.iter().all(|l| {
            (1..=63).contains(&l.len()) && !l.starts_with('-') && !l.ends_with('-') && l.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        });
    ok.then_some(d)
}

/// The tenant ID in the issuer of a tenant's OpenID configuration (`https://login.microsoftonline.com/<id>/v2.0`).
pub fn tenant_of_issuer(issuer: &str) -> Option<String> {
    let id = issuer.strip_prefix("https://login.microsoftonline.com/")?.strip_suffix("/v2.0")?;
    op::tenant_id(id).then(|| id.to_owned())
}

/// The tenant of `domain` through `fetch` (GET of a URL to JSON; the error's first part is the fetch code): Entra
/// answers an unknown domain with 400, so a `status` failure is "unknown" and any other failure "unreachable".
pub fn lookup_tenant(domain: &str, fetch: &dyn Fn(&str) -> Result<Value, (String, String)>) -> Result<String, ApiError> {
    let domain = lookup_domain(domain).ok_or_else(|| invalid(INTUNE_DOMAIN))?;
    let url = format!("https://login.microsoftonline.com/{domain}/v2.0/.well-known/openid-configuration");
    match fetch(&url) {
        Ok(doc) => doc.get("issuer").and_then(Value::as_str).and_then(tenant_of_issuer).ok_or_else(|| invalid(INTUNE_UNKNOWN)),
        Err((code, _)) if code == "status" => Err(invalid(INTUNE_UNKNOWN)),
        Err(_) => Err(invalid(INTUNE_UNREACHABLE)),
    }
}

/// The `intune` value a request's `tenant` asks for: null turns it off; anything else goes as typed, for the relay's
/// check_policy to refuse with its own sentence.
fn intune_of(tenant: Option<&Value>) -> Result<Value, ApiError> {
    match tenant {
        Some(Value::Null) => Ok(Value::Null),
        Some(t @ Value::String(_)) => Ok(json!({"tenant": t})),
        _ => Err(invalid(INTUNE_FIELD)),
    }
}

impl MeetSection {
    /// GET meet/intune: each organization this admin serves with its signed policy's `seq` and `intune`, the saves
    /// being signed and their results, the app registration and bundle ID to set up, and `needs` (the client gate
    /// sentence while the relay's minimum app versions are below IN-1's; null once they are not).
    pub(super) fn intune_view(relay: &Relay, call: &SectionCall) -> Result<Value, ApiError> {
        filters(call.query, &[])?;
        let who = Self::who(relay, &call.caller.email)?;
        let orgs = relay.hub.admin_organizations("", &who).map_err(from_hub)?;
        let needs = op::client_gate(Some(&json!({"intune": {"tenant": "00000000-0000-0000-0000-000000000000"}})), &relay.minimums(&relay.release())).err();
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
                let tenant = policy.get("intune").and_then(|i| i.get("tenant")).and_then(Value::as_str).map(str::to_owned);
                let saving: Vec<Value> = s.saves.iter().filter(|x| x.what == "intune" && x.staged.org == id).map(|x| json!({"request": x.request, "principal": x.principal, "seq": x.staged.policy.get("seq"), "intune": x.staged.policy.get("intune")})).collect();
                let results: Vec<Value> = s.results.iter().filter(|r| r.get("op").and_then(Value::as_str) == Some("intune") && r.get("org").and_then(Value::as_str) == Some(id.as_str())).cloned().collect();
                json!({
                    "id": id, "label": label, "policy": policy.is_object(), "seq": policy.get("seq"),
                    "tenant": tenant, "consent": tenant.as_deref().map(consent_url), "saving": saving, "results": results,
                })
            })
            .collect();
        Ok(json!({"ok": true, "orgs": list, "needs": needs, "client_id": CLIENT_ID, "bundle_id": BUNDLE_ID}))
    }

    /// GET meet/intune/tenant?domain=: the Entra tenant of a Microsoft domain, from Microsoft's public OpenID
    /// configuration, with its consent link.
    pub(super) fn intune_tenant(call: &SectionCall) -> Result<Value, ApiError> {
        let f = filters(call.query, &["domain"])?;
        let fetch = |url: &str| -> Result<Value, (String, String)> {
            let u = crate::api_fetch::check_url(url).map_err(|e| (e.code.to_owned(), e.message))?;
            crate::api_fetch::fetch_json_blocking(&u, false, 64 * 1024, crate::api_fetch::Limits::default()).map_err(|e| (e.code.to_owned(), e.message))
        };
        let tenant = lookup_tenant(f.get("domain").map(String::as_str).unwrap_or(""), &fetch)?;
        Ok(json!({"ok": true, "tenant": tenant, "consent": consent_url(&tenant)}))
    }

    /// POST meet/intune/policy {org, tenant, reason}: `tenant` the Entra tenant ID (null turns Intune off), checked
    /// now with the relay's own check_policy and client_gate; a second admin approves under the two-person rule, then
    /// the run asks the requester's device to sign the next policy.
    pub(super) fn intune_policy(relay: &Relay, call: &SectionCall) -> Result<SectionAnswer, ApiError> {
        let org = ai_org_of(call.body)?;
        let reason = reason_of(call.body.get("reason")).map_err(invalid)?;
        Self::who(relay, &call.caller.email)?;
        let intune = intune_of(call.body.get("tenant"))?;
        let current = ai_policy(relay, &org);
        let next = next_policy_with(&current, "intune", &intune, call.t, &checks(relay))?;
        let params = json!({"org": org, "intune": intune, "reason": reason, "base": current.get("seq")});
        Ok(SectionAnswer::Second { target: org, params, detail: json!({"intune": next.get("intune"), "seq": next.get("seq")}) })
    }

    /// The approved change: refused when the policy moved since it was asked (or no longer passes the relay's
    /// checks); otherwise the requester's device is asked to sign the next policy (`policy_save_start`).
    pub(super) fn intune_policy_run(relay: &Relay, p: &Obj, principal: &str, t: i64) -> Result<Value, ApiError> {
        let org = pj::s(p, "org");
        let current = ai_policy(relay, &org);
        if current.get("seq").is_none() || current.get("seq") != p.get("base") {
            return Err(stale(console_ownnet::MOVED));
        }
        let next = next_policy_with(&current, "intune", p.get("intune").unwrap_or(&Value::Null), t, &checks(relay))?;
        policy_save_start(relay, &org, current, next, principal, &pj::s(p, "reason"), "intune", t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TENANT: &str = "b8207759-64ce-40b1-9467-fa5eefa823b2";
    const ISSUED: i64 = 1_796_000_000;
    const T: i64 = (ISSUED + 600) * 1000;

    fn policy() -> Value {
        json!({"v": 1, "org": "acme", "label": "Acme", "domains": ["acme.test"], "seq": 4, "issued": ISSUED, "expires": ISSUED + 30 * 86_400})
    }

    fn relay_checks(minimums: Value) -> impl Fn(&Value) -> Result<(), String> {
        let terms = op::SignerTerms { org_domains: [("acme".to_string(), vec!["acme.test".to_string()])].into_iter().collect(), ..op::SignerTerms::default() };
        let minimums = minimums.as_object().unwrap().clone();
        move |p: &Value| {
            op::check_policy(p, &terms).map_err(|e| e.to_string())?;
            op::client_gate(Some(p), &minimums)
        }
    }

    fn ready() -> Value {
        json!({"hub": "0.99.8", "ios": "0.99.8", "android": "0.99.8"})
    }

    #[test]
    fn the_tenant_comes_from_the_domains_openid_configuration() {
        let seen = std::cell::RefCell::new(Vec::new());
        let ok = |url: &str| -> Result<Value, (String, String)> {
            seen.borrow_mut().push(url.to_owned());
            Ok(json!({"issuer": format!("https://login.microsoftonline.com/{TENANT}/v2.0")}))
        };
        assert_eq!(lookup_tenant(" Contoso.COM. ", &ok).unwrap(), TENANT);
        assert_eq!(seen.borrow().as_slice(), ["https://login.microsoftonline.com/contoso.com/v2.0/.well-known/openid-configuration"]);
        // Entra answers an unknown domain with 400; a network failure is a retry, not "unknown"
        let unknown = |_: &str| -> Result<Value, (String, String)> { Err(("status".into(), "status 400".into())) };
        assert_eq!(lookup_tenant("nobody.example", &unknown).unwrap_err().message, INTUNE_UNKNOWN);
        let down = |_: &str| -> Result<Value, (String, String)> { Err(("connect".into(), "refused".into())) };
        let e = lookup_tenant("contoso.com", &down).unwrap_err();
        assert_eq!((e.code, e.message), ("invalid", INTUNE_UNREACHABLE.to_string()));
        // an issuer that is not a tenant's (a B2C or another host) is not taken
        for issuer in ["https://login.microsoftonline.com/common/v2.0", "https://evil.example/b8207759-64ce-40b1-9467-fa5eefa823b2/v2.0", "https://login.microsoftonline.com/B8207759-64CE-40B1-9467-FA5EEFA823B2/v2.0"] {
            let odd = |_: &str| -> Result<Value, (String, String)> { Ok(json!({"issuer": issuer})) };
            assert_eq!(lookup_tenant("contoso.com", &odd).unwrap_err().message, INTUNE_UNKNOWN, "{issuer}");
        }
        // only a DNS name is looked up, so nothing else reaches the URL's path
        let never = |_: &str| -> Result<Value, (String, String)> { panic!("no lookup") };
        for raw in ["", "contoso", "contoso.com/../x", "a b.com", "-x.com", "x-.com", "contoso.com?x=1", "ünicode.com", &format!("{}.com", "a".repeat(64))] {
            assert_eq!(lookup_tenant(raw, &never).unwrap_err().message, INTUNE_DOMAIN, "{raw}");
        }
    }

    #[test]
    fn the_consent_link_names_the_tenant_the_app_and_microsofts_return_page() {
        assert_eq!(
            consent_url(TENANT),
            format!("https://login.microsoftonline.com/{TENANT}/adminconsent?client_id=2d5e090e-3e33-4cc6-9da5-1f964b4898ae&redirect_uri=https%3A%2F%2Flogin.microsoftonline.com%2Fcommon%2Foauth2%2Fnativeclient")
        );
    }

    #[test]
    fn setting_and_turning_off_intune_is_a_policy_change_the_relay_checks() {
        let check = relay_checks(ready());
        let on = intune_of(Some(&json!(TENANT))).unwrap();
        let next = next_policy_with(&policy(), "intune", &on, T, &check).unwrap();
        assert_eq!((next["intune"].clone(), next["seq"].as_i64(), next["issued"].as_i64()), (json!({"tenant": TENANT}), Some(5), Some(ISSUED + 600)));
        let off = next_policy_with(&next, "intune", &intune_of(Some(&Value::Null)).unwrap(), T, &check).unwrap();
        assert!(off.get("intune").is_none());
        // a tenant the validator refuses comes back with its sentence; a missing or non-text tenant is the field error
        let bad = next_policy_with(&policy(), "intune", &intune_of(Some(&json!(TENANT.to_uppercase()))).unwrap(), T, &check).unwrap_err();
        assert_eq!((bad.code, bad.message), ("invalid", op::INTUNE_SHAPE.to_string()));
        for t in [None, Some(json!(1)), Some(json!({"tenant": TENANT}))] {
            assert_eq!(intune_of(t.as_ref()).unwrap_err().message, INTUNE_FIELD);
        }
        // the gate holds it until every app reads `intune`; turning it off never waits
        let early = next_policy_with(&policy(), "intune", &on, T, &relay_checks(json!({"hub": "0.99.8", "ios": "0.99.8"}))).unwrap_err();
        assert_eq!(early.message, op::INTUNE_NEEDS);
        assert!(next_policy_with(&next, "intune", &Value::Null, T, &relay_checks(json!({}))).is_ok());
    }
}
