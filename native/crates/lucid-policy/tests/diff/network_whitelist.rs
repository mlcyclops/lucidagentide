// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//! Differential cases for `network_whitelist`. Store and entry inputs are built with
//! `sanitize_store`, the module's own JSON reader (fixture stores are already sanitized shape).
use super::common::*;
use lucid_policy::json::Value;
use lucid_policy::managed_config::{ManagedEgressPolicy, PolicyList};
use lucid_policy::network_whitelist::*;

const M: &str = "network_whitelist";

fn auth_v(a: &AuthRef) -> Value {
    vobj(vec![
        ("kind", vs(a.kind.as_str())),
        ("vaultRef", vs(&a.vault_ref)),
        ("username", vopt(a.username.as_deref())),
        ("header", vopt(a.header.as_deref())),
        ("note", vopt(a.note.as_deref())),
    ])
}

fn entry_v(e: &WhitelistEntry) -> Value {
    vobj(vec![
        ("id", vs(&e.id)),
        ("kind", vs(e.kind.as_str())),
        ("pattern", vs(&e.pattern)),
        ("zone", vs(e.zone.as_str())),
        ("scope", vs(e.scope.as_str())),
        ("project", vopt(e.project.as_deref())),
        ("callBudget", e.call_budget.map_or(Value::Null, vn)),
        ("auth", e.auth.as_ref().map_or(Value::Null, auth_v)),
        ("addedAt", e.added_at.map_or(Value::Null, vn)),
        ("localAddress", e.local_address.map_or(Value::Null, vb)),
        (
            "loopbackAddress",
            e.loopback_address.map_or(Value::Null, vb),
        ),
        ("noLookup", e.no_lookup.map_or(Value::Null, vb)),
    ])
}

fn posture_v(p: EgressPosture) -> Value {
    vobj(vec![
        ("allowAll", vb(p.allow_all)),
        ("allowWebSearch", vb(p.allow_web_search)),
    ])
}

/// The lists as they stand, not as a loaded policy reads them.
fn managed_of(v: &Value) -> Option<ManagedEgressPolicy> {
    let Value::Object(_) = v else { return None };
    Some(ManagedEgressPolicy {
        allowed_hosts: PolicyList::from_value(v.get("allowedHosts")),
        denied_hosts: PolicyList::from_value(v.get("deniedHosts")),
        ..ManagedEgressPolicy::default()
    })
}

fn host_entry_v(e: &HostEntry) -> Value {
    vobj(vec![
        ("host", vs(&e.host)),
        ("sub", vb(e.sub)),
        ("cidr", vopt(e.cidr.as_deref())),
    ])
}

fn store_v(st: &WhitelistStore) -> Value {
    vobj(vec![
        ("version", vn(f64::from(st.version))),
        ("entries", varr(st.entries.iter().map(entry_v).collect())),
        ("posture", posture_v(st.posture)),
        (
            "dropped",
            if st.dropped.is_empty() {
                Value::Null
            } else {
                varr(st.dropped.iter().map(|p| vs(p)).collect())
            },
        ),
    ])
}

fn store_of(v: &Value) -> Option<WhitelistStore> {
    match v {
        Value::Null => None,
        o => Some(sanitize_store(o)),
    }
}

fn entry_of(v: &Value) -> WhitelistEntry {
    let pick = |k: &str| s(get(v, k)).unwrap_or("");
    let auth = match get(v, "auth") {
        Value::Null => None,
        a => Some(AuthRef {
            kind: pick_auth(a),
            vault_ref: opt_s(get(a, "vaultRef")).unwrap_or_default(),
            username: opt_s(get(a, "username")),
            header: opt_s(get(a, "header")),
            note: opt_s(get(a, "note")),
        }),
    };
    WhitelistEntry {
        id: pick("id").to_string(),
        kind: pick("kind").parse().expect("kind"),
        pattern: pick("pattern").to_string(),
        zone: pick("zone").parse().expect("zone"),
        scope: pick("scope").parse().expect("scope"),
        project: opt_s(get(v, "project")),
        call_budget: get(v, "callBudget").as_f64(),
        auth,
        added_at: get(v, "addedAt").as_f64(),
        local_address: get(v, "localAddress").as_bool(),
        loopback_address: get(v, "loopbackAddress").as_bool(),
        no_lookup: get(v, "noLookup").as_bool(),
    }
}

fn pick_auth(a: &Value) -> AuthKind {
    s(get(a, "kind")).unwrap_or("").parse().expect("auth kind")
}

fn ctx_of(v: &Value) -> WhitelistContext {
    WhitelistContext {
        project: opt_s(get(v, "project")),
        r#loop: match get(v, "loop") {
            Value::Bool(x) => Some(*x),
            _ => None,
        },
    }
}

fn opt_bool(v: &Value) -> Option<bool> {
    if let Value::Bool(x) = v {
        Some(*x)
    } else {
        None
    }
}

fn str_of(v: &Value) -> &str {
    s(v).unwrap_or("")
}

pub(crate) fn run(m: &Value) {
    let Value::Object(fns) = m else {
        panic!("network_whitelist fixture missing")
    };
    for (func, cases) in fns {
        for (idx, c) in arr(cases).iter().enumerate() {
            let i = get(c, "input");
            let want = get(c, "output");
            let a = arr(i);
            let got = match func.as_str() {
                "normalizeHost" => vopt(normalize_host(str_of(i)).as_deref()),
                "parseHostEntry" => {
                    parse_host_entry(str_of(i)).map_or(Value::Null, |e| host_entry_v(&e))
                }
                "ipv4Of" => vopt(ipv4_of(str_of(i)).as_deref()),
                "ipv6Groups" => ipv6_groups(str_of(i)).map_or(Value::Null, |g| {
                    varr(g.into_iter().map(|x| vn(f64::from(x))).collect())
                }),
                "isMetadataHost" => vb(is_metadata_host(str_of(i))),
                "managedHostProblem" => vopt(
                    managed_host_problem(managed_of(&a[0]).as_ref(), str_of(&a[1]))
                        .map(ManagedHostProblem::as_str),
                ),
                "isIpv4" => vb(is_ipv4(str_of(i))),
                "ipv4ToInt" => ipv4_to_int(str_of(i)).map_or(Value::Null, |x| vn(f64::from(x))),
                "matchDomain" => vb(match_domain(str_of(&a[0]), str_of(&a[1]))),
                "matchIp" => vb(match_ip(str_of(&a[0]), str_of(&a[1]))),
                "normProject" => vs(&norm_project(str_of(i))),
                "whitelistMatch" => {
                    let st = store_of(&a[0]);
                    whitelist_match(st.as_ref(), str_of(&a[1]), &ctx_of(&a[2]))
                        .map_or(Value::Null, entry_v)
                }
                "whitelistVerdict" => {
                    let st = store_of(&a[0]);
                    vs(whitelist_verdict(st.as_ref(), str_of(&a[1]), &ctx_of(&a[2])).as_str())
                }
                "withinCallBudget" => vb(within_call_budget(
                    n(&a[0]).expect("fixture number"),
                    n(&a[1]),
                )),
                "sanitizeStore" => store_v(&sanitize_store(i)),
                "sanitizePosture" => posture_v(sanitize_posture(i)),
                "setPosture" => {
                    let p = PartialEgressPosture {
                        allow_all: opt_bool(get(&a[1], "allowAll")),
                        allow_web_search: opt_bool(get(&a[1], "allowWebSearch")),
                    };
                    store_v(&set_posture(&sanitize_store(&a[0]), &p))
                }
                "upsertEntry" => store_v(&upsert_entry(&sanitize_store(&a[0]), &entry_of(&a[1]))),
                "removeEntry" => store_v(&remove_entry(&sanitize_store(&a[0]), str_of(&a[1]))),
                "emptyStore" => store_v(&empty_store()),
                o => panic!("network_whitelist: unknown fn {o}"),
            };
            check(M, func, idx, i, &got, want);
        }
    }
}
