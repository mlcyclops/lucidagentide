// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//! 10,000 generated addresses and 2,000 names with several of them, judged here and by the TypeScript rules
//! (`diff/gen_addresses.ts` wrote `fixtures/addresses.json`).

use std::borrow::Cow;

use lucid_policy::address::blocked_address;
use lucid_policy::egress_policy::{EgressStore, extract_host};
use lucid_policy::json::Value;
use lucid_policy::managed_config::{ManagedConfig, ManagedEgressPolicy};
use lucid_policy::network_whitelist::{
    WhitelistContext, WhitelistStore, embedded_ipv4, empty_store, sanitize_store,
};
use lucid_policy::resolved::{AddressAsk, Lists, Rank, address_verdict, decide_resolved};
use serde_json::{Value as Json, json};

const FIXTURE: &str = include_str!("fixtures/addresses.json");

struct Setup {
    whitelist: WhitelistStore,
    egress: EgressStore,
    managed: Option<ManagedEgressPolicy>,
}

fn strings(list: &Json) -> Vec<String> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| x.as_str().map(str::to_owned))
        .collect()
}

fn setup(v: &Json) -> Setup {
    let whitelist = match &v["whitelist"] {
        Json::Null => empty_store(),
        w => sanitize_store(&Value::parse(&w.to_string()).expect("a store")),
    };
    let e = &v["egress"];
    let egress = EgressStore {
        danger_mode: e["dangerMode"] == json!(true),
        allow_hosts: strings(&e["allowHosts"]),
        always_ask_hosts: strings(&e["alwaysAskHosts"]),
        unreadable: e["unreadable"] == json!(true),
        ..EgressStore::default()
    };
    let managed = v.get("managed").map(|m| {
        ManagedConfig::parse(&json!({ "security": { "egress": m } }).to_string())
            .expect("a policy")
            .egress_policy()
            .expect("lists")
    });
    Setup {
        whitelist,
        egress,
        managed,
    }
}

fn text(v: &Json) -> &str {
    v.as_str().expect("a string")
}

fn index(v: &Json) -> usize {
    usize::try_from(v.as_u64().expect("an index")).expect("small")
}

/// As the generator writes a verdict: rank, what is remembered, and the sentence without the name in front.
fn code(verdict: Result<(), AddressAsk>, host: &str) -> String {
    let Err(ask) = verdict else {
        return String::new();
    };
    let rank = match ask.rank {
        Rank::Local => 1,
        Rank::Loopback => 2,
        Rank::Listed => 3,
        Rank::Refused => 4,
    };
    let kept = ask.remember.map_or("-", |k| k.as_str());
    let sentence = ask.refused.or(ask.question).unwrap_or_default();
    format!(
        "{rank} {kept} {}",
        sentence.replacen(&format!("{host} "), "", 1)
    )
}

#[test]
fn generated_addresses_are_judged_as_in_typescript() {
    let file: Json = serde_json::from_str(FIXTURE).expect("the fixture parses");
    let setups: Vec<Setup> = file["setups"]
        .as_array()
        .expect("setups")
        .iter()
        .map(setup)
        .collect();
    let ctx = WhitelistContext::default();
    let lists = |s: &Setup| (s.whitelist.clone(), s.egress.clone(), s.managed.clone());
    let rows = file["rows"].as_array().expect("rows");
    assert_eq!(rows.len(), 10_000);
    let mut failed = Vec::new();
    for row in rows {
        let (address, host) = (text(&row[0]), text(&row[2]));
        let (whitelist, egress, managed) = lists(&setups[index(&row[1])]);
        let input = Lists {
            ctx: &ctx,
            managed: managed.as_ref(),
            whitelist: &whitelist,
            egress: &egress,
        };
        let bare = address.split('%').next().unwrap_or_default();
        let target = if bare.contains(':') && !bare.starts_with('[') {
            format!("[{bare}]")
        } else {
            bare.to_owned()
        };
        let embedded = extract_host(&target)
            .and_then(|h| embedded_ipv4(&h).map(Cow::into_owned))
            .unwrap_or_default();
        let got = [
            code(address_verdict(host, address, input), host),
            blocked_address(address).unwrap_or_default().to_owned(),
            embedded,
        ];
        let want = [text(&row[3]), text(&row[4]), text(&row[5])];
        if got != want {
            failed.push(format!("{row}: got {got:?}"));
        }
    }
    let several = file["lists"].as_array().expect("lists");
    assert_eq!(several.len(), 2_000);
    for row in several {
        let host = text(&row[2]);
        let (whitelist, egress, managed) = lists(&setups[index(&row[1])]);
        let input = Lists {
            ctx: &ctx,
            managed: managed.as_ref(),
            whitelist: &whitelist,
            egress: &egress,
        };
        let d = decide_resolved(&format!("https://{host}/"), input, &strings(&row[0]));
        let got = format!(
            "{} {} {} {}",
            d.verdict.as_str(),
            d.via.as_str(),
            d.remember.map_or("-", |k| k.as_str()),
            d.refused.or(d.question).unwrap_or_default()
        );
        if got != text(&row[3]) {
            failed.push(format!("{row}: got {got:?}"));
        }
    }
    assert!(
        failed.is_empty(),
        "{} differ\n{}",
        failed.len(),
        failed
            .iter()
            .take(25)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}
