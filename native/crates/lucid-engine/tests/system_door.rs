// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `system` behind the front door, compared with `desktop/system_profile.ts` run by bun on this machine: the
//! fields, and the values that do not change from one reading to the next.

#![cfg(target_os = "linux")]

mod common;

use std::sync::Arc;

use common::{Conn, Door, bun, door_with, up};
use lucid_engine::owners::OwnerTable;
use lucid_engine::proxy::Limits;
use lucid_engine::system::System;
use serde_json::{Value, json};

const TOKEN: &str = "ui-token-ui-token-ui-token-ui-to";

const TYPESCRIPT: &str = r#"
const s = await import("./desktop/system_profile.ts");
const snap = await s.sampleSystem();
console.log(JSON.stringify({ ok: true, data: { snap, verdict: s.assessSystem(snap), procs: s.topProcesses() } }));
"#;

async fn front() -> Door {
    let owners = OwnerTable::embedded()
        .with_owners(r#"{"system":"rust"}"#)
        .expect("a table");
    door_with(
        up("127.0.0.1:1".parse().expect("an address")),
        owners,
        Limits::default(),
        |door| door.with_locals(TOKEN.to_owned(), vec![Arc::new(System::default())]),
    )
    .await
}

async fn get(door: &Door, target: &str, token: &str) -> (u16, Vec<u8>) {
    let addr = door.addr;
    let (status, _, body) = Conn::open(addr)
        .await
        .ask(format!(
            "GET {target} HTTP/1.1\r\nHost: {addr}\r\nx-lucid-token: {token}\r\n\r\n"
        ))
        .await;
    (status, body)
}

fn keys(value: &Value) -> Vec<&str> {
    let mut keys: Vec<&str> = value
        .as_object()
        .expect("an object")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    keys
}

#[tokio::test]
async fn the_reading_has_the_shape_and_the_fixed_values_of_typescript() {
    let door = front().await;
    let theirs = bun(TYPESCRIPT, &json!({}));
    let (status, body) = get(&door, "/api/system?fresh=1", TOKEN).await;
    let ours: Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!((status, &ours["ok"]), (200, &json!(true)));
    for part in ["snap", "verdict"] {
        assert_eq!(
            keys(&ours["data"][part]),
            keys(&theirs["data"][part]),
            "{part}"
        );
    }
    for fixed in ["cpuModel", "cores", "memTotalMB"] {
        assert_eq!(
            ours["data"]["snap"][fixed], theirs["data"]["snap"][fixed],
            "{fixed}"
        );
    }
    let busy = ours["data"]["snap"]["cpuBusyPct"]
        .as_u64()
        .expect("sampled");
    assert!(busy <= 100);
    assert_eq!(
        keys(&ours["data"]["procs"][0]),
        keys(&theirs["data"]["procs"][0])
    );

    // A second request within five seconds gets the same reading.
    let (_, again) = get(&door, "/api/system", TOKEN).await;
    assert_eq!(again, body);

    // The knowledge world's verdict is a part of that reading, also when it asks for a fresh one.
    let (status, verdict) = get(&door, "/api/kgw/system?fresh=1", TOKEN).await;
    let verdict: Value = serde_json::from_slice(&verdict).expect("JSON");
    let snap = &ours["data"]["snap"];
    let want = json!({ "ok": true, "data": {
        "level": ours["data"]["verdict"]["level"],
        "cpuBusyPct": snap["cpuBusyPct"],
        "memFreeMB": snap["memFreeMB"],
    } });
    assert_eq!((status, verdict), (200, want));
}

#[tokio::test]
async fn the_route_needs_the_ui_token() {
    let door = front().await;
    let (status, body) = get(&door, "/api/system", "no").await;
    assert_eq!((status, &body[..]), (403, &b"forbidden"[..]));
}
