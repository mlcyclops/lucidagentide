// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `preview-files`, and the preview's egress check of the group `network-rules`, behind the front door,
//! request by request beside the TypeScript modules their handlers in `desktop/dev.ts` call, run by bun. Both look at
//! the same files; only what a request writes goes into a home of its own.

mod common;

use std::collections::HashMap;
use std::io::{Read as _, Write as _};
use std::path::Path;
use std::sync::Arc;

use common::{Conn, Door, Folder, bun_at, door_with, repo, up};
use lucid_engine::engine::EngineState;
use lucid_engine::internal::InternalCalls;
use lucid_engine::network_rules::NetworkRules;
use lucid_engine::owners::OwnerTable;
use lucid_engine::preview_files::PreviewFiles;
use lucid_engine::proxy::Limits;
use lucid_policy::managed_config::{GroupPolicy, PolicySources};
use serde_json::{Value, json};
use tokio::sync::watch;

const TOKEN: &str = "ui-token-ui-token-ui-token-ui-to";

const TYPESCRIPT: &str = r#"
const { readPreviewFile, probePreviewFile } = await import("./desktop/preview_file.ts");
const { detectElectronApp, electronLaunchPlan } = await import("./desktop/preview_electron.ts");
const { parseImageDataUrl } = await import("./desktop/renderer/image_data_url.ts");
const { previewImageHtml } = await import("./desktop/renderer/chat_images.ts");
const { egressDecision } = await import("./desktop/egress_policy.ts");
const { asks } = await Bun.stdin.json();
const answer = async ({ kind, value }) => {
  if (kind === "file") {
    const r = readPreviewFile(value.trim());
    return r.ok
      ? { ok: true, data: { html: r.html, label: r.label, kind: r.kind, mime: r.mime, ...(r.bytes ? { bytes: Buffer.from(r.bytes).toString("base64") } : {}) } }
      : { ok: false, error: r.error };
  }
  if (kind === "probe") {
    const r = probePreviewFile(value.trim());
    return { ok: true, data: r.ok ? { resolves: true, kind: r.kind, bytes: r.bytes } : { resolves: false, error: r.error } };
  }
  if (kind === "server") {
    const target = value.trim();
    let host = "";
    try { host = new URL(target).hostname.toLowerCase(); } catch {}
    if (host !== "localhost" && host !== "127.0.0.1" && host !== "[::1]" && host !== "::1") return { ok: true, data: { resolves: false, error: "not a loopback URL" } };
    try {
      const res = await fetch(target, { redirect: "manual", signal: AbortSignal.timeout(3000) });
      if (res.status >= 400) return { ok: true, data: { resolves: false, status: res.status, error: `HTTP ${res.status}` } };
      const bytes = res.ok ? (await res.arrayBuffer()).byteLength : undefined;
      return { ok: true, data: { resolves: true, kind: "remote", status: res.status, ...(bytes === undefined ? {} : { bytes }) } };
    } catch { return { ok: true, data: { resolves: false, error: "connection refused or timed out" } }; }
  }
  if (kind === "electron") {
    const det = detectElectronApp(value.trim());
    const plan = electronLaunchPlan(det, Bun.which("electron"));
    return { ok: true, data: { electron: det.electron, reasons: det.reasons, appDir: det.appDir, launchable: !!plan, via: plan?.via ?? null } };
  }
  if (kind === "egress") return { ok: true, data: { allow: !!value && egressDecision(value) === "allow" } };
  const parsed = parseImageDataUrl(typeof value === "string" ? value : "");
  if (!parsed) return { ok: false, error: "not a valid PNG, JPEG, WebP or GIF image" };
  return { page: previewImageHtml(`data:${parsed.mimeType};base64,${parsed.base64}`) };
};
const out = [];
for (const a of asks) out.push(await answer(a));
console.log(JSON.stringify(out));
process.exit(0);
"#;

async fn front(home: &Path) -> Door {
    front_with(home, std::env::vars().collect()).await
}

async fn front_with(home: &Path, mut env: HashMap<String, String>) -> Door {
    env.insert("HOME".to_owned(), home.to_string_lossy().into_owned());
    let settings = home.join("gui.json");
    let (state, watched) = watch::channel(EngineState::Down("not started".to_owned()));
    // The door keeps the sender for as long as it runs.
    std::mem::forget(state);
    let calls = InternalCalls::new(watched, 1, "internal");
    let preview = Arc::new(PreviewFiles::new(
        home,
        &repo(),
        settings.clone(),
        env,
        calls,
    ));
    let policy = PolicySources {
        machine: home.join("no-machine-policy.json"),
        variable: None,
        registry: GroupPolicy::Absent,
    };
    let rules = Arc::new(NetworkRules::new(home, &repo(), settings, Some(policy)));
    let owners = OwnerTable::embedded()
        .with_owners(r#"{"preview-files":"rust","network-rules":"rust"}"#)
        .expect("a table");
    door_with(
        up("127.0.0.1:1".parse().expect("an address")),
        owners,
        Limits::default(),
        |door| door.with_locals(TOKEN.to_owned(), vec![preview, rules]),
    )
    .await
}

async fn send(door: &Door, method: &str, path: &str, token: &str, body: &str) -> (u16, Vec<u8>) {
    let addr = door.addr;
    let (status, _, body) = Conn::open(addr)
        .await
        .ask(format!(
            "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nx-lucid-token: {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ))
        .await;
    (status, body)
}

fn escaped(value: &str) -> String {
    url::form_urlencoded::byte_serialize(value.as_bytes()).collect()
}

/// A dev server on this machine: `/moved` redirects, `/gone` is not there, anything else answers five bytes.
fn server() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bound");
    let port = listener.local_addr().expect("an address").port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            std::thread::spawn(move || {
                let mut got = [0_u8; 4096];
                let n = stream.read(&mut got).unwrap_or(0);
                let head = String::from_utf8_lossy(&got[..n]);
                let answer = if head.starts_with("GET /moved") {
                    "HTTP/1.1 302 Found\r\nLocation: http://example.com/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                } else if head.starts_with("GET /gone") {
                    "HTTP/1.1 404 Not Found\r\nContent-Length: 2\r\nConnection: close\r\n\r\nno"
                } else {
                    "HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello"
                };
                let _ = stream.write_all(answer.as_bytes());
            });
        }
    });
    port
}

/// Where the `electron` package keeps its program in the app, as both engines look for it.
const ELECTRON: &str = if cfg!(target_os = "macos") {
    "dev/node_modules/electron/dist/Electron.app/Contents/MacOS/Electron"
} else if cfg!(windows) {
    "dev/node_modules/electron/dist/electron.exe"
} else {
    "dev/node_modules/electron/dist/electron"
};

fn lay(home: &Path) {
    let put = |name: &str, bytes: &[u8]| {
        let path = home.join(name);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("made");
        std::fs::write(path, bytes).expect("written");
    };
    put("ws/a.html", b"\xef\xbb\xbf<p>hi</p>");
    put("ws/b c.svg", b"<svg/>");
    put("ws/n.MD", b"# x \xff");
    put("ws/p.png", &[0x89, b'P', b'N', b'G', 0, 1]);
    put("ws/d.pdf", b"%PDF-1");
    put("ws/x.bin", b"x");
    put("ws/dir.html/in", b"x");
    let big = std::fs::File::create(home.join("ws/big.txt")).expect("made");
    big.set_len(5 * 1024 * 1024 + 1).expect("sized");
    put(
        "dev/package.json",
        br#"{"main":"main.js","devDependencies":{"electron":"^30"},"scripts":{"start":"npx electron ."}}"#,
    );
    put("dev/main.js", b"const { app } = require('electron');");
    put("dev/index.html", b"<p/>");
    put(ELECTRON, b"#!/bin/sh\n");
    put("up/package.json", br#"{"dependencies":{"electron":"1"}}"#);
    put("up/src/index.html", b"<p/>");
    put("imp/package.json", br#"{"main":"/m.js"}"#);
    put("imp/m.js", b"import x from \"electron\";");
    put("imp/index.html", b"<p/>");
    put(
        "plain/package.json",
        br#"{"scripts":{"start":"vite"},"devDependencies":{"electron":""}}"#,
    );
    put("plain/index.html", b"<p/>");
    put("broken/package.json", b"{");
    put("broken/index.html", b"<p/>");
    put(
        ".omp/lucid-whitelist.json",
        br#"{"version":1,"entries":[{"id":"a","pattern":"*.example.org","kind":"domain","scope":"always","via":"user","addedAt":1}],"posture":{"allowAll":false}}"#,
    );
    put(
        ".omp/lucid-egress.json",
        br#"{"version":1,"hosts":{"kept.example.com":"allow","no.example.com":"danger"}}"#,
    );
}

#[tokio::test]
async fn every_read_is_that_of_typescript() {
    let home = Folder::new();
    lay(&home.0);
    let at = |name: &str| format!("{}/{name}", home.0.to_str().expect("text"));
    let mut asks: Vec<(&str, String)> = Vec::new();
    for target in [
        at("ws/a.html"),
        format!("  file://{}  ", at("ws/b%20c.svg")),
        at("ws/n.MD"),
        at("ws/p.png"),
        at("ws/d.pdf"),
        at("ws/x.bin"),
        at("ws/dir.html"),
        at("ws/big.txt"),
        at("ws/none.html"),
        at("ws/p.png?v=2"),
        "a.html".to_owned(),
        "~/a.html".to_owned(),
        "https://example.com/a.html".to_owned(),
        String::new(),
    ] {
        asks.push(("file", target.clone()));
        asks.push(("probe", target));
    }
    for name in ["dev", "up/src", "imp", "plain", "broken", "ws"] {
        asks.push(("electron", at(&format!("{name}/index.html"))));
    }
    let port = server();
    for target in [
        format!("http://127.0.0.1:{port}/"),
        format!("http://localhost:{port}/a?b=1#c"),
        format!("http://127.1:{port}/moved"),
        format!("http://127.0.0.1:{port}/gone"),
        "http://127.0.0.1:1/".to_owned(),
        "http://example.com/".to_owned(),
        "http://10.0.0.1/".to_owned(),
        "http://[::ffff:10.0.0.1]/".to_owned(),
    ] {
        asks.push(("server", target));
    }
    for url in [
        "https://a.example.org/x",
        "https://example.org",
        "https://kept.example.com",
        "https://no.example.com",
        "https://other.example.com",
        "not a url",
        "",
    ] {
        asks.push(("egress", url.to_owned()));
    }
    let listed: Vec<Value> = asks
        .iter()
        .map(|(kind, value)| json!({ "kind": kind, "value": value }))
        .collect();
    let expected = bun_at(&home.0, TYPESCRIPT, &json!({ "asks": listed }));
    let door = front(&home.0).await;
    for (i, (kind, value)) in asks.iter().enumerate() {
        let q = escaped(value);
        let path = match *kind {
            "file" => format!("/api/preview/file?path={q}"),
            "probe" => format!("/api/preview/probe?path={q}"),
            "server" => format!("/api/preview/probe?remote=1&path={q}"),
            "electron" => format!("/api/preview/electron-detect?path={q}"),
            _ => format!("/api/preview/egress-check?url={q}"),
        };
        let (status, body) = send(&door, "GET", &path, TOKEN, "").await;
        assert_eq!(status, 200, "{kind} {value}");
        let got: Value = serde_json::from_slice(&body).expect("JSON");
        assert_eq!(got, expected[i], "{kind} {value}");
    }
}

#[tokio::test]
async fn the_frame_alone_takes_the_token_in_its_address() {
    let home = Folder::new();
    lay(&home.0);
    let door = front(&home.0).await;
    let page = escaped(home.0.join("ws/a.html").to_str().expect("text"));
    let serve = format!("/api/preview/serve?path={page}");

    let (status, headers, body) = Conn::open(door.addr)
        .await
        .ask(format!(
            "GET {serve}&t={TOKEN} HTTP/1.1\r\nHost: {}\r\n\r\n",
            door.addr
        ))
        .await;
    assert_eq!(status, 200);
    let head = format!("{headers:?}").to_ascii_lowercase();
    assert!(
        head.contains("connect-src 'none'") && head.contains("nosniff"),
        "{head}"
    );
    assert!(String::from_utf8_lossy(&body).contains("<p>hi</p>"));

    assert_eq!(send(&door, "GET", &serve, "", "").await.0, 403);
    assert_eq!(
        send(&door, "GET", &format!("{serve}&t=other"), "", "")
            .await
            .0,
        403
    );
    let probe = format!("/api/preview/probe?path={page}&t={TOKEN}");
    assert_eq!(send(&door, "GET", &probe, "", "").await.0, 403);

    // A ticket and a markdown file go to the engine, of which none listens here.
    let ticketed = format!("{serve}&k={}", "0".repeat(32));
    assert_eq!(send(&door, "GET", &ticketed, "", "").await.0, 503);
    let report = escaped(home.0.join("ws/n.MD").to_str().expect("text"));
    let markdown = format!("/api/preview/serve?path={report}");
    assert_eq!(send(&door, "GET", &markdown, TOKEN, "").await.0, 503);
}

#[tokio::test]
async fn an_image_page_is_the_one_typescript_writes() {
    let home = Folder::new();
    let ws = home.0.join("ws");
    std::fs::create_dir_all(&ws).expect("made");
    std::fs::write(
        home.0.join("gui.json"),
        json!({ "workspace": ws }).to_string(),
    )
    .expect("written");
    let values = [
        json!("  data:image/JPG;BASE64,aGk= "),
        json!("data:image/svg+xml;base64,aGk="),
        json!("data:image/png;base64,a\"b"),
        json!(7),
    ];
    let asks: Vec<Value> = values
        .iter()
        .map(|v| json!({ "kind": "image", "value": v }))
        .collect();
    let expected = bun_at(&home.0, TYPESCRIPT, &json!({ "asks": asks }));
    let door = front(&home.0).await;
    for (i, value) in values.iter().enumerate() {
        let body = json!({ "dataUrl": value }).to_string();
        let (status, body) = send(&door, "POST", "/api/preview/image", TOKEN, &body).await;
        assert_eq!(status, 200, "{value}");
        let got: Value = serde_json::from_slice(&body).expect("JSON");
        let Some(page) = expected[i]["page"].as_str() else {
            assert_eq!(got, expected[i], "{value}");
            continue;
        };
        let written = got["data"]["path"].as_str().expect("a path");
        assert!(
            Path::new(written).starts_with(ws.join(".omp").join("images")),
            "{written}"
        );
        assert_eq!(
            std::fs::read_to_string(written).expect("read"),
            page,
            "{value}"
        );
    }
}

// The stand-in app is a shell script.
#[cfg(unix)]
#[tokio::test]
async fn an_app_starts_only_when_it_is_one_and_the_request_is_the_users() {
    use std::os::unix::fs::PermissionsExt as _;

    let home = Folder::new();
    lay(&home.0);
    let binary = home.0.join(ELECTRON);
    std::fs::write(&binary, "#!/bin/sh\nenv > environment\npwd > started\n").expect("written");
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).expect("set");
    // The app is given the door's environment and not this process's, which cargo put these into.
    let mut env: HashMap<String, String> = std::env::vars().collect();
    assert!(env.remove("CARGO_MANIFEST_DIR").is_some() && env.remove("CARGO").is_some());
    for name in [
        "ANTHROPIC_API_KEY",
        "GH_TOKEN",
        "LUCID_MADE_UP",
        "ELECTRON_RUN_AS_NODE",
    ] {
        env.insert(name.to_owned(), "made-up".to_owned());
    }
    env.insert("MADE_UP_PLAIN".to_owned(), "kept".to_owned());
    let door = front_with(&home.0, env).await;
    let page = home.0.join("dev/index.html");
    let body = json!({ "path": page }).to_string();

    let (status, answer) = send(&door, "POST", "/api/preview/electron-launch", "no", &body).await;
    assert_eq!((status, &answer[..]), (403, &b"forbidden"[..]));
    let plain = json!({ "path": home.0.join("plain/index.html") }).to_string();
    let (_, answer) = send(&door, "POST", "/api/preview/electron-launch", TOKEN, &plain).await;
    let answer: Value = serde_json::from_slice(&answer).expect("JSON");
    assert_eq!(answer["data"]["launched"], false);
    let marker = home.0.join("dev/started");
    assert!(!marker.exists());

    let (status, answer) = send(&door, "POST", "/api/preview/electron-launch", TOKEN, &body).await;
    let answer: Value = serde_json::from_slice(&answer).expect("JSON");
    assert_eq!(status, 200);
    assert_eq!(
        answer["data"],
        json!({ "launched": true, "via": "app-local", "appDir": home.0.join("dev") })
    );
    for _ in 0..100 {
        if std::fs::read_to_string(&marker).is_ok_and(|s| !s.is_empty()) {
            let given = std::fs::read_to_string(home.0.join("dev/environment")).expect("written");
            let names: Vec<&str> = given
                .lines()
                .filter_map(|line| line.split_once('=').map(|(name, _)| name))
                .collect();
            assert!(names.contains(&"MADE_UP_PLAIN") && names.contains(&"HOME"));
            for name in [
                "CARGO_MANIFEST_DIR",
                "CARGO",
                "ANTHROPIC_API_KEY",
                "GH_TOKEN",
                "LUCID_MADE_UP",
                "ELECTRON_RUN_AS_NODE",
            ] {
                assert!(!names.contains(&name), "{name}");
            }
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("the app did not run in its folder");
}
