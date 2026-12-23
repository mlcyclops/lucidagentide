// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//! Differential checks for `egress_policy`.

use crate::common::{arr, b, check, get, s, strs, varr, vb, vobj, vopt, vs};
use lucid_policy::egress_policy::*;
use lucid_policy::json::Value;
use lucid_policy::managed_config::{ManagedEgressPolicy, PolicyList};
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
        ("unreadable", vb(x.unreadable)),
    ])
}

/// A `STORES` entry of the case file.
fn store_of(v: &Value) -> EgressStore {
    EgressStore {
        danger_mode: b(get(v, "dangerMode")),
        allow_hosts: strs(get(v, "allowHosts")),
        always_ask_hosts: strs(get(v, "alwaysAskHosts")),
        unreadable: b(get(v, "unreadable")),
        bad_pins: Vec::new(),
    }
}

const CHOICES: [&str; 5] = ["allow-once", "allow-site", "ask-site", "danger", "deny"];

fn url_view(url: &str, stores: &[EgressStore]) -> Value {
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
                stores[3..5]
                    .iter()
                    .flat_map(|st| {
                        CHOICES.iter().map(|c| {
                            let c = c.parse().expect("choice");
                            store_value(&apply_egress_choice(st, url, c))
                        })
                    })
                    .collect(),
            ),
        ),
    ])
}

/// One letter per URL: the layer that allowed it, or "." for a prompt.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "the `allowAll` flag of the case"
)]
fn decisions(
    urls: &[String],
    wl: &WhitelistStore,
    managed: Option<&ManagedEgressPolicy>,
    store: &EgressStore,
    allow_all: bool,
) -> String {
    let mut wl = wl.clone();
    wl.posture.allow_all = allow_all;
    let ctx = WhitelistContext::default();
    urls.iter()
        .map(|url| {
            let d = decide_egress(url, &ctx, managed, &wl, store);
            match (d.verdict, d.via) {
                (EgressVerdict::Prompt, _) => '.',
                (_, EgressVia::Whitelist) => 'W',
                (_, EgressVia::AllowAll) => 'A',
                (_, EgressVia::Host) => 'H',
            }
        })
        .collect()
}

/// The policy as it stands, not as a loaded one reads.
fn managed_policy(v: &Value) -> Option<ManagedEgressPolicy> {
    let policy = Value::parse(s(v)?).expect("policy parses");
    Some(ManagedEgressPolicy {
        allowed_hosts: PolicyList::from_value(policy.get("allowedHosts")),
        denied_hosts: PolicyList::from_value(policy.get("deniedHosts")),
        disable_danger_mode: b(get(&policy, "disableDangerMode")),
        lock: false,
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
    let fixed = get(&arr(get(m, "fixed"))[0], "input");
    let urls = strs(get(fixed, "urls"));
    let wl = sanitize_store(get(fixed, "whitelist"));
    let stores: Vec<EgressStore> = arr(get(fixed, "stores")).iter().map(store_of).collect();
    for (i, c) in arr(get(m, "url")).iter().enumerate() {
        let (input, want) = (get(c, "input"), get(c, "output"));
        let got = url_view(s(get(input, "url")).expect("url"), &stores);
        check("egress_policy", "url", i, input, &got, want);
    }
    for (i, c) in arr(get(m, "managed")).iter().enumerate() {
        let (input, want) = (get(c, "input"), get(c, "output"));
        let managed = managed_policy(get(input, "managed"));
        let managed = managed.as_ref();
        let clamped = stores
            .iter()
            .map(|st| store_value(&clamp_egress(st, managed)))
            .collect();
        let decided = stores
            .iter()
            .flat_map(|st| {
                [true, false].map(|allow_all| vs(&decisions(&urls, &wl, managed, st, allow_all)))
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
            ("decisions", varr(decided)),
            ("posture", varr(vec![posture(true), posture(false)])),
            ("entries", entries(&urls, &wl, managed, false)),
            ("loopEntries", entries(&urls, &wl, managed, true)),
        ]);
        check("egress_policy", "managed", i, input, &got, want);
    }
}
