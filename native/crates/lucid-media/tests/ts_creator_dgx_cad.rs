// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The CAD half of `desktop/creator_dgx_clients.test.ts`, one test per TS test.

mod support;

use lucid_media::creator_dgx_cad::{
    CadOutput, CadTimeouts, DgxCadClient, ExecApproved, build_cad_model_request,
    cad_health_capabilities, check_inspect_name, model_run_body, parse_cad_health,
    parse_cad_model_result,
};
use lucid_media::creator_image::ComfyResponse;
use lucid_policy::creator_registry::CreatorCapabilityId;
use serde_json::{Value, json};
use support::http::{Http, raw, reply};

const BASE: &str = "http://127.0.0.1:8089";

fn client() -> DgxCadClient {
    DgxCadClient::new(BASE, CadTimeouts::default())
}

#[test]
fn inspect_names_are_bare_files_with_a_known_extension() {
    assert_eq!(check_inspect_name("plan.DXF"), Ok("plan.DXF"));
    for name in ["../plan.dxf", "C:\\plan.dxf", "plan.pdf", "", "plan"] {
        assert!(check_inspect_name(name).is_err(), "{name}");
    }
}

#[test]
fn a_model_request_needs_a_script_and_known_outputs_the_timeout_is_capped_at_120_s() {
    for bad in [
        json!({"script": "", "outputs": ["step"]}),
        json!({"script": "result = 1", "outputs": []}),
        json!({"script": "result = 1", "outputs": ["obj"]}),
        json!({"script": "result = 1", "outputs": ["step"], "timeoutSec": 121}),
    ] {
        assert!(build_cad_model_request(&bad).is_err(), "{bad}");
    }
    let request = build_cad_model_request(&json!({"script": "result = 1",
        "outputs": ["step", "stl", "step"], "timeoutSec": 30.9}))
    .expect("a request");
    assert_eq!(request.script, "result = 1");
    assert_eq!(request.outputs, [CadOutput::Step, CadOutput::Stl]);
    assert_eq!(request.timeout_sec, 30);
}

#[test]
fn the_run_body_carries_approved_true_and_is_posted_as_json() {
    let mut http = Http::new([reply(
        200,
        &json!({"ok": true, "log": "ok", "artifacts": [
            {"id": "a".repeat(32), "name": "part.step", "kind": "step", "bytes": 10},
            {"id": "../../etc", "name": "x", "kind": "step"}]}),
    )]);
    let request = build_cad_model_request(&json!({"script": "result = 1", "outputs": ["step"]}))
        .expect("a request");
    let result = client()
        .model_run(&mut http, &model_run_body(&request, ExecApproved))
        .expect("a result");
    let sent = &http.seen[0];
    assert_eq!(sent.url, "http://127.0.0.1:8089/v1/model/run");
    assert_eq!(sent.header("content-type"), Some("application/json"));
    assert_eq!(
        sent.json(),
        json!({"script": "result = 1", "outputs": ["step"], "timeoutSec": 60, "approved": true})
    );
    // A non-hex id is dropped, never fetched.
    let ids: Vec<&str> = result.artifacts.iter().map(|a| a.id.as_str()).collect();
    assert_eq!(ids, ["a".repeat(32)]);
}

#[test]
fn a_service_refusal_surfaces_its_own_error_bounded() {
    let mut http = Http::new([reply(
        403,
        &json!({"error": "refusing without approved: true"}),
    )]);
    let request = build_cad_model_request(&json!({"script": "result = 1", "outputs": ["svg"]}))
        .expect("a request");
    let error = client()
        .model_run(&mut http, &model_run_body(&request, ExecApproved))
        .expect_err("refused");
    assert!(error.error.contains("refusing without approved"));
    assert_eq!(parse_cad_model_result(&json!({"artifacts": []})), None);
}

#[test]
fn an_inspect_over_the_cap_or_with_a_path_name_never_leaves_the_machine() {
    let mut http = Http::new([
        reply(200, &json!({"kind": "dxf"})),
        reply(200, &json!({"kind": "pdf"})),
    ]);
    assert!(client().inspect(&mut http, "../a.dxf", &[1]).is_err());
    assert!(client().inspect(&mut http, "a.dxf", &[]).is_err());
    assert!(http.seen.is_empty());
    let found = client()
        .inspect(&mut http, "a.dxf", &[48])
        .expect("a result");
    assert_eq!(found.get("kind").and_then(Value::as_str), Some("dxf"));
    assert!(client().inspect(&mut http, "a.dxf", &[48]).is_err());
    assert_eq!(
        http.seen[0].header("content-type"),
        Some("application/octet-stream")
    );
}

fn download(disposition: &str, content_type: &str) -> std::io::Result<ComfyResponse> {
    raw(200, &[1, 2]).map(|r| ComfyResponse {
        content_type: Some(content_type.to_string()),
        content_disposition: Some(disposition.to_string()),
        ..r
    })
}

#[test]
fn artifact_ids_must_be_32_hex_and_the_download_keeps_a_bare_file_name() {
    let id = "0123456789abcdef0123456789abcdef";
    let mut http = Http::new([download(
        "attachment; filename=\"../../evil.stl\"",
        "model/stl; charset=binary",
    )]);
    assert!(client().artifact(&mut http, "not-an-id").is_err());
    assert!(http.seen.is_empty());
    let file = client().artifact(&mut http, id).expect("a file");
    assert_eq!(file.mime, "model/stl");
    assert_eq!(file.filename, format!("{id}.bin"));
}

#[test]
fn char_health_download_names_and_a_dead_box() {
    let health = parse_cad_health(&json!({"ok": true, "service": "dgx-cad", "version": 2,
        "capabilities": {"model": true, "dwg": "yes", "ifc": true},
        "detail": {"dxf": "no ezdxf"}}))
    .expect("health");
    assert_eq!(
        cad_health_capabilities(&health),
        [
            CreatorCapabilityId::CadModel,
            CreatorCapabilityId::BimInspect
        ]
    );
    assert_eq!(health.detail.dxf.as_deref(), Some("no ezdxf"));
    assert_eq!(
        parse_cad_health(&json!({"ok": true, "service": "dgx-avatar"})),
        None
    );
    let id = "0123456789abcdef0123456789abcdef";
    let mut http = Http::new([
        download("attachment; FileName=part.stl", ""),
        download("attachment; filename=\"..\"", "a/b"),
        raw(404, b""),
    ]);
    let file = client().artifact(&mut http, id).expect("a file");
    assert_eq!(
        (file.filename.as_str(), file.mime.as_str()),
        ("part.stl", "application/octet-stream")
    );
    let file = client().artifact(&mut http, id).expect("a file");
    assert_eq!(file.filename, format!("{id}.bin"));
    let error = client().artifact(&mut http, id).expect_err("refused");
    assert_eq!(error.status, Some(404));
    assert!(client().artifact(&mut http, id).is_err());
    assert!(client().health(&mut http).is_err());
}

#[test]
fn char_a_script_is_bounded_in_utf16_units() {
    let sized = |units: usize| {
        build_cad_model_request(&json!({"script": "s".repeat(units), "outputs": ["step"]}))
    };
    assert!(sized(200_000).is_ok());
    assert!(sized(200_001).expect_err("refused").contains("over 200000"));
}

#[test]
fn char_a_wrong_output_that_is_a_long_number_is_cut_in_the_message() {
    let error = build_cad_model_request(&json!({"script": "result = 1", "outputs": [1e300]}))
        .expect_err("refused");
    assert!(error.len() < 120, "{error}");
}
