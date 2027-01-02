// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `editor` behind the front door, step by step beside `desktop/editor.ts` run by bun, each in a home of its
//! own. Both scan with the scanner of this checkout.

mod common;

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use common::{Conn, Door, Folder, bun_at, door_with, in_json, repo, up};
use lucid_engine::editor::Editor;
use lucid_engine::owners::OwnerTable;
use lucid_engine::proxy::Limits;
use serde_json::{Value, json};

const TOKEN: &str = "ui-token-ui-token-ui-token-ui-to";

const TYPESCRIPT: &str = r#"
const { readEditorFile, saveEditorFile } = await import("./desktop/editor.ts");
const { steps } = await Bun.stdin.json();
const here = (v) => typeof v === "string" ? v.replaceAll("$HOME", process.env.HOME) : v;
const out = [];
for (const s of steps) {
  const b = Object.fromEntries(Object.entries(s.body).map(([k, v]) => [k, here(v)]));
  const data = s.path === "/api/editor/file"
    ? readEditorFile(String(b.path ?? ""))
    : await saveEditorFile({ path: String(b.path ?? ""), content: String(b.content ?? ""), baseSha: b.baseSha != null ? String(b.baseSha) : undefined, overwrite: !!b.overwrite });
  out.push({ ok: true, data });
}
console.log(JSON.stringify(out));
process.exit(0);
"#;

async fn front(home: &Path, env: HashMap<String, String>) -> Door {
    let editor = Arc::new(Editor::new(home, &repo(), env));
    let owners = OwnerTable::embedded()
        .with_owners(r#"{"editor":"rust"}"#)
        .expect("a table");
    door_with(
        up("127.0.0.1:1".parse().expect("an address")),
        owners,
        Limits::default(),
        |door| door.with_locals(TOKEN.to_owned(), vec![editor]),
    )
    .await
}

fn environment() -> HashMap<String, String> {
    std::env::vars().collect()
}

async fn send(door: &Door, path: &str, token: &str, body: &str) -> (u16, Vec<u8>) {
    let addr = door.addr;
    let (status, _, body) = Conn::open(addr)
        .await
        .ask(format!(
            "POST {path} HTTP/1.1\r\nHost: {addr}\r\nx-lucid-token: {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ))
        .await;
    (status, body)
}

fn lay(home: &Path) {
    std::fs::create_dir_all(home.join("work")).expect("made");
    std::fs::write(home.join("work").join("a.txt"), "one\n").expect("written");
    std::fs::write(home.join("work").join("bytes.bin"), [0x66, 0xff, 0x67]).expect("written");
    let big = std::fs::File::create(home.join("work").join("big.txt")).expect("made");
    big.set_len(5_000_001).expect("sized");
}

#[tokio::test]
async fn every_step_answers_and_writes_as_typescript_does() {
    let mine = Folder::new();
    let theirs = Folder::new();
    lay(&mine.0);
    lay(&theirs.0);
    let read = |path: Value| json!({ "path": "/api/editor/file", "body": { "path": path } });
    let save = |body: Value| json!({ "path": "/api/editor/save", "body": body });
    let one = "2c8b08da5ce60398e1f19af0e5dccc744df274b826abe585eaba68c525434806";
    let hidden = "plain \u{200b}\u{202e}text";
    let steps = vec![
        read(json!("$HOME/work/a.txt")),
        read(json!("  work/a.txt\u{feff} ")),
        read(json!("$HOME/work/../work/a.txt")),
        read(json!("$HOME/work/bytes.bin")),
        read(json!("$HOME/work/big.txt")),
        read(json!("$HOME/work")),
        read(json!("")),
        read(json!("$HOME/work/none")),
        read(json!("$HOME/..")),
        read(json!("/etc/hosts")),
        read(json!("$HOME-other/a")),
        read(json!(7)),
        save(json!({ "path": "/tmp/outside.txt", "content": "x" })),
        save(json!({ "path": "work/new/deep.txt", "content": "made\n" })),
        save(json!({ "path": "work/a.txt", "content": "two\n" })),
        save(json!({ "path": "work/a.txt", "content": "two\n", "baseSha": "" })),
        save(json!({ "path": "work/a.txt", "content": "two\n", "baseSha": "old" })),
        save(json!({ "path": "work/a.txt", "content": "two\n", "baseSha": one })),
        save(json!({ "path": "work/a.txt", "content": "three\n", "overwrite": 1 })),
        save(json!({ "path": "work/a.txt", "content": hidden, "overwrite": true })),
        save(json!({ "path": "work/other.txt", "content": hidden })),
        save(json!({ "path": "work/big.txt", "content": "small", "baseSha": one })),
        save(json!({ "path": "work", "content": "x", "overwrite": true })),
        save(json!({ "path": "work/n.txt", "content": 12.5 })),
        save(json!({ "path": "work/e.txt" })),
        read(json!("work/a.txt")),
    ];
    let expected = bun_at(&theirs.0, TYPESCRIPT, &json!({ "steps": steps }));
    let door = front(&mine.0, environment()).await;
    // The folders as they stand in a JSON text, where Windows has its separators twice.
    let (home, other) = (in_json(&mine.0), in_json(&theirs.0));
    for (i, step) in steps.iter().enumerate() {
        let path = step["path"].as_str().expect("a path");
        let body = step["body"].to_string().replace("$HOME", &home);
        let (status, body) = send(&door, path, TOKEN, &body).await;
        assert_eq!(status, 200, "step {i}");
        let body = String::from_utf8(body).expect("text");
        let mut got: Value = serde_json::from_str(&body.replace(&home, "$HOME")).expect("JSON");
        let mut want: Value =
            serde_json::from_str(&expected[i].to_string().replace(&other, "$HOME")).expect("JSON");
        for side in [&mut got, &mut want] {
            if let Some(mtime) = side["data"].get_mut("mtime") {
                assert!(mtime.is_number(), "step {i}");
                *mtime = Value::Null;
            }
        }
        // The system's own words for a write that fails.
        if step["body"]["path"] == "work" && path == "/api/editor/save" {
            assert_eq!(got["data"]["ok"], false, "step {i}");
            assert_eq!(want["data"]["ok"], false, "step {i}");
            continue;
        }
        assert_eq!(got, want, "step {i}: {step}");
    }
    for name in ["a.txt", "new/deep.txt", "n.txt", "e.txt", "other.txt"] {
        let read = |home: &Path| std::fs::read(home.join("work").join(name)).ok();
        assert_eq!(read(&mine.0), read(&theirs.0), "{name}");
    }
    assert!(!mine.0.join("work").join("other.txt").exists());
}

/// Two windows that opened the same text and save at the same time: one of them hears of the other.
#[tokio::test]
async fn of_saves_that_come_together_one_counts_and_the_others_are_told() {
    let home = Folder::new();
    lay(&home.0);
    let file = home.0.join("work/a.txt");
    let door = front(&home.0, environment()).await;
    let read = json!({ "path": file }).to_string();
    for round in 0..10 {
        let (_, opened) = send(&door, "/api/editor/file", TOKEN, &read).await;
        let opened: Value = serde_json::from_slice(&opened).expect("JSON");
        let texts = [0, 1, 2, 3].map(|n| format!("round {round}, window {n}\n"));
        let [a, b, c, d] = texts
            .each_ref()
            .map(|t| json!({ "path": file, "content": t, "baseSha": opened["data"]["sha256"] }));
        let answers = tokio::join!(
            save(&door, &a),
            save(&door, &b),
            save(&door, &c),
            save(&door, &d)
        );
        let answers: [Value; 4] = answers.into();
        let saved: Vec<usize> = (0..4).filter(|n| answers[*n]["ok"] == true).collect();
        assert_eq!(saved.len(), 1, "round {round}: {answers:?}");
        let others = answers.iter().filter(|a| a["conflict"] == true).count();
        assert_eq!(others, 3, "round {round}: {answers:?}");
        assert_eq!(
            std::fs::read_to_string(&file).expect("there"),
            texts[saved[0]]
        );
    }
}

/// The answer to a save of `body`.
async fn save(door: &Door, body: &Value) -> Value {
    let (status, answer) = send(door, "/api/editor/save", TOKEN, &body.to_string()).await;
    assert_eq!(status, 200, "a save of {body}");
    serde_json::from_slice::<Value>(&answer).expect("JSON")["data"].take()
}

#[tokio::test]
async fn a_file_that_is_not_utf8_is_not_opened() {
    let home = Folder::new();
    lay(&home.0);
    let door = front(&home.0, environment()).await;
    let body = json!({ "path": home.0.join("work/bytes.bin") }).to_string();
    let (_, answer) = send(&door, "/api/editor/file", TOKEN, &body).await;
    let answer: Value = serde_json::from_slice(&answer).expect("JSON");
    assert_eq!(answer["data"]["ok"], false, "{answer}");
    let why = answer["data"]["error"].as_str().expect("a reason");
    assert!(why.contains("not UTF-8"), "{why}");
}

#[cfg(unix)]
#[tokio::test]
async fn a_save_puts_a_new_file_in_the_place_of_the_old_one_and_keeps_its_link_and_mode() {
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};

    let home = Folder::new();
    lay(&home.0);
    let (file, link) = (home.0.join("work/a.txt"), home.0.join("work/link.txt"));
    std::os::unix::fs::symlink("a.txt", &link).expect("linked");
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o750)).expect("set");
    let before = std::fs::metadata(&file).expect("there").ino();
    let door = front(&home.0, environment()).await;
    let saved = save(
        &door,
        &json!({ "path": link, "content": "two\n", "overwrite": true }),
    )
    .await;
    assert_eq!(saved["ok"], true, "{saved}");
    let now = std::fs::metadata(&file).expect("there");
    // A write into the file would keep it, and an interrupted one would leave a part of the new text.
    assert_ne!(now.ino(), before);
    assert_eq!(now.permissions().mode() & 0o7777, 0o750);
    assert!(
        std::fs::symlink_metadata(&link)
            .expect("there")
            .is_symlink()
    );
    assert_eq!(std::fs::read_to_string(&file).expect("text"), "two\n");
    let mut names: Vec<_> = std::fs::read_dir(home.0.join("work"))
        .expect("listed")
        .map(|e| e.expect("an entry").file_name())
        .collect();
    names.sort();
    assert_eq!(names, ["a.txt", "big.txt", "bytes.bin", "link.txt"]);
}

#[cfg(unix)]
#[tokio::test]
async fn a_change_made_while_a_save_is_scanned_is_kept() {
    use std::os::unix::fs::PermissionsExt as _;

    let home = Folder::new();
    lay(&home.0);
    let file = home.0.join("work/a.txt");
    let python = std::process::Command::new("python3")
        .args(["-c", "import sys; print(sys.executable)"])
        .output()
        .expect("python3");
    let python = String::from_utf8(python.stdout).expect("a path");
    // The scanner's Python, which first writes the file as another program would.
    let slow = home.0.join("python");
    std::fs::write(
        &slow,
        format!(
            "#!/bin/sh\nprintf 'theirs\\n' > '{}'\nexec '{}' \"$@\"\n",
            file.display(),
            python.trim()
        ),
    )
    .expect("written");
    std::fs::set_permissions(&slow, std::fs::Permissions::from_mode(0o755)).expect("set");
    let mut env = environment();
    env.insert("SCANNER_PYTHON".to_owned(), slow.display().to_string());
    let door = front(&home.0, env).await;
    let one = "2c8b08da5ce60398e1f19af0e5dccc744df274b826abe585eaba68c525434806";
    let saved = save(
        &door,
        &json!({ "path": file, "content": "mine\n", "baseSha": one }),
    )
    .await;
    assert_eq!(saved["conflict"], true, "{saved}");
    assert_eq!(std::fs::read_to_string(&file).expect("text"), "theirs\n");
}

#[tokio::test]
async fn a_save_without_a_scanner_is_refused() {
    let home = Folder::new();
    let mut env = environment();
    env.insert(
        "SCANNER_PYTHON".to_owned(),
        home.0.join("no-python").to_string_lossy().into_owned(),
    );
    let door = front(&home.0, env).await;
    let (status, body) = send(
        &door,
        "/api/editor/save",
        TOKEN,
        r#"{"path":"a.txt","content":"clean"}"#,
    )
    .await;
    let body: Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(status, 200);
    assert_eq!(
        body["data"],
        json!({ "ok": false, "blocked": true, "reason": "The scanner is unavailable, so the save was blocked (fail-closed)." })
    );
    assert!(!home.0.join("a.txt").exists());
}

#[cfg(unix)]
#[tokio::test]
async fn a_pipe_is_no_file_and_holds_nothing_up() {
    let home = Folder::new();
    let pipe = home.0.join("pipe");
    let made = std::process::Command::new("mkfifo").arg(&pipe).status();
    if !made.is_ok_and(|s| s.success()) {
        return;
    }
    let door = front(&home.0, environment()).await;
    for (path, body) in [
        ("/api/editor/file", r#"{"path":"pipe"}"#),
        ("/api/editor/save", r#"{"path":"pipe","content":"x"}"#),
        (
            "/api/editor/save",
            r#"{"path":"pipe","content":"x","overwrite":true}"#,
        ),
    ] {
        let (status, answer) = send(&door, path, TOKEN, body).await;
        let answer: Value = serde_json::from_slice(&answer).expect("JSON");
        assert_eq!(
            (status, &answer["data"]["error"]),
            (200, &json!("That path is not a file.")),
            "{body}"
        );
    }
}

#[tokio::test]
async fn both_routes_need_the_ui_token() {
    let home = Folder::new();
    let door = front(&home.0, environment()).await;
    for path in ["/api/editor/file", "/api/editor/save"] {
        let (status, body) = send(&door, path, "no", r#"{"path":"a","content":"b"}"#).await;
        assert_eq!((status, &body[..]), (403, &b"forbidden"[..]), "{path}");
    }
}
