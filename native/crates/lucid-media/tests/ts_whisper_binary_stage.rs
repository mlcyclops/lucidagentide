// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/whisper_binary_stage.test.ts`: the fail-closed gate in front of the staged whisper-server. A
//! download of the wrong size or hash never lands in the folder, and a platform without a pinned build refuses with
//! the guided message.

use std::collections::HashMap;
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use lucid_media::whisper_binary_stage::{StageIo, StageResult, stage_whisper_binary};
use lucid_media::whisper_manager::HttpResponse;

static UNIQ: AtomicU64 = AtomicU64::new(0);

fn scratch() -> PathBuf {
    let n = UNIQ.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("whisper-stage-test-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch");
    dir
}

/// TS `fetchBytes(bytes, status)`: `bytes` zero bytes with that status.
fn fetch_bytes(bytes: usize, status: u16) -> impl Fn(&str) -> Result<HttpResponse, String> {
    move |_| {
        Ok(HttpResponse {
            ok: (200..300).contains(&status),
            status,
            content_length: Some(bytes.to_string()),
            body: Some(Box::new(Cursor::new(vec![0_u8; bytes]))),
        })
    }
}

fn unreachable_fetch(_: &str) -> Result<HttpResponse, String> {
    Err("no download is made".to_owned())
}

fn stage(
    dir: &std::path::Path,
    platform: &str,
    arch: &str,
    fetch: &dyn Fn(&str) -> Result<HttpResponse, String>,
) -> StageResult {
    let env = HashMap::new();
    stage_whisper_binary(
        dir,
        &StageIo {
            fetch,
            platform,
            arch,
            env: &env,
        },
    )
}

fn reason(r: StageResult) -> String {
    match r {
        StageResult::Err { reason } => reason,
        other => panic!("staged: {other:?}"),
    }
}

fn listed(dir: &std::path::Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .expect("listed")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect()
}

#[test]
fn ts_whisper_binary_stage_macos_refuses_with_the_guided_source_build_message() {
    let r = stage(
        std::path::Path::new("/nowhere"),
        "darwin",
        "arm64",
        &unreachable_fetch,
    );
    assert!(reason(r).contains("bun run whisper"));
}

#[test]
fn ts_whisper_binary_stage_an_unknown_platform_refuses_and_names_lucid_whisper_bin() {
    let r = stage(
        std::path::Path::new("/nowhere"),
        "freebsd",
        "x64",
        &unreachable_fetch,
    );
    assert!(reason(r).contains("LUCID_WHISPER_BIN"));
}

#[test]
fn ts_whisper_binary_stage_an_http_failure_reports_the_status_and_stages_nothing() {
    let dir = scratch();
    let r = stage(&dir, "win32", "x64", &fetch_bytes(10, 503));
    assert!(reason(r).contains("HTTP 503"));
    assert_eq!(listed(&dir), Vec::<String>::new());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ts_whisper_binary_stage_a_size_mismatch_is_refused_before_hashing_nothing_staged() {
    let dir = scratch();
    let r = stage(&dir, "win32", "x64", &fetch_bytes(1234, 200));
    assert!(reason(r).contains("size mismatch"));
    assert_eq!(listed(&dir), Vec::<String>::new());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ts_whisper_binary_stage_a_right_sized_wrong_content_download_fails_the_hash_gate() {
    let dir = scratch();
    // The pinned win32 size with the wrong content: it must end at the sha256.
    let r = stage(&dir, "win32", "x64", &fetch_bytes(7_982_101, 200));
    assert!(reason(r).contains("hash mismatch"));
    assert_eq!(listed(&dir), Vec::<String>::new());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn char_whisper_binary_stage_a_failed_fetch_is_the_reason() {
    let dir = scratch();
    let r = stage(&dir, "linux", "x64", &|_| Err("no route".to_owned()));
    assert_eq!(reason(r), "whisper-server download failed: no route");
    assert_eq!(listed(&dir), Vec::<String>::new());
    let _ = std::fs::remove_dir_all(&dir);
}
