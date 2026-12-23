// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for creator_drift (see tests/differential.rs).
use std::ffi::OsString;
use std::io;

use lucid_media::creator_drift::*;
use lucid_media::creator_image::{ComfyRequest, ComfyResponse, ComfyTransport};
use serde_json::{Value, json};

fn cases<'a>(f: &'a Value, name: &str) -> &'a Vec<Value> {
    f["creator_drift"][name]
        .as_array()
        .unwrap_or_else(|| panic!("missing cases {name}"))
}

fn env(v: &Value) -> Vec<(OsString, OsString)> {
    v.as_object()
        .expect("an env")
        .iter()
        .map(|(k, v)| (k.into(), v.as_str().expect("a string").into()))
        .collect()
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key]
        .as_str()
        .unwrap_or_else(|| panic!("{key} is text in {v}"))
}

struct Once(u16, Vec<u8>);

impl ComfyTransport for Once {
    fn send(&mut self, _request: &ComfyRequest<'_>) -> io::Result<ComfyResponse> {
        Ok(ComfyResponse {
            status: self.0,
            content_type: None,
            content_disposition: None,
            body: self.1.clone(),
        })
    }
}

pub(super) fn run(f: &Value) {
    for case in cases(f, "path") {
        let i = &case["input"];
        let got = drift_session_path(&env(&i["env"]), text(i, "platform"), text(i, "home"));
        assert_eq!(json!(got), case["output"], "path {i}");
    }
    for case in cases(f, "exes") {
        let i = &case["input"];
        let got = default_drift_exe_paths(text(i, "platform"), &env(&i["env"]));
        assert_eq!(json!(got), case["output"], "exes {i}");
    }
    for case in cases(f, "session") {
        let input = case["input"].as_str().expect("text");
        // A BOM is skipped here; `JSON.parse` refuses it.
        if input.starts_with('\u{feff}') {
            continue;
        }
        let got = parse_drift_session(input).map_or(
            Value::Null,
            |s| json!({"port": s.port, "url": s.url, "token": s.token, "pid": s.pid}),
        );
        assert_eq!(got, case["output"], "session {input}");
    }
    for case in cases(f, "library") {
        let i = &case["input"];
        let bytes: Vec<u8> = serde_json::from_value(i["bytes"].clone()).expect("bytes");
        let got = match plan_drift_library_import(text(i, "path"), &bytes) {
            Ok((kind, mime)) => json!({"ok": true, "kind": kind.as_str(), "mime": mime}),
            Err(error) => json!({"ok": false, "error": error}),
        };
        assert_eq!(got, case["output"], "library {i}");
    }
    for case in cases(f, "call") {
        let i = &case["input"];
        let status = u16::try_from(i["status"].as_u64().expect("status")).expect("a status");
        let mut transport = Once(status, text(i, "body").as_bytes().to_vec());
        let mut client = DriftClient::new("http://127.0.0.1:1", "t", None);
        let got = client.call(&mut transport, " tool ", &json!({}), None);
        let want = &case["output"];
        // Stricter here: a 2xx without a `result` is refused, where TS reads it as an empty success.
        if status == 200 && want["ok"] == true && !text(i, "body").contains("\"result\"") {
            assert!(!got.ok, "call {i}");
            continue;
        }
        assert_eq!(json!(got), *want, "call {i}");
    }
}
