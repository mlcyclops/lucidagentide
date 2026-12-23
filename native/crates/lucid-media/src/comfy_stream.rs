// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The history half of `harness/creator/comfy_stream.ts` (CREATOR-3, ADR-0287): every media file a `ComfyUI`
//! `/history` entry lists, and the magic-byte sniffing. The websocket progress reader is not here.

use serde::Serialize;
use serde_json::Value;

use crate::jsutil::{js_entries, js_trim, slice_utf16, utf16_len};

const MAX_FILENAME: usize = 256;
const MAX_TYPE_FIELD: usize = 32;
const MAX_OUTPUTS: usize = 24;

/// What a produced file is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub enum MediaKind {
    /// A still.
    #[serde(rename = "image")]
    Image,
    /// A clip or an animation.
    #[serde(rename = "video")]
    Video,
    /// A 3D file.
    #[serde(rename = "model-3d")]
    Model3d,
}

impl MediaKind {
    /// The TS name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Video => "video",
            Self::Model3d => "model-3d",
        }
    }
}

/// One output file of a finished prompt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ComfyOutputRef {
    /// File name on the server.
    pub filename: String,
    /// Folder under the server's output root.
    pub subfolder: String,
    /// `output`, `temp` and so on.
    #[serde(rename = "type")]
    pub folder_type: String,
    /// The output key it was listed under.
    pub key: &'static str,
    /// What it is.
    pub kind: MediaKind,
    /// Empty when the name gives no known format: sniff the bytes then.
    pub mime: &'static str,
}

/// The output keys in the order they are visited, with what each claims about its files.
const OUTPUT_KEYS: [(&str, MediaKind); 7] = [
    ("images", MediaKind::Image),
    ("gifs", MediaKind::Video),
    ("animated", MediaKind::Video),
    ("videos", MediaKind::Video),
    ("model_file", MediaKind::Model3d),
    ("3d", MediaKind::Model3d),
    ("glb", MediaKind::Model3d),
];

/// What an extension proves. A `None` kind leaves the kind to the output key.
fn extension_fact(filename: &str) -> Option<(&'static str, Option<MediaKind>)> {
    let base = filename.rsplit(['/', '\\']).next().unwrap_or(filename);
    let (stem, ext) = base.rsplit_once('.')?;
    if stem.is_empty() {
        return None;
    }
    Some(match ext.to_lowercase().as_str() {
        "png" => ("image/png", None),
        "webp" => ("image/webp", None),
        "gif" => ("image/gif", None),
        "jpg" | "jpeg" => ("image/jpeg", Some(MediaKind::Image)),
        "webm" => ("video/webm", Some(MediaKind::Video)),
        "mp4" => ("video/mp4", Some(MediaKind::Video)),
        "glb" => ("model/gltf-binary", Some(MediaKind::Model3d)),
        "gltf" => ("model/gltf+json", Some(MediaKind::Model3d)),
        _ => return None,
    })
}

/// A path part no `ComfyUI` output has and every traversal has.
fn unsafe_path_text(text: &str) -> bool {
    text.contains("..") || text.chars().any(|c| c < ' ' || c == '\u{7f}')
}

fn to_ref(item: &Value, key: &'static str, claimed: MediaKind) -> Option<ComfyOutputRef> {
    let filename = js_trim(item["filename"].as_str()?);
    let subfolder = item["subfolder"].as_str().map_or("", js_trim);
    let refused = |text: &str| utf16_len(text) > MAX_FILENAME || unsafe_path_text(text);
    if filename.is_empty() || refused(filename) || refused(subfolder) {
        return None;
    }
    let folder_type = item["type"]
        .as_str()
        .map(js_trim)
        .filter(|t| !t.is_empty())
        .map_or_else(|| "output".to_string(), |t| slice_utf16(t, MAX_TYPE_FIELD));
    let (mime, kind) = extension_fact(filename).map_or(("", claimed), |(mime, kind)| {
        (mime, kind.unwrap_or(claimed))
    });
    Some(ComfyOutputRef {
        filename: filename.to_string(),
        subfolder: subfolder.to_string(),
        folder_type,
        key,
        kind,
        mime,
    })
}

/// JS `Object.values`: object entries in JS order, or array elements.
pub(crate) fn js_values(v: &Value) -> Vec<&Value> {
    match v {
        Value::Object(map) => js_entries(map).into_iter().map(|(_, v)| v).collect(),
        Value::Array(list) => list.iter().collect(),
        _ => Vec::new(),
    }
}

/// Every media ref of a `/history/<promptId>` payload, whole-history or single-entry, at most 24.
pub fn parse_history_outputs(raw: &Value, prompt_id: &str) -> Vec<ComfyOutputRef> {
    let entry = raw
        .get(prompt_id)
        .filter(|_| !prompt_id.is_empty())
        .unwrap_or(raw);
    let mut refs = Vec::new();
    for node in js_values(&entry["outputs"]) {
        let animated = node["animated"]
            .as_array()
            .is_some_and(|flags| flags.contains(&Value::Bool(true)));
        for (key, listed) in OUTPUT_KEYS {
            // Stills listed beside an `animated` flag are one clip.
            let claimed = if key == "images" && animated {
                MediaKind::Video
            } else {
                listed
            };
            for item in node[key].as_array().into_iter().flatten() {
                if let Some(found) = to_ref(item, key, claimed) {
                    refs.push(found);
                    if refs.len() >= MAX_OUTPUTS {
                        return refs;
                    }
                }
            }
        }
    }
    refs
}

/// Name a payload from its first bytes. This is the only opinion about a file's type that is not the
/// remote server's.
pub fn sniff_mime(bytes: &[u8]) -> Option<&'static str> {
    let at = |from: usize, magic: &[u8]| bytes.get(from..).is_some_and(|b| b.starts_with(magic));
    Some(if at(0, b"\x89PNG") {
        "image/png"
    } else if at(0, b"\xff\xd8\xff") {
        "image/jpeg"
    } else if at(0, b"GIF8") {
        "image/gif"
    } else if at(0, b"RIFF") && at(8, b"WEBP") {
        "image/webp"
    } else if at(0, b"\x1a\x45\xdf\xa3") {
        "video/webm"
    } else if at(4, b"ftyp") {
        "video/mp4"
    } else if at(0, b"glTF") {
        "model/gltf-binary"
    } else {
        return None;
    })
}
