// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
use super::common::*;
use lucid_policy::account_policy::*;
use lucid_policy::json::Value;

fn kind(v: &Value) -> AccountKind {
    match s(v) {
        Some("key") => AccountKind::Key,
        Some("oauth") => AccountKind::Oauth,
        o => panic!("account_policy: bad kind {o:?}"),
    }
}

fn view_in(v: &Value) -> AccountView {
    AccountView {
        id: opt_s(get(v, "id")).expect("view id"),
        name: opt_s(get(v, "name")).unwrap_or_default(),
        kind: kind(get(v, "kind")),
        active: b(get(v, "active")),
        identity: opt_s(get(v, "identity")),
        key_last4: opt_s(get(v, "keyLast4")),
        parked: match get(v, "parked") {
            Value::Bool(x) => Some(*x),
            _ => None,
        },
        removable: b(get(v, "removable")),
    }
}

fn view_out(a: &AccountView) -> Value {
    let mut kv = vec![
        ("id", vs(&a.id)),
        ("name", vs(&a.name)),
        ("kind", vs(a.kind.as_str())),
        ("active", vb(a.active)),
        ("removable", vb(a.removable)),
        ("identity", vopt(a.identity.as_deref())),
        ("keyLast4", vopt(a.key_last4.as_deref())),
    ];
    if let Some(p) = a.parked {
        kv.push(("parked", vb(p)));
    }
    vobj(kv)
}

pub fn run(m: &Value) {
    let Value::Object(fns) = m else {
        panic!("account_policy: module is not an object")
    };
    for (f, cases) in fns {
        for (i, c) in arr(cases).iter().enumerate() {
            let (input, want) = (get(c, "input"), get(c, "output"));
            let got = match f.as_str() {
                "oauthAccountId" => vs(&oauth_account_id(s(input))),
                "identityLabel" => vs(&identity_label(s(input))),
                "deriveAccounts" => {
                    let args = DeriveArgs {
                        oauth_rows: arr(get(input, "oauthRows"))
                            .iter()
                            .map(|r| OauthRowLite {
                                identity_key: opt_s(get(r, "identityKey")),
                                disabled_cause: opt_s(get(r, "disabledCause")),
                            })
                            .collect(),
                        stored: arr(get(input, "stored"))
                            .iter()
                            .map(|r| StoredAccount {
                                id: opt_s(get(r, "id")).expect("stored id"),
                                name: opt_s(get(r, "name")).unwrap_or_default(),
                                kind: kind(get(r, "kind")),
                                key: opt_s(get(r, "key")),
                                identity_key: opt_s(get(r, "identityKey")),
                                created_at: n(get(r, "createdAt")).unwrap_or(0.0) as _,
                            })
                            .collect(),
                        legacy_key: opt_s(get(input, "legacyKey")),
                        active_id: opt_s(get(input, "activeId")),
                    };
                    varr(derive_accounts(&args).iter().map(view_out).collect())
                }
                "switchOffer" => {
                    let accts: Vec<AccountView> =
                        arr(get(input, "accounts")).iter().map(view_in).collect();
                    match switch_offer(s(get(input, "providerId")).expect("providerId"), &accts) {
                        None => Value::Null,
                        Some(o) => vobj(vec![
                            ("providerId", vs(&o.provider_id)),
                            ("from", vopt(o.from.as_deref())),
                            (
                                "to",
                                vobj(vec![
                                    ("id", vs(&o.to.id)),
                                    ("name", vs(&o.to.name)),
                                    ("kind", vs(o.to.kind.as_str())),
                                ]),
                            ),
                        ]),
                    }
                }
                "oneActiveKeep" => {
                    let rows: Vec<ActiveRow> = arr(get(input, "active"))
                        .iter()
                        .map(|r| ActiveRow {
                            identity_key: opt_s(get(r, "identityKey")),
                            updated_at: n(get(r, "updatedAt")).unwrap_or(0.0) as _,
                        })
                        .collect();
                    match one_active_keep(&rows, s(get(input, "activeId"))) {
                        None => Value::Null,
                        Some(k) => vobj(vec![("identityKey", vopt(k.identity_key.as_deref()))]),
                    }
                }
                // TS takes unknown; any non-string input is null without calling Rust.
                "validAccountName" => match s(input) {
                    Some(t) => vopt(valid_account_name(t).as_deref()),
                    None => Value::Null,
                },
                other => panic!("account_policy: unknown fn {other}"),
            };
            check("account_policy", f, i, input, &got, want);
        }
    }
}
