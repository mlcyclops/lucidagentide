// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/creator_dgx_vision.ts`: the HTTP client for the platform's vision service.
//!
//! - Every input image is sniffed from its header and refused before a byte leaves this machine when its
//!   format or decode size is not allowed.
//! - Every request is rebuilt from validated fields: a caller's body is never passed through.
//! - Every response is checked: masks and images are PNGs of the expected size, counts are capped, ids are
//!   slugs and an SVG passes the safety check.
//! - Model text is untrusted data, stripped and capped.

use std::collections::BTreeSet;
use std::fmt;
use std::sync::LazyLock;

use base64::Engine as _;
use base64::engine::{GeneralPurpose, GeneralPurposeConfig};
use lucid_design::limits::{MAX_LABEL, MAX_RASTER_PIXELS, MAX_SIDE};
use lucid_design::sniff::{SniffFormat, check_decode_budget, sniff_image};
use lucid_design::svg_check::svg_safety_check;
use lucid_policy::creator_registry::CreatorCapabilityId;
use regex::Regex;
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::creator_image::{ComfyBody, ComfyMethod, ComfyTransport};
use crate::dgx_client::{Call, ClientError, Unanswered, base_url, finite, send, shown};
use crate::jsutil::{
    js_entries, js_num, js_num_string, js_trim, parse_json, prefix_utf16, ser_num, utf16_len,
};

/// What the service can be asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum VisionOp {
    /// A mask from points, a box or a brush.
    Segment,
    /// Labelled layers.
    Decompose,
    /// The main subject's mask.
    Matte,
    /// Fill a masked region.
    Inpaint,
    /// Super-resolution.
    Upscale,
    /// A depth map.
    Depth,
    /// Region labels.
    Label,
    /// Raster to SVG.
    Vectorize,
}

impl VisionOp {
    /// Every operation.
    pub const ALL: [Self; 8] = [
        Self::Segment,
        Self::Decompose,
        Self::Matte,
        Self::Inpaint,
        Self::Upscale,
        Self::Depth,
        Self::Label,
        Self::Vectorize,
    ];

    /// The wire name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Segment => "segment",
            Self::Decompose => "decompose",
            Self::Matte => "matte",
            Self::Inpaint => "inpaint",
            Self::Upscale => "upscale",
            Self::Depth => "depth",
            Self::Label => "label",
            Self::Vectorize => "vectorize",
        }
    }

    /// The operation of that wire name.
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|op| op.as_str() == name)
    }
}

/// Largest input file forwarded.
pub const VISION_MAX_IMAGE_BYTES: usize = 64 * 1024 * 1024;
/// Input decode budget.
pub const VISION_MAX_PIXELS: u64 = MAX_RASTER_PIXELS;
/// Largest JSON answer read.
pub const VISION_MAX_RESPONSE_BYTES: usize = 256 * 1024 * 1024;
/// Largest artifact download.
pub const VISION_MAX_ARTIFACT_BYTES: usize = 768 * 1024 * 1024;
/// Most layers of one decomposition.
pub const VISION_MAX_LAYERS: usize = 32;
/// [`VISION_MAX_LAYERS`] as a request states it.
const MAX_LAYERS_ASKED: f64 = 32.0;
/// Most labels read.
pub const VISION_MAX_LABELS: usize = 256;
/// Most points of one list.
pub const VISION_MAX_POINTS: usize = 256;
/// Most boxes to label.
pub const VISION_MAX_BOXES: usize = 64;
/// Longest SVG, in UTF-16 units.
pub const VISION_MAX_SVG_CHARS: usize = 20 * 1024 * 1024;
/// Longest label, in UTF-16 units.
pub const VISION_LABEL_MAX: usize = MAX_LABEL;

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a constant pattern compiles")
}

/// The service names jobs and artifacts by 32 lowercase hex digits.
static REMOTE_ID: LazyLock<Regex> = LazyLock::new(|| regex("^[0-9a-f]{32}$"));
static LAYER_ID: LazyLock<Regex> = LazyLock::new(|| regex("^[A-Za-z0-9_-]{1,64}$"));
static B64: LazyLock<Regex> = LazyLock::new(|| regex("^[A-Za-z0-9+/]*={0,2}$"));
static ROLE: LazyLock<Regex> = LazyLock::new(|| regex("^[a-z0-9][a-z0-9_-]{0,47}$"));

/// Whether `id` has the service's form.
pub fn is_vision_remote_id(id: &str) -> bool {
    REMOTE_ID.is_match(id)
}

// ── untrusted text ──────────────────────────────────────────────────────────

/// Untrusted film or model text as data: C0 and C1 controls, bidi overrides, zero-width and BOM characters
/// dropped, runs of spaces collapsed, at most `max` UTF-16 units.
pub fn untrusted_text(text: &str, max: usize) -> String {
    let mut out = String::new();
    let mut units = 0;
    let mut space = false;
    for c in text.chars() {
        if matches!(c, '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}' | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
        {
            if matches!(c, '\t' | '\n' | '\r') {
                space = !out.is_empty();
            }
            continue;
        }
        if c == ' ' {
            space = !out.is_empty();
            continue;
        }
        if space {
            out.push(' ');
            units += 1;
            space = false;
        }
        out.push(c);
        units += c.len_utf16();
        if units >= max {
            break;
        }
    }
    out.truncate(prefix_utf16(&out, max).len());
    out
}

/// [`untrusted_text`] of a JSON value; anything that is not a string is empty.
pub fn untrusted_value(value: &Value, max: usize) -> String {
    value
        .as_str()
        .map_or_else(String::new, |s| untrusted_text(s, max))
}

/// A score in 0 to 1.
fn unit(value: &Value) -> f64 {
    finite(value).map_or(0.0, |n| n.clamp(0.0, 1.0))
}

// ── bytes ───────────────────────────────────────────────────────────────────

/// Node's `Buffer.from` does not look at the unused bits of the last digit.
const BASE64: GeneralPurpose = GeneralPurpose::new(
    &base64::alphabet::STANDARD,
    GeneralPurposeConfig::new().with_decode_allow_trailing_bits(true),
);

/// Strict base64 to bytes, refusing anything over `max_bytes` before decoding.
///
/// # Errors
///
/// Why it is refused.
pub fn decode_b64(value: &Value, max_bytes: usize) -> Result<Vec<u8>, String> {
    let text = value
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("expected base64 data")?;
    if text.len() > max_bytes.div_ceil(3).saturating_mul(4).saturating_add(4) {
        // `Math.round` of the limit in MB.
        let mb = (max_bytes + 512 * 1024) / (1024 * 1024);
        return Err(format!("over the {mb} MB limit"));
    }
    if text.len() % 4 != 0 || !B64.is_match(text) {
        return Err("not valid base64".to_string());
    }
    let bytes = BASE64.decode(text).map_err(|_| "not valid base64")?;
    if bytes.is_empty() {
        return Err("decoded to nothing".to_string());
    }
    Ok(bytes)
}

/// Base64 with padding.
pub fn to_b64(bytes: &[u8]) -> String {
    BASE64.encode(bytes)
}

/// A PNG's header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PngInfo {
    /// Pixels.
    pub width: u32,
    /// Pixels.
    pub height: u32,
    /// Bits per channel.
    pub bit_depth: u8,
    /// PNG color type; 0 is gray.
    pub color_type: u8,
}

/// Read a PNG's `IHDR`. `None` unless the signature and a well-formed first chunk are there.
pub fn png_info(bytes: &[u8]) -> Option<PngInfo> {
    let head: &[u8; 33] = bytes.first_chunk()?;
    if &head[..16] != b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR" {
        return None;
    }
    let u32_at =
        |at: usize| u32::from_be_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
    let (width, height) = (u32_at(16), u32_at(20));
    let sides = 1..=MAX_SIDE;
    (sides.contains(&width) && sides.contains(&height)).then_some(PngInfo {
        width,
        height,
        bit_depth: head[24],
        color_type: head[25],
    })
}

/// A base64 PNG of exactly `width` x `height`.
///
/// # Errors
///
/// Why it is not one.
pub fn check_png_b64(
    value: &Value,
    width: u32,
    height: u32,
    what: &str,
    max_bytes: usize,
) -> Result<PngInfo, String> {
    let bytes = decode_b64(value, max_bytes).map_err(|e| format!("{what}: {e}"))?;
    let info = png_info(&bytes).ok_or_else(|| format!("{what} is not a PNG"))?;
    if info.width != width || info.height != height {
        let (w, h) = (info.width, info.height);
        return Err(format!("{what} is {w}x{h}, expected {width}x{height}"));
    }
    Ok(info)
}

// ── input image ─────────────────────────────────────────────────────────────

/// An input image the service takes. `Debug` shows the size, not the bytes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct VisionImage<'a> {
    /// The file.
    pub bytes: &'a [u8],
    /// Pixels.
    pub width: u32,
    /// Pixels.
    pub height: u32,
    /// Its format.
    pub format: SniffFormat,
}

impl fmt::Debug for VisionImage<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VisionImage")
            .field("bytes", &self.bytes.len())
            .field("width", &self.width)
            .field("height", &self.height)
            .field("format", &self.format)
            .finish()
    }
}

/// Sniff an input image and apply the format allowlist and the decode budget.
///
/// # Errors
///
/// Why it may not be sent.
pub fn check_vision_image(bytes: &[u8], max_pixels: u64) -> Result<VisionImage<'_>, String> {
    if bytes.is_empty() {
        return Err("The image is empty.".to_string());
    }
    if bytes.len() > VISION_MAX_IMAGE_BYTES {
        return Err("The image is over the 64 MB limit for the vision service.".to_string());
    }
    let mut info = sniff_image(bytes);
    let format = info.format;
    if !matches!(
        format,
        SniffFormat::Png
            | SniffFormat::Jpeg
            | SniffFormat::Webp
            | SniffFormat::Bmp
            | SniffFormat::Gif
    ) {
        let name = format.as_str();
        return Err(format!(
            "The vision service takes PNG, JPEG, WebP, BMP, or GIF (first frame), not {name}."
        ));
    }
    let unstated = || "The image header does not state its size.".to_string();
    let (width, height) = info
        .width
        .zip(info.height)
        .filter(|&(w, h)| w != 0 && h != 0)
        .ok_or_else(unstated)?;
    // Only the first frame is sent for.
    info.frames = Some(1);
    check_decode_budget(&info, max_pixels).map_err(|e| e.to_string())?;
    let side = |v: i64| u32::try_from(v).map_err(|_| unstated());
    Ok(VisionImage {
        bytes,
        width: side(width)?,
        height: side(height)?,
        format,
    })
}

// ── health ──────────────────────────────────────────────────────────────────

/// What the box says it can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "the service reports nine independent flags"
)]
pub struct VisionCapabilities {
    /// Masks.
    pub segment: bool,
    /// Layers.
    pub decompose: bool,
    /// Generative layers.
    pub generative_decompose: bool,
    /// Matte.
    pub matte: bool,
    /// Inpaint.
    pub inpaint: bool,
    /// Upscale.
    pub upscale: bool,
    /// Depth.
    pub depth: bool,
    /// Labels.
    pub label: bool,
    /// Vectorize.
    pub vectorize: bool,
}

/// One model on the box.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct VisionModel {
    /// What it is for.
    pub role: String,
    /// Loaded and verified.
    pub ready: bool,
    /// Why not.
    pub detail: String,
}

/// Library versions on the box.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct VisionVersions {
    /// `torch`.
    pub torch: String,
    /// `transformers`.
    pub transformers: String,
    /// `diffusers`.
    pub diffusers: String,
}

/// A checked `/health` reply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct VisionHealth {
    /// Always `true`.
    pub ok: bool,
    /// Always `dgx-vision`.
    pub service: &'static str,
    /// Its version.
    pub version: String,
    /// What it can do.
    pub capabilities: VisionCapabilities,
    /// At most 32 models.
    pub models: Vec<VisionModel>,
    /// Library versions.
    pub versions: VisionVersions,
}

/// Shape-check a `/health` reply. Anything that is not the vision service is `None`.
pub fn parse_vision_health(raw: &Value) -> Option<VisionHealth> {
    if raw["ok"] != true || raw["service"] != "dgx-vision" {
        return None;
    }
    let can = |key: &str| raw["capabilities"][key] == true;
    let models = raw["models"].as_object().map_or_else(Vec::new, |models| {
        js_entries(models)
            .into_iter()
            .filter(|(role, m)| ROLE.is_match(role) && m.is_object())
            .take(32)
            .map(|(role, m)| VisionModel {
                role: role.clone(),
                ready: m["ready"] == true,
                detail: untrusted_value(&m["detail"], 200),
            })
            .collect()
    });
    let version = |key: &str| untrusted_value(&raw["versions"][key], 40);
    Some(VisionHealth {
        ok: true,
        service: "dgx-vision",
        version: untrusted_value(&raw["version"], 40),
        capabilities: VisionCapabilities {
            segment: can("segment"),
            decompose: can("decompose"),
            generative_decompose: can("generative_decompose"),
            matte: can("matte"),
            inpaint: can("inpaint"),
            upscale: can("upscale"),
            depth: can("depth"),
            label: can("label"),
            vectorize: can("vectorize"),
        },
        models,
        versions: VisionVersions {
            torch: version("torch"),
            transformers: version("transformers"),
            diffusers: version("diffusers"),
        },
    })
}

/// What a health reply proves.
pub fn vision_health_capabilities(health: &VisionHealth) -> Vec<CreatorCapabilityId> {
    use CreatorCapabilityId as Cap;
    let c = health.capabilities;
    [
        (c.segment, Cap::Segment),
        (c.decompose || c.generative_decompose, Cap::LayerDecompose),
        (c.matte, Cap::Matte),
        (c.inpaint, Cap::Inpaint),
        (c.upscale, Cap::Upscale),
        (c.depth, Cap::Depth),
        (c.label, Cap::VisionLabel),
        (c.vectorize, Cap::Vectorize),
    ]
    .into_iter()
    .filter_map(|(can, id)| can.then_some(id))
    .collect()
}

/// The probe's line: what is proven, and which models are not ready and why.
pub fn vision_health_detail(health: &VisionHealth) -> String {
    let proven: Vec<&str> = vision_health_capabilities(health)
        .into_iter()
        .map(CreatorCapabilityId::as_str)
        .collect();
    let proven = if proven.is_empty() {
        "nothing".to_string()
    } else {
        proven.join(", ")
    };
    let waiting: Vec<String> = health
        .models
        .iter()
        .filter(|m| !m.ready)
        .take(8)
        .map(|m| {
            if m.detail.is_empty() {
                m.role.clone()
            } else {
                format!("{} ({})", m.role, m.detail)
            }
        })
        .collect();
    let version = &health.version;
    if waiting.is_empty() {
        format!("dgx-vision {version}: proven {proven}.")
    } else {
        let waiting = waiting.join(", ");
        format!("dgx-vision {version}: proven {proven}; not ready: {waiting}.")
    }
}

// ── requests ────────────────────────────────────────────────────────────────

/// A list of `[x, y]` points inside the image.
fn points(raw: Option<&Value>, w: f64, h: f64, what: &str) -> Result<Vec<Value>, String> {
    let Some(raw) = raw else {
        return Ok(Vec::new());
    };
    let shape = || format!("{what} must be a list of [x, y] points.");
    let list = raw.as_array().ok_or_else(shape)?;
    if list.len() > VISION_MAX_POINTS {
        return Err(format!("{what} is capped at {VISION_MAX_POINTS} points."));
    }
    list.iter()
        .map(|p| {
            let pair = p.as_array().filter(|p| p.len() == 2).ok_or_else(shape)?;
            let x = finite(&pair[0]).ok_or_else(shape)?;
            let y = finite(&pair[1]).ok_or_else(shape)?;
            if x < 0.0 || y < 0.0 || x > w || y > h {
                return Err(format!("A {what} point lies outside the {w}x{h} image."));
            }
            Ok(json!([js_num(x), js_num(y)]))
        })
        .collect()
}

/// Four finite numbers.
fn four(raw: &Value) -> Option<[f64; 4]> {
    let list = raw.as_array().filter(|a| a.len() == 4)?;
    let mut out = [0.0; 4];
    for (slot, v) in out.iter_mut().zip(list) {
        *slot = finite(v)?;
    }
    Some(out)
}

/// A box with area inside the image.
fn request_box(raw: &Value, w: f64, h: f64, what: &str) -> Result<Value, String> {
    let [x0, y0, x1, y1] = four(raw).ok_or_else(|| format!("{what} must be [x0, y0, x1, y1]."))?;
    if x0 < 0.0 || y0 < 0.0 || x1 > w || y1 > h || x1 <= x0 || y1 <= y0 {
        return Err(format!(
            "{what} must lie inside the {w}x{h} image with x1 > x0 and y1 > y0."
        ));
    }
    Ok([x0, y0, x1, y1].map(js_num).into_iter().collect())
}

/// An optional whole number from `lo` to `hi`.
fn int_in(raw: Option<&Value>, def: f64, lo: f64, hi: f64, what: &str) -> Result<f64, String> {
    let Some(raw) = raw else {
        return Ok(def);
    };
    finite(raw)
        .filter(|n| n.fract() == 0.0 && *n >= lo && *n <= hi)
        .ok_or_else(|| {
            let (lo, hi) = (js_num_string(lo), js_num_string(hi));
            format!("{what} must be a whole number from {lo} to {hi}.")
        })
}

/// A field that is there and not `null`.
fn given<'a>(input: &'a Value, key: &str) -> Option<&'a Value> {
    input.get(key).filter(|v| !v.is_null())
}

/// An optional boolean.
fn flag(input: &Value, key: &str) -> Result<Option<bool>, String> {
    input
        .get(key)
        .map(|v| {
            v.as_bool()
                .ok_or_else(|| format!("{key} must be true or false."))
        })
        .transpose()
}

/// An optional word out of `words`; the first is the default.
fn word(input: &Value, key: &str, words: [&'static str; 2]) -> Result<&'static str, String> {
    let Some(v) = input.get(key) else {
        return Ok(words[0]);
    };
    words.into_iter().find(|w| v == w).ok_or_else(|| {
        let [a, b] = words;
        format!("{key} must be {a} or {b}.")
    })
}

/// A mask the size of the image, as sent.
fn mask_for(raw: &Value, img: &VisionImage<'_>, what: &str) -> Result<Value, String> {
    check_png_b64(raw, img.width, img.height, what, VISION_MAX_IMAGE_BYTES)?;
    Ok(raw.clone())
}

/// Scale, tile and overlap of an upscale whose result fits the raster limits.
fn upscale_settings(input: &Value, w: f64, h: f64) -> Result<(u32, f64, f64), String> {
    let scale = match input.get("scale") {
        None => 4_u32,
        Some(v) => [2_u32, 4, 8]
            .into_iter()
            .find(|s| v.as_f64() == Some(f64::from(*s)))
            .ok_or("scale must be 2, 4, or 8.")?,
    };
    let tile = int_in(input.get("tile"), 512.0, 128.0, 1024.0, "tile")?;
    let overlap = int_in(input.get("overlap"), 32.0, 0.0, 128.0, "overlap")?;
    if overlap * 2.0 >= tile {
        return Err("overlap must be under half the tile size.".to_string());
    }
    let (ow, oh) = (w * f64::from(scale), h * f64::from(scale));
    let side = f64::from(MAX_SIDE);
    #[expect(
        clippy::as_conversions,
        clippy::cast_precision_loss,
        reason = "the pixel limit is 2^28"
    )]
    let area = MAX_RASTER_PIXELS as f64;
    if ow > side || oh > side || ow * oh > area {
        return Err(format!(
            "A {scale}x upscale of {w}x{h} would be {ow}x{oh}, over the {MAX_SIDE} px side or {MAX_RASTER_PIXELS} pixel limit."
        ));
    }
    Ok((scale, tile, overlap))
}

/// The only way to build a request body for the box. Unknown input keys are ignored and every kept field is
/// checked against the image it applies to.
///
/// # Errors
///
/// What is wrong.
pub fn build_vision_request(
    op: VisionOp,
    input: &Value,
    img: &VisionImage<'_>,
) -> Result<Value, String> {
    let mut body = Map::new();
    body.insert("image".into(), json!({"dataB64": to_b64(img.bytes)}));
    let (w, h) = (f64::from(img.width), f64::from(img.height));
    let mut set = |key: &str, value: Value| {
        body.insert(key.into(), value);
    };
    match op {
        VisionOp::Segment => {
            let positive = points(input.get("positive"), w, h, "positive")?;
            let negative = points(input.get("negative"), w, h, "negative")?;
            let mut anchored = !positive.is_empty();
            set("positive", positive.into());
            set("negative", negative.into());
            if let Some(raw) = given(input, "box") {
                set("box", request_box(raw, w, h, "box")?);
                anchored = true;
            }
            if let Some(raw) = given(input, "maskB64") {
                set("maskB64", mask_for(raw, img, "The brush mask")?);
                anchored = true;
            }
            if !anchored {
                return Err(
                    "Segment needs at least one positive point, a box, or a brush mask."
                        .to_string(),
                );
            }
            set(
                "multimask",
                flag(input, "multimask")?.unwrap_or(false).into(),
            );
        }
        VisionOp::Decompose => {
            let layers = int_in(
                input.get("maxLayers"),
                8.0,
                2.0,
                MAX_LAYERS_ASKED,
                "maxLayers",
            )?;
            let mode = word(input, "mode", ["fast", "generative"])?;
            let fill = flag(input, "fillBackground")?.unwrap_or(true);
            set("maxLayers", js_num(layers));
            set("mode", mode.into());
            set("fillBackground", fill.into());
            // Fast mode only: the smallest automatic mask kept, in pixels.
            if let Some(raw) = given(input, "minArea") {
                set(
                    "minArea",
                    js_num(int_in(Some(raw), 0.0, 1.0, w * h, "minArea")?),
                );
            }
        }
        VisionOp::Matte | VisionOp::Depth => {}
        VisionOp::Inpaint => {
            let raw = input.get("maskB64").unwrap_or(&Value::Null);
            set("maskB64", mask_for(raw, img, "The inpaint mask")?);
        }
        VisionOp::Upscale => {
            let (scale, tile, overlap) = upscale_settings(input, w, h)?;
            set("scale", scale.into());
            set("tile", js_num(tile));
            set("overlap", js_num(overlap));
        }
        VisionOp::Label => {
            if let Some(raw) = given(input, "boxes") {
                let list = raw
                    .as_array()
                    .filter(|a| a.len() <= VISION_MAX_BOXES)
                    .ok_or_else(|| {
                        format!("boxes must be a list of at most {VISION_MAX_BOXES} boxes.")
                    })?;
                let boxes = list
                    .iter()
                    .map(|b| request_box(b, w, h, "Each box"))
                    .collect::<Result<Vec<_>, _>>()?;
                set("boxes", boxes.into());
            }
        }
        VisionOp::Vectorize => {
            let colors = int_in(input.get("colors"), 16.0, 2.0, 64.0, "colors")?;
            let speckle = int_in(input.get("filterSpeckle"), 4.0, 0.0, 128.0, "filterSpeckle")?;
            let mode = word(input, "mode", ["spline", "polygon"])?;
            set("colors", js_num(colors));
            set("filterSpeckle", js_num(speckle));
            set("mode", mode.into());
        }
    }
    Ok(Value::Object(body))
}

// ── responses ───────────────────────────────────────────────────────────────

/// `[x0, y0, x1, y1]` with exclusive far corner, or null for an empty mask. `None` is outside the image.
fn result_box(raw: &Value, w: f64, h: f64) -> Option<Value> {
    if raw.is_null() {
        return Some(Value::Null);
    }
    let [x0, y0, x1, y1] = four(raw)?;
    if x0 < 0.0 || y0 < 0.0 || x1 > w || y1 > h || x1 < x0 || y1 < y0 {
        return None;
    }
    Some([x0, y0, x1, y1].map(js_num).into_iter().collect())
}

/// JS `String(value)` of a size field, for a message; a string is stripped and capped.
fn said_size(value: Option<&Value>) -> String {
    match value {
        None => "undefined".to_string(),
        Some(Value::String(s)) => untrusted_text(s, 40),
        Some(Value::Number(n)) => n.as_f64().map_or_else(String::new, js_num_string),
        Some(Value::Null) => "null".to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(_) => "[object Object]".to_string(),
    }
}

/// An area capped at `max`.
fn area(value: &Value, max: f64) -> Value {
    js_num(
        finite(value)
            .filter(|n| *n >= 0.0)
            .map_or(0.0, |n| n.min(max)),
    )
}

/// A result PNG of the given size; gives the field back.
fn result_png(raw: &Value, w: u32, h: u32, what: &str) -> Result<Value, String> {
    check_png_b64(raw, w, h, what, VISION_MAX_RESPONSE_BYTES)?;
    Ok(raw.clone())
}

fn labels(raw: &Value, w: f64, h: f64) -> Result<Value, String> {
    let list = raw["labels"]
        .as_array()
        .ok_or("The label result carried no labels list.")?;
    let labels: Vec<Value> = list
        .iter()
        .take(VISION_MAX_LABELS)
        .filter_map(|l| {
            let found = result_box(&l["box"], w, h).filter(|b| !b.is_null())?;
            let text = untrusted_value(&l["text"], VISION_LABEL_MAX);
            (!text.is_empty())
                .then(|| json!({"box": found, "text": text, "score": js_num(unit(&l["score"]))}))
        })
        .collect();
    Ok(json!({"labels": labels, "untrusted": true}))
}

fn layer(
    index: usize,
    raw: &Value,
    (w, h): (u32, u32),
    seen: &mut BTreeSet<String>,
) -> Result<Value, String> {
    let number = index + 1;
    if !raw.is_object() {
        return Err(format!("Layer {number} is malformed."));
    }
    let id = raw["id"]
        .as_str()
        .filter(|id| LAYER_ID.is_match(id) && !seen.contains(*id))
        .ok_or_else(|| format!("Layer {number} has a missing, malformed, or duplicate id."))?;
    seen.insert(id.to_string());
    let mut placed = [0.0; 4];
    for (slot, key) in placed.iter_mut().zip(["x", "y", "width", "height"]) {
        *slot = finite(&raw[key])
            .filter(|n| n.fract() == 0.0)
            .ok_or_else(|| format!("Layer {id} has a non-integer position or size."))?;
    }
    let [x, y, lw, lh] = placed;
    if x < 0.0 || y < 0.0 || lw < 1.0 || lh < 1.0 || x + lw > f64::from(w) || y + lh > f64::from(h)
    {
        return Err(format!("Layer {id} lies outside the {w}x{h} image."));
    }
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "whole numbers inside the image"
    )]
    let (width, height) = (lw as u32, lh as u32);
    let png = result_png(&raw["pngB64"], width, height, &format!("Layer {id}"))?;
    Ok(json!({
        "id": id, "pngB64": png, "x": js_num(x), "y": js_num(y), "width": width, "height": height,
        "label": untrusted_value(&raw["label"], VISION_LABEL_MAX),
        "confidence": js_num(unit(&raw["confidence"])), "depth": js_num(unit(&raw["depth"])),
        "area": area(&raw["area"], lw * lh),
    }))
}

/// Check one finished result for `op` against the image it was computed from. `scale` is the upscale
/// factor.
///
/// # Errors
///
/// Why the result is refused.
pub fn parse_vision_result(
    op: VisionOp,
    raw: &Value,
    width: u32,
    height: u32,
    scale: u32,
) -> Result<Value, String> {
    if !raw.is_object() {
        return Err(format!("the {} result was not an object", op.as_str()));
    }
    let (w, h) = (f64::from(width), f64::from(height));
    Ok(match op {
        VisionOp::Segment => {
            let mask = result_png(&raw["maskB64"], width, height, "The mask")?;
            let found =
                result_box(&raw["bbox"], w, h).ok_or("The mask bbox is outside the image.")?;
            json!({"maskB64": mask, "score": js_num(unit(&raw["score"])), "bbox": found,
                "area": area(&raw["area"], w * h)})
        }
        VisionOp::Matte => {
            json!({"maskB64": result_png(&raw["maskB64"], width, height, "The matte")?})
        }
        VisionOp::Inpaint => {
            json!({"pngB64": result_png(&raw["pngB64"], width, height, "The inpainted image")?})
        }
        VisionOp::Depth => {
            let data = &raw["depthB64"];
            let info = check_png_b64(
                data,
                width,
                height,
                "The depth map",
                VISION_MAX_RESPONSE_BYTES,
            )?;
            if info.color_type != 0 {
                return Err("The depth map is not a grayscale PNG.".to_string());
            }
            json!({"depthB64": data, "width": width, "height": height, "bitDepth": info.bit_depth})
        }
        VisionOp::Label => labels(raw, w, h)?,
        VisionOp::Vectorize => {
            let svg = raw["svg"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or("The vectorize result carried no SVG.")?;
            if utf16_len(svg) > VISION_MAX_SVG_CHARS {
                return Err("The SVG is over the 20 MB limit.".to_string());
            }
            svg_safety_check(svg).map_err(|e| format!("The SVG from the box was refused: {e}"))?;
            json!({"svg": svg})
        }
        VisionOp::Decompose => {
            let list = raw["layers"]
                .as_array()
                .ok_or("The decompose result carried no layers list.")?;
            if list.len() > VISION_MAX_LAYERS {
                return Err(format!(
                    "The box returned {} layers; the limit is {VISION_MAX_LAYERS}.",
                    list.len()
                ));
            }
            let mut seen = BTreeSet::new();
            let layers = list
                .iter()
                .enumerate()
                .map(|(i, l)| layer(i, l, (width, height), &mut seen))
                .collect::<Result<Vec<_>, _>>()?;
            if !raw["background"].is_object() {
                return Err("The decompose result carried no background.".to_string());
            }
            let data = &raw["background"]["pngB64"];
            let background = result_png(data, width, height, "The background")?;
            json!({"layers": layers, "background": {"pngB64": background}, "labelsUntrusted": true})
        }
        VisionOp::Upscale => upscale(raw, width, height, scale)?,
    })
}

fn upscale(raw: &Value, width: u32, height: u32, scale: u32) -> Result<Value, String> {
    let too_big = || "The upscale factor is too large.".to_string();
    let ow = width.checked_mul(scale).ok_or_else(too_big)?;
    let oh = height.checked_mul(scale).ok_or_else(too_big)?;
    let is = |key: &str, n: u32| raw[key].as_f64() == Some(f64::from(n));
    if !is("width", ow) || !is("height", oh) {
        let (rw, rh) = (said_size(raw.get("width")), said_size(raw.get("height")));
        return Err(format!(
            "The upscale reports {rw}x{rh}, expected {ow}x{oh}."
        ));
    }
    let png = raw["pngB64"].is_string();
    let artifact = raw["artifactId"].as_str();
    if png == artifact.is_some() {
        return Err(
            "The upscale result must carry exactly one of pngB64 or artifactId.".to_string(),
        );
    }
    if let Some(id) = artifact {
        if !is_vision_remote_id(id) {
            return Err("The upscale artifact id is malformed.".to_string());
        }
        return Ok(json!({"artifactId": id, "width": ow, "height": oh}));
    }
    let data = result_png(&raw["pngB64"], ow, oh, "The upscaled image")?;
    Ok(json!({"pngB64": data, "width": ow, "height": oh}))
}

/// Where a job on the box is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum VisionJobState {
    /// Waiting.
    Queued,
    /// Working.
    Running,
    /// Finished.
    Done,
    /// Failed.
    Error,
    /// Cancelled.
    Cancelled,
}

/// A checked job view. `Debug` shows no result.
#[derive(Clone, PartialEq, Serialize)]
pub struct VisionJobView {
    /// The box's job id.
    pub id: String,
    /// Where it is.
    pub state: VisionJobState,
    /// 0 to 1.
    #[serde(serialize_with = "ser_num")]
    pub progress: f64,
    /// The box's line.
    pub message: String,
    /// Why it failed.
    pub error: String,
    /// The unchecked result, only when done: give it to [`parse_vision_result`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
}

impl fmt::Debug for VisionJobView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VisionJobView")
            .field("state", &self.state)
            .field("progress", &self.progress)
            .finish_non_exhaustive()
    }
}

/// Shape-check a job view.
pub fn parse_vision_job(raw: &Value) -> Option<VisionJobView> {
    let id = raw["id"].as_str().filter(|id| is_vision_remote_id(id))?;
    let state = match raw["state"].as_str()? {
        "queued" => VisionJobState::Queued,
        "running" => VisionJobState::Running,
        "done" => VisionJobState::Done,
        "error" => VisionJobState::Error,
        "cancelled" => VisionJobState::Cancelled,
        _ => return None,
    };
    Some(VisionJobView {
        id: id.to_string(),
        state,
        progress: unit(&raw["progress"]),
        message: untrusted_value(&raw["message"], 300),
        error: untrusted_value(&raw["error"], 500),
        result: raw
            .get("result")
            .filter(|_| state == VisionJobState::Done)
            .cloned(),
    })
}

/// The job id of a submission reply.
pub fn parse_job_submit(raw: &Value) -> Option<&str> {
    raw["jobId"].as_str().filter(|id| is_vision_remote_id(id))
}

// ── the LUCID-side remote job ledger ────────────────────────────────────────

/// The operations that run as jobs on the box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum VisionJobOp {
    /// Layers.
    Decompose,
    /// Super-resolution.
    Upscale,
}

impl VisionJobOp {
    /// The wire name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Decompose => "decompose",
            Self::Upscale => "upscale",
        }
    }
}

/// One Creator job that is a vision job on the box, so a poll survives a restart.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VisionRemoteRow {
    /// LUCID's job.
    pub job_id: String,
    /// The declaration used.
    pub endpoint_id: String,
    /// The box's job.
    pub remote_job_id: String,
    /// What it does.
    pub op: VisionJobOp,
    /// Input pixels.
    #[serde(serialize_with = "ser_num")]
    pub width: f64,
    /// Input pixels.
    #[serde(serialize_with = "ser_num")]
    pub height: f64,
    /// Upscale factor.
    #[serde(serialize_with = "ser_num")]
    pub scale: f64,
    /// The stored result.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artifact_id: Option<String>,
    /// Present only when settled.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub settled: Option<bool>,
}

fn remote_row(line: &str, job_id: &str) -> Option<VisionRemoteRow> {
    if js_trim(line).is_empty() {
        return None;
    }
    let r = parse_json(line.as_bytes())?;
    if r["jobId"] != job_id {
        return None;
    }
    let op = match r["op"].as_str()? {
        "decompose" => VisionJobOp::Decompose,
        "upscale" => VisionJobOp::Upscale,
        _ => return None,
    };
    Some(VisionRemoteRow {
        job_id: job_id.to_string(),
        endpoint_id: r["endpointId"].as_str()?.to_string(),
        remote_job_id: r["remoteJobId"]
            .as_str()
            .filter(|id| is_vision_remote_id(id))?
            .to_string(),
        op,
        width: finite(&r["width"])?,
        height: finite(&r["height"])?,
        scale: finite(&r["scale"])?,
        artifact_id: r["artifactId"].as_str().map(str::to_string),
        settled: (r["settled"] == true).then_some(true),
    })
}

/// The last row for `job_id` in the ledger text. A torn line costs one row.
pub fn vision_remote_row(jsonl: &str, job_id: &str) -> Option<VisionRemoteRow> {
    jsonl
        .split('\n')
        .rev()
        .find_map(|line| remote_row(line, job_id))
}

// ── the client ──────────────────────────────────────────────────────────────

/// Per call budgets in ms.
#[derive(Debug, Clone, Copy)]
pub struct VisionTimeouts {
    /// `/health`.
    pub health: u64,
    /// A synchronous operation.
    pub sync: u64,
    /// A job submission.
    pub submit: u64,
    /// A job status.
    pub job: u64,
    /// An artifact download.
    pub artifact: u64,
}

impl Default for VisionTimeouts {
    fn default() -> Self {
        Self {
            health: 8_000,
            sync: 300_000,
            submit: 60_000,
            job: 15_000,
            artifact: 300_000,
        }
    }
}

/// The client. A dead tunnel is an error value. `Debug` hides the address.
pub struct DgxVisionClient {
    base: String,
    timeouts: VisionTimeouts,
}

impl fmt::Debug for DgxVisionClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DgxVisionClient")
            .field("timeouts", &self.timeouts)
            .finish_non_exhaustive()
    }
}

impl DgxVisionClient {
    /// A client for the declared `url`.
    pub fn new(url: &str, timeouts: VisionTimeouts) -> Self {
        Self {
            base: base_url(url),
            timeouts,
        }
    }

    /// The base URL without trailing slashes.
    pub fn base_url(&self) -> &str {
        &self.base
    }

    fn json(
        &self,
        transport: &mut impl ComfyTransport,
        path: &str,
        body: Option<&Value>,
        timeout_ms: u64,
    ) -> Result<Value, ClientError> {
        let url = format!("{}{path}", self.base);
        let body = body.map(Value::to_string);
        let call = Call {
            method: if body.is_some() {
                ComfyMethod::Post
            } else {
                ComfyMethod::Get
            },
            url: &url,
            content_type: body.as_ref().map(|_| "application/json"),
            body: body.as_deref().map_or(ComfyBody::None, ComfyBody::Json),
            timeout_ms,
            max_bytes: VISION_MAX_RESPONSE_BYTES,
        };
        let reply = send(transport, &call).map_err(|why| {
            ClientError::new(match why {
                Unanswered::Nothing => format!("{} did not answer.", shown(&self.base)),
                Unanswered::TooBig => {
                    "the vision service answered with more data than LUCID accepts.".to_string()
                }
            })
        })?;
        let answer = parse_json(&reply.body).unwrap_or(Value::Null);
        let status = reply.status;
        if (200..300).contains(&status) {
            return Ok(answer);
        }
        let remote = untrusted_value(&answer["error"], 300);
        let error = match (status, remote.is_empty()) {
            (409, false) => format!("the vision service is busy: {remote}"),
            (409, true) => "the vision service queue is full; try again shortly.".to_string(),
            (_, false) => format!("the vision service answered {status}: {remote}"),
            (_, true) => format!("the vision service answered {status}."),
        };
        Err(ClientError {
            error,
            status: Some(status),
        })
    }

    /// `GET /health`.
    ///
    /// # Errors
    ///
    /// No answer, a failure status, or an answer that is not the vision service's.
    pub fn health(&self, transport: &mut impl ComfyTransport) -> Result<VisionHealth, ClientError> {
        let body = self.json(transport, "/health", None, self.timeouts.health)?;
        parse_vision_health(&body).ok_or_else(|| {
            ClientError::new(format!(
                "{} answered, but not as the dgx-vision service.",
                shown(&self.base)
            ))
        })
    }

    /// A synchronous operation, checked against the input image's size. `body` is from
    /// [`build_vision_request`].
    ///
    /// # Errors
    ///
    /// A job operation (nothing is sent), no answer, a failure status or a refused result.
    pub fn run(
        &self,
        transport: &mut impl ComfyTransport,
        op: VisionOp,
        body: &Value,
        width: u32,
        height: u32,
    ) -> Result<Value, ClientError> {
        let name = op.as_str();
        if matches!(op, VisionOp::Decompose | VisionOp::Upscale) {
            return Err(ClientError::new(format!("{name} runs as a job.")));
        }
        let path = format!("/v1/{name}");
        let answer = self.json(transport, &path, Some(body), self.timeouts.sync)?;
        parse_vision_result(op, &answer, width, height, 1).map_err(ClientError::new)
    }

    /// Submit a job; the answer is the box's job id.
    ///
    /// # Errors
    ///
    /// No answer, a failure status or no job id.
    pub fn submit(
        &self,
        transport: &mut impl ComfyTransport,
        op: VisionJobOp,
        body: &Value,
    ) -> Result<String, ClientError> {
        let name = op.as_str();
        let path = format!("/v1/{name}");
        let answer = self.json(transport, &path, Some(body), self.timeouts.submit)?;
        parse_job_submit(&answer)
            .map(str::to_string)
            .ok_or_else(|| {
                ClientError::new(format!("the {name} submission did not return a job id."))
            })
    }

    /// A job's view.
    ///
    /// Stricter than the original: a reply that names another job is refused.
    ///
    /// # Errors
    ///
    /// Not a job id (nothing is sent), no answer, a failure status, an odd shape or another job's reply.
    pub fn job(
        &self,
        transport: &mut impl ComfyTransport,
        remote_job_id: &str,
    ) -> Result<VisionJobView, ClientError> {
        if !is_vision_remote_id(remote_job_id) {
            return Err(ClientError::new("That is not a vision job id."));
        }
        let path = format!("/v1/jobs/{remote_job_id}");
        let answer = self.json(transport, &path, None, self.timeouts.job)?;
        let view = parse_vision_job(&answer)
            .ok_or_else(|| ClientError::new("the job status was not in the expected shape."))?;
        if view.id != remote_job_id {
            return Err(ClientError::new("the service answered about another job."));
        }
        Ok(view)
    }

    /// Download an artifact: a PNG of exactly `width` x `height`.
    ///
    /// # Errors
    ///
    /// Not an artifact id (nothing is sent), no answer, a failure status, or not that PNG.
    pub fn artifact(
        &self,
        transport: &mut impl ComfyTransport,
        id: &str,
        width: u32,
        height: u32,
    ) -> Result<Vec<u8>, ClientError> {
        if !is_vision_remote_id(id) {
            return Err(ClientError::new("That is not a vision artifact id."));
        }
        let url = format!("{}/v1/artifacts/{id}", self.base);
        let call = Call {
            method: ComfyMethod::Get,
            url: &url,
            content_type: None,
            body: ComfyBody::None,
            timeout_ms: self.timeouts.artifact,
            max_bytes: VISION_MAX_ARTIFACT_BYTES,
        };
        let reply = send(transport, &call).map_err(|why| {
            ClientError::new(match why {
                Unanswered::Nothing => format!(
                    "{} did not answer the artifact download.",
                    shown(&self.base)
                ),
                Unanswered::TooBig => "That artifact is over the download limit.".to_string(),
            })
        })?;
        if !(200..300).contains(&reply.status) {
            return Err(ClientError {
                error: format!(
                    "the vision service answered {} for that artifact.",
                    reply.status
                ),
                status: Some(reply.status),
            });
        }
        let info =
            png_info(&reply.body).ok_or_else(|| ClientError::new("That artifact is not a PNG."))?;
        if info.width != width || info.height != height {
            let (w, h) = (info.width, info.height);
            return Err(ClientError::new(format!(
                "That artifact is {w}x{h}, expected {width}x{height}."
            )));
        }
        Ok(reply.body)
    }
}
