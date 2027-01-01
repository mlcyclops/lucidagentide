// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
use crate::common::*;
use lucid_policy::json::Value;
use lucid_policy::lockdown_route::*;

const M: &str = "lockdown_route";

fn providers(v: &Value) -> Option<Vec<EnclaveProviderRef>> {
    if matches!(v, Value::Null) {
        return None;
    }
    Some(
        arr(v)
            .iter()
            .map(|p| EnclaveProviderRef {
                omp_provider: opt_s(get(p, "ompProvider")).unwrap_or_default(),
                enabled: b(get(p, "enabled")),
                enclave: match get(p, "enclave") {
                    Value::Bool(x) => Some(*x),
                    _ => None,
                },
                base_url: opt_s(get(p, "baseUrl")),
            })
            .collect(),
    )
}

/// Builds the crate's set type from a prototype value of that type.
fn like<S: FromIterator<String>>(_proto: &S, v: &Value) -> S {
    strs(v).into_iter().collect()
}

/// Set output compared order-insensitively (Rust set type may not keep TS insertion order).
fn sorted(mut v: Vec<String>) -> Value {
    v.sort();
    varr(v.iter().map(|x| vs(x)).collect())
}

pub(crate) fn run(m: &Value) {
    let Value::Object(fns) = m else {
        panic!("{M}: not an object")
    };
    let proto = enclave_provider_set(None, false);
    for (f, cases) in fns {
        for (i, c) in arr(cases).iter().enumerate() {
            let (inp, want) = (get(c, "input"), get(c, "output"));
            let (got, want) = match f.as_str() {
                "isAsksageRouted" => (vb(is_asksage_routed(s(inp).unwrap_or(""))), want.clone()),
                "enclaveProviderSet" | "enclaveHostSet" => {
                    let p = providers(get(inp, "providers"));
                    let locked = b(get(inp, "managedLocked"));
                    let set = if f == "enclaveProviderSet" {
                        enclave_provider_set(p.as_deref(), locked)
                    } else {
                        enclave_host_set(p.as_deref(), locked)
                    };
                    (sorted(set.iter().cloned().collect()), sorted(strs(want)))
                }
                "isLockdownRoutable" => {
                    let set = like(&proto, get(inp, "enclaveProviders"));
                    (
                        vb(is_lockdown_routable(
                            s(get(inp, "value")).unwrap_or(""),
                            &set,
                        )),
                        want.clone(),
                    )
                }
                "lockdownToggleDecision" => {
                    let d = lockdown_toggle_decision(LockdownToggleInput {
                        enable: b(get(inp, "enable")),
                        asksage_configured: b(get(inp, "asksageConfigured")),
                        providers: providers(get(inp, "providers")),
                        managed_locked: b(get(inp, "managedLocked")),
                    });
                    (
                        vobj(vec![
                            ("ok", vb(d.ok)),
                            ("reason", vopt(d.reason.as_deref())),
                        ]),
                        want.clone(),
                    )
                }
                "httpHost" => (vopt(http_host(s(inp)).as_deref()), want.clone()),
                "isLoopbackHost" => (vb(is_loopback_host(s(inp).unwrap_or(""))), want.clone()),
                "lockdownEgressExempt" => {
                    let set = like(&proto, get(inp, "enclaveHosts"));
                    (
                        vb(lockdown_egress_exempt(s(get(inp, "target")), &set)),
                        want.clone(),
                    )
                }
                "lockdownVoiceVerdict" => {
                    let set = like(&proto, get(inp, "enclaveHosts"));
                    let kind = match s(get(inp, "kind")) {
                        Some("tts") => VoiceKind::Tts,
                        Some("stt") => VoiceKind::Stt,
                        Some("music") => VoiceKind::Music,
                        k => panic!("{M}: bad kind {k:?}"),
                    };
                    let v = lockdown_voice_verdict(
                        b(get(inp, "locked")),
                        kind,
                        s(get(inp, "engine")).unwrap_or(""),
                        s(get(inp, "url")),
                        &set,
                    );
                    (
                        vobj(vec![("allowed", vb(v.allowed)), ("reason", vs(&v.reason))]),
                        want.clone(),
                    )
                }
                other => panic!("{M}: unknown fn {other}"),
            };
            check(M, f, i, inp, &got, &want);
        }
    }
}
