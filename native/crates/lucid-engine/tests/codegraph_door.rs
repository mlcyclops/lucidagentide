// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `code-graph` behind the front door, compared with `desktop/code_graph.ts` and `desktop/symbol_graph.ts`
//! run by bun on the same workspace.

mod common;

use std::path::Path;
use std::sync::{Arc, Mutex};

use common::{Conn, Door, Folder, SmallEngine, bun, door_with, up};
use lucid_engine::codegraph::CodeGraphs;
use lucid_engine::owners::OwnerTable;
use lucid_engine::proxy::Limits;
use serde_json::{Value, json};

const TOKEN: &str = "ui-token-ui-token-ui-token-ui-to";

/// The handler of `desktop/dev.ts` over the real modules. `steps` are its requests. A POST of the symbol level is
/// left to TypeScript; here it writes a graph of the shape `ingestSymbolGraph` saves, which needs no compiler.
const TYPESCRIPT: &str = r#"
const c = await import("./desktop/code_graph.ts");
const s = await import("./desktop/symbol_graph.ts");
const { writeFileSync } = await import("node:fs");
const { root, steps } = await Bun.stdin.json();
const symbols = { level: "symbol", nodes: [{ id: "src/a.ts#a", name: "a", kind: "function", trust: "trusted", count: 1 }],
  edges: [{ from: "src/a.ts#a", to: "src/b.ts#b", relation: "calls" }], root, fileCount: 4, symbolCount: 1, edgeCount: 1, updatedAt: 1790000000000 };
console.log(JSON.stringify(steps.map(([method, level]) => {
  if (method === "POST") {
    if (level === "symbol") { writeFileSync(root + "/.omp/codegraph-symbol.json", JSON.stringify(symbols)); return null; }
    const g = c.ingestCodeGraph(root);
    return { ok: true, data: { level, ingested: true, root, fileCount: g.fileCount, symbolCount: 0, edgeCount: g.edgeCount, updatedAt: g.updatedAt, nodes: g.nodes, edges: g.edges } };
  }
  const g = level === "symbol" ? s.loadSymbolGraph(root) : c.loadCodeGraph(root);
  const symCount = level === "symbol" ? (g?.symbolCount ?? 0) : 0;
  return { ok: true, data: { level, ingested: !!g, root, fileCount: g?.fileCount ?? 0, symbolCount: symCount, edgeCount: g?.edgeCount ?? 0, updatedAt: g?.updatedAt ?? 0, nodes: g?.nodes ?? [], edges: g?.edges ?? [] } };
})));
"#;

fn put(at: &Path, text: &str) {
    std::fs::create_dir_all(at.parent().expect("a folder")).expect("made");
    std::fs::write(at, text).expect("written");
}

fn workspace(root: &Path) {
    put(
        &root.join("src/a.ts"),
        "import { b } from \"./b\";\nexport function a() { return b(); }\n",
    );
    put(
        &root.join("src/b.ts"),
        "export function b() { return 1; }\n",
    );
    put(
        &root.join("lib/c.js"),
        "const a = require('../src/a');\nexport const c = () => a;\n",
    );
    put(&root.join("lib/index.ts"), "export * from \"./c\";\n");
    put(
        &root.join("node_modules/x/index.js"),
        "export const x = 1;\n",
    );
}

struct Front {
    door: Door,
    /// The requests the TypeScript engine got.
    passed: Arc<Mutex<Vec<String>>>,
    _engine: SmallEngine,
}

async fn front(home: &Folder, root: &Path) -> Front {
    let settings = home.0.join("lucid-gui.json");
    std::fs::write(&settings, json!({ "workspace": root }).to_string()).expect("written");
    let graphs = Arc::new(CodeGraphs::new(&home.0, &home.0, settings));
    let owners = OwnerTable::embedded()
        .with_owners(r#"{"code-graph":"rust"}"#)
        .expect("a table");
    let passed = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&passed);
    let engine = SmallEngine::start(move |mut c: Conn| {
        let seen = Arc::clone(&seen);
        async move {
            while let Some(head) = c.head().await {
                let body = c.body(&head).await;
                let line = head.split(" HTTP/").next().expect("a line").to_owned();
                seen.lock()
                    .expect("lock poisoned")
                    .push(format!("{line} {}", String::from_utf8_lossy(&body)));
                c.send("HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nthem")
                    .await;
            }
        }
    })
    .await;
    let door = door_with(up(engine.addr), owners, Limits::default(), |door| {
        door.with_locals(TOKEN.to_owned(), vec![graphs])
    })
    .await;
    Front {
        door,
        passed,
        _engine: engine,
    }
}

async fn send(
    front: &Front,
    method: &str,
    target: &str,
    token: &str,
    body: &str,
) -> (u16, Vec<u8>) {
    let addr = front.door.addr;
    let (status, _, body) = Conn::open(addr)
        .await
        .ask(format!(
            "{method} {target} HTTP/1.1\r\nHost: {addr}\r\nx-lucid-token: {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ))
        .await;
    (status, body)
}

/// The answer without the time of the build, which differs from one build to the next, and with the files in one
/// order: bun lists a folder as the system gives it, the Rust port by name.
fn timeless(mut answer: Value) -> Value {
    if let Some(data) = answer["data"].as_object_mut() {
        let at = data.remove("updatedAt").expect("a time");
        assert_eq!(
            at.as_u64() > Some(0),
            data["ingested"] == true,
            "a time only for a graph that was built"
        );
        for key in ["nodes", "edges"] {
            data[key]
                .as_array_mut()
                .expect("a list")
                .sort_by_cached_key(Value::to_string);
        }
    }
    answer
}

#[tokio::test]
async fn every_answer_is_that_of_typescript() {
    let (home, rust, typescript) = (Folder::new(), Folder::new(), Folder::new());
    workspace(&rust.0);
    workspace(&typescript.0);
    let front = front(&home, &rust.0).await;
    let steps = [
        ("GET", "file"),
        ("GET", "symbol"),
        ("POST", "file"),
        ("GET", "file"),
        ("POST", "symbol"),
        ("GET", "symbol"),
    ];
    let theirs = bun(TYPESCRIPT, &json!({ "root": typescript.0, "steps": steps }));
    for (i, (method, level)) in steps.into_iter().enumerate() {
        if (method, level) == ("POST", "symbol") {
            // Lent: the request goes on as it came; its effect is the one bun made.
            let (status, body) = send(
                &front,
                method,
                "/api/codegraph",
                TOKEN,
                r#"{"level":"symbol"}"#,
            )
            .await;
            assert_eq!((status, &body[..]), (200, &b"them"[..]));
            let symbols = ".omp/codegraph-symbol.json";
            let built = std::fs::read_to_string(typescript.0.join(symbols)).expect("built");
            let root = |f: &Folder| f.0.to_str().expect("text").to_owned();
            put(
                &rust.0.join(symbols),
                &built.replace(&root(&typescript), &root(&rust)),
            );
            continue;
        }
        let (target, sent) = if method == "GET" {
            (format!("/api/codegraph?level={level}"), String::new())
        } else {
            (
                "/api/codegraph".to_owned(),
                json!({ "level": level }).to_string(),
            )
        };
        let (status, body) = send(&front, method, &target, TOKEN, &sent).await;
        let ours: Value = serde_json::from_slice(&body).expect("JSON");
        let mut expected = theirs[i].clone();
        expected["data"]["root"] = rust.0.to_str().expect("text").into();
        assert_eq!(
            (status, timeless(ours)),
            (200, timeless(expected)),
            "{method} {level}"
        );
    }
    assert_eq!(theirs[3]["data"]["fileCount"], 4);
    assert!(theirs[5]["data"]["symbolCount"].as_u64() > Some(0));
    assert_eq!(
        *front.passed.lock().expect("lock poisoned"),
        [r#"POST /api/codegraph {"level":"symbol"}"#]
    );
}

#[tokio::test]
async fn a_body_that_is_no_json_builds_nothing() {
    let (home, root) = (Folder::new(), Folder::new());
    workspace(&root.0);
    let front = front(&home, &root.0).await;
    for body in ["", "null"] {
        let (status, _) = send(&front, "POST", "/api/codegraph", TOKEN, body).await;
        assert_eq!(status, 500, "{body}");
    }
    assert!(!root.0.join(".omp/codegraph.json").exists());
}

#[tokio::test]
async fn every_request_needs_the_ui_token() {
    let (home, root) = (Folder::new(), Folder::new());
    let front = front(&home, &root.0).await;
    for method in ["GET", "POST"] {
        let (status, body) = send(&front, method, "/api/codegraph", "no", "{}").await;
        assert_eq!((status, &body[..]), (403, &b"forbidden"[..]), "{method}");
    }
    assert!(front.passed.lock().expect("lock poisoned").is_empty());
}
