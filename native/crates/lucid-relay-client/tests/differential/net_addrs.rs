//! Differential check for `net_addrs`: runs the Rust port on every fixture input.
use lucid_relay_client::net_addrs::{
    BindAddress, BindKind, IpFamily, RawIface, classify_bind_addresses, with_loopback_fallback,
};
use serde_json::{Value, json};

fn s(v: &Value) -> String {
    v.as_str().expect("string").to_string()
}

fn to_json(list: &[BindAddress]) -> Value {
    Value::Array(
        list.iter()
            .map(|a| json!({ "address": a.address, "family": a.family.as_str(), "kind": a.kind.as_str(), "label": a.label }))
            .collect(),
    )
}

fn from_json(v: &Value) -> Vec<BindAddress> {
    v.as_array()
        .expect("bind list")
        .iter()
        .map(|a| BindAddress {
            address: s(&a["address"]),
            family: match a["family"].as_str() {
                Some("IPv4") => IpFamily::V4,
                Some("IPv6") => IpFamily::V6,
                other => panic!("family {other:?}"),
            },
            kind: match a["kind"].as_str() {
                Some("loopback") => BindKind::Loopback,
                Some("lan") => BindKind::Lan,
                Some("vpn") => BindKind::Vpn,
                Some("other") => BindKind::Other,
                other => panic!("kind {other:?}"),
            },
            label: s(&a["label"]),
        })
        .collect()
}

pub(crate) fn run(cases: &[Value]) {
    for (i, c) in cases.iter().enumerate() {
        let f = c["fn"].as_str().expect("fn");
        let want = &c["output"];
        match f {
            "classifyBindAddresses" => {
                let ifaces: Vec<(String, Vec<RawIface>)> = c["input"]
                    .as_array()
                    .expect("entries")
                    .iter()
                    .map(|e| {
                        let list = e[1]
                            .as_array()
                            .expect("iface list")
                            .iter()
                            .map(|r| RawIface {
                                address: s(&r["address"]),
                                family: s(&r["family"]),
                                internal: r["internal"].as_bool().expect("internal"),
                            })
                            .collect();
                        (s(&e[0]), list)
                    })
                    .collect();
                assert_eq!(
                    to_json(&classify_bind_addresses(&ifaces)),
                    *want,
                    "{f} case {i}"
                );
            }
            "withLoopbackFallback" => {
                assert_eq!(
                    to_json(&with_loopback_fallback(from_json(&c["input"]))),
                    *want,
                    "{f} case {i}"
                );
            }
            other => panic!("net_addrs case {i}: unknown fn {other}"),
        }
    }
}
