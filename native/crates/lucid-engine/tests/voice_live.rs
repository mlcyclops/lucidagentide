// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Clips through `lucid-engine-rs` with the REAL engine (`desktop/dev.ts`) behind it, while the program owns `voice`:
//! the first clip starts one whisper-server and brings its text back, and the next one uses the same. The server is a
//! stand-in run by bun; the program, the engine, the settings and the processes are real.
//!
//! It needs bun and `bun install` in the root and in `desktop/`, and opens ports, so it runs by hand in a network of
//! its own:
//!
//! ```text
//! unshare -rn sh -c 'ip link set lo up && cargo test -p lucid-engine --test voice_live -- --ignored'
//! ```
#![cfg(unix)]

mod common;

use std::net::{Ipv4Addr, SocketAddr};
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use common::{Folder, connect, connect_when_up, free_port, repo, soon};
use rustix::process::{Pid, Signal, kill_process};
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt as _;
use tokio::process::Command;

const UI: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const SETTINGS: &str = "settings-token-of-this-test-0123456789abcdef";
/// `RIFFlive test`, 13 bytes.
const CLIP: &str = r#"{"audioB64":"UklGRmxpdmUgdGVzdA==","mime":"audio/wav"}"#;

/// What stands in for whisper-server: the two routes LUCID asks, and a line in `starts` for each start.
fn server(starts: &Path) -> String {
    let starts = json!(starts.to_str().expect("UTF-8"));
    format!(
        r#"#!/usr/bin/env bun
require("node:fs").appendFileSync({starts}, process.pid + "\n");
// Its own end, if the test is killed.
setTimeout(() => process.exit(1), 300_000);
const port = Number(process.argv[process.argv.indexOf("--port") + 1]);
const headers = {{ connection: "close" }};
Bun.serve({{ hostname: "127.0.0.1", port, async fetch(req) {{
  const path = new URL(req.url).pathname;
  if (path === "/health") return Response.json({{ status: "ok" }}, {{ headers }});
  if (path !== "/inference") return new Response("not found", {{ status: 404, headers }});
  const clip = (await req.formData()).get("file");
  return Response.json({{ text: "heard " + clip.size + " bytes" }}, {{ headers }});
}} }});
"#
    )
}

/// The status and the body of one request with the UI token.
async fn ask(addr: SocketAddr, method: &str, target: &str, body: &str) -> (u16, Vec<u8>) {
    let mut client = connect_when_up(addr).await;
    let length = body.len();
    let request = format!(
        "{method} {target} HTTP/1.1\r\nHost: {addr}\r\nx-lucid-token: {UI}\r\nContent-Type: application/json\r\n\
         Content-Length: {length}\r\n\r\n{body}"
    );
    let (status, _, body) = soon(target, client.ask(request)).await;
    (status, body)
}

#[tokio::test]
#[ignore = "starts the real engine"]
async fn the_first_clip_starts_one_server_and_brings_its_text_back() {
    common::limit_run();
    let data = Folder::new();
    let home = data.0.join("home");
    let models = home.join(".omp/whisper");
    std::fs::create_dir_all(&models).expect("made");
    // The model is there, so nothing is downloaded.
    std::fs::write(models.join("ggml-tiny.en.bin"), "w").expect("written");
    let (starts, settings) = (data.0.join("starts"), data.0.join("gui.json"));
    let bin = data.0.join("whisper-server");
    std::fs::write(&bin, server(&starts)).expect("written");
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).expect("executable");
    let owners = data.0.join("owners.json");
    std::fs::write(&owners, r#"{"voice":"rust"}"#).expect("written");

    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, free_port()));
    let whisper = free_port();
    let mut program = Command::new(env!("CARGO_BIN_EXE_lucid-engine-rs"));
    // Nothing of whoever runs the test.
    for (name, _) in std::env::vars_os() {
        let name = name.to_string_lossy();
        if ["LUCID_", "PI_", "OMP_"]
            .iter()
            .any(|p| name.starts_with(p))
        {
            program.env_remove(&*name);
        }
    }
    program
        .args(["--port", &addr.port().to_string(), "--owners"])
        .arg(&owners)
        .arg("--engine-folder")
        .arg(repo())
        .args(["--", "bun", "run", "desktop/dev.ts"])
        .env("HOME", &home)
        .env("USERPROFILE", &home)
        .env("LUCID_DATA_ROOT", &data.0)
        .env("OMP_DAEMON_DIR", &data.0)
        .env("LUCID_GUI_SETTINGS_FILE", &settings)
        .env("LUCID_JOB_OS_TASKS", "0")
        .env("LUCID_WHISPER_BIN", &bin)
        .env("LUCID_WHISPER_PORT", whisper.to_string())
        .env("LUCID_ENGINE_HANDOFF", "stdin")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .kill_on_drop(true);
    let mut program = program.spawn().expect("starts");
    let line = json!({ "v": 1, "mainToken": UI, "settingsToken": SETTINGS });
    let mut input = program.stdin.take().expect("piped");
    input
        .write_all(format!("{line}\n").as_bytes())
        .await
        .expect("told");
    soon("the engine", async {
        while ask(addr, "GET", "/api/health", "").await.0 != 200 {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await;
    assert!(!starts.exists(), "no server before the first clip");

    for clip in ["the first clip", "the next one"] {
        let (status, body) = ask(addr, "POST", "/api/transcribe", CLIP).await;
        let body: Value = serde_json::from_slice(&body).expect("JSON");
        assert_eq!(
            (status, &body["data"]["text"]),
            (200, &json!("heard 13 bytes")),
            "{clip}: {body}"
        );
    }
    let started = std::fs::read_to_string(&starts).expect("a start");
    assert_eq!(started.lines().count(), 1, "one server: {started}");
    let stored: Value =
        serde_json::from_slice(&std::fs::read(&settings).expect("read")).expect("JSON");
    assert_eq!(
        stored["sttUrl"],
        json!(format!("http://127.0.0.1:{whisper}"))
    );

    // Asked to end, the program ends its server with it.
    let pid = program.id().and_then(|id| i32::try_from(id).ok());
    let pid = pid.and_then(Pid::from_raw).expect("it runs");
    kill_process(pid, Signal::TERM).expect("signalled");
    soon("the program's end", program.wait())
        .await
        .expect("ended");
    soon("the server's end", async {
        while connect(SocketAddr::from((Ipv4Addr::LOCALHOST, whisper)))
            .await
            .is_ok()
        {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
}
