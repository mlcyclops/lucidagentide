// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

#![expect(
    clippy::assert_is_empty,
    reason = "the TS asserts emptiness directly (toEqual([]) / toBe(0)); kept 1:1 in the port test"
)]
#![expect(
    clippy::unwrap_used,
    reason = "test code: a panic is the assertion, fixtures are known-good"
)]
#![cfg(unix)]
// Unix only: the fixture pins POSIX paths (<ADDON>/connectors/x) and Linux signal exit codes.
// The seam reads LUCID_ADDON_DIR from the process environment. Changing it inside this shared, multi-threaded
// test binary would race every other test's env reads, so `diff_addon_seam` builds the fake add-on tree and
// re-runs this binary as a child (env set at spawn) to execute `diff_addon_seam_child` alone.

use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use lucid_base::addon_seam::{
    addon_dir, connector_status, connector_version, run_connector, run_connector_reply,
};
use serde_json::{Value, json};

const CHILD_FLAG: &str = "LUCID_DIFF_ADDON_CHILD";

fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same(v, w)))
        }
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(v, w)| same(v, w))
        }
        _ => a == b,
    }
}

fn cases() -> Vec<Value> {
    super::common::fixture()["addon_seam"]
        .as_array()
        .expect("addon_seam cases")
        .clone()
}

fn build_tree(root: &Path, connectors: &Value) {
    for (name, c) in connectors.as_object().unwrap() {
        let dir = name
            .split('/')
            .fold(root.join("connectors"), |d, s| d.join(s));
        fs::create_dir_all(dir.join("src")).unwrap();
        if let Some(pkg) = c["packageJson"].as_str() {
            fs::write(dir.join("package.json"), pkg).unwrap();
        }
        if let Some(cli) = c["cli"].as_str() {
            fs::write(dir.join("src").join("cli.ts"), cli).unwrap();
        }
    }
}

fn run(f: &str, input: &Value) -> Value {
    let name = input["name"].as_str().unwrap_or_default();
    let verb = input["verb"].as_str().unwrap_or_default();
    let file = input["artifactFile"].as_str().unwrap_or_default();
    let timeout = Duration::from_millis(input["timeoutMs"].as_u64().unwrap_or_default());
    match f {
        "addonDir" => json!(addon_dir()),
        "connectorStatus" => {
            let s = connector_status(name);
            let mut v = json!({ "installed": s.installed, "note": s.note });
            if let Some(d) = s.dir {
                v["dir"] = json!(d);
            }
            v
        }
        "connectorVersion" => json!(connector_version(name)),
        "runConnector" => {
            let r = run_connector(name, verb, file, timeout);
            let mut v = json!({ "ok": r.ok, "detail": r.detail });
            if let Some(u) = r.url {
                v["url"] = json!(u);
            }
            v
        }
        "runConnectorReply" => {
            let r = run_connector_reply(name, verb, file, timeout);
            json!({ "ok": r.ok, "detail": r.detail, "reply": r.reply })
        }
        other => panic!("unknown fn {other}"),
    }
}

#[test]
fn diff_addon_seam() {
    let cases = cases();
    assert!(!cases.is_empty());
    let root = std::env::temp_dir().join(format!("lucid-diff-addon-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    build_tree(&root, &cases[0]["input"]["connectors"]);
    // Canonical path: on macOS temp_dir() is under the /tmp -> /private/tmp symlink, and the seam reports
    // resolved paths, so the <ADDON> placeholder must replace the resolved form.
    let root = fs::canonicalize(&root).unwrap();
    let out = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "addon_seam::diff_addon_seam_child",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("LUCID_ADDON_DIR", &root)
        .env(CHILD_FLAG, "1")
        .output()
        .unwrap();
    let _ = fs::remove_dir_all(&root);
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success(), "{text}");
    assert!(text.contains("1 passed"), "child ran no test: {text}");
}

#[test]
#[ignore = "run by diff_addon_seam in a child process with LUCID_ADDON_DIR set"]
fn diff_addon_seam_child() {
    if std::env::var_os(CHILD_FLAG).is_none() {
        return;
    }
    let root = std::env::var("LUCID_ADDON_DIR").unwrap();
    let root_json = serde_json::to_string(&root).unwrap();
    let root_json = &root_json[1..root_json.len() - 1];
    let mut failures = Vec::new();
    for c in cases() {
        let f = c["fn"].as_str().unwrap();
        let got = run(f, &c["input"]);
        let got: Value =
            serde_json::from_str(&got.to_string().replace(root_json, "<ADDON>")).unwrap();
        if !same(&got, &c["output"]) {
            failures.push(format!(
                "{f}({}) = {got}, TS = {}",
                c["input"]["name"], c["output"]
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
