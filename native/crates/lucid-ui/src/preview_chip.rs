// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The one preview chip: its pending registry, wording, and the small motion and geometry decisions.
//!
//! Port of the second half of `desktop/renderer/preview_curtain.ts` (P-PREVIEW.CHIP1). The Agent Worlds
//! placement functions (`nodeOnStage`, `chipStackAt`, `chipCardAt`) are deferred with that area (ADR-R004).
//! The curtain's verdict is in [`crate::preview_curtain`].

#![expect(
    clippy::todo,
    clippy::needless_pass_by_value,
    unused_variables,
    reason = "packet skeleton"
)]

/// Panel swing-out duration.
pub const SWING_MS: u64 = 380;

/// A chip is preparing or inviting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ChipPhase {
    /// The page loads out of sight.
    Loading,
    /// The page rendered.
    Ready,
}

/// One pending chip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CurtainEntry {
    /// Preview tab: `agent` or `lane:<id>`. One entry per key.
    pub key: String,
    /// The target.
    pub path: String,
    /// File name or host.
    pub label: String,
    /// Loading or ready.
    pub phase: ChipPhase,
    /// Monotone order stamp.
    pub seq: u64,
    /// Page title.
    pub title: Option<String>,
    /// PNG data URL.
    pub thumb: Option<String>,
}

/// What a ready page brings; an empty string is absent.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReadyPage {
    /// Page title.
    pub title: String,
    /// PNG data URL.
    pub thumb: String,
}

/// What the single composer chip shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChipView<'a> {
    /// The entry named on the chip.
    pub head: Option<&'a CurtainEntry>,
    /// Other entries behind it.
    pub more: usize,
    /// Ready entries.
    pub ready: usize,
}

/// One chip's state on any surface.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChipState {
    /// Loading or ready.
    pub phase: ChipPhase,
    /// File name or host.
    pub label: String,
    /// The target.
    pub path: String,
    /// Page title.
    pub title: Option<String>,
    /// PNG data URL.
    pub thumb: Option<String>,
    /// Invitations waiting behind this one.
    pub more: usize,
}

/// What a chip says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChipText {
    /// Kicker line.
    pub k: &'static str,
    /// Name line.
    pub name: String,
    /// Accessible name.
    pub aria: String,
    /// Tooltip title.
    pub tip_title: &'static str,
    /// Tooltip body.
    pub tip_desc: String,
}

/// The performance tier (`perf_tier.ts`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PerfTier {
    /// Weakest.
    Minimal,
    /// Battery saver.
    Reduced,
    /// Default.
    Full,
    /// Above full; reads as full outside Visualize.
    Ultra,
    /// Above ultra; reads as full outside Visualize.
    Cinematic,
}

/// How much the chip and swing animate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CurtainMotion {
    /// Everything.
    Full,
    /// Shimmer only.
    Calm,
    /// Nothing.
    Still,
}

/// The OS reduced-motion preference.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum MotionPreference {
    /// No preference.
    NoPreference,
    /// Reduce motion.
    Reduce,
}

/// A rectangle in client pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    /// Left edge.
    pub left: f64,
    /// Top edge.
    pub top: f64,
    /// Width.
    pub width: f64,
    /// Height.
    pub height: f64,
}

/// Adds or restarts an entry at the front, always `Loading`.
pub fn upsert_curtain(list: &[CurtainEntry], e: CurtainEntry) -> Vec<CurtainEntry> {
    todo!()
}

/// Settles an entry: `Some` keeps it as ready, `None` (blank or error) retires it. A superseded path changes nothing.
pub fn settle_curtain(
    list: &[CurtainEntry],
    key: &str,
    path: &str,
    ready: Option<&ReadyPage>,
) -> Vec<CurtainEntry> {
    todo!()
}

/// Removes a tab's entry.
pub fn drop_curtain(list: &[CurtainEntry], key: &str) -> Vec<CurtainEntry> {
    todo!()
}

/// The newest ready entry, else the newest loading one.
pub fn chip_view(list: &[CurtainEntry]) -> ChipView<'_> {
    todo!()
}

/// The file name (or host) to name a target by.
pub fn curtain_label(path: &str) -> String {
    todo!()
}

/// How many hidden probe frames may run at once.
pub fn probe_concurrency(tier: PerfTier) -> usize {
    todo!()
}

/// Reduced motion first, then the tier.
pub fn curtain_motion(tier: PerfTier, motion: MotionPreference) -> CurtainMotion {
    todo!()
}

/// For a new state `v` of a lane chip hidden while it showed `hidden`: what to paint, and whether the hide holds.
pub fn chip_after_hide(
    hidden: Option<&str>,
    v: Option<ChipState>,
) -> (Option<ChipState>, Option<&str>) {
    todo!()
}

/// Whose chip a tab key feeds.
pub fn chip_target(key: &str) -> Option<&str> {
    todo!()
}

/// The composer chip's state.
pub fn head_chip(list: &[CurtainEntry]) -> Option<ChipState> {
    todo!()
}

/// One wording on every surface.
pub fn chip_text(v: &ChipState) -> ChipText {
    todo!()
}

/// The point of the panel nearest the clicked chip, as `(x, y)` inside the panel.
pub fn swing_origin(chip: Option<Rect>, panel: Rect) -> (f64, f64) {
    todo!()
}
