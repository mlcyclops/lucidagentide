// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Studio Video pane's decisions: why a button is disabled, and what a settled `OpenFilm` job means.
//!
//! Port of the pure half of `desktop/renderer/creator_video.ts`. Every `OpenFilm` verdict string is untrusted
//! film text and stays plain text.

use lucid_api::creator::{
    OpenfilmJobKind, OpenfilmJobState, OpenfilmJobView, OpenfilmLookVerdictView,
};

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

fn cui_refusal(reason: &str) -> String {
    format!("Refused under CUI lockdown: {reason}")
}

/// The gate both project renders share: CUI refusal first, then a missing directory.
fn project_block(refused: Option<&str>, project_dir: &str, missing: &str) -> Option<String> {
    refused
        .map(cui_refusal)
        .or_else(|| project_dir.trim().is_empty().then(|| missing.to_owned()))
}

/// Why the avatar Render button is disabled; `None` when it may be pressed.
pub fn video_render_block(form: &AvatarForm<'_>) -> Option<String> {
    if !form.busy.is_empty() {
        return Some(form.busy.to_owned());
    }
    if form.endpoints.is_empty() {
        return Some(
            "No dgx-avatar endpoint is declared. Import one from the Private AI Platform or connect one under Integrations."
                .to_owned(),
        );
    }
    let Some(endpoint) = form.endpoints.iter().find(|e| e.id == form.endpoint_id) else {
        return Some("Pick a dgx-avatar endpoint.".to_owned());
    };
    if let Some(reason) = &endpoint.refused {
        return Some(cui_refusal(reason));
    }
    let missing = if form.template_path.is_empty() {
        "Pick a template (a portrait video or image on the DGX box)."
    } else if form.text.trim().is_empty() {
        "Write what the avatar should say."
    } else if form.voice.is_empty() {
        "Pick a voice for the dots-tts narration."
    } else {
        return None;
    };
    Some(missing.to_owned())
}

/// Why the `HyperFrames` Render button is disabled; `None` when it may be pressed.
pub fn hyperframes_render_block(refused: Option<&str>, project_dir: &str) -> Option<String> {
    project_block(
        refused,
        project_dir,
        "Enter the HyperFrames project directory (the folder holding index.html).",
    )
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
    project_block(
        refused,
        project_dir,
        "Enter the OpenFilm project directory (the folder holding film.html).",
    )
    .or_else(|| {
        let whole = fps.fract() == 0.0 && (1.0..=240.0).contains(&fps);
        (action == OpenfilmAction::Render && !whole)
            .then(|| "FPS must be a whole number from 1 to 240.".to_owned())
    })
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

/// A settled outcome with only a status line.
fn settled(status: String, tone: Tone) -> OpenfilmOutcome {
    OpenfilmOutcome {
        settled: true,
        status,
        tone,
        look: None,
        artifact_id: None,
    }
}

/// A failed, cancelled or refused job.
fn stopped_outcome(
    what: &str,
    state: &str,
    error: &str,
    look: Option<&OpenfilmLookVerdictView>,
) -> OpenfilmOutcome {
    let reason = if error.is_empty() {
        "no reason given"
    } else {
        error
    };
    OpenfilmOutcome {
        look: look.cloned(),
        ..settled(format!("OpenFilm {what} {state}: {reason}"), Tone::Error)
    }
}

/// A finished job: a render hands over its video, a look its verdict.
fn done_outcome(job: &OpenfilmJobView, look: Option<&OpenfilmLookVerdictView>) -> OpenfilmOutcome {
    if job.kind != OpenfilmJobKind::Look {
        return match job.artifacts.first().filter(|id| !id.is_empty()) {
            Some(id) => OpenfilmOutcome {
                artifact_id: Some(id.clone()),
                ..settled(
                    "OpenFilm render complete; the video is in the Creator library.".to_owned(),
                    Tone::Ok,
                )
            },
            None => settled(
                "OpenFilm render finished but stored no video.".to_owned(),
                Tone::Error,
            ),
        };
    }
    let Some(look) = look else {
        return settled(
            "OpenFilm look finished; the engine restarted since, so the verdict is gone. Run Look again."
                .to_owned(),
            Tone::Error,
        );
    };
    let (status, tone) = if look.ok {
        ("Look passed: the same t drew the same picture.", Tone::Ok)
    } else {
        ("Look found film errors.", Tone::Error)
    };
    OpenfilmOutcome {
        look: Some(look.clone()),
        ..settled(status.to_owned(), tone)
    }
}

/// The pane state for a polled job.
pub fn openfilm_job_outcome(job: &OpenfilmJobView) -> OpenfilmOutcome {
    let (what, look) = match job.kind {
        OpenfilmJobKind::Look => ("look", job.look.as_ref()),
        _ => ("render", None),
    };
    match job.state {
        OpenfilmJobState::Queued | OpenfilmJobState::Running => {
            let state = if job.state == OpenfilmJobState::Queued {
                "queued"
            } else {
                "running"
            };
            OpenfilmOutcome {
                settled: false,
                ..settled(
                    format!("OpenFilm {what} {state} (job {}).", job.job_id),
                    Tone::Plain,
                )
            }
        }
        OpenfilmJobState::Done => done_outcome(job, look),
        OpenfilmJobState::Failed => stopped_outcome(what, "failed", &job.error, look),
        OpenfilmJobState::Cancelled => stopped_outcome(what, "cancelled", &job.error, look),
        OpenfilmJobState::Refused => stopped_outcome(what, "refused", &job.error, look),
        _ => settled(
            format!(
                "OpenFilm {what} job {} is no longer known to the engine.",
                job.job_id
            ),
            Tone::Error,
        ),
    }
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
    let verdict = if look.ok {
        "Look passed"
    } else {
        "Look found errors"
    };
    let verdict = if look.head.is_empty() {
        verdict.to_owned()
    } else {
        format!("{verdict}: {}", look.head)
    };
    let plain = |kind| move |text: &String| (kind, text.clone());
    let lines = (look.errors.iter().map(plain(LookLineKind::Error)))
        .chain(look.warnings.iter().map(plain(LookLineKind::Warning)))
        .chain((look.passed.iter()).map(|p| (LookLineKind::Passed, format!("Passed: {p}"))))
        .chain(look.notes.iter().map(plain(LookLineKind::Note)))
        .collect();
    LookCard { verdict, lines }
}

/// The color of the avatar job card for a job state.
pub fn avatar_job_tone(state: &str) -> Tone {
    match state {
        "done" => Tone::Ok,
        "failed" | "cancelled" | "refused" => Tone::Error,
        _ => Tone::Plain,
    }
}
