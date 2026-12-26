// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The engine's provider auth status (`GET /api/auth`), mirroring `desktop/renderer/bridge.ts`
//! `ProviderAuth` and `AuthStatus`. Only what the hub and the re-login notice read is kept.

use serde_json::Value;

/// JavaScript truthiness of a JSON value (`!!v`), as the renderer reads flags.
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// An extra per-provider config field (`ProviderFieldAuth`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProviderField {
    /// Env var it sets.
    pub env: String,
    /// Its label.
    pub label: String,
    /// Holds a secret (an access key), not a bare config value.
    pub secret: bool,
    /// Has a value.
    pub set: bool,
    /// Placeholder of a non-secret field.
    pub placeholder: Option<String>,
    /// Current value of a non-secret field (the engine echoes it to pre-fill).
    pub value: Option<String>,
    /// Last four of a saved secret field.
    pub last4: Option<String>,
    /// A closed choice: (value, label) pairs; the first is the unset default.
    pub options: Vec<(String, String)>,
}

/// A risk-gated card's own words, from the engine (`auth_status.ts` `SignInCopy`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SignInCopy {
    /// The card's sign-in button.
    pub button: String,
    /// The heading above the warning.
    pub title: String,
    /// The acceptance checkbox label.
    pub accept: String,
    /// The button that starts the sign-in once accepted.
    pub proceed: String,
    /// Shown while the sign-in helper starts.
    pub starting: String,
    /// The instruction beside the paste box.
    pub paste: String,
    /// Shown after the code was sent.
    pub waiting: String,
}

impl SignInCopy {
    /// Reads the copy object; missing members read as empty.
    pub fn from_json(v: &Value) -> Self {
        Self {
            button: s(v, "button"),
            title: s(v, "title"),
            accept: s(v, "accept"),
            proceed: s(v, "proceed"),
            starting: s(v, "starting"),
            paste: s(v, "paste"),
            waiting: s(v, "waiting"),
        }
    }
}

/// Why the last OAuth attempt died (`oauthError`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OauthError {
    /// The broker's failure text.
    pub message: String,
    /// When it was recorded, epoch milliseconds.
    pub at: u64,
}

/// A sign-in that used to work and is gone (P-AUTH.RELOGIN1).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Relogin {
    /// `expired` or `missing`, as the engine sends it.
    pub reason: String,
}

/// One provider row of `/api/auth`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "mirrors the engine's JSON flags"
)]
pub struct ProviderAuth {
    /// Provider id.
    pub id: String,
    /// Display name, e.g. "Anthropic · Claude".
    pub name: String,
    /// Env var of its primary key; empty for a sign-in-only card.
    pub env: String,
    /// OAuth broker id; empty when there is none.
    pub oauth_id: String,
    /// Offers an OAuth sign-in.
    pub can_oauth: bool,
    /// Signed in now.
    pub oauth_active: bool,
    /// A primary key is saved.
    pub key_set: bool,
    /// Last four of the saved key, if the engine sent them.
    pub key_last4: Option<String>,
    /// Who is signed in, if the engine sent it.
    pub oauth_identity: Option<String>,
    /// Extra config fields.
    pub fields: Vec<ProviderField>,
    /// Set when a sign-in was lost.
    pub relogin: Option<Relogin>,
    /// The model the user was on when the sign-in was lost.
    pub restore_model: Option<String>,
    /// A device-code broker for the same account (P-PROV.3).
    pub device_oauth_id: Option<String>,
    /// The sign-in needs the user's explicit account-risk acceptance first (issue #722).
    pub risk_gated: bool,
    /// The gated card's words, when the engine sent them.
    pub sign_in_copy: Option<SignInCopy>,
    /// Why the last sign-in attempt died.
    pub oauth_error: Option<OauthError>,
}

/// The whole `/api/auth` status (the `data` of `{ok:true,data}`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AuthStatus {
    /// Government gateway providers.
    pub gateway: Vec<ProviderAuth>,
    /// Frontier (U.S.) providers.
    pub majors: Vec<ProviderAuth>,
    /// Every other provider.
    pub others: Vec<ProviderAuth>,
    /// The version the previous engine start ran, when it differs.
    pub upgraded_from: Option<String>,
    /// Where saved keys live, as `(state, custody)`; `None` when the engine sent no status.
    pub vault: Option<(String, String)>,
}

fn s(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn opt_s(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn b(v: &Value, key: &str) -> bool {
    v.get(key).is_some_and(truthy)
}

impl ProviderField {
    /// Reads one field object; missing members read as empty or false.
    pub fn from_json(v: &Value) -> Self {
        Self {
            env: s(v, "env"),
            label: s(v, "label"),
            secret: b(v, "secret"),
            set: b(v, "set"),
            placeholder: opt_s(v, "placeholder"),
            value: opt_s(v, "value"),
            last4: opt_s(v, "last4"),
            options: v
                .get("options")
                .and_then(Value::as_array)
                .map(|a| a.iter().map(|o| (s(o, "value"), s(o, "label"))).collect())
                .unwrap_or_default(),
        }
    }
}

impl ProviderAuth {
    /// Reads one provider object; missing members read as empty, false or absent.
    pub fn from_json(v: &Value) -> Self {
        Self {
            id: s(v, "id"),
            name: s(v, "name"),
            env: s(v, "env"),
            oauth_id: s(v, "oauthId"),
            can_oauth: b(v, "canOauth"),
            oauth_active: b(v, "oauthActive"),
            key_set: b(v, "keySet"),
            key_last4: opt_s(v, "keyLast4"),
            oauth_identity: opt_s(v, "oauthIdentity"),
            fields: v
                .get("fields")
                .and_then(Value::as_array)
                .map(|a| a.iter().map(ProviderField::from_json).collect())
                .unwrap_or_default(),
            relogin: v.get("relogin").filter(|r| truthy(r)).map(|r| Relogin {
                reason: s(r, "reason"),
            }),
            restore_model: opt_s(v, "restoreModel"),
            device_oauth_id: opt_s(v, "deviceOauthId").filter(|d| !d.is_empty()),
            risk_gated: b(v, "riskGated"),
            sign_in_copy: v
                .get("signInCopy")
                .filter(|c| c.is_object())
                .map(SignInCopy::from_json),
            oauth_error: v
                .get("oauthError")
                .filter(|e| truthy(e))
                .map(|e| OauthError {
                    message: s(e, "message"),
                    at: e.get("at").and_then(Value::as_u64).unwrap_or_default(),
                }),
        }
    }
}

impl AuthStatus {
    /// Reads the status object (the reply's `data`); a missing group reads as empty.
    pub fn from_json(v: &Value) -> Self {
        let group = |key: &str| {
            v.get(key)
                .and_then(Value::as_array)
                .map(|a| a.iter().map(ProviderAuth::from_json).collect())
                .unwrap_or_default()
        };
        Self {
            gateway: group("gateway"),
            majors: group("majors"),
            others: group("others"),
            upgraded_from: opt_s(v, "upgradedFrom").filter(|u| !u.is_empty()),
            vault: v
                .get("vault")
                .filter(|v| v.is_object())
                .map(|v| (s(v, "state"), s(v, "custody"))),
        }
    }

    /// Every provider: gateway, then majors, then others.
    pub fn all(&self) -> impl Iterator<Item = &ProviderAuth> {
        self.gateway.iter().chain(&self.majors).chain(&self.others)
    }
}
