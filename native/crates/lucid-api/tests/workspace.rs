// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `workspace` routes against an in-process fake engine. Wire shapes come from `desktop/dev.ts`.

#[allow(
    dead_code,
    clippy::allow_attributes,
    reason = "the shared fake engine serves every test file; this file uses a subset"
)]
mod support;

use lucid_api::Client;
use lucid_api::workspace::{
    AgentsInitResult, GithubVia, PickFolderOpts, RepoChoiceSource, RepoSource, Toggle,
    WorkspacePurpose, preview_serve_url,
};
use serde_json::{Value, json};
use support::{Reply, Server};

const TOKEN: &str = "t0k3n";

fn client(s: &Server) -> Client {
    Client::new(s.port, TOKEN).expect("client")
}

#[tokio::test]
async fn workspace_info_decodes_camel_case_and_ignores_unknown_fields() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": true, "data": {
                "current": "/w", "name": "w", "isGit": true, "extra": 1,
                "recent": [{ "path": "/r", "name": "r", "isGit": false }]
            } }),
        )
    })
    .await;
    let info = client(&s).workspace().await.expect("ok").expect("data");
    assert_eq!(info.current, "/w");
    assert!(info.is_git);
    assert_eq!(info.recent.len(), 1);
    assert!(!info.recent[0].is_git);
    assert_eq!(s.count("/api/workspace"), 1);
}

#[tokio::test]
async fn clone_omits_an_empty_pat_and_sends_a_given_one() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": true, "data": {
                "current": "/c", "name": "c", "isGit": true, "recent": [],
                "cloned": false, "error": "auth failed"
            } }),
        )
    })
    .await;
    let c = client(&s);
    let out = c
        .clone_workspace("https://github.com/a/b", Some(""))
        .await
        .expect("ok")
        .expect("data");
    assert!(!out.cloned);
    assert_eq!(out.error.as_deref(), Some("auth failed"));
    assert_eq!(out.workspace.current, "/c");
    c.clone_workspace("https://github.com/a/b", Some("tok"))
        .await
        .expect("ok");
    let bodies = s.bodies("/api/workspace/clone");
    assert_eq!(bodies[0], json!({ "url": "https://github.com/a/b" }));
    assert_eq!(
        bodies[1],
        json!({ "url": "https://github.com/a/b", "pat": "tok", "patSaved": true })
    );
}

#[tokio::test]
async fn refused_agents_init_reads_no_data_as_none() {
    let s = Server::start(|_| Reply::Json(200, json!({ "ok": false, "error": "invalid purpose" })))
        .await;
    let got = client(&s)
        .agents_init(WorkspacePurpose::Docs, Toggle::On)
        .await
        .expect("ok");
    assert!(got.is_none());
    assert_eq!(
        s.bodies("/api/workspace/agents-init")[0],
        json!({ "purpose": "docs", "scan": true })
    );
}

#[tokio::test]
async fn agents_init_failure_keeps_its_data_and_error() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": false, "data": { "ok": false, "created": [], "skipped": ["AGENTS.md"], "error": "read-only" }, "error": "read-only" }),
        )
    })
    .await;
    let got: AgentsInitResult = client(&s)
        .agents_init(WorkspacePurpose::App, Toggle::Off)
        .await
        .expect("ok")
        .expect("data");
    assert!(!got.ok);
    assert_eq!(got.skipped, vec!["AGENTS.md".to_string()]);
    assert_eq!(got.error.as_deref(), Some("read-only"));
}

#[tokio::test]
async fn repo_github_adds_refresh_only_when_asked() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": true, "data": { "repos": [], "via": "none", "error": "no gh" } }),
        )
    })
    .await;
    let c = client(&s);
    let got = c.repo_github(Toggle::Off).await.expect("ok").expect("data");
    assert_eq!(got.via, GithubVia::None);
    assert_eq!(got.error.as_deref(), Some("no gh"));
    c.repo_github(Toggle::On).await.expect("ok");
    assert_eq!(s.count("/api/repo/github"), 1);
    assert_eq!(s.count("/api/repo/github?refresh=1"), 1);
}

#[tokio::test]
async fn repo_context_maps_source_and_absent_repo() {
    let s = Server::start(|_| {
        Reply::Json(200, json!({ "ok": true, "data": { "cwd": "/x", "repo": null, "source": null, "others": [] } }))
    })
    .await;
    let got = client(&s).repo_context().await.expect("ok").expect("data");
    assert!(got.repo.is_none());
    assert!(got.source.is_none());
    assert_eq!(got.others.len(), 0);
    let s2 = Server::start(|_| {
        Reply::Json(200, json!({ "ok": true, "data": { "cwd": "/x", "repo": null, "source": "folder", "others": [] } }))
    })
    .await;
    let got2 = client(&s2).repo_context().await.expect("ok").expect("data");
    assert_eq!(got2.source, Some(RepoSource::Folder));
}

#[tokio::test]
async fn repo_choices_keeps_the_source_tag() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": true, "data": [{ "path": "/p", "name": "p", "source": "nearby", "isGit": true, "branch": "main", "slug": "", "provider": "" }] }),
        )
    })
    .await;
    let got = client(&s).repo_choices().await.expect("ok").expect("data");
    assert_eq!(got[0].source, RepoChoiceSource::Nearby);
}

#[tokio::test]
async fn list_dir_encodes_the_path_and_omits_an_empty_one() {
    let s = Server::start(|_| {
        Reply::Json(200, json!({ "ok": true, "data": { "path": "/a b", "parent": null, "home": "/h", "isGit": false, "dirs": [] } }))
    })
    .await;
    let c = client(&s);
    c.list_dir(Some("/a b&c")).await.expect("ok");
    c.list_dir(Some("")).await.expect("ok");
    assert_eq!(s.count("/api/fs/list?path=%2Fa%20b%26c"), 1);
    assert_eq!(s.count("/api/fs/list"), 1);
}

#[tokio::test]
async fn pick_folder_cancel_is_supported_with_no_path() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": true, "data": { "supported": true, "path": null } }),
        )
    })
    .await;
    let mut opts = PickFolderOpts::default();
    opts.title = Some("Pick".into());
    let got = client(&s)
        .pick_folder_native(&opts)
        .await
        .expect("ok")
        .expect("data");
    assert!(got.supported);
    assert!(got.path.is_none());
    assert_eq!(
        s.bodies("/api/fs/pickfolder")[0],
        json!({ "title": "Pick" })
    );
}

#[tokio::test]
async fn preview_egress_reads_a_missing_answer_as_refused() {
    let s = Server::start(|_| Reply::Json(500, json!({ "ok": false, "error": "boom" }))).await;
    let allowed = client(&s)
        .preview_egress_allows("https://x.test/?a=1&b=2")
        .await
        .expect("ok");
    assert!(!allowed);
    assert_eq!(
        s.paths(),
        vec!["/api/preview/egress-check?url=https%3A%2F%2Fx.test%2F%3Fa%3D1%26b%3D2".to_string()]
    );
}

#[tokio::test]
async fn preview_probe_info_sends_remote_only_when_asked() {
    let s = Server::start(|_| {
        Reply::Json(200, json!({ "ok": true, "data": { "resolves": false, "status": 404, "error": "HTTP 404" } }))
    })
    .await;
    let c = client(&s);
    let info = c
        .preview_probe_info("http://localhost:3000", Toggle::On)
        .await
        .expect("ok");
    assert!(!info.resolves);
    assert_eq!(info.status, Some(404));
    assert!(!c.preview_probe("/tmp/x.html").await.expect("ok"));
    assert_eq!(
        s.count("/api/preview/probe?path=http%3A%2F%2Flocalhost%3A3000&remote=1"),
        1
    );
    assert_eq!(s.count("/api/preview/probe?path=%2Ftmp%2Fx.html"), 1);
}

#[tokio::test]
async fn preview_probe_info_reports_a_missing_answer() {
    let s = Server::start(|_| Reply::Json(500, json!({ "ok": false, "error": "boom" }))).await;
    let c = client(&s);
    let info = c.preview_probe_info("/x", Toggle::Off).await.expect("ok");
    assert!(!info.resolves);
    assert_eq!(info.error.as_deref(), Some("the engine did not answer"));
    assert!(!c.preview_probe("/x").await.expect("ok"));
}

#[test]
fn preview_serve_url_encodes_and_omits_an_empty_token() {
    assert_eq!(
        preview_serve_url("/a b&c.html", "t/+=", "lz4"),
        "/api/preview/serve?path=%2Fa%20b%26c.html&t=t%2F%2B%3D&v=lz4"
    );
    assert_eq!(
        preview_serve_url("/x", "", "1"),
        "/api/preview/serve?path=%2Fx&v=1"
    );
}

#[tokio::test]
async fn set_developer_mode_passes_the_settings_through() {
    let settings = json!({ "developerMode": true, "lastModel": "m", "providers": {} });
    let answer = settings.clone();
    let s = Server::start(move |_| Reply::Json(200, json!({ "ok": true, "data": answer }))).await;
    let got = client(&s).set_developer_mode(Toggle::On).await.expect("ok");
    assert_eq!(got, Some(settings));
    assert_eq!(s.bodies("/api/dev")[0], json!({ "enabled": true }));
}

#[tokio::test]
async fn release_cleanup_ack_posts_and_reads_the_flag() {
    let s = Server::start(|_| Reply::Json(200, json!({ "ok": true, "data": false }))).await;
    let got = client(&s).release_cleanup_ack().await.expect("ok");
    assert_eq!(got, Some(false));
    assert_eq!(s.bodies("/api/release-cleanup/ack")[0], json!({}));
}

#[tokio::test]
async fn preview_image_refusal_is_none() {
    let s = Server::start(|_| Reply::Json(200, json!({ "ok": false, "error": "not a valid PNG" })))
        .await;
    let got = client(&s)
        .preview_image("data:text/plain,x")
        .await
        .expect("ok");
    assert!(got.is_none());
}

#[tokio::test]
async fn inspect_result_passes_the_renderer_json_through() {
    let s =
        Server::start(|_| Reply::Json(200, json!({ "ok": true, "data": { "resolved": true } })))
            .await;
    let result: Value = json!({ "text": "hi", "nested": [1, null] });
    let got = client(&s)
        .preview_inspect_result("q-1", &result)
        .await
        .expect("ok")
        .expect("data");
    assert!(got.resolved);
    assert_eq!(
        s.bodies("/api/preview/inspect/result")[0],
        json!({ "id": "q-1", "result": result })
    );
}

#[tokio::test]
async fn a_hung_engine_is_a_transport_or_timeout_error_not_a_panic() {
    let s = Server::start(|_| Reply::Close).await;
    let res = client(&s).dev().await;
    assert!(res.is_err(), "a closed socket must surface as an error");
}

#[tokio::test]
async fn dev_view_reads_turns_blocks_and_netdiag() {
    let s = Server::start(|_| {
        Reply::Json(200, json!({ "ok": true, "data": {
            "enabled": true, "snapshot": null,
            "blocks": { "quarantined": [], "approved": [], "total": 0 },
            "turns": [{ "id": "t", "sessionId": "s", "seq": 1, "role": "user", "sanitized": "hi", "rawSha256": "ab", "trust": "trusted", "at": "now" }],
            "netdiag": { "watching": true, "platform": "linux", "supported": true, "ports": [1455], "probes": [{ "port": 1455, "state": "open" }],
                "listeners": [], "connections": [], "dns": [], "events": [{ "at": 1, "kind": "probe", "text": "x" }], "startedAt": null },
            "future": 1
        } }))
    })
    .await;
    let v = client(&s).dev().await.expect("read").expect("data");
    assert_eq!(v.turns[0].raw_sha256, "ab");
    let n = v.netdiag.expect("netdiag");
    assert_eq!(n.probes[0].state, "open");
    assert_eq!(n.started_at, None);
}
