// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The owner table against `tools/engine_owners.ts`, run live in bun.

mod common;

use std::collections::BTreeSet;

use common::{bun, repo};
use lucid_engine::owners::{Group, OwnerTable, engine_path};
use serde_json::{Value, json};

const METHODS: [&str; 8] = ["GET", "HEAD", "POST", "DELETE", "OPTIONS", "ANY", "get", ""];

fn table() -> Value {
    let text = std::fs::read_to_string(repo().join("docs/parity/engine-owners.json"));
    serde_json::from_str(&text.expect("the table")).expect("JSON")
}

/// Every path the table names, what each star could stand for, and the paths around them.
fn paths(table: &Value) -> BTreeSet<String> {
    let mut paths: BTreeSet<String> = [
        "/",
        "//",
        "/api",
        "/api/",
        "/nobody",
        "/nobody/at/all",
        "/api/nobody",
        "/index.html",
        "/a b",
        "/api/guides/../guides",
        "/*",
        "/**",
        "/\u{e9}",
        "",
        "api/guides",
    ]
    .map(str::to_owned)
    .into();
    let routes = table["groups"]
        .as_array()
        .expect("groups")
        .iter()
        .flat_map(|g| g["routes"].as_array().expect("routes"));
    for route in routes {
        let (_, path) = route
            .as_str()
            .and_then(|r| r.split_once(' '))
            .expect("METHOD /path");
        for star in ["", "x", "x.y-z", "a/b", "*", "\u{1f600}", "wake"] {
            let path = path.replace("**", star).replace('*', star);
            for around in ["", "/", "x", "/x"] {
                paths.insert(format!("{path}{around}"));
            }
            paths.insert(path.to_uppercase());
            let mut shorter = path.clone();
            shorter.pop();
            paths.insert(shorter);
            paths.insert(format!("/x{path}"));
            if let Some((folder, _)) = path.rsplit_once('/') {
                paths.insert(folder.to_owned());
            }
        }
    }
    paths
}

#[test]
fn every_request_belongs_to_the_same_group_on_both_sides() {
    const SCRIPT: &str = r#"
const { ownerOf, parseTable } = await import("./tools/engine_owners.ts");
const { tables, methods, paths } = await Bun.stdin.json();
console.log(JSON.stringify(tables.map((t) => {
  const { table, problems } = parseTable(JSON.stringify(t));
  if (!table) throw new Error(problems.join("\n"));
  return paths.map((p) => methods.map((m) => ownerOf(table, m, p)?.name ?? null));
})));"#;
    let full = table();
    // Without the entry that takes every path, what no other group names belongs to nobody.
    let mut open = full.clone();
    for group in open["groups"].as_array_mut().expect("groups") {
        let routes = group["routes"].as_array_mut().expect("routes");
        routes.retain(|r| r != "ANY /**");
    }
    // Stars in the places the real table has none.
    let odd = json!({ "version": 1, "groups": [
        { "name": "a", "step": 0, "owner": "rust", "files": [], "routes":
            ["GET /api/*", "ANY /api/*/x", "ANY /api/ch*t", "POST /api/*/*", "GET /*/guides", "ANY /*.js"] },
        { "name": "b", "step": 5, "owner": "typescript", "files": [], "routes":
            ["ANY /api/*", "POST /api/chat", "ANY /api/chat", "ANY /api/*/x/**", "GET /api/*/*", "ANY /api/c*"] }] });
    let paths: Vec<String> = paths(&full).into_iter().collect();
    let tables = [full, open, odd];
    let want = bun(
        SCRIPT,
        &json!({ "tables": tables, "methods": METHODS, "paths": paths }),
    );
    let mut nobody = 0;
    for (n, text) in tables.iter().enumerate() {
        let table = OwnerTable::from_json(&text.to_string()).expect("a valid table");
        for (i, path) in paths.iter().enumerate() {
            for (j, method) in METHODS.iter().enumerate() {
                let got = table.group_of(method, path).map(Group::name);
                nobody += usize::from(got.is_none());
                assert_eq!(json!(got), want[n][i][j], "table {n}: {method} {path:?}");
            }
        }
    }
    assert!(paths.len() > 2000, "only {} paths", paths.len());
    assert!(
        nobody > 5000,
        "only {nobody} requests that belong to nobody"
    );
}

#[test]
fn both_sides_refuse_the_same_tables() {
    const SCRIPT: &str = r#"
const { parseTable } = await import("./tools/engine_owners.ts");
console.log(JSON.stringify((await Bun.stdin.json()).map((t) => parseTable(t).table !== null)));"#;
    let group = |g: &str| format!(r#"{{ "version": 1, "groups": [{g}] }}"#);
    let route = |r: &str| {
        group(&format!(
            r#"{{ "name": "a", "step": 0, "owner": "rust", "routes": [{r}], "files": [] }}"#
        ))
    };
    let mut texts: Vec<String> = [
        "",
        "[]",
        "{}",
        "null",
        r#"{ "version": 1 }"#,
        r#"{ "version": 2, "groups": [] }"#,
        r#"{ "version": "1", "groups": [] }"#,
        r#"{ "version": 1, "groups": [], "more": 1 }"#,
        r#"{ "version": 1, "groups": [] }"#,
    ]
    .map(str::to_owned)
    .into();
    texts.extend(
        [
            r#"{ "name": "a", "step": 0, "owner": "python", "routes": [], "files": [] }"#,
            r#"{ "name": "a", "step": 0, "owner": "Rust", "routes": [], "files": [] }"#,
            r#"{ "name": "a", "step": 0, "routes": [], "files": [] }"#,
            r#"{ "name": "a", "step": -1, "owner": "rust", "routes": [], "files": [] }"#,
            r#"{ "name": "a", "step": 0, "owner": "rust", "routes": [] }"#,
            r#"{ "name": "a", "step": 0, "owner": "rust", "routes": [], "files": [], "note": "" }"#,
            r#"{ "name": "a", "step": 0, "owner": "rust", "routes": [], "files": [{ "file": "omp:a" }] }"#,
            r#"{ "name": "a", "step": 0, "owner": "rust", "routes": [], "files": [{ "file": "omp:a", "by": ["b"], "c": 1 }] }"#,
            r#"{ "name": "a", "step": 0, "owner": "rust", "routes": [], "files": [{ "file": "omp:a", "by": ["b"] }] }"#,
            r#"{ "name": "a", "step": 0, "owner": "rust", "routes": ["ANY /a", "GET /b/*"], "lent": ["GET /a", "POST /a", "GET /b/c"], "files": [] }"#,
            r#"{ "name": "a", "step": 0, "owner": "rust", "routes": ["ANY /a"], "lent": [], "files": [] }"#,
            r#"{ "name": "a", "step": 0, "owner": "rust", "routes": ["ANY /a"], "lent": ["ANY /a"], "files": [] }"#,
            r#"{ "name": "a", "step": 0, "owner": "rust", "routes": ["ANY /a"], "lent": ["PUT /a"], "files": [] }"#,
            r#"{ "name": "a", "step": 0, "owner": "rust", "routes": ["ANY /a"], "lent": ["GET /b"], "files": [] }"#,
            r#"{ "name": "a", "step": 0, "owner": "rust", "routes": ["ANY /a/*"], "lent": ["GET /a/*"], "files": [] }"#,
            r#"{ "name": "a", "step": 0, "owner": "rust", "routes": ["GET /a"], "lent": ["POST /a"], "files": [] }"#,
            r#"{ "name": "a", "step": 0, "owner": "rust", "routes": ["GET /a"], "lent": "GET /a", "files": [] }"#,
        ]
        .map(group),
    );
    texts.extend(
        [
            "1",
            r#""/api/a""#,
            r#""GET""#,
            r#""GET api/a""#,
            r#""get /api/a""#,
            r#""OPTIONS /a""#,
            r#""GET  /a""#,
            r#""GET /a?b""#,
            r#""GET /a b""#,
            r#""GET //a""#,
            r#""GET /a/**/b""#,
            r#""GET /a**""#,
            r#""GET /***""#,
            r#""GET /**""#,
            r#""GET /a/**""#,
            r#""ANY /a/*/b""#,
            r#""GET /a*b*.js""#,
            r#""GET /""#,
        ]
        .map(route),
    );
    let want = bun(SCRIPT, &json!(texts));
    for (text, want) in texts.iter().zip(want.as_array().expect("a list")) {
        assert_eq!(&json!(OwnerTable::from_json(text).is_ok()), want, "{text}");
    }
}

#[test]
fn a_path_is_read_as_the_engine_reads_it() {
    const SCRIPT: &str = r#"
console.log(JSON.stringify((await Bun.stdin.json()).map((t) => {
  try { return new URL("http://127.0.0.1" + t).pathname; } catch { return null; }
})));"#;
    let targets = [
        "/",
        "/api/guides",
        "/api/guides?x=/y",
        "/api/./guides",
        "/api/x/../guides",
        "/api/x/%2e%2E/guides",
        "/..",
        "/api/%2e/guides/",
        "//api/guides",
        "//",
        "/api//guides",
        r"/api\guides",
        r"/x\..\api\guides",
        "/api/guides%2Fa",
        "/%61pi/guides",
        "/a|b^c`{}\"",
        "/?",
        "/a;b=c",
        "/a:80/b",
        "/@b",
        "/%",
        "/%zz",
        "/api/guides/..;/x",
    ];
    let want = bun(SCRIPT, &json!(targets));
    for (target, want) in targets.iter().zip(want.as_array().expect("a list")) {
        assert_eq!(&json!(engine_path(target)), want, "{target}");
    }
}
