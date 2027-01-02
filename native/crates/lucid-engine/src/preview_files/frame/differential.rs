// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! This module against `desktop/preview_serve.ts`, run by bun on the same files. A stale copy of a frame script
//! (`bun tools/gen_preview_frame.ts`) fails here.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Map, Value, json};

use super::serve;
use crate::local::Outcome;

const REPO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../..");

const SCRIPT: &str = r#"
const { readFileSync, writeFileSync } = await import("node:fs");
const { join } = await import("node:path");
const { previewServeResponse } = await import(join(process.env.REPO, "desktop/preview_serve.ts"));
const i = JSON.parse(readFileSync(process.env.INPUT, "utf8"));
const out = [];
for (const target of i.targets) {
  const res = previewServeResponse(target.trim(), i.askImages);
  out.push({ status: res.status, headers: Object.fromEntries(res.headers), body: Buffer.from(await res.arrayBuffer()).toString("base64") });
}
writeFileSync(process.env.OUTPUT, JSON.stringify(out));
"#;

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn answered(outcome: Outcome) -> Value {
    let Outcome::File {
        status,
        headers,
        body,
    } = outcome
    else {
        panic!("not a reply of its own: {outcome:?}");
    };
    let headers: Map<String, Value> = headers
        .into_iter()
        .map(|(k, v)| (k.as_str().to_owned(), v.into()))
        .collect();
    json!({ "status": status.as_u16(), "headers": headers, "body": STANDARD.encode(body) })
}

/// A name that HTML has to escape, as far as the system allows one.
const CSV: &str = if cfg!(windows) { "a&b.csv" } else { "a<&>.csv" };

const PAGE: &str = r#"<!doctype html><HTML><Head><meta charset="utf-8">
<link rel="stylesheet" href="css/a.css?v=2"><LINK HREF='./css/a.css#x' REL=stylesheet><link rel="icon" href="p.png">
<link rel="stylesheet" href="../outside.css"><link rel=stylesheet href="missing.css">
<link rel="stylesheet" href="https://cdn.example.com/x.css"><link rel="preload" as="font" href="//cdn.example.com/f.woff2">
<link rel="modulepreload" href="http://cdn.example.com/m.js"><link rel=prefetch as=image href="https://cdn.example.com/i.png">
<style>@font-face{font-family:x;src:url(https://cdn.example.com/face.woff)}
body{background:url( 'p.png' )} .b{background:url("https://cdn.example.com/bg.png")} .c{background:url(p.png )} .d{background:url(   )}</style>
</Head><body>
<script type="module" src="js/a.js" defer></script><script src='js/a.js'></script><script src="https://cdn.example.com/lib.js"></script>
<script>fetch("https://api.example.com/1"); fetch('//api.example.com/2'); x.open("GET", `https://api.example.com/3`); fetch("/local")</script>
<img src="p.png"><img alt=x data-src="/p.png" src="./sub/../p.png"><img src="big.bin"><img src="data:image/png;base64,aGk="><img src="https://cdn.example.com/a.png">
<video src="https://cdn.example.com/v.mp4"></video><iframe src="child/one.html?q=1" title="a"></iframe><iframe src="https://example.com/"></iframe>
<iframe src="css/a.css"></iframe>
</body></HTML>"#;

#[test]
#[expect(clippy::too_many_lines, reason = "one folder of cases")]
fn the_served_documents_match_typescript() {
    let bun = std::env::var_os("LUCID_TEST_BUN").unwrap_or_else(|| "bun".into());
    let scratch = std::env::temp_dir().join(format!("lucid-preview-frame-{}", std::process::id()));
    let _ = fs::remove_dir_all(&scratch);
    fs::create_dir_all(&scratch).expect("made");
    let scratch = Folder(fs::canonicalize(&scratch).expect("there"));
    let root = scratch.0.join("a folder");
    let ask = scratch.0.join("ask-lucid/images");
    let put = |name: &str, bytes: &[u8]| {
        let path = root.join(name);
        fs::create_dir_all(path.parent().expect("a parent")).expect("made");
        fs::write(path, bytes).expect("written");
    };
    put("page.html", PAGE.as_bytes());
    put(
        "css/a.css",
        b".a{background:URL(\"../p.png\")} .b{background:url(p.png)}\xff",
    );
    put("js/a.js", b"document.write('</SCRIPT><script>')\n");
    put("p.png", &[0x89, b'P', b'N', b'G', 0, 255]);
    put("big.bin", &vec![0_u8; 2 * 1024 * 1024 + 1]);
    put("child/one.html", b"<html><body>\"&amp;\"<img src=p.png><img src='q.gif'><iframe src=\"two.html\"></iframe></body></html>");
    put("child/q.gif", b"GIF89a");
    put(
        "child/two.html",
        b"<p>two</p><iframe src=\"three.html\"></iframe>",
    );
    put("child/three.html", b"<p>three</p>");
    put(
        "bare.html",
        b"\xef\xbb\xbf<!DOCTYPE html><p>hi \xf0\x9f</p>",
    );
    put(
        "headless.html",
        b"<html lang=en><header>x</header><img src=\"http://e.com/a\"></html>",
    );
    put("empty.html", b"");
    put(
        "s.svg",
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><text>hi</text></SVG>",
    );
    put("open.svg", b"<svg/>");
    put("d.pdf", b"%PDF-1.7\x00\xff");
    put("t.txt", b"<b> & \"quoted\" 'single'\n\xff");
    put("data.json", b"{\"a\":\"<\"}");
    let mut long = "é".repeat(1024 * 1024 - 1);
    long.push_str("\u{1f600}tail");
    put("long.log", long.as_bytes());
    let mut link = "https://example.com/".to_owned();
    link.push_str(&"a".repeat(279));
    link.push('\u{1f600}');
    put("long.html", format!("<img src=\"{link}\">").as_bytes());
    put(CSV, b"1,2");
    put("huge.txt", &vec![b'x'; 5 * 1024 * 1024 + 1]);
    put("dir.html/in", b"x");
    put("x.bin", b"x");
    fs::create_dir_all(&ask).expect("made");
    fs::write(ask.join("edited.png"), b"png").expect("written");

    let at = |name: &str| root.join(name).to_string_lossy().into_owned();
    let mut targets: Vec<String> = [
        "page.html",
        "bare.html",
        "headless.html",
        "empty.html",
        "s.svg",
        "open.svg",
        "d.pdf",
        "t.txt",
        "data.json",
        "long.log",
        "long.html",
        CSV,
        "huge.txt",
        "dir.html",
        "x.bin",
        "p.png",
        "gone.html",
    ]
    .iter()
    .map(|name| at(name))
    .collect();
    targets.push(ask.join("edited.png").to_string_lossy().into_owned());
    targets.push(format!("file://{}", at("page.html").replace(' ', "%20")));
    targets.extend([String::new(), "https://example.com/a.html".to_owned()]);

    let input = scratch.0.join("input.json");
    let output = scratch.0.join("output.json");
    fs::write(
        &input,
        json!({ "targets": &targets, "askImages": &ask }).to_string(),
    )
    .expect("written");
    let run = Command::new(bun)
        .args(["-e", SCRIPT])
        .env("REPO", REPO)
        .env("INPUT", &input)
        .env("OUTPUT", &output)
        .output()
        .expect("bun runs");
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let typescript: Vec<Value> =
        serde_json::from_slice(&fs::read(&output).expect("read")).expect("json");
    assert_eq!(typescript.len(), targets.len());
    for (target, expected) in targets.iter().zip(typescript) {
        let ours = answered(serve(target, &ask));
        let text = |v: &Value| {
            let bytes = STANDARD
                .decode(v["body"].as_str().unwrap_or_default())
                .expect("base64");
            String::from_utf8_lossy(&bytes).into_owned()
        };
        assert_eq!(text(&ours), text(&expected), "{target}");
        assert_eq!(ours, expected, "{target}");
    }
}

#[test]
fn markdown_goes_to_the_typescript_engine() {
    let dir = std::env::temp_dir();
    let target = dir.join("no-such-report.md");
    assert_eq!(serve(&target.to_string_lossy(), &dir), Outcome::Pass);
}
