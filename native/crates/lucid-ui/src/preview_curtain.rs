// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The loading curtain in front of auto previews: the paint-look parser, the pixel check and the verdict.
//!
//! Port of `desktop/renderer/preview_curtain.ts` (P-PREVIEW-CURTAIN.1, ADR-0621). Pure: the view owns the
//! hidden probe frame. The chip half of that file is in [`crate::preview_chip`].

#![expect(clippy::todo, unused_variables, reason = "packet skeleton")]

use serde_json::Value;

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
    todo!()
}

/// The paint-look command handed to the in-frame bridge.
pub fn paint_command() -> Value {
    todo!()
}

/// Classifies one canvas readback.
pub fn canvas_verdict(c: &CanvasSample) -> CanvasRead {
    todo!()
}

/// Does this canvas show something?
pub fn canvas_shows(c: &CanvasSample, page_errors: f64) -> bool {
    todo!()
}

/// Is there anything on this page worth looking at?
pub fn paint_contentful(p: &PaintStats) -> bool {
    todo!()
}

/// Only a served HTML document carries the bridge.
pub fn paint_applies(kind: Option<&str>) -> bool {
    todo!()
}

/// Ask the engine again?
pub fn should_reprobe(p: &CurtainProbe, attempt: u32) -> bool {
    todo!()
}

/// The decision.
pub fn classify_curtain(i: &CurtainInput<'_>) -> CurtainDecision {
    todo!()
}

/// The chip thumbnail, only from a canvas that shows content; empty otherwise.
pub fn thumb_for(p: Option<&PaintStats>) -> &str {
    todo!()
}
