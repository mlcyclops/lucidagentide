// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `/api/settings` (who the user is, and what the first run has asked) and the switches that are one setting each.

use hyper::StatusCode;
use lucid_base::ui_pref_keys::{is_ui_pref_key, is_ui_pref_value, sanitize_ui_prefs};
use lucid_policy::managed_config::{ManagedConfig, Policy, email_domain_allowed, skip_allowed};
use lucid_session::util::{js_string, js_trim, truthy};
use lucid_settings::change::Object;
use serde_json::{Value, json};

use super::host_name::host_name;
use super::{Answer, Asked, Routed, SettingsGroup, done, json_answer, on, or, policy};

const ROLES: [&str; 5] = [
    "developer",
    "security",
    "manager",
    "executive",
    "lucid-agent",
];

/// `b[key] != null`, as `String(..)` gives it.
fn given(body: &Object, key: &str) -> Option<String> {
    body.get(key).filter(|v| !v.is_null()).map(js_string)
}

/// `/^\d{1,4}\.\d{1,4}\.\d{1,4}(-[0-9A-Za-z.-]{1,40})?$/`.
fn is_version(text: &str) -> bool {
    let (numbers, rest) = match text.split_once('-') {
        Some((numbers, rest)) => (numbers, Some(rest)),
        None => (text, None),
    };
    let parts: Vec<_> = numbers.split('.').collect();
    let number = |p: &&str| (1..=4).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit());
    let word = |r: &str| {
        (1..=40).contains(&r.len())
            && r.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b))
    };
    parts.len() == 3 && parts.iter().all(number) && rest.is_none_or(word)
}

/// `attribution()`.
fn attribution(values: &Object, config: Option<&ManagedConfig>) -> Value {
    let workstation = host_name();
    let email = values
        .get("email")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let allow_skip = skip_allowed(config);
    let require = policy::at(config, &["attribution", "requireEmail"]);
    let skipped = values.get("attributionMode").and_then(Value::as_str) == Some("workstation");
    let by_email = !email.is_empty() && email_domain_allowed(email, config);
    // A prior skip only counts while the policy allows one.
    let (identity, source, decided) = if skipped && allow_skip {
        (&*workstation, "workstation", true)
    } else if by_email {
        (email, "email", true)
    } else if email.is_empty() {
        (&*workstation, "workstation", false)
    } else {
        (email, "email", false)
    };
    json!({
        "email": email,
        "workstation": workstation,
        "managed": config.is_some(),
        "orgName": config.and_then(ManagedConfig::org_name).unwrap_or_default(),
        "requireEmail": require.is_some_and(|r| truthy(&r)),
        "allowSkip": allow_skip,
        "allowedDomains": policy::at(config, &["attribution", "allowedEmailDomains"]).unwrap_or(json!([])),
        "identity": identity,
        "source": source,
        "decided": decided,
    })
}

/// `settingsData()`.
fn data(values: &Object, config: Option<&ManagedConfig>) -> Value {
    let role = values.get("userRole").and_then(Value::as_str);
    json!({
        "username": or(values, "username", json!("")),
        "email": or(values, "email", json!("")),
        "attribution": attribution(values, config),
        "role": role.filter(|r| ROLES.contains(r)),
        "tourSeen": on(values, "tourSeen"),
        "govconCui": values.get("govconCui").map(truthy),
        "theme": or(values, "theme", json!("")),
        "whatsNewSeen": values.get("whatsNewSeen"),
    })
}

/// Why the email in `body` cannot be taken.
fn email_refusal(body: &Object, policy: &Policy) -> Option<String> {
    let config = policy.config();
    if body.get("skip").is_some_and(truthy) && !skip_allowed(config) {
        return Some("Your organization requires a corporate email.".to_owned());
    }
    let email = given(body, "email").filter(|e| !js_trim(e).is_empty())?;
    if email_domain_allowed(&email, config) {
        return None;
    }
    if matches!(policy, Policy::Unusable { .. }) {
        return Some("The company policy cannot be read, so no work email can be accepted. Ask your administrator to repair it.".to_owned());
    }
    let domains = policy::at(config, &["attribution", "allowedEmailDomains"]);
    let domains = domains.as_ref().and_then(Value::as_array);
    let named: Vec<_> = domains
        .into_iter()
        .flatten()
        .map(|d| format!("@{}", js_string(d)))
        .collect();
    Some(if named.is_empty() {
        "Use your corporate email.".to_owned()
    } else {
        format!("Use your corporate email ({}).", named.join(", "))
    })
}

/// Makes the changes of `body`. The first ones hold also when a later one is refused, for the reason given.
fn change(values: &mut Object, body: &Object, policy: &Policy) -> Option<String> {
    let mut set = |key: &str, value: Value| {
        values.insert(key.to_owned(), value);
    };
    if let Some(role) = given(body, "role").filter(|r| ROLES.contains(&&**r)) {
        set("userRole", role.into());
    }
    if let Some(seen) = body.get("tourSeen").filter(|v| !v.is_null()) {
        set("tourSeen", truthy(seen).into());
    }
    if let Some(Value::String(version)) = body.get("whatsNewSeen") {
        if !is_version(version) {
            return Some("whatsNewSeen must be a version like 2.7.1".to_owned());
        }
        set("whatsNewSeen", version.clone().into());
    }
    if let Some(cui @ Value::Bool(_)) = body.get("govconCui") {
        set("govconCui", cui.clone());
    }
    if let Some(Value::String(theme)) = body.get("theme") {
        match js_trim(theme) {
            "" => _ = values.shift_remove("theme"),
            theme => set("theme", theme.into()),
        }
    }
    if let Some(why) = email_refusal(body, policy) {
        return Some(why);
    }
    let mut set = |key: &str, value: String| {
        values.insert(key.to_owned(), value.into());
    };
    if body.get("skip").is_some_and(truthy) {
        set("attributionMode", "workstation".to_owned());
        return None;
    }
    if let Some(name) = given(body, "username") {
        set("username", name);
    }
    if let Some(email) = given(body, "email") {
        let email = js_trim(&email);
        set("email", email.to_owned());
        if !email.is_empty() {
            set("attributionMode", "email".to_owned());
        }
    }
    None
}

pub(super) fn settings(group: &SettingsGroup, asked: &Asked<'_>) -> Routed {
    let policy = group.policy().policy;
    let refused = if asked.post() {
        let body = asked.members()?;
        group.update(|values| change(values, &body, &policy))?
    } else {
        None
    };
    let data = data(&group.values()?, policy.config());
    match refused {
        Some(why) => Ok(json_answer(
            &json!({ "ok": false, "error": why, "data": data }),
        )),
        None => Ok(done(data)),
    }
}

/// A warning the user has to acknowledge once, kept in the setting `key`.
fn acknowledged(group: &SettingsGroup, asked: &Asked<'_>, key: &str) -> Routed {
    let yes = if asked.post() {
        let yes = on(&asked.members()?, "acknowledge");
        group.update(|values| values.insert(key.to_owned(), yes.into()))?;
        yes
    } else {
        on(&group.values()?, key)
    };
    Ok(done(json!({ "acknowledged": yes })))
}

pub(super) fn china_ack(group: &SettingsGroup, asked: &Asked<'_>) -> Routed {
    acknowledged(group, asked, "chinaModelsAcknowledged")
}

pub(super) fn thirdparty_ack(group: &SettingsGroup, asked: &Asked<'_>) -> Routed {
    acknowledged(group, asked, "thirdPartyProvidersAcknowledged")
}

pub(super) fn codegraph_agent(group: &SettingsGroup, asked: &Asked<'_>) -> Routed {
    const KEY: &str = "codeGraphAgent";
    if !asked.post() {
        return Ok(done(json!({ "enabled": on(&group.values()?, KEY) })));
    }
    let enabled = on(&asked.members()?, "enabled");
    group.update(|values| values.insert(KEY.to_owned(), enabled.into()))?;
    group.agent.restart();
    Ok(done(json!({ "enabled": enabled })))
}

/// `uiPrefs()`.
fn prefs(values: &Object) -> Object {
    let stored = values.get("uiPrefs").unwrap_or(&Value::Null);
    sanitize_ui_prefs(stored)
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value.into()))
        .collect()
}

pub(super) fn ui_prefs(group: &SettingsGroup, asked: &Asked<'_>) -> Routed {
    if !asked.post() {
        return Ok(done(json!({ "prefs": prefs(&group.values()?) })));
    }
    let body = asked.members()?;
    let value = match body.get("value") {
        None | Some(Value::Null) => Some(None),
        Some(Value::String(v)) if is_ui_pref_value(v) => Some(Some(v)),
        Some(_) => None,
    };
    let key = body.get("key").and_then(Value::as_str);
    let (Some(key), Some(value)) = (key.filter(|k| is_ui_pref_key(k)), value) else {
        let why = json!({ "ok": false, "error": "unknown preference or malformed value" });
        return Ok(Answer::Status(StatusCode::BAD_REQUEST, why.to_string()));
    };
    let next = group.update(|values| {
        let mut next = prefs(values);
        match value {
            Some(value) => _ = next.insert(key.to_owned(), value.clone().into()),
            None => _ = next.shift_remove(key),
        }
        values.insert("uiPrefs".to_owned(), next.clone().into());
        next
    })?;
    Ok(done(json!({ "prefs": next })))
}

#[cfg(test)]
mod tests {
    use super::is_version;

    #[test]
    fn a_version_is_three_numbers_and_a_short_word() {
        for yes in ["2.7.1", "0.0.0", "9999.1.2", "1.2.3-rc.1", "1.2.3-a-b"] {
            assert!(is_version(yes), "{yes}");
        }
        let long = format!("1.2.3-{}", "x".repeat(41));
        for no in [
            "",
            "1.2",
            "1.2.3.4",
            "12345.1.1",
            "1.2.3-",
            "1.2.3-é",
            "v1.2.3",
            " 1.2.3",
            "1..3",
            &long,
        ] {
            assert!(!is_version(no), "{no}");
        }
    }
}
