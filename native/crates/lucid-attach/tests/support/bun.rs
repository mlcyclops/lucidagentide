// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Runs the embedded in-frame JavaScript with `bun`, as the frame's browser would.

use lucid_attach::preview_pick::{PICK_CORE_JS, PICK_FRAME_JS};
use serde_json::{Value, json};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

/// Evaluate `body`, a function body over `pick_dom.js`, and return what it returns.
pub(crate) fn frame_js(body: &str) -> Value {
    let script = format!(
        "const PICK_CORE_JS = {};\nconst PICK_FRAME_JS = {};\n{}\nconsole.log(JSON.stringify((() => {{\n{body}\n}})()));",
        json!(PICK_CORE_JS),
        json!(PICK_FRAME_JS),
        include_str!("pick_dom.js"),
    );
    let child = Command::new("bun")
        .args(["-e", &script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("bun is on PATH (CI installs it)");
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || tx.send(child.wait_with_output()));
    let out = rx
        .recv_timeout(Duration::from_secs(60))
        .expect("bun finished within a minute")
        .expect("bun ran");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("JSON on stdout")
}
