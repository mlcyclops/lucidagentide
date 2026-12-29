// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/whistle_stage.ts`: stage the pinned Whistle model and Needle wasm engine at run time, for a run
//! without bundled ones, into the folder (`~/.omp/whistle`) that `resolve_whistle_dir` looks in. Every download passes
//! the size and sha256 pin of `whistle_assets` before it takes its name, and a file that is there and passes is not
//! fetched again.

use std::io::Read as _;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use sha2::{Digest as _, Sha256};

use crate::whisper_manager::HttpResponse;
use crate::whistle_assets::{WhistleAssetName, WhistleAssetSpec, verify_whistle_asset};

/// Download and check the assets of `specs` (the app passes `WHISTLE_ASSETS`) into `dir`, in order, and return the
/// names that were downloaded. `fetch` is TS `fetch(url)`; its `Err` is a rejected promise.
///
/// # Errors
///
/// What the user is told about the first failure: `dir` cannot be made, or an asset cannot be downloaded, does not
/// match its pin or cannot be written. The assets after it are not tried.
pub fn stage_whistle_assets(
    fetch: &dyn Fn(&str) -> Result<HttpResponse, String>,
    dir: &Path,
    specs: &[WhistleAssetSpec],
) -> Result<Vec<WhistleAssetName>, String> {
    std::fs::create_dir_all(dir)
        .map_err(|e| format!("whistle: cannot create {}: {e}", dir.display()))?;
    let mut staged = Vec::new();
    for spec in specs {
        let name = spec.name.as_str();
        let path = dir.join(name);
        if std::fs::read(&path).is_ok_and(|present| verify(spec, &present).is_ok()) {
            continue;
        }
        let bytes = download(fetch, spec)?;
        // The part file of a TypeScript run that stopped.
        let _ = std::fs::remove_file(dir.join(format!("{name}.part")));
        verify(spec, &bytes)?;
        place(&bytes, &path, &dir.join(own_part(name)))
            .map_err(|e| format!("{name}: write failed: {e}"))?;
        staged.push(spec.name);
    }
    Ok(staged)
}

fn verify(spec: &WhistleAssetSpec, bytes: &[u8]) -> Result<(), String> {
    verify_whistle_asset(spec, bytes, &format!("{:x}", Sha256::digest(bytes)))
}

fn download(
    fetch: &dyn Fn(&str) -> Result<HttpResponse, String>,
    spec: &WhistleAssetSpec,
) -> Result<Vec<u8>, String> {
    let name = spec.name.as_str();
    let failed = |e: &dyn std::fmt::Display| format!("{name}: download failed: {e}");
    let res = fetch(spec.url).map_err(|e| failed(&e))?;
    if !res.ok {
        return Err(format!("{name}: download failed (HTTP {})", res.status));
    }
    let mut bytes = Vec::new();
    if let Some(mut body) = res.body {
        body.read_to_end(&mut bytes).map_err(|e| failed(&e))?;
    }
    Ok(bytes)
}

/// A part file name no other call writes to, in this process or another.
fn own_part(name: &str) -> String {
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    format!("{name}.{}-{n}.part", std::process::id())
}

/// Writes `bytes` to `part` and renames it to `path`, so `path` only ever holds all of them.
// ponytail: a run killed between the two leaves its part file; sweep the folder if that ever adds up.
fn place(bytes: &[u8], path: &Path, part: &Path) -> std::io::Result<()> {
    std::fs::write(part, bytes)
        .and_then(|()| std::fs::rename(part, path))
        .inspect_err(|_| {
            // Best effort: the write error is what is reported.
            let _ = std::fs::remove_file(part);
        })
}
