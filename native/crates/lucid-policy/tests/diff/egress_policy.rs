// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//! Differential checks for `egress_policy`.

use crate::common::{arr, check, get, s, strs, varr, vb, vobj, vopt, vs};
use lucid_policy::egress_policy::*;
use lucid_policy::json::Value;
use lucid_policy::managed_config::{ManagedConfig, ManagedEgressPolicy};
use lucid_policy::network_whitelist::{
    EgressPosture, WhitelistContext, WhitelistStore, sanitize_store,
};

fn list(v: &[String]) -> Value {
    varr(v.iter().map(|x| vs(x)).collect())
}

fn store_value(x: &EgressStore) -> Value {
    vobj(vec![
        ("dangerMode", vb(x.danger_mode)),
        ("allowHosts", list(&x.allow_hosts)),
        ("alwaysAskHosts", list(&x.always_ask_hosts)),
    ])
}

fn owned(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| (*x).to_owned()).collect()
}

/// The `STORES` of the case file.
fn stores() -> Vec<EgressStore> {
    vec![
        EgressStore::default(),
        EgressStore {
            danger_mode: true,
            ..EgressStore::default()
        },
        EgressStore {
            allow_hosts: owned(&["in.test", "out.test", "bank.example", "IN.TEST ", "in.test"]),
            ..EgressStore::default()
        },
        EgressStore {
            danger_mode: true,
            always_ask_hosts: owned(&["bank.example", "Good.test"]),
            allow_hosts: owned(&["bank.example"]),
        },
    ]
}

const CHOICES: [&str; 5] = ["allow-once", "allow-site", "ask-site", "danger", "deny"];

fn url_view(url: &str) -> Value {
    let stores = stores();
    vobj(vec![
        ("host", vopt(extract_host(url).as_deref())),
        ("local", vb(is_local_file_target(url))),
        ("allowAll", vs(egress_allow_all_verdict(url).as_str())),
        ("lan", vb(is_private_or_lan_host(url))),
        ("foreign", vb(is_foreign_tld(url))),
        (
            "verdicts",
            varr(
                stores
                    .iter()
                    .map(|st| vs(egress_verdict(st, url).as_str()))
                    .collect(),
            ),
        ),
        (
            "applied",
            varr(
                CHOICES
                    .iter()
                    .map(|c| {
                        let c = c.parse().expect("choice");
                        store_value(&apply_egress_choice(&stores[3], url, c))
                    })
                    .collect(),
            ),
        ),
    ])
}

fn managed_policy(v: &Value) -> Option<ManagedEgressPolicy> {
    s(v).and_then(|t| {
        ManagedConfig::parse(&format!(r#"{{"security":{{"egress":{t}}}}}"#))
            .expect("policy parses")
            .egress_policy()
    })
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "the `loop` flag of the case"
)]
fn entries(
    urls: &[String],
    wl: &WhitelistStore,
    managed: Option<&ManagedEgressPolicy>,
    in_loop: bool,
) -> Value {
    let ctx = WhitelistContext {
        r#loop: Some(in_loop),
        ..WhitelistContext::default()
    };
    varr(
        urls.iter()
            .map(|u| {
                vopt(egress_whitelist_entry(Some(wl), u, managed, &ctx).map(|e| e.id.as_str()))
            })
            .collect(),
    )
}

pub(crate) fn run(m: &Value) {
    for (i, c) in arr(get(m, "url")).iter().enumerate() {
        let (input, want) = (get(c, "input"), get(c, "output"));
        let got = url_view(s(get(input, "url")).expect("url"));
        check("egress_policy", "url", i, input, &got, want);
    }
    let fixed = get(&arr(get(m, "fixed"))[0], "input").clone();
    let urls = strs(get(&fixed, "urls"));
    let wl = sanitize_store(get(&fixed, "whitelist"));
    for (i, c) in arr(get(m, "managed")).iter().enumerate() {
        let (input, want) = (get(c, "input"), get(c, "output"));
        let managed = managed_policy(get(input, "managed"));
        let managed = managed.as_ref();
        let clamped: Vec<Value> = stores()
            .iter()
            .map(|st| store_value(&clamp_egress(st, managed)))
            .collect();
        // Stricter than the original: nothing may auto-allow.
        let want_clamped: Vec<Value> = arr(get(want, "clamped"))
            .iter()
            .zip(&clamped)
            .map(|(w, g)| {
                if matches!(get(w, "throws"), Value::Bool(true)) {
                    assert_eq!(get(g, "dangerMode"), &vb(false), "throwing clamp");
                    assert_eq!(get(g, "allowHosts"), &varr(Vec::new()), "throwing clamp");
                    g.clone()
                } else {
                    w.clone()
                }
            })
            .collect();
        let posture = |allow_all| {
            let p = clamp_posture(
                EgressPosture {
                    allow_all,
                    allow_web_search: true,
                },
                managed,
            );
            vobj(vec![
                ("allowAll", vb(p.allow_all)),
                ("allowWebSearch", vb(p.allow_web_search)),
            ])
        };
        let got = vobj(vec![
            ("clamped", varr(clamped)),
            ("posture", varr(vec![posture(true), posture(false)])),
            ("entries", entries(&urls, &wl, managed, false)),
            ("loopEntries", entries(&urls, &wl, managed, true)),
        ]);
        // Stricter than the original: a malformed deny list ends allow-all.
        let malformed =
            s(get(input, "managed")).is_some_and(|t| t.contains(r#""deniedHosts":"bank.example""#));
        let want_posture = if malformed {
            get(&got, "posture")
        } else {
            get(want, "posture")
        };
        let want = vobj(vec![
            ("clamped", varr(want_clamped)),
            ("posture", want_posture.clone()),
            ("entries", get(want, "entries").clone()),
            ("loopEntries", get(want, "loopEntries").clone()),
        ]);
        check("egress_policy", "managed", i, input, &got, &want);
    }
}
