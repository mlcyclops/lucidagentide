// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `folders` behind the front door: the listings compared with `desktop/fs_browse.ts` run by bun, and the
//! folder dialog with a stand-in for the window.

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use common::{Conn, Door, Folder, bun, door_with, up};
use lucid_base::native_dialog::{NativePickOpts, NativePickResult};
use lucid_engine::folders::Folders;
use lucid_engine::owners::OwnerTable;
use lucid_engine::proxy::Limits;
use lucid_policy::managed_config::{GroupPolicy, PolicySources};
use serde_json::{Value, json};

const TOKEN: &str = "ui-token-ui-token-ui-token-ui-to";

const TYPESCRIPT: &str = r#"
const { listDir } = await import("./desktop/fs_browse.ts");
const { home, roots, wants } = await Bun.stdin.json();
console.log(JSON.stringify(wants.map((want) => ({ ok: true, data: listDir(want, { home, allowedRoots: roots }) }))));
"#;

/// Answers as the dialog would, with what it was asked in `reason`.
fn pick(opts: &NativePickOpts) -> NativePickResult {
    let mut picked =
        pick_folder_like((opts.title.as_deref() != Some("cancel")).then_some("/picked"));
    if opts.title.as_deref() == Some("none") {
        picked.supported = false;
        picked.path = None;
        picked.reason = Some("no dialog here".to_owned());
    }
    picked
}

fn pick_folder_like(folder: Option<&str>) -> NativePickResult {
    NativePickResult {
        supported: true,
        path: folder.map(str::to_owned),
        reason: None,
    }
}

/// A door whose organization policy is that of the file `policy` names, if any.
async fn front(home: &Folder, policy: Option<PathBuf>) -> Door {
    let sources = PolicySources {
        machine: home.0.join("no-machine-policy.json"),
        variable: policy,
        registry: GroupPolicy::Absent,
    };
    let folders = Arc::new(Folders::new(home.0.clone(), &home.0, sources).with_dialog(pick));
    let owners = OwnerTable::embedded()
        .with_owners(r#"{"folders":"rust"}"#)
        .expect("a table");
    door_with(
        up("127.0.0.1:1".parse().expect("an address")),
        owners,
        Limits::default(),
        |door| door.with_locals(TOKEN.to_owned(), vec![folders]),
    )
    .await
}

async fn send(door: &Door, method: &str, target: &str, token: &str, body: &str) -> (u16, Vec<u8>) {
    let addr = door.addr;
    let (status, _, body) = Conn::open(addr)
        .await
        .ask(format!(
            "{method} {target} HTTP/1.1\r\nHost: {addr}\r\nx-lucid-token: {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ))
        .await;
    (status, body)
}

fn made(at: &Path) {
    std::fs::create_dir_all(at).expect("made");
}

#[tokio::test]
async fn every_listing_is_that_of_typescript() {
    let home = Folder::new();
    for dir in [
        "work/.git",
        "Zeta",
        "alpha",
        ".hidden",
        "with space",
        "work/inner",
    ] {
        made(&home.0.join(dir));
    }
    std::fs::write(home.0.join("a-file"), "x").expect("written");
    let door = front(&home, None).await;
    let at = |rest: &str| format!("{}{rest}", home.0.to_str().expect("text"));
    let wants = [
        None,
        Some(String::new()),
        Some(at("")),
        Some(at("/work")),
        Some(at("/work/inner/..")),
        Some(at("/with space")),
        Some(at("/a-file")),
        Some(at("/missing")),
        Some("/".to_owned()),
    ];
    let theirs = bun(
        TYPESCRIPT,
        &json!({ "home": home.0, "roots": null, "wants": wants }),
    );
    for (i, want) in wants.iter().enumerate() {
        let query = want.as_ref().map_or_else(String::new, |w| {
            let encoded: String = url::form_urlencoded::byte_serialize(w.as_bytes()).collect();
            format!("?path={encoded}")
        });
        let (status, body) = send(&door, "GET", &format!("/api/fs/list{query}"), TOKEN, "").await;
        let body: Value = serde_json::from_slice(&body).expect("JSON");
        assert_eq!((status, &body), (200, &theirs[i]), "{want:?}");
    }
    assert!(theirs[2]["data"]["dirs"].as_array().map(Vec::len) >= Some(4));
}

#[tokio::test]
async fn a_managed_root_bounds_the_listing_as_in_typescript() {
    let home = Folder::new();
    made(&home.0.join("allowed").join("inner"));
    made(&home.0.join("other"));
    let allowed = home.0.join("allowed");
    let policy = home.0.join("policy.json");
    std::fs::write(&policy, json!({ "workspaceRoots": [allowed] }).to_string()).expect("written");
    let door = front(&home, Some(policy)).await;
    let wants = [
        None,
        Some(home.0.join("other")),
        Some(allowed.join("inner")),
    ];
    let theirs = bun(
        TYPESCRIPT,
        &json!({ "home": home.0, "roots": [allowed], "wants": wants }),
    );
    for (i, want) in wants.iter().enumerate() {
        let query = want.as_ref().map_or_else(String::new, |w| {
            let text = w.to_str().expect("text").as_bytes();
            let encoded: String = url::form_urlencoded::byte_serialize(text).collect();
            format!("?path={encoded}")
        });
        let (status, body) = send(&door, "GET", &format!("/api/fs/list{query}"), TOKEN, "").await;
        let body: Value = serde_json::from_slice(&body).expect("JSON");
        assert_eq!((status, &body), (200, &theirs[i]), "{want:?}");
    }
}

#[tokio::test]
async fn the_dialog_answers_as_the_engine_does() {
    let home = Folder::new();
    let door = front(&home, None).await;
    for (body, data) in [
        ("{}", json!({ "supported": true, "path": "/picked" })),
        (
            r#"{"title":"cancel","buttonLabel":7}"#,
            json!({ "supported": true, "path": null }),
        ),
        (
            r#"{"title":"none"}"#,
            json!({ "supported": false, "path": null, "reason": "no dialog here" }),
        ),
    ] {
        let (status, answer) = send(&door, "POST", "/api/fs/pickfolder", TOKEN, body).await;
        let answer: Value = serde_json::from_slice(&answer).expect("JSON");
        assert_eq!(
            (status, answer),
            (200, json!({ "ok": true, "data": data })),
            "{body}"
        );
    }
    for body in ["", "null"] {
        let (status, _) = send(&door, "POST", "/api/fs/pickfolder", TOKEN, body).await;
        assert_eq!(status, 500, "{body}");
    }
}

#[tokio::test]
async fn every_route_needs_the_ui_token() {
    let home = Folder::new();
    let door = front(&home, None).await;
    for (method, target) in [("GET", "/api/fs/list"), ("POST", "/api/fs/pickfolder")] {
        let (status, body) = send(&door, method, target, "no", "{}").await;
        assert_eq!((status, &body[..]), (403, &b"forbidden"[..]), "{target}");
    }
}
