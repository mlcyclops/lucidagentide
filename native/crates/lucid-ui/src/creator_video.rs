// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Studio Video pane's decisions: why a button is disabled, and what a settled `OpenFilm` job means.
//!
//! Port of the pure half of `desktop/renderer/creator_video.ts`. Every `OpenFilm` verdict string is untrusted
//! film text and stays plain text.

#![expect(clippy::todo, unused_variables, reason = "packet skeleton")]

use lucid_api::creator::{OpenfilmJobView, OpenfilmLookVerdictView};

/// One dgx-avatar endpoint of the dropdown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndpointChoice {
    /// Endpoint id.
    pub id: String,
    /// The CUI lockdown's reason when it refuses this endpoint.
    pub refused: Option<String>,
}

/// The avatar form as the gate reads it.
#[derive(Debug, Clone, Copy)]
pub struct AvatarForm<'a> {
    /// The running action's text; empty when idle.
    pub busy: &'a str,
    /// The declared endpoints.
    pub endpoints: &'a [EndpointChoice],
    /// The picked endpoint.
    pub endpoint_id: &'a str,
    /// The picked template.
    pub template_path: &'a str,
    /// What the avatar says.
    pub text: &'a str,
    /// The picked voice.
    pub voice: &'a str,
}

/// Why the avatar Render button is disabled; `None` when it may be pressed.
pub fn video_render_block(form: &AvatarForm<'_>) -> Option<String> {
    todo!()
}

/// Why the `HyperFrames` Render button is disabled; `None` when it may be pressed.
pub fn hyperframes_render_block(refused: Option<&str>, project_dir: &str) -> Option<String> {
    todo!()
}

/// Which `OpenFilm` button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum OpenfilmAction {
    /// Contact sheet and checks.
    Look,
    /// The video.
    Render,
}

/// Why an `OpenFilm` button is disabled; `None` when it may be pressed. `fps` is what the number field holds.
pub fn openfilm_block(
    refused: Option<&str>,
    project_dir: &str,
    fps: f64,
    action: OpenfilmAction,
) -> Option<String> {
    todo!()
}

/// The color of a status line or card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Tone {
    /// No color.
    Plain,
    /// Success.
    Ok,
    /// Failure.
    Error,
}

/// What an `OpenFilm` job means for the pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenfilmOutcome {
    /// False while queued or running.
    pub settled: bool,
    /// The status line.
    pub status: String,
    /// Its color.
    pub tone: Tone,
    /// The look verdict to show.
    pub look: Option<OpenfilmLookVerdictView>,
    /// The video to play.
    pub artifact_id: Option<String>,
}

/// The pane state for a polled job.
pub fn openfilm_job_outcome(job: &OpenfilmJobView) -> OpenfilmOutcome {
    todo!()
}

/// The style of one verdict line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum LookLineKind {
    /// A film error.
    Error,
    /// A warning.
    Warning,
    /// A passed check.
    Passed,
    /// A note.
    Note,
}

/// The verdict card's headline and its lines in paint order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LookCard {
    /// `Look passed` / `Look found errors`, then the head.
    pub verdict: String,
    /// Errors, warnings, passed checks, notes.
    pub lines: Vec<(LookLineKind, String)>,
}

/// The verdict card of a look.
pub fn look_card(look: &OpenfilmLookVerdictView) -> LookCard {
    todo!()
}

/// The color of the avatar job card for a job state.
pub fn avatar_job_tone(state: &str) -> Tone {
    todo!()
}
