// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `desktop/creator_drift.test.ts`, one test per TS test.

mod support;

use std::ffi::OsString;
use std::io;

use lucid_media::creator_drift::{
    DriftActivity, DriftActivityLog, DriftActivitySource, DriftClient, DriftImage,
    DriftSessionState, DriftSessionStatus, default_drift_exe_paths, drift_session_endpoint_def,
    drift_session_path, drift_session_status, parse_drift_session, plan_drift_library_import,
};
use lucid_media::creator_image::{ArtifactKind, ComfyMethod};
use serde_json::{Value, json};
use support::http::{Http, reply};

const SESSION: &str =
    r#"{"port":4731,"url":"http://127.0.0.1:4731/mcp","token":"abc123def456","pid":5152}"#;
const BASE: &str = "http://127.0.0.1:4731";

fn env(list: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
    list.iter().map(|(k, v)| (k.into(), v.into())).collect()
}

#[test]
fn the_session_path_follows_the_platform_and_drift_mcp_session_path_overrides_it() {
    assert_eq!(
        drift_session_path(&[], "win32", "C:\\Users\\operator"),
        "C:\\Users\\operator/drift/mcp-session.json"
    );
    assert_eq!(
        drift_session_path(&[], "darwin", "/Users/operator"),
        "/Users/operator/Library/Application Support/drift/mcp-session.json"
    );
    assert_eq!(
        drift_session_path(
            &env(&[("XDG_RUNTIME_DIR", "/run/user/1000")]),
            "linux",
            "/home/operator"
        ),
        "/run/user/1000/drift/mcp-session.json"
    );
    assert_eq!(
        drift_session_path(&[], "linux", "/home/operator"),
        "/tmp/drift/mcp-session.json"
    );
    assert_eq!(
        drift_session_path(
            &env(&[("DRIFT_MCP_SESSION_PATH", "D:\\drift\\s.json")]),
            "win32",
            "C:\\Users\\operator"
        ),
        "D:\\drift\\s.json"
    );
}

#[test]
fn a_complete_loopback_session_parses_anything_incomplete_or_non_loopback_is_none() {
    let s = parse_drift_session(SESSION).expect("a session");
    assert_eq!(
        (s.port, s.url.as_str(), s.token.as_str(), s.pid),
        (4731, "http://127.0.0.1:4731/mcp", "abc123def456", 5152)
    );
    for bad in [
        "{",
        "[]",
        r#"{"port":4731,"url":"http://127.0.0.1:4731/mcp","pid":5152}"#,
        r#"{"port":0,"token":"t","pid":1}"#,
        r#"{"port":4731,"token":"t","pid":1,"url":"http://10.0.0.5:4731/mcp"}"#,
    ] {
        assert!(parse_drift_session(bad).is_none(), "{bad}");
    }
    let plain = parse_drift_session(r#"{"port":4731,"token":"t","pid":1}"#).expect("a session");
    assert_eq!(plain.url, "http://127.0.0.1:4731/mcp");
}

#[test]
fn the_default_executable_paths_per_platform() {
    assert_eq!(
        default_drift_exe_paths(
            "win32",
            &env(&[("LOCALAPPDATA", "C:\\Users\\operator\\AppData\\Local")])
        ),
        [
            "C:\\Program Files\\Drift\\drift.exe",
            "C:\\Users\\operator\\AppData\\Local\\Programs\\Drift\\drift.exe",
        ]
    );
    assert_eq!(
        default_drift_exe_paths("darwin", &[]),
        ["/Applications/Drift.app/Contents/MacOS/Drift"]
    );
    let linux = default_drift_exe_paths("linux", &env(&[("HOME", "/home/operator")]));
    assert!(linux.contains(
        &"/home/operator/.local/share/flatpak/exports/bin/org.cutwire.Drift".to_string()
    ));
}

#[test]
fn the_synthesized_endpoint_is_loopback_enabled_and_carries_no_token() {
    let def = drift_session_endpoint_def(&parse_drift_session(SESSION).expect("a session"));
    let value = serde_json::to_value(&def).expect("serializes");
    assert_eq!(
        value,
        json!({"id": "drift-session", "providerId": "drift", "label": "Drift (Agent access session)",
            "baseUrl": "http://127.0.0.1:4731", "zone": "local", "enabled": true})
    );
    assert!(!value.to_string().contains("abc123def456"));
}

#[test]
fn the_status_payloads_session_block_carries_port_pid_and_path_never_the_token() {
    let path = "C:\\Users\\operator/drift/mcp-session.json";
    let state = DriftSessionState {
        path: path.into(),
        session: parse_drift_session(SESSION),
        error: String::new(),
    };
    let present = drift_session_status(&state);
    assert_eq!(
        present,
        DriftSessionStatus {
            path: path.into(),
            present: true,
            port: 4731,
            pid: 5152,
            error: String::new(),
        }
    );
    let json = serde_json::to_string(&present).expect("serializes");
    assert!(
        !json.contains("token") && !json.contains("abc123def456"),
        "{json}"
    );
    assert!(!format!("{state:?}").contains("abc123def456"));
    let gone = drift_session_status(&DriftSessionState {
        path: path.into(),
        session: None,
        error: "ENOENT".into(),
    });
    assert_eq!(
        (gone.present, gone.port, gone.pid, gone.error.as_str()),
        (false, 0, 0, "ENOENT")
    );
}

fn rpc_reply(result: &Value) -> io::Result<lucid_media::creator_image::ComfyResponse> {
    reply(200, &json!({"jsonrpc": "2.0", "id": 1, "result": result}))
}

fn tool_reply(
    payload: &Value,
    is_error: &Value,
    extra: Option<Value>,
) -> io::Result<lucid_media::creator_image::ComfyResponse> {
    let mut content = vec![json!({"type": "text", "text": payload.to_string()})];
    content.extend(extra);
    rpc_reply(&json!({"content": content, "isError": is_error}))
}

#[test]
fn initialize_sends_the_bearer_token_in_the_header_only_and_reads_the_version() {
    let mut http = Http::new([rpc_reply(&json!({"protocolVersion": "2025-03-26",
        "capabilities": {"tools": {}}, "serverInfo": {"name": "drift", "version": "0.7.3"},
        "instructions": "hi"}))]);
    let mut client = DriftClient::new("http://127.0.0.1:4731/", "secret-token", None);
    let init = client.initialize(&mut http).expect("initialized");
    assert_eq!(
        (init.version.as_str(), init.instructions.as_str()),
        ("0.7.3", "hi")
    );
    assert_eq!(http.seen.len(), 1);
    let sent = &http.seen[0];
    assert_eq!(sent.method, ComfyMethod::Post);
    assert_eq!(sent.url, "http://127.0.0.1:4731/mcp");
    assert_eq!(sent.header("authorization"), Some("Bearer secret-token"));
    assert_eq!(sent.json()["method"], "initialize");
    assert!(!sent.body.contains("secret-token"));
}

#[test]
fn unauthorized_is_named_a_dead_port_is_a_refusal_naming_agent_access() {
    let mut client = DriftClient::new(BASE, "x", None);
    let mut unauthorized = Http::new([reply(401, &json!({"error": "unauthorized"}))]);
    let error = client.initialize(&mut unauthorized).expect_err("refused");
    assert_eq!((error.error.as_str(), error.status), ("unauthorized", 401));
    let mut dead = Http::default();
    let result = client.call(&mut dead, "inspect", &json!({}), None);
    assert!(!result.ok && result.is_error);
    assert_eq!(result.status, Some(0));
    assert!(result.error.expect("why").contains("Agent access"));
    let health = client.health(&mut dead);
    assert_eq!((health.ok, health.status), (false, 0));
}

#[test]
fn tools_call_parses_the_text_payload_collects_images_and_flags_is_error_from_the_payload() {
    let mut client = DriftClient::new(BASE, "x", None);
    let image = json!({"type": "image", "data": "AAAA", "mimeType": "image/jpeg"});
    let mut ok = Http::new([tool_reply(
        &json!({"ok": true, "revision": 7}),
        &json!(false),
        Some(image),
    )]);
    let result = client.call(&mut ok, "capture", &json!({"at": 2}), None);
    assert!(result.ok);
    assert_eq!(result.payload, json!({"ok": true, "revision": 7}));
    assert_eq!(
        result.images,
        [DriftImage {
            mime_type: "image/jpeg".into(),
            data: "AAAA".into()
        }]
    );
    let soft = json!({"ok": false, "error": "not_found", "detail": "clip u9"});
    let mut soft = Http::new([tool_reply(&soft, &json!(false), None)]);
    let result = client.call(&mut soft, "set_duration", &json!({"clip": "u9"}), None);
    assert!(!result.ok && result.is_error);
    assert_eq!(
        result.error.as_deref(),
        Some("set_duration: not_found (clip u9)")
    );
    let mut flagged = Http::new([tool_reply(&json!({"ok": true}), &json!(true), None)]);
    assert!(
        client
            .call(&mut flagged, "inspect", &json!({}), None)
            .is_error
    );
    let body = json!({"jsonrpc": "2.0", "id": 1, "error": {"code": -32601, "message": "Method not found"}});
    let mut rejected = Http::new([reply(200, &body)]);
    let result = client.call(&mut rejected, "nope", &json!({}), None);
    assert!(!result.ok);
    assert!(result.error.expect("why").contains("Method not found"));
}

fn activity(tool: &str) -> DriftActivity {
    DriftActivity {
        at: 1,
        source: DriftActivitySource::Agent,
        tool: tool.into(),
        ok: true,
        summary: tool.into(),
        undoable: false,
        revision: None,
    }
}

#[test]
fn the_log_sequences_monotonically_latest_is_newest_first_since_is_ascending_and_exclusive() {
    let mut log = DriftActivityLog::default();
    let seqs: Vec<u64> = ["a", "b", "c"]
        .iter()
        .map(|t| log.push(activity(t)).seq)
        .collect();
    assert_eq!(seqs, [1, 2, 3]);
    let tools = |entries: Vec<lucid_media::creator_drift::DriftActivityEntry>| {
        entries
            .into_iter()
            .map(|e| e.entry.tool)
            .collect::<Vec<_>>()
    };
    assert_eq!(tools(log.latest(2)), ["c", "b"]);
    assert_eq!(tools(log.since(1.0)), ["b", "c"]);
    assert_eq!(tools(log.since(3.0)), Vec::<String>::new());
}

#[test]
fn the_ring_keeps_the_last_200_and_seq_keeps_counting() {
    let mut log = DriftActivityLog::default();
    for i in 0..230 {
        log.push(activity(&format!("t{i}")));
    }
    assert_eq!(log.latest(500).len(), 200);
    assert_eq!(log.latest(1)[0].seq, 230);
    assert_eq!(log.since(0.0)[0].entry.tool, "t30");
}

const MP4: &[u8] = b"\0\0\0\x18ftypisom";
const GIF: &[u8] = b"GIF89a\x10\0";
const PNG: &[u8] = &[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];

#[test]
fn magic_bytes_decide_the_kind_the_extension_is_ignored() {
    assert_eq!(
        plan_drift_library_import("C:\\out\\cut.webm", MP4),
        Ok((ArtifactKind::Video, "video/mp4"))
    );
    assert_eq!(
        plan_drift_library_import("/home/n/anim.mp4", GIF),
        Ok((ArtifactKind::Gif, "image/gif"))
    );
}

#[test]
fn relative_paths_empty_files_and_non_media_bytes_are_refused_with_a_reason() {
    let refused =
        |path: &str, bytes: &[u8]| plan_drift_library_import(path, bytes).expect_err("refused");
    assert!(refused("out/cut.mp4", MP4).contains("absolute"));
    assert!(refused("C:\\out\\cut.mp4", &[]).contains("empty"));
    assert!(refused("C:\\out\\cut.mp4", PNG).contains("image/png"));
}

#[test]
fn char_an_unknown_answer_is_refused_and_a_lone_surrogate_does_not_lose_the_reply() {
    let mut client = DriftClient::new(BASE, "x", None);
    for body in [&b"<html>"[..], b"{}", b"[1]", b""] {
        let mut http = Http::new([support::http::raw(200, body)]);
        let result = client.call(&mut http, "inspect", &json!({}), None);
        assert!(!result.ok, "{body:?}");
    }
    let mut http = Http::new([support::http::raw(
        200,
        br#"{"result":{"content":[{"type":"text","text":"a\ud800b"}]}}"#,
    )]);
    let result = client.call(&mut http, "inspect", &json!({}), None);
    assert!(result.ok);
    assert_eq!(result.text, "a\u{fffd}b");
}

#[test]
fn char_no_request_leaves_for_an_address_that_is_not_http_without_credentials() {
    for base in ["file:///x", "http://u:p@127.0.0.1:1", "nonsense", ""] {
        let mut http = Http::new([rpc_reply(&json!({}))]);
        let mut client = DriftClient::new(base, "tok", None);
        assert!(client.initialize(&mut http).is_err(), "{base}");
        assert!(!client.health(&mut http).ok);
        assert!(http.seen.is_empty(), "{base}");
    }
    assert!(!format!("{:?}", DriftClient::new(BASE, "tok-secret", None)).contains("tok-secret"));
    let with_password = r#"{"port":1,"token":"t","pid":1,"url":"http://u:p@127.0.0.1:1/mcp"}"#;
    assert!(parse_drift_session(with_password).is_none());
}

#[test]
fn char_a_tool_payload_that_cannot_be_held_is_an_error_and_plain_text_is_not() {
    let deep = format!(
        r#"{{"ok":false,"error":"nope","x":{}{}}}"#,
        "[".repeat(130),
        "]".repeat(130)
    );
    let mut client = DriftClient::new(BASE, "x", None);
    let text =
        |t: &str| rpc_reply(&json!({"content": [{"type": "text", "text": t}], "isError": false}));
    for tool_text in [r#"{"ok":false,"error":"nope","x":1e999}"#, &deep] {
        let mut http = Http::new([text(tool_text)]);
        let result = client.call(&mut http, "inspect", &json!({}), None);
        assert!(!result.ok && result.is_error, "{tool_text:.40}");
        assert_eq!(
            result.error.as_deref(),
            Some("inspect returned a result that cannot be read.")
        );
        assert_eq!(result.text, tool_text);
    }
    for tool_text in ["done", "{half", "1.e999"] {
        let mut http = Http::new([text(tool_text)]);
        assert!(client.call(&mut http, "inspect", &json!({}), None).ok);
    }
}

#[test]
fn char_a_failed_call_stays_failed_when_its_text_is_cut() {
    let mut client = DriftClient::new(BASE, "x", None);
    let limit = 4 * 1024 * 1024;
    let payload = json!({"ok": false, "error": "nope", "pad": "x".repeat(limit)});
    let mut http = Http::new([tool_reply(&payload, &json!(false), None)]);
    let result = client.call(&mut http, "inspect", &json!({}), None);
    assert!(!result.ok && result.is_error);
    assert_eq!(result.error.as_deref(), Some("inspect: nope"));
    assert_eq!(result.text.len(), limit);
}
