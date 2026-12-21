// The Admin Console's Microsoft Intune card on the organization page (contract IN-1 section 9,
// MeetingHubaddon docs/protect/contract-in1.md): an organization that runs its phones under Intune (government
// commercial, GCC, GCC High or DoD, and anyone else) sets it up itself. Lucid holds no Microsoft tenant: the
// organization registers Lucid Meet in its own tenant with the script the card shows, the console looks up the
// tenant and its cloud from a Microsoft domain or tenant ID, and writes `intune` into the organization's policy as
// the Mobile app protection card writes `protect`: a second admin approves, the requester's own device signs.
//
// A child module of console_meet.rs (declared there with #[path]) so the change shares the AI save's signing state.

use super::console_protect::{checks, next_policy_with};
use super::*;
use crate::meet_org_policy as op;

/// IN-1 2: the app's bundle ID (iPhone) and package name (Android) the organization's Intune admin targets, and the
/// redirect URIs its app registration lists: the iPhone app's, and the Android app's (MSAL's form, with the URL-encoded
/// Base64 SHA-1 of the release signing certificate, the upload key `lucid-meet-upload`).
pub const BUNDLE_ID: &str = "com.lucid.LucidMeet";
pub const IOS_REDIRECT: &str = "msauth.com.lucid.LucidMeet://auth";
pub const ANDROID_REDIRECT: &str = "msauth://com.lucid.LucidMeet/p5h%2FvWG9fFQNVJlUax7th0QmOVU%3D";
/// IN-1 2: the registration script, run in Azure Cloud Shell (Bash) signed in to the organization's own tenant (Azure
/// Government's for GCC High and DoD). It registers Lucid Meet as a public client of that tenant only, with the
/// delegated "Microsoft Mobile Application Management" permission, grants the admin consent, and prints the
/// application (client) ID to paste in the card.
pub const REGISTER_SCRIPT: &str = concat!(
    "APP=$(az ad app create --display-name \"Lucid Meet (Intune)\" --sign-in-audience AzureADMyOrg ",
    "--is-fallback-public-client true --public-client-redirect-uris \"msauth.com.lucid.LucidMeet://auth\" ",
    "\"msauth://com.lucid.LucidMeet/p5h%2FvWG9fFQNVJlUax7th0QmOVU%3D\" ",
    "--required-resource-accesses '[{\"resourceAppId\":\"0a5f63c0-b750-4f38-a71c-4fc0d58b89e2\",",
    "\"resourceAccess\":[{\"id\":\"3c7192af-9629-4473-9276-d35e4e4b36c5\",\"type\":\"Scope\"}]}]' ",
    "--query appId -o tsv) && az ad sp create --id \"$APP\" -o none && az ad app permission admin-consent --id \"$APP\" && echo \"$APP\"",
);

/// Console words (not given by the contract).
pub const INTUNE_FIELD: &str = "tenant is the Entra tenant ID, or null to turn Microsoft Intune off.";
pub const INTUNE_NAME: &str = "Type the organization's Microsoft domain (like contoso.com) or its tenant ID.";
pub const INTUNE_UNKNOWN: &str = "Microsoft does not know that domain or tenant. Check it, or paste the tenant ID from the Microsoft Entra admin center.";
pub const INTUNE_UNREACHABLE: &str = "Microsoft could not be reached to look up the tenant. Try again in a minute.";

/// What may be looked up: a lowercase DNS name with at least one dot, or a tenant ID (trimmed, lowercased, one
/// trailing dot dropped); None otherwise, so nothing else reaches the URL.
pub fn lookup_name(raw: &str) -> Option<String> {
    let d = raw.trim().trim_end_matches('.').to_ascii_lowercase();
    if op::tenant_id(&d) {
        return Some(d);
    }
    let labels: Vec<&str> = d.split('.').collect();
    let ok = d.len() <= 253
        && labels.len() >= 2
        && labels.iter().all(|l| {
            (1..=63).contains(&l.len()) && !l.starts_with('-') && !l.ends_with('-') && l.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        });
    ok.then_some(d)
}

/// The tenant ID and cloud in the issuer of a tenant's OpenID configuration: `https://login.microsoftonline.com/<id>/v2.0`
/// is `public` (commercial and GCC), `https://login.microsoftonline.us/<id>/v2.0` is `usgov` (GCC High and DoD).
pub fn tenant_of_issuer(issuer: &str) -> Option<(String, &'static str)> {
    let (rest, cloud) = if let Some(r) = issuer.strip_prefix("https://login.microsoftonline.com/") {
        (r, "public")
    } else {
        (issuer.strip_prefix("https://login.microsoftonline.us/")?, "usgov")
    };
    let id = rest.strip_suffix("/v2.0")?;
    op::tenant_id(id).then(|| (id.to_owned(), cloud))
}

/// The tenant of a domain or tenant ID through `fetch` (GET of a URL to JSON; the error's first part is the fetch
/// code), with its cloud and Microsoft's region words (`tenant_region_sub_scope`: GCC, DOD, DODCON; empty for
/// commercial). Microsoft answers an unknown name with 400, so a `status` failure is "unknown", any other
/// "unreachable". Microsoft's commercial endpoint answers for government tenants too.
pub fn lookup_tenant(name: &str, fetch: &dyn Fn(&str) -> Result<Value, (String, String)>) -> Result<Value, ApiError> {
    let name = lookup_name(name).ok_or_else(|| invalid(INTUNE_NAME))?;
    let url = format!("https://login.microsoftonline.com/{name}/v2.0/.well-known/openid-configuration");
    match fetch(&url) {
        Ok(doc) => {
            let (tenant, cloud) = doc.get("issuer").and_then(Value::as_str).and_then(tenant_of_issuer).ok_or_else(|| invalid(INTUNE_UNKNOWN))?;
            let region = doc.get("tenant_region_sub_scope").and_then(Value::as_str).filter(|r| r.len() <= 16 && r.bytes().all(|b| b.is_ascii_uppercase())).unwrap_or("");
            Ok(json!({"ok": true, "tenant": tenant, "cloud": cloud, "region": region}))
        }
        Err((code, _)) if code == "status" => Err(invalid(INTUNE_UNKNOWN)),
        Err(_) => Err(invalid(INTUNE_UNREACHABLE)),
    }
}

/// The `intune` value a request asks for: `tenant` null turns it off; otherwise the tenant, the client ID and the
/// cloud go as typed (a missing one left out), for the relay's check_policy to refuse with its own sentence.
fn intune_of(b: &Value) -> Result<Value, ApiError> {
    match b.get("tenant") {
        Some(Value::Null) => Ok(Value::Null),
        Some(Value::String(_)) => {
            let picked: Obj = ["tenant", "client_id", "cloud"].iter().filter_map(|k| b.get(*k).filter(|v| !v.is_null()).map(|v| ((*k).to_owned(), v.clone()))).collect();
            Ok(Value::Object(picked))
        }
        _ => Err(invalid(INTUNE_FIELD)),
    }
}

impl MeetSection {
    /// GET meet/intune: each organization this admin serves with its signed policy's `seq` and `intune`, the saves
    /// being signed and their results, what the organization's registration needs (bundle ID, redirect URI, the
    /// script) and `needs` (the client gate sentence while the relay's minimum app versions are below IN-1's).
    pub(super) fn intune_view(relay: &Relay, call: &SectionCall) -> Result<Value, ApiError> {
        filters(call.query, &[])?;
        let who = Self::who(relay, &call.caller.email)?;
        let orgs = relay.hub.admin_organizations("", &who).map_err(from_hub)?;
        let zero = "00000000-0000-0000-0000-000000000000";
        let needs = op::client_gate(Some(&json!({"intune": {"tenant": zero, "client_id": zero, "cloud": "public"}})), &relay.minimums(&relay.release())).err();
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
                let saving: Vec<Value> = s.saves.iter().filter(|x| x.what == "intune" && x.staged.org == id).map(|x| json!({"request": x.request, "principal": x.principal, "seq": x.staged.policy.get("seq"), "intune": x.staged.policy.get("intune")})).collect();
                let results: Vec<Value> = s.results.iter().filter(|r| r.get("op").and_then(Value::as_str) == Some("intune") && r.get("org").and_then(Value::as_str) == Some(id.as_str())).cloned().collect();
                json!({
                    "id": id, "label": label, "policy": policy.is_object(), "seq": policy.get("seq"),
                    "intune": policy.get("intune"), "saving": saving, "results": results,
                })
            })
            .collect();
        Ok(json!({"ok": true, "orgs": list, "needs": needs, "bundle_id": BUNDLE_ID, "redirect_uris": [IOS_REDIRECT, ANDROID_REDIRECT], "script": REGISTER_SCRIPT}))
    }

    /// GET meet/intune/tenant?name=: the Entra tenant and cloud of a Microsoft domain or tenant ID, from Microsoft's
    /// public OpenID configuration.
    pub(super) fn intune_tenant(call: &SectionCall) -> Result<Value, ApiError> {
        let f = filters(call.query, &["name"])?;
        let fetch = |url: &str| -> Result<Value, (String, String)> {
            let u = crate::api_fetch::check_url(url).map_err(|e| (e.code.to_owned(), e.message))?;
            crate::api_fetch::fetch_json_blocking(&u, false, 64 * 1024, crate::api_fetch::Limits::default()).map_err(|e| (e.code.to_owned(), e.message))
        };
        lookup_tenant(f.get("name").map(String::as_str).unwrap_or(""), &fetch)
    }

    /// POST meet/intune/policy {org, tenant, client_id, cloud, reason}: `tenant` null turns Intune off; checked now
    /// with the relay's own check_policy and client_gate; a second admin approves under the two-person rule, then the
    /// run asks the requester's device to sign the next policy.
    pub(super) fn intune_policy(relay: &Relay, call: &SectionCall) -> Result<SectionAnswer, ApiError> {
        let org = ai_org_of(call.body)?;
        let reason = reason_of(call.body.get("reason")).map_err(invalid)?;
        Self::who(relay, &call.caller.email)?;
        let intune = intune_of(call.body)?;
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
    const APP: &str = "2d5e090e-3e33-4cc6-9da5-1f964b4898ae";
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
    fn the_tenant_and_its_cloud_come_from_microsofts_openid_configuration() {
        let seen = std::cell::RefCell::new(Vec::new());
        let answer = |issuer: String, region: &'static str| {
            let seen = &seen;
            move |url: &str| -> Result<Value, (String, String)> {
                seen.borrow_mut().push(url.to_owned());
                Ok(json!({"issuer": issuer, "tenant_region_sub_scope": region}))
            }
        };
        // a commercial domain, a GCC domain and a DoD domain (the shapes Microsoft answered on 2026-12-21)
        let commercial = lookup_tenant(" Contoso.COM. ", &answer(format!("https://login.microsoftonline.com/{TENANT}/v2.0"), "")).unwrap();
        assert_eq!((commercial["tenant"].as_str(), commercial["cloud"].as_str(), commercial["region"].as_str()), (Some(TENANT), Some("public"), Some("")));
        let gcc = lookup_tenant("dhs.gov", &answer(format!("https://login.microsoftonline.com/{TENANT}/v2.0"), "GCC")).unwrap();
        assert_eq!((gcc["cloud"].as_str(), gcc["region"].as_str()), (Some("public"), Some("GCC")));
        let dod = lookup_tenant(&TENANT.to_uppercase(), &answer(format!("https://login.microsoftonline.us/{TENANT}/v2.0"), "DOD")).unwrap();
        assert_eq!((dod["tenant"].as_str(), dod["cloud"].as_str(), dod["region"].as_str()), (Some(TENANT), Some("usgov"), Some("DOD")));
        assert_eq!(
            seen.borrow().as_slice(),
            [
                "https://login.microsoftonline.com/contoso.com/v2.0/.well-known/openid-configuration".to_string(),
                "https://login.microsoftonline.com/dhs.gov/v2.0/.well-known/openid-configuration".to_string(),
                format!("https://login.microsoftonline.com/{TENANT}/v2.0/.well-known/openid-configuration"),
            ]
        );
        // Microsoft answers an unknown name with 400; a network failure is a retry, not "unknown"
        let unknown = |_: &str| -> Result<Value, (String, String)> { Err(("status".into(), "status 400".into())) };
        assert_eq!(lookup_tenant("nobody.example", &unknown).unwrap_err().message, INTUNE_UNKNOWN);
        let down = |_: &str| -> Result<Value, (String, String)> { Err(("connect".into(), "refused".into())) };
        assert_eq!(lookup_tenant("contoso.com", &down).unwrap_err().message, INTUNE_UNREACHABLE);
        // an issuer that is not a tenant's on a Microsoft sign-in host is not taken
        for issuer in [
            "https://login.microsoftonline.com/common/v2.0",
            "https://evil.example/b8207759-64ce-40b1-9467-fa5eefa823b2/v2.0",
            "https://login.microsoftonline.us.evil.example/b8207759-64ce-40b1-9467-fa5eefa823b2/v2.0",
            "https://login.microsoftonline.com/B8207759-64CE-40B1-9467-FA5EEFA823B2/v2.0",
        ] {
            let odd = |_: &str| -> Result<Value, (String, String)> { Ok(json!({"issuer": issuer})) };
            assert_eq!(lookup_tenant("contoso.com", &odd).unwrap_err().message, INTUNE_UNKNOWN, "{issuer}");
        }
        // only a DNS name or a tenant ID is looked up, so nothing else reaches the URL's path
        let never = |_: &str| -> Result<Value, (String, String)> { panic!("no lookup") };
        for raw in ["", "contoso", "contoso.com/../x", "a b.com", "-x.com", "x-.com", "contoso.com?x=1", "ünicode.com", &format!("{}.com", "a".repeat(64))] {
            assert_eq!(lookup_tenant(raw, &never).unwrap_err().message, INTUNE_NAME, "{raw}");
        }
    }

    #[test]
    fn the_script_registers_a_single_tenant_public_client_with_the_mam_permission_and_consents() {
        for part in [
            "--sign-in-audience AzureADMyOrg",
            "--is-fallback-public-client true",
            "--public-client-redirect-uris \"msauth.com.lucid.LucidMeet://auth\"",
            "\"resourceAppId\":\"0a5f63c0-b750-4f38-a71c-4fc0d58b89e2\"",
            "{\"id\":\"3c7192af-9629-4473-9276-d35e4e4b36c5\",\"type\":\"Scope\"}",
            "az ad sp create --id \"$APP\"",
            "az ad app permission admin-consent --id \"$APP\"",
            "echo \"$APP\"",
        ] {
            assert!(REGISTER_SCRIPT.contains(part), "{part}");
        }
        assert!(REGISTER_SCRIPT.contains(IOS_REDIRECT));
        assert!(REGISTER_SCRIPT.contains(&format!("\"{IOS_REDIRECT}\" \"{ANDROID_REDIRECT}\" --required-resource-accesses")));
    }

    #[test]
    fn setting_and_turning_off_intune_is_a_policy_change_the_relay_checks() {
        let check = relay_checks(ready());
        let on = intune_of(&json!({"tenant": TENANT, "client_id": APP, "cloud": "usgov"})).unwrap();
        let next = next_policy_with(&policy(), "intune", &on, T, &check).unwrap();
        assert_eq!((next["intune"].clone(), next["seq"].as_i64()), (json!({"tenant": TENANT, "client_id": APP, "cloud": "usgov"}), Some(5)));
        let off = next_policy_with(&next, "intune", &intune_of(&json!({"tenant": null})).unwrap(), T, &check).unwrap();
        assert!(off.get("intune").is_none());
        // a missing client ID or cloud, or a value the validator refuses, comes back with its sentence
        for body in [json!({"tenant": TENANT, "cloud": "public"}), json!({"tenant": TENANT, "client_id": APP}), json!({"tenant": TENANT, "client_id": APP, "cloud": "gcc"})] {
            let e = next_policy_with(&policy(), "intune", &intune_of(&body).unwrap(), T, &check).unwrap_err();
            assert_eq!((e.code, e.message), ("invalid", op::INTUNE_SHAPE.to_string()), "{body}");
        }
        for body in [json!({}), json!({"tenant": 1}), json!({"tenant": {"id": TENANT}})] {
            assert_eq!(intune_of(&body).unwrap_err().message, INTUNE_FIELD);
        }
        // the gate holds it until every app reads `intune`; turning it off never waits
        let early = next_policy_with(&policy(), "intune", &on, T, &relay_checks(json!({"hub": "0.99.8", "ios": "0.99.8"}))).unwrap_err();
        assert_eq!(early.message, op::INTUNE_NEEDS);
        assert!(next_policy_with(&next, "intune", &Value::Null, T, &relay_checks(json!({}))).is_ok());
    }
}
