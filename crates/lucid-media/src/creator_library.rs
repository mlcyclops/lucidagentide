// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/creator_library.ts` (CREATOR-0, ADR-0281): the local song / audio library.
//! Append-only ledger fold plus guarded operations over injected IO ([`LibraryIo`]).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TrackOrigin {
    Suno,
    Elevenlabs,
    DotsTts,
    Comfyui,
    Local,
}

pub const TRACK_ORIGINS: [TrackOrigin; 5] = [
    TrackOrigin::Suno,
    TrackOrigin::Elevenlabs,
    TrackOrigin::DotsTts,
    TrackOrigin::Comfyui,
    TrackOrigin::Local,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrackKind {
    Original,
    Remix,
    Reprompt,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatorTrack {
    pub id: String,
    pub title: String,
    pub origin: TrackOrigin,
    /// File name inside the library's audio directory. Never a user-supplied path.
    pub file: String,
    pub mime: String,
    pub bytes: u64,
    pub created_at: i64,
    pub updated_at: i64,
    pub prompt: String,
    pub lyrics: String,
    pub tags: Vec<String>,
    /// 1-5, or `None` when unrated.
    pub rating: Option<f64>,
    pub review: String,
    pub parent_id: Option<String>,
    pub kind: TrackKind,
}

/// Editable fields. `None` means "absent" (TS `undefined`).
/// `rating`: `None` keeps, `Some(None)` clears (TS `null`), `Some(Some(n))` sets (clamped on apply).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TrackPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lyrics: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "double_option"
    )]
    pub rating: Option<Option<f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<String>,
}

/// serde helper: distinguishes an absent field (`None`) from an explicit `null` (`Some(None)`).
mod double_option {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(v: &Option<Option<f64>>, s: S) -> Result<S::Ok, S::Error> {
        match v {
            Some(inner) => inner.serialize(s),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Option<f64>>, D::Error> {
        Option::<f64>::deserialize(d).map(Some)
    }
}

/// Injected IO. `read_text` returns "" when the file does not exist.
pub trait LibraryIo {
    fn ensure_dir(&mut self, dir: &str);
    fn read_text(&mut self, path: &str) -> String;
    fn append_line(&mut self, path: &str, line: &str);
    /// Copy the picked file into the library. Returns its size in bytes.
    fn copy_in(&mut self, src: &str, dest: &str) -> std::io::Result<u64>;
    fn read_base64(&mut self, path: &str) -> std::io::Result<String>;
    fn remove_file(&mut self, path: &str) -> std::io::Result<()>;
    fn exists(&mut self, path: &str) -> bool;
    fn now(&mut self) -> i64;
    fn id(&mut self) -> String;
}

/// Audio containers LUCID will take in (TS `TRACK_MIME` record), extension -> mime.
pub const TRACK_MIME: [(&str, &str); 7] = [
    ("mp3", "audio/mpeg"),
    ("wav", "audio/wav"),
    ("flac", "audio/flac"),
    ("ogg", "audio/ogg"),
    ("opus", "audio/ogg"),
    ("m4a", "audio/mp4"),
    ("aac", "audio/aac"),
];

pub const MAX_TRACK_BYTES: u64 = 200 * 1024 * 1024;

pub fn library_dir(base: &str) -> String {
    let _ = base;
    todo!()
}

pub fn library_ledger(base: &str) -> String {
    let _ = base;
    todo!()
}

pub fn library_audio_dir(base: &str) -> String {
    let _ = base;
    todo!()
}

/// Tags are lowercase, trimmed, deduped, and bounded (12 tags, 40 UTF-16 units each).
/// Takes untyped JSON like TS `raw: unknown`: a non-array yields `[]`, non-string items are skipped.
pub fn normalize_tags(raw: &Value) -> Vec<String> {
    let _ = raw;
    todo!()
}

/// Extension of a picked file, lowercased and without the dot; "" when it has none.
pub fn extension_of(path: &str) -> String {
    let _ = path;
    todo!()
}

/// Fold the append-only ledger into the live library. Newest first.
pub fn fold_library(jsonl: &str) -> Vec<CreatorTrack> {
    let _ = jsonl;
    todo!()
}

/// Only the editable fields move, each clamped.
pub fn apply_patch(track: &CreatorTrack, patch: &TrackPatch, at: i64) -> CreatorTrack {
    let _ = (track, patch, at);
    todo!()
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddTrackInput {
    pub source_path: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub origin: Option<TrackOrigin>,
    #[serde(default)]
    pub prompt: Option<String>,
    #[serde(default)]
    pub lyrics: Option<String>,
    #[serde(default)]
    pub tags: Option<Vec<String>>,
    #[serde(default)]
    pub parent_id: Option<String>,
    #[serde(default)]
    pub kind: Option<TrackKind>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LibraryResult {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track: Option<CreatorTrack>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracks: Option<Vec<CreatorTrack>>,
}

/// Import a file into the library under a generated id.
pub fn add_track(io: &mut impl LibraryIo, base: &str, input: &AddTrackInput) -> LibraryResult {
    let _ = (io, base, input);
    todo!()
}

pub fn update_track(
    io: &mut impl LibraryIo,
    base: &str,
    id: &str,
    patch: &TrackPatch,
) -> LibraryResult {
    let _ = (io, base, id, patch);
    todo!()
}

pub fn remove_track(io: &mut impl LibraryIo, base: &str, id: &str) -> LibraryResult {
    let _ = (io, base, id);
    todo!()
}

/// TS `{ ok; error?; audioB64?; mime?; title? }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackAudio {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_b64: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

/// Playable bytes for one track, base64.
pub fn track_audio(io: &mut impl LibraryIo, base: &str, id: &str) -> TrackAudio {
    let _ = (io, base, id);
    todo!()
}

/// Oldest ancestor first, ending at `id`. Cycle-safe and bounded to 20.
pub fn lineage_of(tracks: &[CreatorTrack], id: &str) -> Vec<CreatorTrack> {
    let _ = (tracks, id);
    todo!()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LibraryStats {
    pub tracks: usize,
    pub remixes: usize,
    pub reviewed: usize,
    pub bytes: u64,
    pub origins: BTreeMap<String, usize>,
}

pub fn library_stats(tracks: &[CreatorTrack]) -> LibraryStats {
    let _ = tracks;
    todo!()
}
