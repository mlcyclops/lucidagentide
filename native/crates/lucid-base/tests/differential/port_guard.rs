// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

#![expect(
    clippy::ref_option,
    reason = "test helper takes the same Option reference shape as the API under test"
)]
#![expect(
    clippy::unwrap_used,
    reason = "test code: a panic is the assertion, fixtures are known-good"
)]

use std::collections::HashMap;

use lucid_base::exe_path::powershell_exe;
use lucid_base::port_guard::{
    HealthVerdict, PortIncidentInput, SquatterInfo, format_port_incident, format_squatter,
    health_verdict, owner_probe_spec, parse_owner_probe,
};
use serde_json::{Value, json};

fn squatter_in(v: &Value) -> Option<SquatterInfo> {
    let s = |k: &str| v[k].as_str().map(str::to_string);
    v.is_object().then(|| SquatterInfo {
        pid: v["pid"].as_i64(),
        name: s("name"),
        started_at: s("startedAt"),
        command: s("command"),
        parent_pid: v["parentPid"].as_i64(),
    })
}

fn squatter_out(s: &Option<SquatterInfo>) -> Value {
    match s {
        None => Value::Null,
        Some(s) => json!({
            "pid": s.pid,
            "name": s.name,
            "startedAt": s.started_at,
            "command": s.command,
            "parentPid": s.parent_pid,
        }),
    }
}

fn verdict(s: &str) -> HealthVerdict {
    [
        HealthVerdict::Ours,
        HealthVerdict::ForeignMissingNonce,
        HealthVerdict::ForeignWrongNonce,
        HealthVerdict::NotReady,
    ]
    .into_iter()
    .find(|v| v.as_str() == s)
    .unwrap()
}

#[test]
fn diff_port_guard() {
    let all = super::common::fixture();
    let fx = &all["port_guard"];
    let cases = |f: &str| {
        let list = fx[f].as_array().unwrap().clone();
        assert!(list.len() >= 10, "{f}");
        list
    };

    for c in cases("healthVerdict") {
        let i = &c["input"];
        let got = health_verdict(
            i["nonce"].as_str().unwrap(),
            i["httpOk"].as_bool().unwrap(),
            i.get("body"),
        );
        assert_eq!(json!(got.as_str()), c["output"], "healthVerdict {i}");
        assert_eq!(got.to_string(), got.as_str());
    }
    for c in cases("formatSquatter") {
        let got = format_squatter(squatter_in(&c["input"]).as_ref());
        assert_eq!(json!(got), c["output"], "formatSquatter {}", c["input"]);
    }
    for c in cases("formatPortIncident") {
        let i = &c["input"];
        let s = |k: &str| i[k].as_str().unwrap().to_string();
        let got = format_port_incident(&PortIncidentInput {
            port: u16::try_from(i["port"].as_u64().unwrap()).unwrap(),
            product_name: s("productName"),
            app_version: s("appVersion"),
            platform: s("platform"),
            engine_description: s("engineDescription"),
            verdict: verdict(i["verdict"].as_str().unwrap()),
            observed: squatter_in(&i["observed"]),
        });
        assert_eq!(json!(got), c["output"], "formatPortIncident {i}");
    }
    let env = HashMap::new();
    let ps = powershell_exe(&env);
    for c in cases("ownerProbeSpec") {
        let i = &c["input"];
        let spec = owner_probe_spec(
            i["platform"].as_str().unwrap(),
            u16::try_from(i["port"].as_u64().unwrap()).unwrap(),
            &env,
        );
        let got = spec.map(|s| {
            let cmd = if s.cmd == ps {
                "<powershell>".to_string()
            } else {
                s.cmd
            };
            json!({ "cmd": cmd, "args": s.args })
        });
        assert_eq!(json!(got), c["output"], "ownerProbeSpec {i}");
    }
    for c in cases("parseOwnerProbe") {
        let i = &c["input"];
        let got = parse_owner_probe(
            i["platform"].as_str().unwrap(),
            i["stdout"].as_str().unwrap(),
        );
        assert_eq!(squatter_out(&got), c["output"], "parseOwnerProbe {i}");
    }
}
