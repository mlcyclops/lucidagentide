// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/creator_image.ts` (CREATOR-IMG, ADR-0291): `ComfyUI` generation and artifact storage.
//!
//! The user supplies the workflow; LUCID fills its `{{...}}` placeholders and calls only documented routes,
//! through the injected [`ComfyTransport`]. Artifacts are written under `<base>/artifacts` through
//! [`ArtifactIo`], named by a generated id. Sprite sheets and GIFs come from [`crate::imaging`].

use std::fmt::{self, Write as _};
use std::io;
use std::sync::LazyLock;
use std::time::Instant;

use base64::Engine as _;
use base64::alphabet;
use base64::engine::DecodePaddingMode;
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig};
use regex::Regex;
use serde::Serialize;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use url::{Url, form_urlencoded};

use crate::comfy_stream::{ComfyOutputRef, MediaKind, js_values, parse_history_outputs};
use crate::imaging::{
    GifDelay, GifOptions, RgbaFrame, compose_sprite_sheet, encode_gif, encode_png, sheet_manifest,
    sprite_css,
};
use crate::jsutil::{
    JS_WS, join, js_entries, js_num, js_num_string, js_round, js_trim, parse_json, read_json,
    safe_name, ser_num, slice_utf16,
};
use lucid_base::json;

// ── ComfyUI capability probe ─────────────────────────────────────────────────

/// Node inputs that hold a model list, in the order they are trusted.
const MODEL_SOURCES: [(&str, &str, ModelKind); 4] = [
    ("CheckpointLoaderSimple", "ckpt_name", ModelKind::Checkpoint),
    ("CheckpointLoader", "config_name", ModelKind::Checkpoint),
    ("UNETLoader", "unet_name", ModelKind::Diffusion),
    ("VAELoader", "vae_name", ModelKind::Vae),
];
const MAX_MODELS: usize = 400;

/// What a discovered model is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum ModelKind {
    /// A checkpoint.
    Checkpoint,
    /// A diffusion model.
    Diffusion,
    /// A VAE.
    Vae,
}

/// One model name a server offers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DiscoveredModel {
    /// The name.
    pub id: String,
    /// What it is.
    pub kind: ModelKind,
    /// The node that offers it.
    pub node: &'static str,
}

/// The model names of an `/object_info` payload. Unknown shapes give none.
pub fn parse_object_info_models(raw: &Value) -> Vec<DiscoveredModel> {
    let mut out: Vec<DiscoveredModel> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (node, input, kind) in MODEL_SOURCES {
        // ComfyUI shape: [["a.safetensors", "b.safetensors"], {opts}]
        let names = raw[node]["input"]["required"][input][0].as_array();
        for name in names.into_iter().flatten().filter_map(Value::as_str) {
            if js_trim(name).is_empty() || !seen.insert((kind, name)) {
                continue;
            }
            out.push(DiscoveredModel {
                id: name.to_string(),
                kind,
                node,
            });
            if out.len() >= MAX_MODELS {
                return out;
            }
        }
    }
    out
}

// ── workflow templating ──────────────────────────────────────────────────────

/// An uploaded input image and the role `{{image:role}}` binds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompositionInput {
    /// What the image is for.
    pub role: String,
    /// The name `ComfyUI` returned.
    pub filename: String,
}

/// The values a template asks for.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CompositionSpec {
    /// `{{prompt}}`.
    pub prompt: String,
    /// `{{negative}}`.
    pub negative: Option<String>,
    /// `{{model}}`.
    pub model: Option<String>,
    /// `{{seed}}`.
    pub seed: Option<f64>,
    /// `{{width}}`.
    pub width: Option<f64>,
    /// `{{height}}`.
    pub height: Option<f64>,
    /// `{{image:role}}`.
    pub inputs: Vec<CompositionInput>,
}

/// A filled template.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TemplateResult {
    /// The workflow.
    pub workflow: Value,
    /// Placeholders the spec did not satisfy. Any at all means: do not submit.
    pub unresolved: Vec<String>,
    /// How many were filled.
    pub substitutions: usize,
}

enum Fill<'a> {
    Text(&'a str),
    Number(f64),
}

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a constant pattern compiles")
}

const TOKEN: &str = r"([a-zA-Z][a-zA-Z0-9_]*(?::[^}]+)?)";

static PLACEHOLDER: LazyLock<Regex> =
    LazyLock::new(|| regex(&format!(r"\{{\{{[{JS_WS}]*{TOKEN}[{JS_WS}]*\}}\}}")));
static WHOLE_PLACEHOLDER: LazyLock<Regex> =
    LazyLock::new(|| regex(&format!(r"^\{{\{{[{JS_WS}]*{TOKEN}[{JS_WS}]*\}}\}}$")));

struct Template<'a> {
    spec: &'a CompositionSpec,
    unresolved: Vec<String>,
    substitutions: usize,
}

impl<'a> Template<'a> {
    fn lookup(&mut self, token: &str) -> Option<Fill<'a>> {
        let spec = self.spec;
        let (name, arg) = token.split_once(':').unwrap_or((token, ""));
        let number = |v: Option<f64>| v.map(|v| Fill::Number(v.trunc()));
        let fill = match name.to_lowercase().as_str() {
            "prompt" => Some(Fill::Text(&spec.prompt)),
            "negative" => Some(Fill::Text(spec.negative.as_deref().unwrap_or(""))),
            "model" => spec.model.as_deref().map(Fill::Text),
            "seed" => number(spec.seed),
            "width" => number(spec.width),
            "height" => number(spec.height),
            "image" => {
                let role = js_trim(arg).to_lowercase();
                spec.inputs
                    .iter()
                    .rev()
                    .find(|i| js_trim(&i.role).to_lowercase() == role)
                    .map(|i| Fill::Text(&i.filename))
            }
            _ => None,
        };
        if fill.is_some() {
            self.substitutions += 1;
        } else if !self.unresolved.iter().any(|t| t == token) {
            self.unresolved.push(token.to_string());
        }
        fill
    }

    fn string(&mut self, node: &str) -> Value {
        // A string that is one placeholder keeps the value's type: ComfyUI checks each input's type.
        if let Some(whole) = WHOLE_PLACEHOLDER.captures(js_trim(node)) {
            return match self.lookup(&whole[1]) {
                Some(Fill::Text(text)) => Value::from(text),
                Some(Fill::Number(n)) => js_num(n),
                None => Value::from(node),
            };
        }
        let filled =
            PLACEHOLDER.replace_all(node, |m: &regex::Captures<'_>| match self.lookup(&m[1]) {
                Some(Fill::Text(text)) => text.to_string(),
                Some(Fill::Number(n)) => js_num_string(n),
                None => m[0].to_string(),
            });
        Value::from(filled.into_owned())
    }

    fn walk(&mut self, node: &Value) -> Value {
        match node {
            Value::String(s) => self.string(s),
            Value::Array(list) => list.iter().map(|v| self.walk(v)).collect(),
            Value::Object(map) => {
                let mut out = Map::new();
                for (k, v) in js_entries(map) {
                    out.insert(k.clone(), self.walk(v));
                }
                Value::Object(out)
            }
            // `20.0` is written back as JavaScript writes it.
            Value::Number(n) if n.is_f64() => n.as_f64().map_or(Value::Null, js_num),
            other => other.clone(),
        }
    }
}

/// Fill `{{...}}` placeholders in the string values of a workflow template.
pub fn apply_workflow_template(template: &Value, spec: &CompositionSpec) -> TemplateResult {
    let mut state = Template {
        spec,
        unresolved: Vec::new(),
        substitutions: 0,
    };
    let workflow = state.walk(template);
    TemplateResult {
        workflow,
        unresolved: state.unresolved,
        substitutions: state.substitutions,
    }
}

// ── history and view ─────────────────────────────────────────────────────────

const MAX_HISTORY_IMAGES: usize = 24;

/// One produced image.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ComfyImageRef {
    /// File name on the server.
    pub filename: String,
    /// Folder under the server's output root.
    pub subfolder: String,
    /// `output`, `temp` and so on.
    #[serde(rename = "type")]
    pub folder_type: String,
}

impl From<&ComfyOutputRef> for ComfyImageRef {
    fn from(r: &ComfyOutputRef) -> Self {
        Self {
            filename: r.filename.clone(),
            subfolder: r.subfolder.clone(),
            folder_type: r.folder_type.clone(),
        }
    }
}

/// The image refs of a `/history/<promptId>` payload, whole-history or single-entry, at most 24.
pub fn parse_history_images(raw: &Value, prompt_id: &str) -> Vec<ComfyImageRef> {
    let entry = raw.get(prompt_id).unwrap_or(raw);
    let images = js_values(&entry["outputs"])
        .into_iter()
        .filter_map(|node| node["images"].as_array())
        .flatten();
    images
        .filter_map(|image| {
            let filename = image["filename"].as_str()?;
            (!js_trim(filename).is_empty()).then(|| ComfyImageRef {
                filename: filename.to_string(),
                subfolder: image["subfolder"].as_str().unwrap_or("").to_string(),
                folder_type: image["type"].as_str().unwrap_or("output").to_string(),
            })
        })
        .take(MAX_HISTORY_IMAGES)
        .collect()
}

/// The `/view` URL of one ref, every component encoded.
pub fn view_url(base_url: &str, image: &ComfyImageRef) -> String {
    let query = form_urlencoded::Serializer::new(String::new())
        .append_pair("filename", &image.filename)
        .append_pair("subfolder", &image.subfolder)
        .append_pair("type", &image.folder_type)
        .finish();
    format!("{}/view?{query}", base_url.trim_end_matches('/'))
}

/// `/history` lists only finished prompts, so absence means pending.
pub fn is_prompt_finished(history: &Value, prompt_id: &str) -> bool {
    history.get(prompt_id).is_some()
}

// ── artifacts ────────────────────────────────────────────────────────────────

/// What an artifact is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum ArtifactKind {
    /// An image, layered ones included.
    #[default]
    Image,
    /// A sprite sheet.
    Sheet,
    /// An animated GIF.
    Gif,
    /// A meme.
    Meme,
    /// A markup export.
    Markup,
    /// A video.
    Video,
    /// A 3D file.
    Model3d,
    /// A 2D drawing.
    Drawing,
    /// A Design SVG export.
    Vector,
    /// A Design document.
    Design,
}

impl ArtifactKind {
    /// The name in the ledger.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Sheet => "sheet",
            Self::Gif => "gif",
            Self::Meme => "meme",
            Self::Markup => "markup",
            Self::Video => "video",
            Self::Model3d => "model-3d",
            Self::Drawing => "drawing",
            Self::Vector => "vector",
            Self::Design => "design",
        }
    }
}

/// One row of the artifact ledger.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatorArtifact {
    /// Stable id.
    pub id: String,
    /// An [`ArtifactKind`] name; a newer one is kept as written.
    pub kind: String,
    /// File name under the artifacts directory.
    pub file: String,
    /// Media type.
    pub mime: String,
    /// Size.
    pub bytes: u64,
    /// Hex digest of the bytes.
    pub sha256: String,
    /// Epoch ms.
    #[serde(serialize_with = "ser_num")]
    pub created_at: f64,
    /// Pixels.
    #[serde(serialize_with = "ser_num")]
    pub width: f64,
    /// Pixels.
    #[serde(serialize_with = "ser_num")]
    pub height: f64,
    /// What produced it.
    pub source: String,
    /// The prompt.
    pub prompt: String,
    /// The model.
    pub model: String,
    /// Files written beside it.
    pub sidecars: Vec<String>,
}

/// The file operations storage needs.
pub trait ArtifactIo {
    /// Create `dir` and its parents.
    fn ensure_dir(&mut self, dir: &str);
    /// Write a file.
    ///
    /// # Errors
    ///
    /// The write failed.
    fn write_bytes(&mut self, path: &str, bytes: &[u8]) -> io::Result<()>;
    /// Write a text file.
    ///
    /// # Errors
    ///
    /// The write failed.
    fn write_text(&mut self, path: &str, text: &str) -> io::Result<()>;
    /// Append one line.
    ///
    /// # Errors
    ///
    /// The write failed.
    fn append_line(&mut self, path: &str, line: &str) -> io::Result<()>;
    /// The file's text, empty when absent.
    fn read_text(&mut self, path: &str) -> String;
    /// Epoch ms.
    fn now(&mut self) -> i64;
    /// A fresh id.
    fn id(&mut self) -> String;
}

/// `<base>/artifacts`.
pub fn artifact_dir(base: &str) -> String {
    join(&[base, "artifacts"])
}

/// The ledger file.
pub fn artifact_ledger(base: &str) -> String {
    join(&[&artifact_dir(base), "artifacts.jsonl"])
}

/// A ledger row: any object with a string `id` and `file`. Other fields default.
fn artifact_row(line: &str) -> Option<CreatorArtifact> {
    let rec = json::parse(line).ok()?;
    let text = |k: &str| rec[k].as_str().unwrap_or("").to_string();
    let number = |k: &str| rec[k].as_f64().unwrap_or(0.0);
    Some(CreatorArtifact {
        id: rec["id"].as_str()?.to_string(),
        file: rec["file"].as_str()?.to_string(),
        kind: text("kind"),
        mime: text("mime"),
        bytes: rec["bytes"].as_u64().unwrap_or(0),
        sha256: text("sha256"),
        created_at: number("createdAt"),
        width: number("width"),
        height: number("height"),
        source: text("source"),
        prompt: text("prompt"),
        model: text("model"),
        sidecars: rec["sidecars"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
    })
}

/// Fold the append-only ledger, newest first. A torn line costs one record.
pub fn fold_artifacts(jsonl: &str) -> Vec<CreatorArtifact> {
    let mut out: Vec<_> = jsonl
        .split('\n')
        .map(js_trim)
        .filter_map(artifact_row)
        .collect();
    // Stable, so equal times keep the ledger's order.
    out.sort_by(|a, b| {
        b.created_at
            .partial_cmp(&a.created_at)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    out
}

/// The extension a media type is stored under.
fn extension(mime: &str) -> Option<&'static str> {
    Some(match mime {
        "image/png" | "image/apng" => "png",
        "image/gif" => "gif",
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        "video/webm" => "webm",
        "video/mp4" => "mp4",
        "video/quicktime" => "mov",
        "model/gltf-binary" => "glb",
        "model/gltf+json" => "gltf",
        "model/step" => "step",
        "model/stl" => "stl",
        "image/vnd.dxf" => "dxf",
        "image/svg+xml" => "svg",
        "image/vnd.adobe.photoshop" => "psd",
        "application/vnd.lucid.design+json" => "design.json",
        _ => return None,
    })
}

/// What [`store_artifact`] writes. `Debug` shows sizes, not contents.
#[derive(Clone, Copy, Default)]
pub struct StoreArtifactInput<'a> {
    /// What it is.
    pub kind: ArtifactKind,
    /// The file.
    pub bytes: &'a [u8],
    /// Its media type.
    pub mime: &'a str,
    /// Pixels.
    pub width: f64,
    /// Pixels.
    pub height: f64,
    /// What produced it.
    pub source: &'a str,
    /// The prompt.
    pub prompt: Option<&'a str>,
    /// The model.
    pub model: Option<&'a str>,
    /// Text files written beside it, as (extension, text).
    pub sidecars: &'a [(&'a str, &'a str)],
    /// `psb` for a Photoshop mime; anything else is refused.
    pub ext: Option<&'a str>,
}

impl fmt::Debug for StoreArtifactInput<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StoreArtifactInput")
            .field("kind", &self.kind)
            .field("mime", &self.mime)
            .field("bytes", &self.bytes.len())
            .field("sidecars", &self.sidecars.len())
            .finish_non_exhaustive()
    }
}

/// A stored artifact and where it is.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StoredArtifact {
    /// The ledger row.
    pub artifact: CreatorArtifact,
    /// The file.
    pub path: String,
}

/// Write one artifact and its sidecars and append the ledger row. The path comes from a generated id, so no
/// caller value steers the write.
///
/// # Errors
///
/// An unstorable type or extension, no bytes, or a failed write of the file or the ledger. A failed sidecar
/// is only left out.
///
/// # Panics
///
/// Not in practice: an artifact always serializes.
pub fn store_artifact(
    io: &mut impl ArtifactIo,
    base: &str,
    input: &StoreArtifactInput<'_>,
) -> Result<StoredArtifact, String> {
    let mime = input.mime;
    let ext = match input.ext {
        Some(ext) if mime == "image/vnd.adobe.photoshop" && ext == "psb" => Some("psb"),
        Some(ext) => {
            return Err(format!(
                ".{} is not an extension LUCID stores for {mime}.",
                slice_utf16(ext, 20)
            ));
        }
        None => extension(mime),
    };
    let Some(ext) = ext else {
        return Err(format!("{mime} is not a media type LUCID stores."));
    };
    if input.bytes.is_empty() {
        return Err("That artifact has no bytes.".to_string());
    }
    let dir = artifact_dir(base);
    io.ensure_dir(&dir);
    let id = io.id();
    let file = format!("{id}.{ext}");
    let path = join(&[&dir, &file]);
    io.write_bytes(&path, input.bytes)
        .map_err(|_| "Could not write that artifact.")?;
    let mut sidecars = Vec::new();
    for (side_ext, text) in input.sidecars {
        let side_ext: String = side_ext
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect();
        let name = format!("{id}.{side_ext}");
        if io.write_text(&join(&[&dir, &name]), text).is_ok() {
            sidecars.push(name);
        }
    }
    let pixels = |v: f64| if v.is_nan() { v } else { v.trunc().max(0.0) };
    #[expect(
        clippy::as_conversions,
        clippy::cast_precision_loss,
        reason = "epoch ms is exact in f64"
    )]
    let created_at = io.now() as f64;
    let artifact = CreatorArtifact {
        id,
        kind: input.kind.as_str().to_string(),
        file,
        mime: mime.to_string(),
        bytes: u64::try_from(input.bytes.len()).expect("usize fits u64"),
        sha256: Sha256::digest(input.bytes)
            .iter()
            .fold(String::with_capacity(64), |mut hex, b| {
                write!(hex, "{b:02x}").expect("writing to a String cannot fail");
                hex
            }),
        created_at,
        width: pixels(input.width),
        height: pixels(input.height),
        source: slice_utf16(input.source, 200),
        prompt: slice_utf16(input.prompt.unwrap_or(""), 4000),
        model: slice_utf16(input.model.unwrap_or(""), 200),
        sidecars,
    };
    let line = serde_json::to_string(&artifact).expect("an artifact serializes");
    io.append_line(&artifact_ledger(base), &line)
        .map_err(|_| "Could not record that artifact in the ledger.")?;
    Ok(StoredArtifact { artifact, path })
}

// ── frames on the wire ───────────────────────────────────────────────────────

/// Most frames in one request.
pub const MAX_WIRE_FRAMES: usize = 64;
/// Longest side of a frame.
pub const MAX_WIRE_EDGE: u32 = 2048;
/// Most pixel bytes in one request.
pub const MAX_WIRE_BYTES: usize = 64 * 1024 * 1024;

/// `Buffer.from(text, "base64")` for text already limited to the base64 alphabet: it stops at the first `=`
/// and ignores a dangling character.
fn node_base64(text: &str) -> &str {
    let data = text.split('=').next().unwrap_or(text);
    &data[..data.len() - usize::from(data.len() % 4 == 1)]
}

fn decoded_len(data: &str) -> usize {
    data.len() / 4 * 3 + (data.len() % 4).saturating_sub(1)
}

fn decode(data: &str) -> Option<Vec<u8>> {
    const NODE: GeneralPurpose = GeneralPurpose::new(
        &alphabet::STANDARD,
        GeneralPurposeConfig::new()
            .with_decode_padding_mode(DecodePaddingMode::RequireNone)
            .with_decode_allow_trailing_bits(true),
    );
    NODE.decode(data).ok()
}

fn is_base64_text(text: &str) -> bool {
    text.bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
}

/// One wire side: a number truncated into 1..=[`MAX_WIRE_EDGE`].
fn wire_edge(v: &Value) -> Option<u32> {
    let n = v.as_f64()?.trunc();
    if n <= 0.0 || n > f64::from(MAX_WIRE_EDGE) {
        return None;
    }
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a whole number in 1..=2048"
    )]
    let n = n as u32;
    Some(n)
}

fn wire_frame(item: &Value, number: usize) -> Result<RgbaFrame, String> {
    if !(item.is_object() || item.is_array()) {
        return Err(format!("Frame {number} is malformed."));
    }
    let (Some(width), Some(height)) = (wire_edge(&item["width"]), wire_edge(&item["height"]))
    else {
        return Err(format!(
            "Frame {number} must be between 1 and {MAX_WIRE_EDGE} pixels on each side."
        ));
    };
    let invalid = || format!("Frame {number} carried no valid pixel data.");
    let text = item["rgbaB64"]
        .as_str()
        .filter(|t| is_base64_text(t))
        .ok_or_else(invalid)?;
    let data = node_base64(text);
    let got = decoded_len(data);
    let want = usize::try_from(u64::from(width) * u64::from(height) * 4).expect("at most 16 MiB");
    // Checked on the length, so a wrong-sized payload is never decoded.
    if got != want {
        return Err(format!(
            "Frame {number} has {got} bytes but {width}x{height} needs {want}."
        ));
    }
    Ok(RgbaFrame {
        width,
        height,
        rgba: decode(data).ok_or_else(invalid)?,
    })
}

/// Decode `[{width, height, rgbaB64}]`. One bad frame refuses the whole request.
///
/// # Errors
///
/// What is wrong with the request, in words.
pub fn decode_wire_frames(raw: &Value) -> Result<Vec<RgbaFrame>, String> {
    let Some(list) = raw.as_array().filter(|l| !l.is_empty()) else {
        return Err("Send at least one frame.".to_string());
    };
    if list.len() > MAX_WIRE_FRAMES {
        return Err(format!("That is more than {MAX_WIRE_FRAMES} frames."));
    }
    let mut frames = Vec::with_capacity(list.len());
    let mut total = 0;
    for (i, item) in list.iter().enumerate() {
        let frame = wire_frame(item, i + 1)?;
        total += frame.rgba.len();
        if total > MAX_WIRE_BYTES {
            return Err("Those frames exceed the size limit for one request.".to_string());
        }
        frames.push(frame);
    }
    Ok(frames)
}

/// A decoded data URL. `Debug` shows the size only.
#[derive(Clone, PartialEq, Eq)]
pub struct DataUrl {
    /// The image.
    pub bytes: Vec<u8>,
    /// Its claimed type.
    pub mime: &'static str,
}

impl fmt::Debug for DataUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DataUrl")
            .field("mime", &self.mime)
            .field("bytes", &self.bytes.len())
            .finish()
    }
}

/// Accept a base64 PNG, JPEG or WEBP data URL; a PNG must start with the PNG signature.
///
/// # Errors
///
/// What is wrong with it, in words.
pub fn decode_png_data_url(raw: &Value) -> Result<DataUrl, String> {
    let Some(text) = raw.as_str() else {
        return Err("Send a PNG data URL.".to_string());
    };
    let found = ["image/png", "image/jpeg", "image/webp"]
        .into_iter()
        .find_map(|mime| {
            let data = text
                .strip_prefix("data:")?
                .strip_prefix(mime)?
                .strip_prefix(";base64,")?;
            (!data.is_empty() && is_base64_text(data)).then_some((mime, data))
        });
    let Some((mime, data)) = found else {
        return Err("Only base64 PNG, JPEG, or WEBP data URLs are accepted.".to_string());
    };
    let bytes = decode(node_base64(data)).filter(|b| !b.is_empty());
    let Some(bytes) = bytes else {
        return Err("That data URL decoded to nothing.".to_string());
    };
    if mime == "image/png" && !bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        return Err("That is labeled PNG but does not start with the PNG signature.".to_string());
    }
    Ok(DataUrl { bytes, mime })
}

// ── the ComfyUI client ───────────────────────────────────────────────────────

/// Most bytes of a JSON reply.
pub const MAX_JSON_BYTES: usize = 32 * 1024 * 1024;
/// Most bytes of one produced file.
pub const MAX_MEDIA_BYTES: usize = 512 * 1024 * 1024;

/// HTTP method.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ComfyMethod {
    /// GET.
    Get,
    /// POST.
    Post,
}

/// One field of a form. `Debug` shows its name and size.
#[derive(Clone, Copy)]
pub struct FormPart<'a> {
    /// The field's name.
    pub name: &'a str,
    /// A file name and media type, for a file field.
    pub file: Option<(&'a str, &'a str)>,
    /// The value.
    pub bytes: &'a [u8],
}

impl fmt::Debug for FormPart<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FormPart")
            .field("name", &self.name)
            .field("bytes", &self.bytes.len())
            .finish_non_exhaustive()
    }
}

/// What a request carries. `Debug` shows the kind only.
#[derive(Clone, Copy)]
#[non_exhaustive]
pub enum ComfyBody<'a> {
    /// Nothing.
    None,
    /// A JSON document.
    Json(&'a str),
    /// Bytes as they are; the content type is in the headers.
    Bytes(&'a [u8]),
    /// A `multipart/form-data` form. The implementor picks the boundary and the content type header.
    Form(&'a [FormPart<'a>]),
    /// The `/upload/image` form: file field `image`, plus `overwrite=true`.
    Upload {
        /// The file's name.
        filename: &'a str,
        /// Its media type.
        mime: &'a str,
        /// Its bytes.
        bytes: &'a [u8],
    },
}

impl fmt::Debug for ComfyBody<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::None => "None",
            Self::Json(_) => "Json(..)",
            Self::Upload { .. } => "Upload(..)",
            Self::Bytes(_) => "Bytes(..)",
            Self::Form(_) => "Form(..)",
        })
    }
}

/// One request. `Debug` hides the URL, headers and body.
pub struct ComfyRequest<'a> {
    /// Method.
    pub method: ComfyMethod,
    /// Full URL, `http` or `https` without credentials.
    pub url: &'a str,
    /// Headers, the bearer token among them.
    pub headers: Vec<(String, String)>,
    /// Body.
    pub body: ComfyBody<'a>,
    /// Give up after this long, body included.
    pub timeout_ms: u64,
    /// Read no more of the reply than this.
    pub max_bytes: usize,
}

impl fmt::Debug for ComfyRequest<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ComfyRequest")
            .field("method", &self.method)
            .field("timeout_ms", &self.timeout_ms)
            .finish_non_exhaustive()
    }
}

/// One reply. `Debug` shows the body's size only.
#[derive(Clone, PartialEq, Eq)]
pub struct ComfyResponse {
    /// Status code.
    pub status: u16,
    /// The `content-type` header.
    pub content_type: Option<String>,
    /// The `content-disposition` header.
    pub content_disposition: Option<String>,
    /// The body.
    pub body: Vec<u8>,
}

impl fmt::Debug for ComfyResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ComfyResponse")
            .field("status", &self.status)
            .field("body_bytes", &self.body.len())
            .finish_non_exhaustive()
    }
}

/// The HTTP the clients need.
pub trait ComfyTransport {
    /// Send one request. The implementor keeps to `timeout_ms` and `max_bytes`, and never follows a redirect:
    /// a 3xx is the reply. The caller has checked only the address it gave, and both the headers
    /// (`authorization`, `xi-api-key`) and the body are meant for that address alone.
    ///
    /// # Errors
    ///
    /// No answer or a timeout; [`io::ErrorKind::FileTooLarge`] for a reply over the limit.
    fn send(&mut self, request: &ComfyRequest<'_>) -> io::Result<ComfyResponse>;
}

/// Time for the history poll.
pub trait Waiter {
    /// A monotonic clock in ms.
    fn now_ms(&mut self) -> u64;
    /// Block for `ms`.
    fn sleep_ms(&mut self, ms: u64);
}

/// The process clock and `thread::sleep`.
#[derive(Debug)]
pub struct SystemWaiter(Instant);

impl Default for SystemWaiter {
    fn default() -> Self {
        Self(Instant::now())
    }
}

impl Waiter for SystemWaiter {
    fn now_ms(&mut self) -> u64 {
        u64::try_from(self.0.elapsed().as_millis()).unwrap_or(u64::MAX)
    }
    fn sleep_ms(&mut self, ms: u64) {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
}

/// How long to poll. `None` is every second for three minutes; the interval is never under 250 ms.
#[derive(Debug, Clone, Copy, Default)]
pub struct WaitLimits {
    /// Between polls.
    pub poll_ms: Option<f64>,
    /// In all.
    pub max_wait_ms: Option<f64>,
}

/// The models a probe found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModelProbe {
    /// The server answered.
    pub ok: bool,
    /// Its models.
    pub models: Vec<DiscoveredModel>,
    /// One line when there is nothing to show.
    pub note: String,
}

/// A produced file read back. `Debug` shows the size only.
#[derive(Clone, PartialEq, Eq)]
pub struct FetchedImage {
    /// The file.
    pub bytes: Vec<u8>,
    /// The server's type for it.
    pub mime: String,
}

impl fmt::Debug for FetchedImage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FetchedImage")
            .field("mime", &self.mime)
            .field("bytes", &self.bytes.len())
            .finish()
    }
}

/// A `ComfyUI` server. A dead or odd server is an error value, never a panic. `Debug` hides the address and
/// the token.
pub struct ComfyClient {
    base: String,
    token: String,
    timeout_ms: u64,
}

impl fmt::Debug for ComfyClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ComfyClient")
            .field("timeout_ms", &self.timeout_ms)
            .finish_non_exhaustive()
    }
}

/// Only `http` and `https` addresses without credentials are contacted.
pub(crate) fn may_contact(url: &str) -> bool {
    Url::parse(url).is_ok_and(|u| {
        matches!(u.scheme(), "http" | "https") && u.username().is_empty() && u.password().is_none()
    })
}

/// The address as it may appear in a message: without credentials.
fn shown(base: &str) -> String {
    let unnamed = || "the declared address".to_string();
    match Url::parse(base) {
        // `user:password@host` parses as a URL of the scheme `user`, with no user name.
        Ok(u) if !matches!(u.scheme(), "http" | "https") && base.contains('@') => unnamed(),
        Ok(mut u) if !u.username().is_empty() || u.password().is_some() => {
            // Neither setter fails on a URL that has credentials.
            let _ = u.set_username("");
            let _ = u.set_password(None);
            u.as_str().trim_end_matches('/').to_string()
        }
        Err(_) if base.contains('@') => unnamed(),
        _ => base.to_string(),
    }
}

/// JS `encodeURIComponent`.
pub(crate) fn encode_uri_component(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            out.push(char::from(byte));
        } else {
            write!(out, "%{byte:02X}").expect("writing to a String cannot fail");
        }
    }
    out
}

/// The error for JSON the server meant and a [`Value`] cannot hold. Asking again gets the same reply.
const UNREADABLE: &str = "that server sent a reply that cannot be read";

fn is_ok(status: u16) -> bool {
    (200..300).contains(&status)
}

impl ComfyClient {
    /// A client for `base_url`. An empty `token` sends no header; the timeout is 20 s, and never under 1 s.
    pub fn new(base_url: &str, token: &str, timeout_ms: Option<f64>) -> Self {
        let timeout = timeout_ms.unwrap_or(20_000.0).max(1000.0);
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "at least 1000; `as` saturates above u64"
        )]
        let timeout_ms = timeout as u64;
        Self {
            base: base_url.trim_end_matches('/').to_string(),
            token: token.to_string(),
            timeout_ms,
        }
    }

    /// The base URL without trailing slashes.
    pub fn base_url(&self) -> &str {
        &self.base
    }

    fn send(
        &self,
        transport: &mut impl ComfyTransport,
        method: ComfyMethod,
        url: &str,
        body: ComfyBody<'_>,
        max_bytes: usize,
    ) -> Option<ComfyResponse> {
        if !may_contact(url) {
            return None;
        }
        let mut headers = Vec::new();
        if !self.token.is_empty() {
            headers.push((
                "authorization".to_string(),
                format!("Bearer {}", self.token),
            ));
        }
        if matches!(body, ComfyBody::Json(_)) {
            headers.push(("content-type".to_string(), "application/json".to_string()));
        }
        let request = ComfyRequest {
            method,
            url,
            headers,
            body,
            timeout_ms: self.timeout_ms,
            max_bytes,
        };
        transport
            .send(&request)
            .ok()
            .filter(|r| r.body.len() <= max_bytes)
    }

    fn json(
        &self,
        transport: &mut impl ComfyTransport,
        method: ComfyMethod,
        path: &str,
        body: ComfyBody<'_>,
    ) -> Result<Value, String> {
        let silent = || "no answer from that server".to_string();
        let url = format!("{}{path}", self.base);
        let reply = self
            .send(transport, method, &url, body, MAX_JSON_BYTES)
            .ok_or_else(silent)?;
        if !is_ok(reply.status) {
            return Err(format!("that server answered {}", reply.status));
        }
        read_json(&reply.body).map_err(|error| match error {
            json::Error::Unheld(_) => UNREADABLE.to_string(),
            _ => silent(),
        })
    }

    /// A live read of the server's model loaders.
    pub fn probe_models(&self, transport: &mut impl ComfyTransport) -> ModelProbe {
        match self.json(transport, ComfyMethod::Get, "/object_info", ComfyBody::None) {
            Err(error) => ModelProbe {
                ok: false,
                models: Vec::new(),
                note: format!("Could not reach ComfyUI at {}: {error}.", shown(&self.base)),
            },
            Ok(body) => {
                let models = parse_object_info_models(&body);
                let note = if models.is_empty() {
                    "ComfyUI answered but published no checkpoint or diffusion model names."
                } else {
                    ""
                };
                ModelProbe {
                    ok: true,
                    models,
                    note: note.to_string(),
                }
            }
        }
    }

    /// Upload one input image; returns the name a placeholder can use.
    ///
    /// # Errors
    ///
    /// Refused, or no usable reply.
    pub fn upload_image(
        &self,
        transport: &mut impl ComfyTransport,
        name: &str,
        bytes: &[u8],
        mime: &str,
    ) -> Result<String, String> {
        let incomplete = || "the upload did not complete".to_string();
        let url = format!("{}/upload/image", self.base);
        let body = ComfyBody::Upload {
            filename: name,
            mime,
            bytes,
        };
        let reply = self
            .send(transport, ComfyMethod::Post, &url, body, MAX_JSON_BYTES)
            .ok_or_else(incomplete)?;
        if !is_ok(reply.status) {
            return Err(format!("upload was refused with {}", reply.status));
        }
        let body = parse_json(&reply.body).ok_or_else(incomplete)?;
        Ok(body["name"].as_str().unwrap_or(name).to_string())
    }

    /// Queue a workflow and return `ComfyUI`'s prompt id. A `client_id` addresses progress frames to one
    /// caller; empty sends none.
    ///
    /// # Errors
    ///
    /// Rejected, or no usable reply.
    ///
    /// # Panics
    ///
    /// Not in practice: a JSON value always serializes.
    pub fn submit(
        &self,
        transport: &mut impl ComfyTransport,
        workflow: &Value,
        client_id: &str,
    ) -> Result<String, String> {
        #[derive(Serialize)]
        struct Payload<'a> {
            prompt: &'a Value,
            #[serde(skip_serializing_if = "str::is_empty")]
            client_id: &'a str,
        }
        let payload = serde_json::to_string(&Payload {
            prompt: workflow,
            client_id,
        })
        .expect("a JSON value serializes");
        let body = self.json(
            transport,
            ComfyMethod::Post,
            "/prompt",
            ComfyBody::Json(&payload),
        )?;
        if let Some(id) = body["prompt_id"].as_str() {
            // Stricter than the original: the id is one path segment under `/history/`.
            if matches!(id, "" | "." | "..") {
                return Err("ComfyUI did not return a usable prompt id".to_string());
            }
            Ok(id.to_string())
        } else if body.get("node_errors").is_some() {
            Err(
                "ComfyUI rejected the workflow (check the template against this server's nodes)"
                    .to_string(),
            )
        } else {
            Err("ComfyUI did not return a prompt id".to_string())
        }
    }

    /// Poll `/history` until the prompt is listed, and return the history.
    fn wait(
        &self,
        transport: &mut impl ComfyTransport,
        prompt_id: &str,
        limits: WaitLimits,
        waiter: &mut impl Waiter,
    ) -> Result<Value, String> {
        let poll = limits.poll_ms.unwrap_or(1000.0).max(250.0);
        let max_wait = limits.max_wait_ms.unwrap_or(180_000.0).max(poll);
        #[expect(
            clippy::as_conversions,
            clippy::cast_precision_loss,
            reason = "ms since start is exact in f64"
        )]
        let now = |waiter: &mut dyn Waiter| waiter.now_ms() as f64;
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "at least 250; `as` saturates above u64"
        )]
        let poll_ms = poll as u64;
        let path = format!("/history/{}", encode_uri_component(prompt_id));
        let deadline = now(waiter) + max_wait;
        loop {
            match self.json(transport, ComfyMethod::Get, &path, ComfyBody::None) {
                Ok(body) if is_prompt_finished(&body, prompt_id) => return Ok(body),
                // Only a finished prompt has a history to send.
                Err(error) if error == UNREADABLE => return Err(error),
                _ => {}
            }
            if now(waiter) >= deadline {
                return Err(format!(
                    "that render did not finish within {}s",
                    js_round(max_wait / 1000.0)
                ));
            }
            waiter.sleep_ms(poll_ms);
        }
    }

    /// Wait for a prompt's still images.
    ///
    /// # Errors
    ///
    /// The deadline passed, or it finished with no image.
    pub fn wait_for_images(
        &self,
        transport: &mut impl ComfyTransport,
        prompt_id: &str,
        limits: WaitLimits,
        waiter: &mut impl Waiter,
    ) -> Result<Vec<ComfyImageRef>, String> {
        let history = self.wait(transport, prompt_id, limits, waiter)?;
        let refs = parse_history_images(&history, prompt_id);
        if refs.is_empty() {
            return Err("that workflow finished but produced no image output".to_string());
        }
        Ok(refs)
    }

    /// Wait for every output, or only those of the kind `want`. Another kind is never substituted.
    ///
    /// # Errors
    ///
    /// The deadline passed, or it finished without what was asked for.
    pub fn wait_for_outputs(
        &self,
        transport: &mut impl ComfyTransport,
        prompt_id: &str,
        want: Option<MediaKind>,
        limits: WaitLimits,
        waiter: &mut impl Waiter,
    ) -> Result<Vec<ComfyOutputRef>, String> {
        let history = self.wait(transport, prompt_id, limits, waiter)?;
        let all = parse_history_outputs(&history, prompt_id);
        let saw = if all.is_empty() {
            "it produced no output at all".to_string()
        } else {
            let kinds: Vec<_> = all.iter().map(|o| o.kind.as_str()).collect();
            format!("it produced {} instead", kinds.join(", "))
        };
        let refs: Vec<_> = all
            .into_iter()
            .filter(|o| want.is_none_or(|w| o.kind == w))
            .collect();
        if !refs.is_empty() {
            return Ok(refs);
        }
        Err(match want {
            Some(want) => format!(
                "that workflow finished but produced no {} output: {saw}",
                want.as_str()
            ),
            None => "that workflow finished but produced no output".to_string(),
        })
    }

    /// Read one produced file through `/view`.
    ///
    /// # Errors
    ///
    /// Refused, or no usable reply.
    pub fn fetch_image(
        &self,
        transport: &mut impl ComfyTransport,
        image: &ComfyImageRef,
    ) -> Result<FetchedImage, String> {
        let url = view_url(&self.base, image);
        let reply = self
            .send(
                transport,
                ComfyMethod::Get,
                &url,
                ComfyBody::None,
                MAX_MEDIA_BYTES,
            )
            .ok_or("reading the image did not complete")?;
        if !is_ok(reply.status) {
            return Err(format!("reading the image failed with {}", reply.status));
        }
        let mime = reply
            .content_type
            .as_deref()
            .map_or("image/png", |t| js_trim(t.split(';').next().unwrap_or(t)));
        Ok(FetchedImage {
            mime: mime.to_string(),
            bytes: reply.body,
        })
    }
}

// ── the local builders ───────────────────────────────────────────────────────

/// Sprite sheet choices.
#[derive(Debug, Clone, Default)]
pub struct SheetOptions {
    /// CSS class and manifest name.
    pub name: Option<String>,
    /// Cells per row.
    pub columns: Option<f64>,
    /// The whole cycle; 100 ms a frame when absent.
    pub duration_ms: Option<f64>,
}

/// A stored sheet with its sidecar texts.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SheetBuildResult {
    /// The ledger row.
    pub artifact: CreatorArtifact,
    /// The PNG.
    pub path: String,
    /// The CSS.
    pub css: String,
    /// The manifest.
    pub manifest: String,
}

/// Compose frames into a sprite sheet and store the PNG, its manifest and its CSS.
///
/// # Errors
///
/// Frames that cannot be composed, or a failed store.
pub fn build_sprite_sheet(
    io: &mut impl ArtifactIo,
    base: &str,
    frames: &[RgbaFrame],
    options: &SheetOptions,
) -> Result<SheetBuildResult, String> {
    let name = slice_utf16(&safe_name(options.name.as_deref().unwrap_or("sprite")), 40);
    let name = if name.is_empty() { "sprite" } else { &name };
    let per_frame = f64::from(u32::try_from(frames.len()).unwrap_or(u32::MAX)) * 100.0;
    let duration_ms = options
        .duration_ms
        .unwrap_or(per_frame)
        .trunc()
        .clamp(50.0, 60_000.0);
    let (sheet, layout) = compose_sprite_sheet(frames, options.columns)?;
    let png = encode_png(&sheet)?;
    let manifest = sheet_manifest(name, &layout, duration_ms);
    let css = sprite_css(name, &layout, duration_ms);
    let source = format!(
        "sprite sheet - {} frames, {}x{}",
        layout.count, layout.columns, layout.rows
    );
    let stored = store_artifact(
        io,
        base,
        &StoreArtifactInput {
            kind: ArtifactKind::Sheet,
            bytes: &png,
            mime: "image/png",
            width: f64::from(sheet.width),
            height: f64::from(sheet.height),
            source: &source,
            sidecars: &[("json", &manifest), ("css", &css)],
            ..StoreArtifactInput::default()
        },
    )?;
    Ok(SheetBuildResult {
        artifact: stored.artifact,
        path: stored.path,
        css,
        manifest,
    })
}

/// Encode frames into an animated GIF and store it.
///
/// # Errors
///
/// Frames that cannot be encoded, or a failed store.
pub fn build_gif(
    io: &mut impl ArtifactIo,
    base: &str,
    frames: &[RgbaFrame],
    delay: GifDelay,
    loop_count: f64,
) -> Result<StoredArtifact, String> {
    let gif = encode_gif(
        frames,
        &GifOptions {
            delay,
            loop_count,
            ..GifOptions::default()
        },
    )?;
    // `encode_gif` refused an empty list.
    let first = &frames[0];
    let source = format!("gif - {} frames", frames.len());
    store_artifact(
        io,
        base,
        &StoreArtifactInput {
            kind: ArtifactKind::Gif,
            bytes: &gif,
            mime: "image/gif",
            width: f64::from(first.width),
            height: f64::from(first.height),
            source: &source,
            ..StoreArtifactInput::default()
        },
    )
}
