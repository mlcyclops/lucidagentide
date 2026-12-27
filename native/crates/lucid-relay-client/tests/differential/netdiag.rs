// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Differential check for `netdiag`'s pure helpers: runs the Rust port on every fixture input.
use lucid_relay_client::netdiag::{
    NetEvent, NetSocket, Snapshot, diff_sockets, is_loopback, parse_lsof_line, parse_netstat_line,
    parse_tasklist_csv, port_of, relevant, socket_key,
};
use serde_json::{Value, json};

fn socket(v: &Value) -> NetSocket {
    let s = |k: &str| v[k].as_str().expect("socket field").to_owned();
    NetSocket {
        proto: s("proto"),
        local: s("local"),
        foreign: s("foreign"),
        state: s("state"),
        pid: s("pid"),
        proc: s("proc"),
        port: v["port"].as_i64(),
        loopback: v["loopback"].as_bool().expect("loopback"),
    }
}

fn snapshot(v: &Value) -> Snapshot {
    v.as_array().expect("sockets").iter().map(socket).collect()
}

pub(crate) fn run(cases: &[Value]) {
    for (i, c) in cases.iter().enumerate() {
        let f = c["fn"].as_str().expect("fixture case names its fn");
        let input = &c["input"];
        let got = match f {
            "addr" => {
                let a = input.as_str().expect("address");
                json!({"port": port_of(a), "loopback": is_loopback(a)})
            }
            "netstat" => json!(
                parse_netstat_line(input.as_str().expect("line"), |p| format!("pid {p}"))
                    .map(|s| s.to_json())
            ),
            "lsof" => json!(parse_lsof_line(input.as_str().expect("line")).map(|s| s.to_json())),
            "tasklist" => {
                let mut pairs: Vec<(String, String)> =
                    parse_tasklist_csv(input.as_str().expect("csv"))
                        .into_iter()
                        .collect();
                pairs.sort();
                json!(pairs)
            }
            "socket" => {
                let s = socket(input);
                json!({"key": socket_key(&s), "relevant": relevant(&s)})
            }
            "diff" => {
                let ports: Vec<u16> = input["ports"]
                    .as_array()
                    .expect("ports")
                    .iter()
                    .map(|p| u16::try_from(p.as_u64().expect("port")).expect("fits"))
                    .collect();
                let events = diff_sockets(
                    &snapshot(&input["prev"]),
                    &snapshot(&input["cur"]),
                    1000,
                    &ports,
                );
                json!(events.iter().map(NetEvent::to_json).collect::<Vec<_>>())
            }
            other => panic!("netdiag case {i}: unknown fn {other}"),
        };
        assert_eq!(got, c["output"], "netdiag {f} case {i}");
    }
}
