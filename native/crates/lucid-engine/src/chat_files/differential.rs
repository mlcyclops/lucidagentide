// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! This module against `desktop/chat_link.ts`, run by bun on the same folder and the same links.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

use hyper::StatusCode;
use serde_json::{Value, json};

use super::{Viewer, media, resolve};
use crate::local::{Asked, Outcome};

const REPO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../..");

const SCRIPT: &str = r#"
const { readFileSync, writeFileSync } = await import("node:fs");
const { join } = await import("node:path");
const { resolveChatLink, chatMediaResponse } = await import(join(process.env.REPO, "desktop/chat_link.ts"));
const i = JSON.parse(readFileSync(process.env.INPUT, "utf8"));
const links = await Promise.all(i.links.map((href) => resolveChatLink(i.root, href)));
const allowed = await Promise.all(i.allowed.map(([href, confirmedPath, blockSystemOpen]) => resolveChatLink(i.root, href, { confirmedPath, blockSystemOpen })));
const media = [];
for (const m of i.media) {
  const url = new URL("http://x/api/chat/media?" + new URLSearchParams(m.query));
  const res = await chatMediaResponse(i.root, url, m.range);
  const headers = Object.fromEntries([...res.headers].filter(([k]) => k === "content-range" || k === "content-security-policy" || k === "accept-ranges"));
  media.push({ status: res.status, headers, body: Buffer.from(await res.arrayBuffer()).toString("latin1") });
}
writeFileSync(process.env.OUTPUT, JSON.stringify({ links, allowed, media }));
"#;

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Nothing allowed yet, and nothing forbidden.
const ASKED: Viewer<'_> = Viewer {
    confirmed: None,
    blocked: false,
};

/// The answer as the script gives it.
fn answered(outcome: Outcome) -> Value {
    let Outcome::Raw {
        status,
        headers,
        body,
    } = outcome
    else {
        panic!("not a reply of its own");
    };
    let body = body.map_or_else(Vec::new, |slice| {
        let all = fs::read(slice.path).expect("read");
        let from = usize::try_from(slice.from).expect("small");
        let len = usize::try_from(slice.len).expect("small");
        all.get(from..from + len).expect("in the file").to_vec()
    });
    let headers: serde_json::Map<String, Value> = headers
        .into_iter()
        .filter(|(k, _)| ["content-range", "content-security-policy", "accept-ranges"].contains(k))
        .map(|(k, v)| (k.to_owned(), v.into()))
        .collect();
    let body: String = body.into_iter().map(char::from).collect();
    json!({ "status": status.as_u16(), "headers": headers, "body": body })
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one scenario against the TypeScript module"
)]
fn links_and_media_match_typescript() {
    let bun = std::env::var_os("LUCID_TEST_BUN").unwrap_or_else(|| "bun".into());
    let scratch = std::env::temp_dir().join(format!("lucid-chat-link-{}", std::process::id()));
    let _ = fs::remove_dir_all(&scratch);
    fs::create_dir_all(&scratch).expect("made");
    let real = fs::canonicalize(&scratch).expect("there");
    // As the engine writes a folder on Windows.
    let real = real.to_str().expect("text").trim_start_matches(r"\\?\");
    let scratch = Folder(PathBuf::from(real));
    let root = scratch.0.join("work space");
    let outside = scratch.0.join("outside");
    for dir in [root.join("sub"), outside.clone()] {
        fs::create_dir_all(dir).expect("made");
    }
    for name in [
        "a.txt",
        "sub/b c.md",
        "sub/clip.mp4",
        "Song.MP3",
        "hash#name.txt",
        "data.bin",
        "ü.png",
        "Report.DOCX",
        "sub/all.zip",
    ] {
        fs::write(root.join(name), b"0123456789").expect("written");
    }
    fs::write(outside.join("far.mp4"), b"far-away").expect("written");
    fs::write(outside.join("far.txt"), b"far-away").expect("written");
    fs::write(outside.join("far #2.PDF"), b"far-away").expect("written");
    fs::create_dir_all(outside.join("folder.pdf")).expect("made");
    fs::write(root.join("empty.mp4"), b"").expect("written");
    fs::File::create(root.join("huge.md"))
        .and_then(|f| f.set_len(6 * 1024 * 1024))
        .expect("made");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(outside.join("far.mp4"), root.join("out.mp4")).expect("linked");
        std::os::unix::fs::symlink(outside.join("far.mp4"), outside.join("again.mp4"))
            .expect("linked");
        std::os::unix::fs::symlink(root.join("a.txt"), root.join("sub/in.txt")).expect("linked");
        std::os::unix::fs::symlink(outside.join("far.txt"), outside.join("again.txt"))
            .expect("linked");
        std::os::unix::fs::symlink(root.join("Report.DOCX"), root.join("linked.docx"))
            .expect("linked");
    }

    let root_text = root.to_str().expect("text").to_owned();
    let out_text = outside.to_str().expect("text").to_owned();
    let mut links: Vec<String> = [
        "a.txt",
        " a.txt ",
        "./sub/../a.txt",
        "sub/b%20c.md",
        "sub/b c.md#L10",
        "sub\\b c.md?x=1",
        "hash%23name.txt",
        "data.bin",
        "huge.md",
        "%C3%BC.png",
        "ü.png",
        "sub",
        "",
        "   ",
        ".",
        "..",
        "../outside/far.mp4",
        "../outside/far.txt",
        "//server/share/a.mp4",
        "\\\\server\\a.mp4",
        "a.txt\u{202e}",
        "a\u{0}.txt",
        "https://example.com/a.mp4",
        "c:/a.mp4",
        "c%3a/a.mp4",
        "missing.txt",
        "%",
        "%ff",
        "out.mp4",
        "sub/in.txt",
        "sub/clip.mp4",
        "Song.MP3",
        "file://host/a.mp4",
        "empty.mp4",
        "Report.DOCX",
        "./sub/../Report.DOCX",
        "sub/all.zip",
        "gone.xlsx",
        "linked.docx",
        "x.docm",
        "a\u{7f}.pdf",
        "../outside/far%20%232.PDF",
        "//server/share/a.pdf",
        "C:\\aux.pdf",
        "C:/dir./a.pdf",
        "C:/a.pdf:b",
        "C:/COM1.pdf",
        "C:/com¹.pdf",
        "C:/com10.pdf",
        "C:/a /b.pdf",
        "C%3A%5Cexports%5Cguide%20book.docx",
        "file:///C:/exports/guide.pdf",
        "file:///a/%2e%2e/b.pdf",
        "file:///a/../b.pdf",
        "c:guide.pdf",
    ]
    .map(str::to_owned)
    .to_vec();
    for base in [&root_text, &out_text] {
        for name in [
            "a.txt",
            "far.mp4",
            "far.txt",
            "again.mp4",
            "sub/clip.mp4",
            "no.mp4",
            "no.pdf",
            "again.txt",
            "far%20%232.PDF",
            "folder.pdf",
            "x.exe",
            "../far.txt",
        ] {
            links.push(format!("{base}/{name}"));
            links.push(format!("file://{base}/{name}").replace(' ', "%20"));
            links.push(format!("FILE%3A//{base}/{name}").replace(' ', "%20"));
        }
    }

    // What the user allowed: the path the engine named, another one, and any while it is forbidden.
    let named: Vec<(String, String)> = links
        .iter()
        .filter_map(|href| {
            let link = resolve(Some(&root_text), href, || ASKED).value();
            let path = link["path"].as_str().filter(|_| link["document"] == true)?;
            Some((href.clone(), path.to_owned()))
        })
        .collect();
    assert!(named.len() > 10, "{named:?}");
    let mut allowed = Vec::new();
    for (href, path) in &named {
        allowed.push((href.clone(), Some(path.clone()), false));
        allowed.push((href.clone(), Some(format!("{path}x")), false));
        allowed.push((href.clone(), Some(path.clone()), true));
        allowed.push((href.clone(), None, true));
    }

    let ranges = [
        None,
        Some("bytes=0-"),
        Some("bytes=2-4"),
        Some("bytes=-3"),
        Some("bytes=-99"),
        Some("bytes=4-99"),
        Some("bytes=5-2"),
        Some("bytes=10-"),
        Some("bytes=-"),
        Some("bytes=a-1"),
        Some("items=0-1"),
        Some("bytes=0-1,3-4"),
    ];
    let mut asked = Vec::new();
    for href in [
        "sub/clip.mp4".to_owned(),
        "Song.MP3".to_owned(),
        "empty.mp4".to_owned(),
        "a.txt".to_owned(),
        "out.mp4".to_owned(),
        format!("{out_text}/far.mp4"),
        format!("{out_text}/again.mp4"),
        format!("{out_text}/no.mp4"),
    ] {
        let path = resolve(Some(&root_text), &href, || ASKED).value()["path"]
            .as_str()
            .unwrap_or("none")
            .to_owned();
        for (n, range) in ranges.iter().enumerate() {
            let mut query = vec![("href", href.clone()), ("path", path.clone())];
            if n % 3 != 1 {
                query.push(("outside", "yes".to_owned()));
            }
            asked.push((query, *range));
        }
        asked.push((vec![("href", href), ("path", "/other".to_owned())], None));
    }

    let input = json!({
        "root": root_text,
        "links": links,
        "allowed": allowed,
        "media": asked.iter().map(|(query, range)| json!({ "query": query, "range": range })).collect::<Vec<_>>(),
    });
    let input_path = scratch.0.join("input.json");
    let output_path = scratch.0.join("output.json");
    fs::write(&input_path, input.to_string()).expect("written");
    let ran = Command::new(bun)
        .args(["-e", SCRIPT])
        .env("REPO", REPO)
        .env("INPUT", &input_path)
        .env("OUTPUT", &output_path)
        .output()
        .expect("bun runs");
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    let expected: Value =
        serde_json::from_str(&fs::read_to_string(&output_path).expect("written")).expect("JSON");

    for (n, href) in links.iter().enumerate() {
        assert_eq!(
            resolve(Some(&root_text), href, || ASKED).value(),
            expected["links"][n],
            "{href:?}"
        );
    }
    let mut opened = 0;
    for (n, (href, confirmed, blocked)) in allowed.iter().enumerate() {
        let viewer = || Viewer {
            confirmed: confirmed.as_deref(),
            blocked: *blocked,
        };
        let got = resolve(Some(&root_text), href, viewer).value();
        assert_eq!(got, expected["allowed"][n], "{href:?} {confirmed:?}");
        opened += usize::from(got["confirmed"] == true);
    }
    assert!(opened > 5, "some are let through: {opened}");
    for (n, (query, range)) in asked.iter().enumerate() {
        let query = url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(query)
            .finish();
        let mut request = Asked::new("GET", "/api/chat/media", Some(&query));
        request.range = *range;
        let got = answered(media(Some(&root_text), &request));
        assert_eq!(got, expected["media"][n], "{query} {range:?}");
    }
    assert_eq!(
        answered(media(None, &Asked::new("GET", "/api/chat/media", None)))["status"],
        StatusCode::FORBIDDEN.as_u16()
    );
}
