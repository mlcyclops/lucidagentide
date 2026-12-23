//! Runs the Rust port on every input in tests/fixtures/differential.json (written by diff/gen.ts from the TS
//! originals) and asserts equal outputs.

mod common;
#[path = "differential/kgw_assets.rs"]
mod kgw_assets;
#[path = "differential/skill_publish.rs"]
mod skill_publish;

use common::*;
use lucid_base::url_policy::plugin_origin;
use lucid_policy::address::blocked_address;
use lucid_skills::guides_manifest::{GUIDE_FILES, guide_file};
use lucid_skills::kgw_url_fetch::*;
use lucid_skills::mcp::{EnvVar, PluginMcpRegistry, PluginMcpServer};
use serde_json::{Value, json};

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/differential.json")).expect("fixture is valid JSON")
}

fn s(v: &Value) -> &str {
    v.as_str().expect("string")
}

fn opt(v: &Value) -> Option<&str> {
    v.as_str()
}

#[test]
fn guides_manifest_matches_ts() {
    let f = fixture();
    let entries: Vec<(&str, &str)> = f["guides"]["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (s(&e[0]), s(&e[1])))
        .collect();
    assert_eq!(GUIDE_FILES, entries.as_slice());
    for c in f["guides"]["cases"].as_array().unwrap() {
        assert_eq!(guide_file(s(&c["id"])), opt(&c["out"]), "{}", c["id"]);
    }
}

#[test]
fn ports_plugin_origin_matches_ts() {
    for c in fixture()["ports"]["cases"].as_array().unwrap() {
        assert_eq!(
            plugin_origin(s(&c["url"])).as_deref(),
            opt(&c["out"]),
            "{}",
            c["url"]
        );
    }
}

fn server(v: &Value) -> PluginMcpServer {
    PluginMcpServer {
        name: s(&v["name"]).into(),
        command: s(&v["command"]).into(),
        args: v["args"]
            .as_array()
            .expect("args is an array")
            .iter()
            .map(|a| s(a).into())
            .collect(),
        env: v["env"]
            .as_array()
            .expect("env is an array")
            .iter()
            .map(|e| EnvVar {
                name: s(&e["name"]).into(),
                value: s(&e["value"]).into(),
            })
            .collect(),
    }
}

#[test]
fn mcp_registry_matches_ts() {
    for sc in fixture()["mcp"].as_array().unwrap() {
        let name = s(&sc["name"]);
        let mut reg = PluginMcpRegistry::default();
        let mut removes = Vec::new();
        for op in sc["ops"].as_array().unwrap() {
            match s(&op["op"]) {
                "set" => reg.set(s(&op["id"]), server(&op["server"])),
                _ => removes.push(reg.remove(s(&op["id"]))),
            }
        }
        let want_removes: Vec<bool> = sc["removes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| b.as_bool().unwrap())
            .collect();
        assert_eq!(removes, want_removes, "{name}: remove results");
        let ts: Vec<PluginMcpServer> = sc["servers"]
            .as_array()
            .unwrap()
            .iter()
            .map(server)
            .collect();
        let bytes: Vec<PluginMcpServer> = sc["byteOrder"]
            .as_array()
            .unwrap()
            .iter()
            .map(server)
            .collect();
        if sc["divergent"].as_bool().unwrap() {
            // Known, documented divergence: TS orders ids with localeCompare, Rust by byte order (PORTING.md).
            assert_eq!(reg.servers(), bytes, "{name}: byte order");
            assert_ne!(
                reg.servers(),
                ts,
                "{name}: the fixture marks this case divergent"
            );
        } else {
            assert_eq!(reg.servers(), ts, "{name}");
        }
    }
}

#[test]
fn blocked_address_matches_ts() {
    for c in fixture()["blocked"].as_array().unwrap() {
        assert_eq!(
            blocked_address(s(&c["ip"])),
            opt(&c["out"]),
            "{:?}",
            c["ip"]
        );
    }
}

#[test]
fn html_to_text_matches_ts() {
    for c in fixture()["html"].as_array().unwrap() {
        let r = html_to_text(s(&c["html"]));
        assert_eq!(
            json!({ "text": r.text, "title": r.title }),
            c["out"],
            "{:?}",
            c["html"]
        );
    }
}

fn b64(input: &str) -> Vec<u8> {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let (mut out, mut acc, mut bits) = (Vec::new(), 0u32, 0);
    for c in input.bytes().filter(|&c| c != b'=') {
        acc = (acc << 6)
            | T.iter()
                .position(|&t| t == c)
                .map(|i| u32::try_from(i).expect("index below 64"))
                .expect("base64");
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(u8::try_from(acc >> bits).expect("a byte"));
            acc &= (1 << bits) - 1;
        }
    }
    out
}

fn result_json(r: &SafeFetchResult) -> Value {
    match r {
        SafeFetchResult::Page {
            text,
            title,
            final_url,
        } => json!({ "ok": true, "text": text, "title": title, "finalUrl": final_url }),
        SafeFetchResult::Refused { reason } => json!({ "ok": false, "reason": reason }),
    }
}

#[test]
fn safe_fetch_text_matches_ts() {
    for sc in fixture()["fetch"].as_array().unwrap() {
        let name = s(&sc["name"]);
        let responses = sc["responses"].as_array().unwrap().clone();
        let f = fetcher(move |_, n, _| {
            let r = &responses[n.min(responses.len() - 1)];
            if let Some(t) = r.get("throw") {
                return Err(s(t).into());
            }
            let headers: Vec<(&str, &str)> = r
                .get("headers")
                .map(|h| {
                    h.as_object()
                        .unwrap()
                        .iter()
                        .map(|(k, v)| (k.as_str(), s(v)))
                        .collect()
                })
                .unwrap_or_default();
            let chunks = r
                .get("chunks")
                .map(|c| c.as_array().unwrap().iter().map(|x| b64(s(x))).collect())
                .unwrap_or_default();
            Ok(resp(
                r.get("status").map_or(200, |x| {
                    u16::try_from(x.as_u64().expect("status is a number")).expect("status fits u16")
                }),
                &headers,
                chunks,
            ))
        });
        let dns_entries: Vec<(String, Vec<String>)> = sc["dns"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(h, a)| {
                (
                    h.clone(),
                    a.as_array()
                        .unwrap()
                        .iter()
                        .map(|x| s(x).to_string())
                        .collect(),
                )
            })
            .collect();
        let refs: Vec<(&str, Vec<&str>)> = dns_entries
            .iter()
            .map(|(h, a)| (h.as_str(), a.iter().map(String::as_str).collect()))
            .collect();
        let slices: Vec<(&str, &[&str])> = refs.iter().map(|(h, a)| (*h, a.as_slice())).collect();
        let d = dns(&slices);
        let o = SafeFetchOptions {
            max_bytes: sc["options"]["maxBytes"]
                .as_u64()
                .map(|n| usize::try_from(n).expect("maxBytes fits usize")),
            ..Default::default()
        };
        let r = safe_fetch_text(s(&sc["url"]), &o, &d, &f);
        assert_eq!(result_json(&r), sc["result"], "{name}: result");
        let calls: Vec<Value> = f
            .calls()
            .iter()
            .map(|c| json!({ "url": c.url, "host": c.host }))
            .collect();
        assert_eq!(Value::Array(calls), sc["calls"], "{name}: calls");
    }
}

#[test]
fn kgw_assets_matches_ts() {
    kgw_assets::run(&fixture()["kgw"]);
}

#[test]
fn skill_publish_matches_ts() {
    skill_publish::run(&fixture()["publish"]);
}
