// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `creator-reads`: what `desktop/dev.ts` answers from the ledgers of the Creator data folder alone:
//! `/api/creator/artifacts`, `/api/creator/track`, `/api/creator/mixer/tracks`, and the reading half of
//! `/api/creator/library` and `/api/creator/jobs`. Their POSTs are lent: every write to those ledgers stays with the
//! TypeScript engine (the group `creator`), which appends a line at a time; a reading skips a line that is not whole.
//!
//! One difference: an artifact whose ledger row names a file outside the artifacts folder counts as missing.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use lucid_base::build_flavor::{flavor_info, resolve_build_flavor};
use lucid_base::path_guard::path_within;
use lucid_media::creator_image::{artifact_dir, artifact_ledger, fold_artifacts};
use lucid_media::creator_jobs::{fold_jobs, job_stats, jobs_ledger};
use lucid_media::creator_library::{
    LibraryIo, fold_library, library_ledger, library_stats, track_audio,
};
use lucid_media::creator_mixer::mixer_tracks;
use serde_json::{Value, json};

use crate::local::{Asked, Local, Outcome, number};

const ARTIFACTS: &str = "/api/creator/artifacts";
const JOBS: &str = "/api/creator/jobs";
const LIBRARY: &str = "/api/creator/library";
const MIXER: &str = "/api/creator/mixer/tracks";
const TRACK: &str = "/api/creator/track";

/// The Creator ledgers, read only.
#[derive(Debug)]
pub struct CreatorReads {
    /// `CREATOR_DIR`.
    base: String,
    /// `BUILD.creatorBuild`.
    creator_build: bool,
}

impl CreatorReads {
    /// `folder` is the TypeScript engine's, from which a relative name is read, and `env` its environment.
    pub fn new(home: &Path, folder: &Path, env: &HashMap<String, String>) -> Self {
        let named = |name| env.get(name).filter(|v| !v.is_empty());
        let base: PathBuf = match named("LUCID_CREATOR_DIR") {
            Some(dir) => folder.join(dir),
            None => named("LUCID_DATA_ROOT")
                .map_or_else(|| home.join(".omp"), |root| folder.join(root))
                .join("creator"),
        };
        Self {
            base: base.to_string_lossy().into_owned(),
            creator_build: flavor_info(resolve_build_flavor(Some(env), None)).creator_build,
        }
    }

    fn artifacts(&self, id: Option<String>) -> Value {
        let mut all = fold_artifacts(&text(&artifact_ledger(&self.base)));
        let Some(id) = id.filter(|id| !id.is_empty()) else {
            return json!({ "ok": true, "data": { "artifacts": all } });
        };
        let Some(at) = all.iter().position(|a| a.id == id) else {
            return json!({ "ok": false, "error": "That artifact is not in the library." });
        };
        let artifact = all.swap_remove(at);
        let dir = artifact_dir(&self.base);
        let file = Path::new(&dir).join(&artifact.file);
        let bytes = path_within(&dir, &file.to_string_lossy()).and_then(|file| fs::read(file).ok());
        match bytes {
            Some(bytes) => {
                let url = format!("data:{};base64,{}", artifact.mime, STANDARD.encode(bytes));
                json!({ "ok": true, "data": { "artifact": artifact, "dataUrl": url } })
            }
            None => json!({ "ok": false, "error": "That artifact's file is missing." }),
        }
    }
}

/// `readText`: "" for what cannot be read.
fn text(path: &str) -> String {
    fs::read(path).map_or_else(
        |_| String::new(),
        |bytes| String::from_utf8_lossy(&bytes).into_owned(),
    )
}

/// The library's file operations for readers: it changes nothing.
struct ReadOnly;

impl LibraryIo for ReadOnly {
    fn ensure_dir(&mut self, _dir: &str) {}
    fn read_text(&mut self, path: &str) -> String {
        text(path)
    }
    fn append_line(&mut self, _path: &str, _line: &str) -> io::Result<()> {
        Err(io::ErrorKind::ReadOnlyFilesystem.into())
    }
    fn copy_in(&mut self, _src: &str, _dest: &str) -> io::Result<u64> {
        Err(io::ErrorKind::ReadOnlyFilesystem.into())
    }
    fn read_base64(&mut self, path: &str) -> io::Result<String> {
        fs::read(path).map(|bytes| STANDARD.encode(bytes))
    }
    fn remove_file(&mut self, _path: &str) -> io::Result<()> {
        Err(io::ErrorKind::ReadOnlyFilesystem.into())
    }
    fn exists(&mut self, path: &str) -> bool {
        Path::new(path).exists()
    }
    fn now(&mut self) -> i64 {
        0
    }
    fn id(&mut self) -> String {
        String::new()
    }
}

/// Every number as `JSON.stringify` writes it.
fn as_js(value: Value) -> Value {
    match value {
        Value::Number(n) if n.is_f64() => n.as_f64().map_or(Value::Null, number),
        Value::Array(items) => items.into_iter().map(as_js).collect(),
        Value::Object(all) => Value::Object(all.into_iter().map(|(k, v)| (k, as_js(v))).collect()),
        other => other,
    }
}

impl Local for CreatorReads {
    fn group(&self) -> &'static str {
        "creator-reads"
    }

    fn takes(&self, asked: &Asked<'_>) -> bool {
        !(asked.method == "POST" && matches!(asked.path, JOBS | LIBRARY))
    }

    fn answer(&self, asked: &Asked<'_>, _body: &[u8]) -> Outcome {
        let refused = match asked.path {
            ARTIFACTS => "Creator image tools are only in the Creator build.",
            JOBS => "Creator jobs are only in the Creator build.",
            MIXER => "The Creator mixer is only in the Creator build.",
            _ => "The Creator library is only in the Creator build.",
        };
        if !self.creator_build {
            return Outcome::json(&json!({ "ok": false, "error": refused }));
        }
        let answer = match asked.path {
            ARTIFACTS => self.artifacts(asked.param("id")),
            JOBS => {
                let jobs = fold_jobs(&text(&jobs_ledger(&self.base)));
                let stats = job_stats(&jobs);
                json!({ "ok": true, "data": { "jobs": jobs, "stats": stats } })
            }
            LIBRARY => {
                let tracks = fold_library(&text(&library_ledger(&self.base)));
                let stats = library_stats(&tracks);
                json!({ "ok": true, "data": { "tracks": tracks, "stats": stats } })
            }
            MIXER => json!({ "ok": true, "data": mixer_tracks(&mut ReadOnly, &self.base) }),
            TRACK => {
                let id = asked.param("id").unwrap_or_default();
                let found = track_audio(&mut ReadOnly, &self.base, &id);
                if found.ok {
                    json!({ "ok": true, "data": {
                        "audioB64": found.audio_b64,
                        "mime": found.mime,
                        "title": found.title,
                    } })
                } else {
                    json!({ "ok": false, "error": found.error, "data": null })
                }
            }
            _ => return Outcome::failed(&"not a path of this group"),
        };
        Outcome::json(&as_js(answer))
    }
}
