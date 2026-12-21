// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of desktop/whisper_manager.ts: resolve the whisper.cpp server binary and download a model with
//! all I/O injected, plus the real (non-shell) native server spawn.

use std::collections::HashMap;
use std::io::Read;

use serde::{Deserialize, Serialize};

use crate::whisper_install::WhisperModel;
use crate::whisper_runtime::WhisperProc;

/// Injected I/O for [`resolve_whisper_bin`]. An empty string in `env`, `resources_path` or `staged_dir`
/// counts as absent (TS truthiness).
pub struct BinResolveIo<'a> {
    pub env: &'a HashMap<String, String>,
    pub exists: &'a dyn Fn(&str) -> bool,
    pub which: &'a dyn Fn(&str) -> Option<String>,
    /// Packaged-app resources dir (process.resourcesPath), if any.
    pub resources_path: Option<&'a str>,
    /// P-STT.7: the runtime-staged dir (~/.omp/whisper/bin).
    pub staged_dir: Option<&'a str>,
    /// process.platform ("darwin", "win32", "linux", ...).
    pub platform: &'a str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BinSource {
    Env,
    Bundled,
    Staged,
    Path,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedBin {
    pub path: String,
    pub source: BinSource,
}

/// Find the whisper.cpp server binary (env -> bundled -> staged -> PATH), or None. Pure (I/O injected).
pub fn resolve_whisper_bin(io: &BinResolveIo) -> Option<ResolvedBin> {
    let _ = io;
    todo!()
}

/// Start the native server without a shell (stdin/stdout ignored, stderr piped and bounded to its last
/// 2000 chars). On Linux `LD_LIBRARY_PATH` is prefixed with the binary's directory. A launch error is not
/// returned as `Err`: it surfaces through `WhisperProc::failure` as
/// `Could not start whisper-server: <message>`, an exit as `whisper-server exited (<code|signal>)`, each
/// followed by `: <trimmed stderr>` when stderr is non-empty.
pub fn spawn_whisper_server(bin: &str, args: &[String]) -> WhisperProc {
    let _ = (bin, args);
    todo!()
}

/// The subset of a fetch `Response` the download flow reads.
pub struct HttpResponse {
    pub ok: bool,
    /// HTTP status; 0 when unknown.
    pub status: u16,
    /// Raw `content-length` header value (parsed with JS `Number()` semantics), None when absent.
    pub content_length: Option<String>,
    /// The response body stream; None when the response has no body.
    pub body: Option<Box<dyn Read>>,
}

/// Injected fetch + fs for [`download_whisper_model`]. `Err(message)` models a rejected promise.
#[allow(clippy::type_complexity)]
pub struct DownloadIo<'a> {
    pub fetch: Box<dyn Fn(&str) -> Result<HttpResponse, String> + 'a>,
    /// Stream the body to `path`, returning the bytes written; reports byte counts as they land.
    pub write_stream:
        Box<dyn Fn(&str, Box<dyn Read>, &mut dyn FnMut(u64)) -> Result<u64, String> + 'a>,
    pub read_head: Box<dyn Fn(&str, usize) -> Result<Vec<u8>, String> + 'a>,
    pub rename: Box<dyn Fn(&str, &str) -> Result<(), String> + 'a>,
    pub remove: Box<dyn Fn(&str) -> Result<(), String> + 'a>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DownloadResult {
    Ok { path: String, bytes: u64 },
    Err { reason: String },
}

impl DownloadResult {
    /// TS `r.ok`.
    pub fn is_ok(&self) -> bool {
        todo!()
    }
}

/// Download `model` to `dest_path` via `<dest>.part` + rename, streaming progress and running the
/// fail-closed integrity gate (`looks_like_whisper_model`) before committing. Never panics or errors:
/// every failure is a `DownloadResult::Err`.
pub fn download_whisper_model(
    model: &WhisperModel,
    dest_path: &str,
    io: &DownloadIo,
    on_progress: Option<&mut dyn FnMut(f64)>,
) -> DownloadResult {
    let _ = (model, dest_path, io, on_progress);
    todo!()
}
