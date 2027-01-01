// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `bundled` answered by the front door, as `desktop/dev.ts` answers `/api/guides`,
//! `/vendor/monaco-worker.js` and `/vendor/monaco/**`.

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use common::{Conn, Door, SmallEngine, bun_at, door_with, header, up};
use lucid_engine::bundled::Bundled;
use lucid_engine::owners::OwnerTable;
use lucid_engine::proxy::Limits;

const UI: &str = "UiToken";

/// A `desktop/` folder of its own, with what each test puts in.
fn desktop(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = std::env::temp_dir().join(format!("bundled-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    for (file, text) in files {
        let path = root.join(file);
        std::fs::create_dir_all(path.parent().expect("a folder")).expect("a folder");
        std::fs::write(&path, text).expect("written");
    }
    std::fs::create_dir_all(&root).expect("a folder");
    root
}

/// An engine that answers everything, so that a request that reaches it shows.
async fn engine() -> SmallEngine {
    SmallEngine::start(|mut c| async move {
        while let Some(head) = c.head().await {
            let _ = c.body(&head).await;
            c.send(b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\nengine")
                .await;
        }
    })
    .await
}

async fn door(engine: &SmallEngine, owners: OwnerTable, desktop: &Path) -> Door {
    let bundled = Arc::new(Bundled::new(desktop.to_owned(), UI.to_owned()));
    door_with(up(engine.addr), owners, Limits::default(), |door| {
        door.with_bundled(bundled)
    })
    .await
}

/// The table with the group `bundled` given to this program.
fn rust_owns_bundled() -> OwnerTable {
    OwnerTable::from_json(
        r#"{ "version": 1, "groups": [{ "name": "bundled", "step": 0, "owner": "rust", "files": [],
            "routes": ["ANY /api/guides", "ANY /vendor/monaco-worker.js", "ANY /vendor/monaco/**"] }] }"#,
    )
    .expect("a table")
}

fn get(door: &Door, target: &str, headers: &str) -> String {
    format!(
        "GET {target} HTTP/1.1\r\nHost: {}\r\n{headers}\r\n",
        door.host
    )
}

fn token() -> String {
    format!("x-lucid-token: {UI}\r\n")
}

fn text(body: &[u8]) -> String {
    String::from_utf8(body.to_vec()).expect("UTF-8")
}

fn json_path(path: &Path) -> String {
    serde_json::Value::from(path.to_string_lossy()).to_string()
}

#[tokio::test]
async fn the_guides_that_are_there_are_named_in_the_order_of_the_manifest() {
    let folder = desktop(
        "guides",
        &[
            ("renderer/guides/openai_plans.html", "o"),
            ("renderer/guides/choosing_a_provider.html", "c"),
            // `existsSync` takes a folder of that name too.
            ("renderer/guides/xai_plans.html/inside", "x"),
        ],
    );
    let engine = engine().await;
    let door = door(&engine, rust_owns_bundled(), &folder).await;
    let mut client = Conn::open(door.addr).await;
    let guides = folder.join("renderer").join("guides");
    let choosing = json_path(&guides.join("choosing_a_provider.html"));
    let want = format!(
        r#"{{"ok":true,"data":{{"choosing":{choosing},"openai":{},"xai":{},"elevenlabs":{choosing}}}}}"#,
        json_path(&guides.join("openai_plans.html")),
        json_path(&guides.join("xai_plans.html")),
    );
    let post = format!(
        "POST /api/guides HTTP/1.1\r\nHost: {}\r\n{}Content-Type: application/json\r\nContent-Length: 2\r\n\r\n{{}}",
        door.host,
        token()
    );
    for request in [get(&door, "/api/guides", &token()), post] {
        let (code, head, body) = client.ask(request).await;
        assert_eq!((code, text(&body)), (200, want.clone()));
        assert_eq!(
            header(&head, "content-type"),
            Some("application/json; charset=utf-8")
        );
        assert_eq!(header(&head, "cache-control"), Some("no-store"));
    }
    assert_eq!(engine.accepted(), 0, "nothing reached the engine");
    let _ = std::fs::remove_dir_all(&folder);
}

/// The handler of `/api/arcade/games`.
const GAMES: &str = r#"
const { existsSync } = await import("node:fs");
const { join } = await import("node:path");
const { ARCADE_GAMES } = await import("./desktop/arcade_games.ts");
const { renderer } = await Bun.stdin.json();
const out = {};
for (const [id, game] of Object.entries(ARCADE_GAMES)) {
  const abs = join(renderer, "games", game.file);
  if (existsSync(abs)) out[id] = abs;
}
console.log(JSON.stringify({ text: JSON.stringify({ ok: true, data: out }), files: Object.values(ARCADE_GAMES).map((g) => g.file) }));
"#;

#[tokio::test]
async fn the_games_that_are_there_are_named_as_typescript_names_them() {
    let folder = desktop("games", &[]);
    let renderer = folder.join("renderer");
    let games = renderer.join("games");
    let ask = || bun_at(&folder, GAMES, &serde_json::json!({ "renderer": renderer }));
    std::fs::create_dir_all(&games).expect("a folder");
    let files = ask()["files"].clone();
    // Every game of the manifest but the first.
    for file in files.as_array().expect("files").iter().skip(1) {
        std::fs::write(games.join(file.as_str().expect("a name")), "g").expect("written");
    }
    let engine = engine().await;
    let door = door(&engine, OwnerTable::embedded(), &folder).await;
    let mut client = Conn::open(door.addr).await;
    let (code, _, body) = client.ask(get(&door, "/api/arcade/games", &token())).await;
    assert_eq!(
        (code, &*text(&body)),
        (200, ask()["text"].as_str().expect("text"))
    );
    let (code, _, _) = client.ask(get(&door, "/api/arcade/games", "")).await;
    assert_eq!(code, 403);
    assert_eq!(engine.accepted(), 0, "nothing reached the engine");
    let _ = std::fs::remove_dir_all(&folder);
}
#[tokio::test]
async fn the_guides_need_the_ui_token_in_its_header() {
    let folder = desktop("token", &[("renderer/guides/openai_plans.html", "o")]);
    let engine = engine().await;
    let door = door(&engine, rust_owns_bundled(), &folder).await;
    let mut client = Conn::open(door.addr).await;
    for (target, headers) in [
        ("/api/guides", String::new()),
        ("/api/guides", "x-lucid-token: UiTokem\r\n".to_owned()),
        ("/api/guides", "x-lucid-token: UiToke\r\n".to_owned()),
        ("/api/guides", "x-lucid-token: \r\n".to_owned()),
        // Two values are read as one, joined.
        ("/api/guides", format!("{}{}", token(), token())),
        // Only a few routes take the token in the query.
        ("/api/guides?t=UiToken", String::new()),
    ] {
        let (code, head, body) = client.ask(get(&door, target, &headers)).await;
        assert_eq!(
            (code, text(&body)),
            (403, "forbidden".to_owned()),
            "{headers}"
        );
        assert_eq!(
            header(&head, "content-type"),
            Some("text/plain;charset=utf-8")
        );
    }
    assert_eq!(engine.accepted(), 0);
    let _ = std::fs::remove_dir_all(&folder);
}

#[tokio::test]
async fn a_language_worker_loads_the_asset_of_its_label() {
    let assets = "node_modules/monaco-editor/min/vs/assets";
    let files: Vec<(String, &str)> = [
        "ts.worker-T1.js",
        "json.worker-J1.js",
        "css.worker-C1.js",
        "html.worker-H1.js",
        "editor.worker-E1.js",
        // Not `<key>.worker-*.js`.
        "ts.worker-.jsx",
        "xts.worker-X.js",
    ]
    .iter()
    .map(|f| (format!("{assets}/{f}"), "//"))
    .collect();
    let files: Vec<(&str, &str)> = files.iter().map(|(f, t)| (f.as_str(), *t)).collect();
    let folder = desktop("worker", &files);
    let engine = engine().await;
    let door = door(&engine, rust_owns_bundled(), &folder).await;
    let mut client = Conn::open(door.addr).await;
    let loads = |asset: &str| {
        format!(
            r#"self.MonacoEnvironment={{baseUrl:self.location.origin+"/vendor/monaco/"}};importScripts(self.location.origin+"/vendor/monaco/assets/{asset}");"#
        )
    };
    for (query, asset) in [
        ("?label=typescript", "ts.worker-T1.js"),
        ("?label=javascript", "ts.worker-T1.js"),
        ("?label=type%73cript", "ts.worker-T1.js"),
        ("?label=json&label=css", "json.worker-J1.js"),
        ("?label=css", "css.worker-C1.js"),
        ("?label=scss", "css.worker-C1.js"),
        ("?label=less", "css.worker-C1.js"),
        ("?label=html", "html.worker-H1.js"),
        ("?label=handlebars", "html.worker-H1.js"),
        ("?label=razor", "html.worker-H1.js"),
        ("?label=TypeScript", "editor.worker-E1.js"),
        ("?label=python", "editor.worker-E1.js"),
        ("", "editor.worker-E1.js"),
    ] {
        let target = format!("/vendor/monaco-worker.js{query}");
        let (code, head, body) = client.ask(get(&door, &target, "")).await;
        assert_eq!((code, text(&body)), (200, loads(asset)), "{query}");
        assert_eq!(
            header(&head, "content-type"),
            Some("text/javascript; charset=utf-8")
        );
        assert_eq!(header(&head, "cache-control"), Some("no-store"));
    }
    // A build without the assets folder.
    let bare = desktop("worker-bare", &[]);
    let door = door_with(
        up(engine.addr),
        rust_owns_bundled(),
        Limits::default(),
        |d| d.with_bundled(Arc::new(Bundled::new(bare.clone(), UI.to_owned()))),
    )
    .await;
    let mut client = Conn::open(door.addr).await;
    let (code, _, body) = client
        .ask(get(&door, "/vendor/monaco-worker.js?label=json", ""))
        .await;
    assert_eq!(
        (code, text(&body)),
        (200, "/* monaco worker asset not found */".to_owned())
    );
    assert_eq!(engine.accepted(), 0);
    let _ = std::fs::remove_dir_all(&folder);
    let _ = std::fs::remove_dir_all(&bare);
}

#[tokio::test]
async fn a_file_of_the_monaco_build_comes_with_its_type() {
    let vs = "node_modules/monaco-editor/min/vs";
    let files: Vec<(String, &str)> = [
        ("loader.js", "var loader;"),
        ("base/style.css", "a{}"),
        ("base/codicon.ttf", "ttf"),
        ("LOUD.JS", "loud"),
        ("plain", "plain"),
        // Kept as it was sent: `%2F` is no folder.
        ("a%2Fb.js", "encoded"),
        ("etc/passwd", "inside"),
    ]
    .iter()
    .map(|(f, t)| (format!("{vs}/{f}"), *t))
    .collect();
    let files: Vec<(&str, &str)> = files.iter().map(|(f, t)| (f.as_str(), *t)).collect();
    let folder = desktop("files", &files);
    let engine = engine().await;
    let door = door(&engine, rust_owns_bundled(), &folder).await;
    let mut client = Conn::open(door.addr).await;
    let (js, other) = ("text/javascript", "application/octet-stream");
    // The type of a file, or `None` for "not found".
    for (target, kind, want) in [
        ("/vendor/monaco/loader.js", Some(js), "var loader;"),
        ("/vendor/monaco/base/style.css", Some("text/css"), "a{}"),
        ("/vendor/monaco/base/codicon.ttf", Some("font/ttf"), "ttf"),
        ("/vendor/monaco/LOUD.JS", Some(other), "loud"),
        ("/vendor/monaco/plain", Some(other), "plain"),
        ("/vendor/monaco/a%2Fb.js", Some(js), "encoded"),
        // `join` puts an absolute rest below the folder.
        ("/vendor/monaco//etc/passwd", Some(other), "inside"),
        ("/vendor/monaco/x/../loader.js", Some(js), "var loader;"),
        ("/vendor/monaco/missing.js", None, "not found"),
        // A file named as a folder is not there for Bun.
        ("/vendor/monaco/loader.js/", None, "not found"),
        // A folder is not a file.
        ("/vendor/monaco/base", None, "not found"),
        ("/vendor/monaco/", None, "not found"),
    ] {
        let (code, head, body) = client.ask(get(&door, target, "")).await;
        let (want_code, want_kind, cache) = match kind {
            Some(kind) => (200, format!("{kind}; charset=utf-8"), Some("max-age=86400")),
            None => (404, "text/plain;charset=utf-8".to_owned(), None),
        };
        assert_eq!(
            (code, text(&body)),
            (want_code, want.to_owned()),
            "{target}"
        );
        assert_eq!(
            header(&head, "content-type"),
            Some(want_kind.as_str()),
            "{target}"
        );
        assert_eq!(header(&head, "cache-control"), cache, "{target}");
    }
    assert_eq!(engine.accepted(), 0);
    let _ = std::fs::remove_dir_all(&folder);
}

#[tokio::test]
async fn the_table_this_program_was_built_with_gives_it_the_group() {
    let folder = desktop(
        "embedded",
        &[
            ("renderer/guides/openai_plans.html", "o"),
            ("node_modules/monaco-editor/min/vs/loader.js", "var loader;"),
        ],
    );
    let engine = engine().await;
    let door = door(&engine, OwnerTable::embedded(), &folder).await;
    let mut client = Conn::open(door.addr).await;
    for (target, headers) in [
        ("/api/guides", token()),
        ("/vendor/monaco-worker.js", String::new()),
        ("/vendor/monaco/loader.js", String::new()),
    ] {
        let (code, _, body) = client.ask(get(&door, target, &headers)).await;
        assert_eq!(code, 200, "{target}");
        assert_ne!(text(&body), "engine", "{target}");
    }
    assert_eq!(engine.accepted(), 0, "nothing reached the engine");
    // The rest still goes there.
    assert_eq!(client.ask(get(&door, "/vendor/monaco", "")).await.0, 200);
    assert_eq!(engine.accepted(), 1);
    let _ = std::fs::remove_dir_all(&folder);
}
