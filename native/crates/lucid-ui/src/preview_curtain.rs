// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The loading curtain in front of auto previews: the paint-look parser, the pixel check and the verdict.
//!
//! Port of `desktop/renderer/preview_curtain.ts` (P-PREVIEW-CURTAIN.1, ADR-0621). Pure: the view owns the
//! hidden probe frame. The chip half of that file is in [`crate::preview_chip`].

use serde_json::{Value, json};

/// Canvases read per look.
const MAX_CANVASES: usize = 3;
/// The bridge clamps its grid edge to 96.
const MAX_PX: usize = 4 * 96 * 96;
/// Title characters kept.
const MAX_TITLE: usize = 120;
/// Longest thumbnail data URL kept.
const MAX_THUMB: usize = 200_000;
/// Error text of refusals that are final at once, lowercase.
const FINAL_REFUSALS: [&str; 5] = [
    "not approved",
    "not a previewable",
    "too large",
    "not a local",
    "not a loopback",
];

/// Probes asked again for a missing, empty or refusing target.
pub const PROBE_RETRIES: u32 = 5;
/// Pause between those probes.
pub const PROBE_RETRY_MS: u64 = 700;
/// First paint look, after the probe frame's load event.
pub const FIRST_LOOK_MS: u64 = 700;
/// Second and last look.
pub const SECOND_LOOK_MS: u64 = 2200;
/// A paint look unanswered this long counts as no answer.
pub const LOOK_TIMEOUT_MS: u64 = 2500;
/// A probe frame that never fired `load` in this long hung.
pub const LOAD_TIMEOUT_MS: u64 = 9000;
/// Visible characters below this are not content on their own.
pub const MIN_TEXT_CHARS: f64 = 3.0;
/// Boxes, media and canvases smaller than this (CSS px squared) are ignored.
pub const MIN_BOX_PX: u32 = 64;
/// A box covering at least this share of the viewport is background.
pub const FULL_FRAC: f64 = 0.9;
/// Canvas readback grid edge (samples per side).
pub const SAMPLE_EDGE: u32 = 48;
/// A canvas is one solid color when this share of samples sit within [`COLOR_TOL`].
pub const UNIFORM_SHARE: f64 = 0.985;
/// Per-channel tolerance for "the same color".
pub const COLOR_TOL: f64 = 12.0;
/// A solid color whose every channel is at least this is near-white.
pub const NEAR_WHITE: f64 = 240.0;
/// Samples with alpha below this read as transparent.
pub const ALPHA_FLOOR: u8 = 8;
/// Chip thumbnail width.
pub const THUMB_W: u32 = 112;
/// Chip thumbnail height.
pub const THUMB_H: u32 = 70;

/// What the curtain says about a target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CurtainVerdict {
    /// Worth an invitation.
    Ready,
    /// Nothing visible.
    Blank,
    /// Did not resolve, load or run.
    Error,
    /// Ask again later.
    Loading,
}

/// The engine's answer about the target (`/api/preview/probe`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CurtainProbe {
    /// The target exists and may be previewed.
    pub resolves: bool,
    /// `html`, `svg`, `image`, ...
    pub kind: Option<String>,
    /// File or body size, when the engine said.
    pub bytes: Option<u64>,
    /// HTTP status of a loopback target.
    pub status: Option<u16>,
    /// The engine's refusal.
    pub error: Option<String>,
}

/// One canvas read back on a grid.
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasSample {
    /// Canvas width.
    pub w: f64,
    /// Canvas height.
    pub h: f64,
    /// RGBA bytes; `None` when the readback was refused.
    pub px: Option<Vec<u8>>,
}

/// What one in-frame paint look reports.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PaintStats {
    /// Page title, at most 120 characters.
    pub title: String,
    /// Visible text characters.
    pub text_chars: f64,
    /// Loaded images, video, svg, frames, embeds.
    pub media: f64,
    /// Boxes that paint something the background does not.
    pub boxes: f64,
    /// At most three canvases.
    pub canvases: Vec<CanvasSample>,
    /// Captured errors.
    pub errors: f64,
    /// The "stopped early" banner is up.
    pub script_error: bool,
    /// The blocked-remote-references banner is up.
    pub blocked_refs: bool,
    /// PNG data URL of the largest canvas.
    pub thumb: Option<String>,
}

/// What one canvas readback holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PixelVerdict {
    /// A drawn scene.
    Content,
    /// One color.
    Uniform,
    /// Nearly all clear.
    Transparent,
    /// Zero sized.
    Empty,
    /// Readback refused.
    Unreadable,
}

/// The pixel check's result.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CanvasRead {
    /// The class.
    pub verdict: PixelVerdict,
    /// Share of samples behind the class.
    pub share: f64,
    /// The dominant color is near-white.
    pub near_white: bool,
}

/// Everything the verdict is decided from.
#[derive(Clone, Copy, Debug)]
pub struct CurtainInput<'a> {
    /// The engine's probe; `None` while unanswered.
    pub probe: Option<&'a CurtainProbe>,
    /// Latest answered paint look.
    pub paint: Option<&'a PaintStats>,
    /// Looks attempted.
    pub looks: u32,
    /// The probe frame fired `load`.
    pub loaded: bool,
    /// Milliseconds since the gate started.
    pub elapsed_ms: u64,
}

/// A verdict and the one-line reason the dev log records.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CurtainDecision {
    /// The verdict.
    pub verdict: CurtainVerdict,
    /// Why.
    pub reason: String,
}

/// Reads a paint look's answer. It comes from the previewed page, so it is untrusted: a wrong shape is `None`.
pub fn parse_paint(raw: &Value) -> Option<PaintStats> {
    let text_chars = raw.get("textChars")?.as_f64()?;
    let canvases = raw.get("canvases")?.as_array()?;
    let count = |key: &str| clamp(raw.get(key).and_then(Value::as_f64));
    let flag = |key: &str| raw.get(key).and_then(Value::as_bool) == Some(true);
    let text = |key: &str| raw.get(key).and_then(Value::as_str);
    Some(PaintStats {
        title: text("title")
            .unwrap_or_default()
            .chars()
            .take(MAX_TITLE)
            .collect(),
        text_chars: clamp(Some(text_chars)),
        media: count("media"),
        boxes: count("boxes"),
        canvases: canvases
            .iter()
            .take(MAX_CANVASES)
            .map(parse_canvas)
            .collect(),
        errors: count("errors"),
        script_error: flag("scriptError"),
        blocked_refs: flag("blockedRefs"),
        thumb: text("thumb")
            .filter(|t| !t.is_empty() && t.len() <= MAX_THUMB)
            .map(str::to_owned),
    })
}

/// A count from the page: finite and positive, else zero.
fn clamp(v: Option<f64>) -> f64 {
    v.filter(|n| n.is_finite() && *n > 0.0).unwrap_or(0.0)
}

/// One canvas of a look; an oversized or non-byte pixel array is a refused readback.
fn parse_canvas(c: &Value) -> CanvasSample {
    let px = c
        .get("px")
        .and_then(Value::as_array)
        .filter(|a| a.len() <= MAX_PX)
        .and_then(|a| {
            a.iter()
                .map(|v| v.as_u64().and_then(|n| u8::try_from(n).ok()))
                .collect()
        });
    CanvasSample {
        w: clamp(c.get("w").and_then(Value::as_f64)),
        h: clamp(c.get("h").and_then(Value::as_f64)),
        px,
    }
}

/// The paint-look command handed to the in-frame bridge.
pub fn paint_command() -> Value {
    json!({
        "what": "paint",
        "minBoxPx": MIN_BOX_PX,
        "fullFrac": FULL_FRAC,
        "sampleEdge": SAMPLE_EDGE,
        "thumbW": THUMB_W,
        "thumbH": THUMB_H,
    })
}

/// Classifies one canvas readback.
pub fn canvas_verdict(c: &CanvasSample) -> CanvasRead {
    let read = |verdict, share, near_white| CanvasRead {
        verdict,
        share,
        near_white,
    };
    if c.w <= 0.0 || c.h <= 0.0 {
        return read(PixelVerdict::Empty, 1.0, false);
    }
    let Some(px) = &c.px else {
        return read(PixelVerdict::Unreadable, 0.0, false);
    };
    let samples = px.as_chunks::<4>().0;
    if samples.is_empty() {
        return read(PixelVerdict::Empty, 1.0, false);
    }
    let total = samples.iter().fold(0.0, |n, _| n + 1.0);
    let opaque = || samples.iter().filter(|&&[.., a]| a >= ALPHA_FLOOR);
    let mut buckets = [0_u32; 4096];
    let mut clear = total;
    for &sample in opaque() {
        clear -= 1.0;
        if let Some(n) = buckets.get_mut(bucket(sample)) {
            *n += 1;
        }
    }
    if clear / total >= UNIFORM_SHARE {
        return read(PixelVerdict::Transparent, clear / total, false);
    }
    // The mode bucket's mean color, then everything within tolerance of it (a bucket edge cannot split one
    // flat fill in two). A tie goes to the bucket seen first.
    let (mut mode, mut mode_count) = (0, 0);
    for &sample in opaque() {
        let key = bucket(sample);
        let n = buckets.get(key).copied().unwrap_or_default();
        if n > mode_count {
            (mode, mode_count) = (key, n);
        }
    }
    let mut sum = [0.0_f64; 3];
    for &[r, g, b, _] in opaque().filter(|&&s| bucket(s) == mode) {
        for (acc, v) in sum.iter_mut().zip([r, g, b]) {
            *acc += f64::from(v);
        }
    }
    let mean = sum.map(|v| v / f64::from(mode_count));
    let near = opaque()
        .filter(|&&[r, g, b, _]| {
            [r, g, b]
                .iter()
                .zip(mean)
                .all(|(&v, m)| (f64::from(v) - m).abs() <= COLOR_TOL)
        })
        .fold(0.0, |n, _| n + 1.0);
    // Transparent samples show whatever is behind the canvas, a color of their own: a half-clear,
    // half-red canvas shows two colors, not one.
    let share = near / total;
    let verdict = if share >= UNIFORM_SHARE {
        PixelVerdict::Uniform
    } else {
        PixelVerdict::Content
    };
    read(verdict, share, mean.iter().all(|&v| v >= NEAR_WHITE))
}

/// The top four bits of each color channel.
fn bucket([r, g, b, _]: [u8; 4]) -> usize {
    (usize::from(r >> 4) << 8) | (usize::from(g >> 4) << 4) | usize::from(b >> 4)
}

/// Does this canvas show something?
pub fn canvas_shows(c: &CanvasSample, page_errors: f64) -> bool {
    match canvas_verdict(c).verdict {
        PixelVerdict::Content | PixelVerdict::Unreadable => true,
        // A cleared WebGL buffer reads transparent; with an error on the page it is the classic dead page.
        PixelVerdict::Transparent => page_errors == 0.0,
        PixelVerdict::Uniform | PixelVerdict::Empty => false,
    }
}

/// Is there anything on this page worth looking at?
pub fn paint_contentful(p: &PaintStats) -> bool {
    let errors = p.errors + f64::from(u8::from(p.script_error));
    p.text_chars >= MIN_TEXT_CHARS
        || p.media > 0.0
        || p.boxes > 0.0
        || p.canvases.iter().any(|c| canvas_shows(c, errors))
}

/// Only a served HTML document carries the bridge.
pub fn paint_applies(kind: Option<&str>) -> bool {
    kind == Some("html")
}

/// Ask the engine again?
pub fn should_reprobe(p: &CurtainProbe, attempt: u32) -> bool {
    if attempt >= PROBE_RETRIES {
        return false;
    }
    if p.resolves {
        return p.bytes == Some(0);
    }
    let error = p.error.as_deref().unwrap_or_default().to_ascii_lowercase();
    !FINAL_REFUSALS.iter().any(|r| error.contains(r))
}

/// The decision.
pub fn classify_curtain(i: &CurtainInput<'_>) -> CurtainDecision {
    use CurtainVerdict::{Blank, Error, Loading, Ready};
    let say = |verdict, reason: &str| CurtainDecision {
        verdict,
        reason: reason.to_owned(),
    };
    let Some(p) = i.probe else {
        return say(Loading, "waiting for the engine probe");
    };
    if !p.resolves {
        let reason = match (p.error.as_deref(), p.status) {
            (Some(e), _) if !e.is_empty() => e.to_owned(),
            (_, Some(status)) if status != 0 => format!("HTTP {status}"),
            _ => "the target does not resolve".to_owned(),
        };
        return CurtainDecision {
            verdict: Error,
            reason,
        };
    }
    if p.bytes == Some(0) {
        return say(Blank, "the file is empty");
    }
    if !paint_applies(p.kind.as_deref()) {
        let kind = p.kind.as_deref().filter(|k| !k.is_empty());
        return CurtainDecision {
            verdict: Ready,
            reason: format!("{} resolves and is not empty", kind.unwrap_or("target")),
        };
    }
    if !i.loaded {
        return if i.elapsed_ms >= LOAD_TIMEOUT_MS {
            say(Error, "the page never finished loading")
        } else {
            say(Loading, "the page is loading")
        };
    }
    if i.paint.is_some_and(paint_contentful) {
        return say(Ready, "the page painted content");
    }
    if i.looks < 2 {
        return say(
            Loading,
            if i.paint.is_some() {
                "nothing painted yet, looking again"
            } else {
                "waiting for the first look"
            },
        );
    }
    let Some(paint) = i.paint else {
        return say(
            Error,
            "the page never answered (a served error page, or its script hung)",
        );
    };
    if paint.script_error || paint.errors > 0.0 {
        return say(Error, "its script failed and nothing painted");
    }
    if paint.blocked_refs {
        return say(
            Error,
            "the sandbox refused its remote files and nothing painted",
        );
    }
    say(
        Blank,
        "nothing visible: no text, media, painted boxes or drawn canvas",
    )
}

/// The chip thumbnail, only from a canvas that shows content; empty otherwise.
pub fn thumb_for(p: Option<&PaintStats>) -> &str {
    let Some(p) = p else { return "" };
    match (p.thumb.as_deref(), p.canvases.first()) {
        (Some(thumb), Some(first))
            if thumb.starts_with("data:image/png;base64,")
                && canvas_verdict(first).verdict == PixelVerdict::Content =>
        {
            thumb
        }
        _ => "",
    }
}
