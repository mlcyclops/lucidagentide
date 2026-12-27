// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/creator_library.ts` (CREATOR-0, ADR-0281): the local song / audio library.
//! Append-only ledger fold plus guarded operations over injected IO ([`LibraryIo`]).

use lucid_base::json;
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::jsutil::{is_js_ws, join, js_trim, slice_utf16};
use serde_json::{Value, json};

/// Where a track came from (TS `TrackOrigin`), serialized kebab-case.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum TrackOrigin {
    /// Generated with Suno.
    Suno,
    /// Generated with `ElevenLabs`.
    Elevenlabs,
    /// Generated with dots.tts.
    DotsTts,
    /// Generated with `ComfyUI`.
    Comfyui,
    /// Imported from a local file.
    Local,
}

/// Every [`TrackOrigin`], in TS declaration order.
pub const TRACK_ORIGINS: [TrackOrigin; 5] = [
    TrackOrigin::Suno,
    TrackOrigin::Elevenlabs,
    TrackOrigin::DotsTts,
    TrackOrigin::Comfyui,
    TrackOrigin::Local,
];

/// How a track relates to its parent (TS `TrackKind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum TrackKind {
    /// A new track with no parent.
    Original,
    /// A remix of a parent track.
    Remix,
    /// A re-prompt of a parent track.
    Reprompt,
}

/// One library entry (TS `CreatorTrack`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatorTrack {
    /// Generated track id.
    pub id: String,
    /// Display title.
    pub title: String,
    /// Where the track came from.
    pub origin: TrackOrigin,
    /// File name inside the library's audio directory. Never a user-supplied path.
    pub file: String,
    /// Audio mime type, from [`TRACK_MIME`].
    pub mime: String,
    /// File size in bytes.
    pub bytes: u64,
    /// Creation time, epoch milliseconds.
    pub created_at: i64,
    /// Last edit time, epoch milliseconds.
    pub updated_at: i64,
    /// Generation prompt (at most 4000 UTF-16 units).
    pub prompt: String,
    /// Lyrics (at most 20000 UTF-16 units).
    pub lyrics: String,
    /// Normalized tags, see [`normalize_tags`].
    pub tags: Vec<String>,
    /// 1-5, or `None` when unrated.
    pub rating: Option<f64>,
    /// Free-text review (at most 4000 UTF-16 units).
    pub review: String,
    /// Parent track id for a remix or re-prompt.
    pub parent_id: Option<String>,
    /// Relation to the parent track.
    pub kind: TrackKind,
}

/// Editable fields. `None` means "absent" (TS `undefined`).
/// `rating`: `None` keeps, `Some(None)` clears (TS `null`), `Some(Some(n))` sets (clamped on apply).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TrackPatch {
    /// New title; ignored when blank after trimming.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// New prompt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    /// New lyrics.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lyrics: Option<String>,
    /// New tags, normalized on apply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
    /// Rating change, see the type docs.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "double_option"
    )]
    pub rating: Option<Option<f64>>,
    /// New review.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<String>,
}

/// serde helper: distinguishes an absent field (`None`) from an explicit `null` (`Some(None)`).
mod double_option {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[expect(
        clippy::ref_option,
        clippy::option_option,
        reason = "signature fixed by serde `with`; absent vs null needs the nested Option"
    )]
    pub(super) fn serialize<S: Serializer>(
        v: &Option<Option<f64>>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        match v {
            Some(inner) => inner.serialize(s),
            None => s.serialize_none(),
        }
    }

    #[expect(
        clippy::option_option,
        reason = "absent vs null needs the nested Option"
    )]
    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        d: D,
    ) -> Result<Option<Option<f64>>, D::Error> {
        Option::<f64>::deserialize(d).map(Some)
    }
}

/// Injected IO. `read_text` returns "" when the file does not exist.
pub trait LibraryIo {
    /// Create `dir` (and parents) if missing.
    fn ensure_dir(&mut self, dir: &str);
    /// Whole file as text, or "" when it does not exist.
    fn read_text(&mut self, path: &str) -> String;
    /// Append `line` plus a newline to `path`.
    ///
    /// # Errors
    /// Any IO failure. The line is then not recorded, and the caller refuses the operation.
    fn append_line(&mut self, path: &str, line: &str) -> std::io::Result<()>;
    /// Copy the picked file into the library. Returns its size in bytes.
    ///
    /// # Errors
    /// Any IO failure reading `src` or writing `dest`.
    fn copy_in(&mut self, src: &str, dest: &str) -> std::io::Result<u64>;
    /// Whole file, base64-encoded.
    ///
    /// # Errors
    /// Any IO failure reading `path`.
    fn read_base64(&mut self, path: &str) -> std::io::Result<String>;
    /// Delete `path`.
    ///
    /// # Errors
    /// Any IO failure removing `path`.
    fn remove_file(&mut self, path: &str) -> std::io::Result<()>;
    /// Whether `path` exists.
    fn exists(&mut self, path: &str) -> bool;
    /// Current time, epoch milliseconds.
    fn now(&mut self) -> i64;
    /// A fresh unique track id.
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

/// Largest accepted track, 200 MiB.
pub const MAX_TRACK_BYTES: u64 = 200 * 1024 * 1024;

/// `<base>/library`.
pub fn library_dir(base: &str) -> String {
    join(&[base, "library"])
}

/// `<base>/library/tracks.jsonl`, the append-only ledger.
pub fn library_ledger(base: &str) -> String {
    join(&[&library_dir(base), "tracks.jsonl"])
}

/// `<base>/library/audio`, where track files live.
pub fn library_audio_dir(base: &str) -> String {
    join(&[&library_dir(base), "audio"])
}

/// Tags are lowercase, trimmed, deduped, and bounded (12 tags, 40 UTF-16 units each).
/// Takes untyped JSON like TS `raw: unknown`: a non-array yields `[]`, non-string items are skipped.
pub fn normalize_tags(raw: &Value) -> Vec<String> {
    match raw {
        Value::Array(items) => normalize_strs(items.iter().map(Value::as_str)),
        _ => Vec::new(),
    }
}

/// Extension of a picked file, lowercased and without the dot; "" when it has none.
pub fn extension_of(path: &str) -> String {
    let norm = path.replace('\\', "/");
    let base = norm.rsplit('/').next().unwrap_or("");
    match base.rfind('.') {
        Some(dot) if dot > 0 => base[dot + 1..].to_lowercase(),
        _ => String::new(),
    }
}

/// Fold the append-only ledger into the live library. Newest first.
pub fn fold_library(jsonl: &str) -> Vec<CreatorTrack> {
    let mut by_id: Vec<CreatorTrack> = Vec::new();
    for line in jsonl.split('\n') {
        let raw = line.trim();
        if raw.is_empty() {
            continue;
        }
        let Ok(rec) = json::parse(raw) else {
            continue;
        };
        let Some(op) = rec.get("op").and_then(Value::as_str) else {
            continue;
        };
        let id = rec.get("id").and_then(Value::as_str);
        if op == "add"
            && let Some(track) = rec.get("track")
            && track.get("id").is_some_and(Value::is_string)
        {
            let Ok(mut track) = serde_json::from_value::<CreatorTrack>(track.clone()) else {
                continue;
            };
            track.tags = normalize_strs(track.tags.iter().map(|t| Some(t.as_str())));
            match by_id.iter_mut().find(|t| t.id == track.id) {
                Some(slot) => *slot = track,
                None => by_id.push(track),
            }
            continue;
        }
        if op == "remove"
            && let Some(id) = id
        {
            by_id.retain(|t| t.id != id);
            continue;
        }
        if op == "update"
            && let Some(id) = id
            && let Some(patch) = rec.get("patch").filter(|p| js_truthy(p))
        {
            let Some(cur) = by_id.iter_mut().find(|t| t.id == id) else {
                continue;
            };
            let Ok(patch) = serde_json::from_value::<TrackPatch>(patch.clone()) else {
                continue;
            };
            #[expect(
                clippy::as_conversions,
                clippy::cast_possible_truncation,
                reason = "TS keeps the raw number; Rust `as` truncates toward zero, saturates, NaN to 0, kept as shipped"
            )]
            let at = rec
                .get("at")
                .and_then(Value::as_f64)
                .map_or(cur.updated_at, |n| n as i64);
            *cur = apply_patch(cur, &patch, at);
        }
    }
    by_id.sort_by_key(|t| std::cmp::Reverse(t.created_at));
    by_id
}

/// Only the editable fields move, each clamped.
pub fn apply_patch(track: &CreatorTrack, patch: &TrackPatch, at: i64) -> CreatorTrack {
    let rating = match patch.rating {
        Some(None) => None,
        Some(Some(n)) if n.is_finite() => Some((n + 0.5).floor().clamp(1.0, 5.0)),
        _ => track.rating,
    };
    let mut out = track.clone();
    if let Some(t) = &patch.title {
        let t = slice_utf16(t, 200);
        let t = js_trim(&t);
        if !t.is_empty() {
            out.title = t.to_string();
        }
    }
    if let Some(v) = &patch.prompt {
        out.prompt = slice_utf16(v, 4000);
    }
    if let Some(v) = &patch.lyrics {
        out.lyrics = slice_utf16(v, 20000);
    }
    if let Some(v) = &patch.tags {
        out.tags = normalize_strs(v.iter().map(|t| Some(t.as_str())));
    }
    out.rating = rating;
    if let Some(v) = &patch.review {
        out.review = slice_utf16(v, 4000);
    }
    out.updated_at = at;
    out
}

/// Input for [`add_track`] (TS `AddTrackInput`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddTrackInput {
    /// Path of the picked audio file.
    pub source_path: String,
    /// Title; defaults to the file name without extension.
    #[serde(default)]
    pub title: Option<String>,
    /// Origin; defaults to [`TrackOrigin::Local`].
    #[serde(default)]
    pub origin: Option<TrackOrigin>,
    /// Generation prompt.
    #[serde(default)]
    pub prompt: Option<String>,
    /// Lyrics.
    #[serde(default)]
    pub lyrics: Option<String>,
    /// Tags, normalized on add.
    #[serde(default)]
    pub tags: Option<Vec<String>>,
    /// Parent track id, required for a remix or re-prompt.
    #[serde(default)]
    pub parent_id: Option<String>,
    /// Relation to the parent; defaults to [`TrackKind::Original`].
    #[serde(default)]
    pub kind: Option<TrackKind>,
}

/// Outcome of a library operation (TS `{ ok; error?; track?; tracks? }`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LibraryResult {
    /// Whether the operation succeeded.
    pub ok: bool,
    /// User-facing error when `ok` is false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The affected track.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track: Option<CreatorTrack>,
    /// A track list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracks: Option<Vec<CreatorTrack>>,
}

/// Said when the ledger append fails (TS throws the IO error out of the operation).
const UNRECORDED: &str = "Could not record that in the library ledger.";

/// Import a file into the library under a generated id.
pub fn add_track(io: &mut impl LibraryIo, base: &str, input: &AddTrackInput) -> LibraryResult {
    let src = js_trim(&input.source_path);
    if src.is_empty() {
        return fail("Pick an audio file to add.");
    }
    let ext = extension_of(src);
    let Some(mime) = TRACK_MIME.iter().find(|(e, _)| *e == ext).map(|(_, m)| *m) else {
        let what = if ext.is_empty() {
            "That file".to_string()
        } else {
            format!(".{ext}")
        };
        return fail(&format!(
            "{what} is not an audio container LUCID takes (mp3, wav, flac, ogg, opus, m4a, aac)."
        ));
    };
    if !io.exists(src) {
        return fail("That file is not there any more.");
    }
    let origin = input.origin.unwrap_or(TrackOrigin::Local);
    let kind = match input.kind {
        Some(k @ (TrackKind::Remix | TrackKind::Reprompt)) => k,
        _ => TrackKind::Original,
    };
    let parent_id = match kind {
        TrackKind::Original => None,
        _ => input.parent_id.clone().filter(|p| !p.is_empty()),
    };
    if kind != TrackKind::Original && parent_id.is_none() {
        return fail("A remix or re-prompt needs the track it came from.");
    }
    let id = io.id();
    let file = format!("{id}.{ext}");
    let audio_dir = library_audio_dir(base);
    io.ensure_dir(&audio_dir);
    let dest = join(&[&audio_dir, &file]);
    let Ok(bytes) = io.copy_in(src, &dest) else {
        return fail("Could not copy that file into the library.");
    };
    if bytes > MAX_TRACK_BYTES {
        // ponytail: TS lets a rollback throw escape; Rust ignores it and returns the same error.
        let _ = io.remove_file(&dest);
        return fail(&format!(
            "That file is larger than the {} MB library limit.",
            MAX_TRACK_BYTES / (1024 * 1024)
        ));
    }
    let at = io.now();
    let norm = src.replace('\\', "/");
    let base_name = norm.rsplit('/').next().unwrap_or("");
    let fallback = match base_name.rfind('.') {
        Some(dot) if dot + 1 < base_name.len() => &base_name[..dot],
        _ => base_name,
    };
    let title = slice_utf16(input.title.as_deref().unwrap_or(""), 200);
    let title = js_trim(&title);
    let track = CreatorTrack {
        id,
        title: if title.is_empty() { fallback } else { title }.to_string(),
        origin,
        file,
        mime: mime.to_string(),
        bytes,
        created_at: at,
        updated_at: at,
        prompt: slice_utf16(input.prompt.as_deref().unwrap_or(""), 4000),
        lyrics: slice_utf16(input.lyrics.as_deref().unwrap_or(""), 20000),
        tags: input
            .tags
            .as_ref()
            .map(|t| normalize_strs(t.iter().map(|s| Some(s.as_str()))))
            .unwrap_or_default(),
        rating: None,
        review: String::new(),
        parent_id,
        kind,
    };
    let line = json!({ "op": "add", "at": at, "track": track });
    if io
        .append_line(&library_ledger(base), &line.to_string())
        .is_err()
    {
        // The ledger is the truth: an unrecorded copy would be an orphan.
        let _ = io.remove_file(&dest);
        return fail(UNRECORDED);
    }
    LibraryResult {
        ok: true,
        error: None,
        track: Some(track),
        tracks: None,
    }
}

/// Whether a ledger row's `file` names a file in the audio folder itself, on every platform.
fn is_plain_name(file: &str) -> bool {
    !file.contains(['/', '\\', ':']) && !file.trim_end_matches(['.', ' ']).is_empty()
}

/// Apply `patch` to track `id` and log it to the ledger.
pub fn update_track(
    io: &mut impl LibraryIo,
    base: &str,
    id: &str,
    patch: &TrackPatch,
) -> LibraryResult {
    let Some(cur) = find(io, base, id) else {
        return fail("That track is not in the library.");
    };
    let at = io.now();
    let line = json!({ "op": "update", "at": at, "id": id, "patch": patch });
    if io
        .append_line(&library_ledger(base), &line.to_string())
        .is_err()
    {
        return fail(UNRECORDED);
    }
    LibraryResult {
        ok: true,
        error: None,
        track: Some(apply_patch(&cur, patch, at)),
        tracks: None,
    }
}

/// Log the removal of track `id` and delete its audio file.
pub fn remove_track(io: &mut impl LibraryIo, base: &str, id: &str) -> LibraryResult {
    let Some(cur) = find(io, base, id) else {
        return fail("That track is not in the library.");
    };
    let line = json!({ "op": "remove", "at": io.now(), "id": id });
    if io
        .append_line(&library_ledger(base), &line.to_string())
        .is_err()
    {
        return fail(UNRECORDED);
    }
    if is_plain_name(&cur.file) {
        let _ = io.remove_file(&join(&[&library_audio_dir(base), &cur.file]));
    }
    LibraryResult {
        ok: true,
        error: None,
        track: Some(cur),
        tracks: None,
    }
}

/// TS `{ ok; error?; audioB64?; mime?; title? }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackAudio {
    /// Whether the read succeeded.
    pub ok: bool,
    /// User-facing error when `ok` is false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Audio bytes, base64.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_b64: Option<String>,
    /// Audio mime type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime: Option<String>,
    /// Track title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

/// Playable bytes for one track, base64.
pub fn track_audio(io: &mut impl LibraryIo, base: &str, id: &str) -> TrackAudio {
    let err = |e: &str| TrackAudio {
        ok: false,
        error: Some(e.to_string()),
        audio_b64: None,
        mime: None,
        title: None,
    };
    let Some(cur) = find(io, base, id) else {
        return err("That track is not in the library.");
    };
    let path = join(&[&library_audio_dir(base), &cur.file]);
    if !is_plain_name(&cur.file) || !io.exists(&path) {
        return err("The audio file for that track is missing.");
    }
    match io.read_base64(&path) {
        Ok(b64) => TrackAudio {
            ok: true,
            error: None,
            audio_b64: Some(b64),
            mime: Some(cur.mime),
            title: Some(cur.title),
        },
        Err(_) => err("Could not read that track."),
    }
}

/// Oldest ancestor first, ending at `id`. Cycle-safe and bounded to 20.
pub fn lineage_of(tracks: &[CreatorTrack], id: &str) -> Vec<CreatorTrack> {
    let mut by_id: std::collections::HashMap<&str, &CreatorTrack> =
        std::collections::HashMap::default();
    for t in tracks {
        by_id.insert(&t.id, t);
    }
    let mut chain: Vec<CreatorTrack> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut cur = by_id.get(id).copied();
    while let Some(t) = cur {
        if chain.len() >= 20 || !seen.insert(t.id.as_str()) {
            break;
        }
        chain.push(t.clone());
        cur = t
            .parent_id
            .as_deref()
            .filter(|p| !p.is_empty())
            .and_then(|p| by_id.get(p).copied());
    }
    chain.reverse();
    chain
}

/// Library totals (TS `libraryStats`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LibraryStats {
    /// Track count.
    pub tracks: usize,
    /// Remixes and re-prompts.
    pub remixes: usize,
    /// Tracks with a review or rating.
    pub reviewed: usize,
    /// Total bytes.
    pub bytes: u64,
    /// Track count per origin.
    pub origins: BTreeMap<String, usize>,
}

/// Totals over `tracks`.
pub fn library_stats(tracks: &[CreatorTrack]) -> LibraryStats {
    let mut st = LibraryStats {
        tracks: tracks.len(),
        remixes: 0,
        reviewed: 0,
        bytes: 0,
        origins: BTreeMap::new(),
    };
    for t in tracks {
        let key = json!(t.origin).as_str().unwrap_or("").to_string();
        *st.origins.entry(key).or_insert(0) += 1;
        if t.kind != TrackKind::Original {
            st.remixes += 1;
        }
        if !js_trim(&t.review).is_empty() || t.rating.is_some() {
            st.reviewed += 1;
        }
        st.bytes += t.bytes;
    }
    st
}

fn js_truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

/// Core of `normalizeTags`; `None` items (non-strings) normalize to "" and are skipped.
fn normalize_strs<'a>(items: impl Iterator<Item = Option<&'a str>>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for t in items {
        let v = match t {
            Some(t) => {
                let lower = js_trim(t).to_lowercase();
                let mut collapsed = String::with_capacity(lower.len());
                let mut in_ws = false;
                for c in lower.chars() {
                    if is_js_ws(c) {
                        if !in_ws {
                            collapsed.push(' ');
                        }
                        in_ws = true;
                    } else {
                        collapsed.push(c);
                        in_ws = false;
                    }
                }
                slice_utf16(&collapsed, 40)
            }
            None => String::new(),
        };
        if !v.is_empty() && !out.contains(&v) {
            out.push(v);
        }
        if out.len() >= 12 {
            break;
        }
    }
    out
}

fn fail(e: &str) -> LibraryResult {
    LibraryResult {
        ok: false,
        error: Some(e.to_string()),
        track: None,
        tracks: None,
    }
}

fn find(io: &mut impl LibraryIo, base: &str, id: &str) -> Option<CreatorTrack> {
    fold_library(&io.read_text(&library_ledger(base)))
        .into_iter()
        .find(|t| t.id == id)
}
