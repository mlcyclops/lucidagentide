// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Preview panel's zoom: whole 10% steps, fit-to-content layout and wheel accumulation.
//!
//! Port of `desktop/renderer/preview_zoom.ts`.

#![expect(clippy::todo, dead_code, unused_variables, reason = "packet skeleton")]

/// Zoom floor (1 = 100%).
pub const PREVIEW_ZOOM_MIN: f64 = 0.25;
/// Zoom ceiling.
pub const PREVIEW_ZOOM_MAX: f64 = 4.0;
/// A wheel event at least this large is a mouse notch: one step by itself.
pub const PREVIEW_WHEEL_NOTCH_PX: f64 = 50.0;
/// Smaller deltas add up to this much travel per step.
pub const PREVIEW_WHEEL_STEP_PX: f64 = 100.0;
/// Never lay a document out larger than this.
pub const PREVIEW_CONTENT_MAX_PX: f64 = 8192.0;

/// Step direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ZoomStep {
    /// Zoom in.
    In,
    /// Zoom out.
    Out,
}

/// The "Fit" toggle, or the user's zoom.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum ZoomMode {
    /// Show an oversized document whole.
    Fit,
    /// The picked zoom.
    Manual(f64),
}

/// What the previewed document reported about its own size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PreviewContentSize {
    /// Content width.
    pub w: f64,
    /// Content height.
    pub h: f64,
    /// The document cannot scroll itself.
    pub fixed: bool,
}

/// The frame size and CSS zoom of one preview tab.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PreviewLayout {
    /// Frame width.
    pub stage_w: f64,
    /// Frame height.
    pub stage_h: f64,
    /// Applied zoom.
    pub zoom: f64,
    /// Zoom "Fit" would pick.
    pub fit_zoom: f64,
}

/// Turns wheel travel into whole zoom steps.
#[derive(Clone, Copy, Debug, Default)]
pub struct PreviewWheelSteps {
    acc: f64,
}

impl PreviewWheelSteps {
    /// Feeds wheel pixels (negative zooms in). Returns -1, 0 or 1.
    pub fn feed(&mut self, pixels: f64) -> i8 {
        todo!()
    }
}

/// One 10-point step from `zoom`, clamped to the range.
pub fn step_preview_zoom(zoom: f64, step: ZoomStep) -> f64 {
    todo!()
}

/// The stage size and zoom for the desktop device mode.
pub fn preview_layout(
    viewport_w: f64,
    viewport_h: f64,
    content: Option<PreviewContentSize>,
    mode: ZoomMode,
) -> PreviewLayout {
    todo!()
}
