// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/creator_blender.ts` (CREATOR-3, ADR-0287): the seam that runs one Blender render.
//!
//! Every refusal happens before the spawn: a bad argv, a missing file, an unapproved `--python`, and a
//! refused or absent admission. The caller supplies the process ([`BlenderSpawn`]); nothing here builds a
//! command line or a shell.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::blender_cli::{
    BlenderOutcome, BlenderRenderInput, blender_render_argv, classify_blender_output,
};
use crate::creator_jobs::{
    CreateJobInput, CreatorJobKind, JobAdmissionSnapshot, JobIo, JobOutcome, create_job,
    finish_job, start_job,
};
use crate::creator_monitor::CreatorJobNeed;
use crate::jsutil::slice_utf16;

const DEFAULT_TIMEOUT_MS: u64 = 1_800_000;
/// A day.
const MAX_TIMEOUT_MS: f64 = 86_400_000.0;
const MAX_LABEL_CHARS: usize = 120;

/// What a finished child reported. `Debug` shows the output's length only.
#[derive(Clone, PartialEq, Eq)]
pub struct SpawnResult {
    /// Exit code, `None` when killed.
    pub code: Option<i64>,
    /// Standard output.
    pub stdout: String,
    /// Standard error.
    pub stderr: String,
}

impl fmt::Debug for SpawnResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SpawnResult")
            .field("code", &self.code)
            .field("stdout_bytes", &self.stdout.len())
            .field("stderr_bytes", &self.stderr.len())
            .finish()
    }
}

/// How to run the argv.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpawnOptions<'a> {
    /// Working directory.
    pub cwd: Option<&'a str>,
    /// Kill the child after this long.
    pub timeout_ms: u64,
}

/// Runs the argv. The implementor owns the process, the kill on timeout and the bound on captured output.
pub trait BlenderSpawn {
    /// Run `argv[0]` with the rest as arguments, without a shell.
    ///
    /// # Errors
    ///
    /// Why the process did not run.
    fn spawn(&mut self, argv: &[String], opts: &SpawnOptions<'_>) -> Result<SpawnResult, String>;
}

/// The seams a render needs.
pub struct BlenderDeps<'a, S: BlenderSpawn, J: JobIo> {
    /// The process.
    pub spawn: &'a mut S,
    /// The job ledger.
    pub job_io: &'a mut J,
    /// Whether a path exists.
    pub exists: &'a dyn Fn(&str) -> bool,
    /// Epoch ms.
    pub now: &'a dyn Fn() -> i64,
}

impl<S: BlenderSpawn, J: JobIo> fmt::Debug for BlenderDeps<'_, S, J> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BlenderDeps").finish_non_exhaustive()
    }
}

/// One render request.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BlenderRunInput {
    /// What to render.
    #[serde(flatten)]
    pub render: BlenderRenderInput,
    /// The governor's verdict. `None` means nobody asked, which is a refusal. The engine sets it: a request
    /// body cannot.
    #[serde(skip)]
    pub admission: Option<JobAdmissionSnapshot>,
    /// The line shown in the job list.
    pub label: Option<String>,
    /// Kill after this long.
    pub timeout_ms: Option<f64>,
    /// Working directory.
    pub cwd: Option<String>,
    /// The user's `--python` passed the exec-approval gate.
    pub approved: bool,
    /// VRAM the caller measured for this render. `None` is unknown, not zero.
    #[serde(rename = "vramMB")]
    pub vram_mb: Option<f64>,
}

/// Where a run stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum BlenderStage {
    /// The argv was refused.
    Argv,
    /// No executable.
    MissingExe,
    /// No `.blend` file.
    MissingBlend,
    /// The user's script is not approved.
    Approval,
    /// The governor refused or was not asked.
    Admission,
    /// The process did not run.
    Spawn,
    /// Blender's report was a failure.
    Classify,
    /// Rendered.
    Done,
}

/// What [`run_blender_render`] returns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BlenderRunResult {
    /// Rendered.
    pub ok: bool,
    /// Why not.
    pub error: String,
    /// Empty when refused before a job was written.
    pub job_id: String,
    /// What was or would have been spawned.
    pub argv: Vec<String>,
    /// The classification, when Blender ran.
    pub outcome: Option<BlenderOutcome>,
    /// Where it stopped.
    pub stage: BlenderStage,
    /// What ran, in words.
    pub note: String,
}

/// What to ask the governor for. Cycles, EEVEE and an unpinned engine declare the GPU; Workbench does not.
pub fn blender_job_need(input: &BlenderRunInput) -> CreatorJobNeed {
    let label = match &input.label {
        Some(label) => slice_utf16(label, MAX_LABEL_CHARS),
        None => slice_utf16(
            &format!("Blender render of {}", input.render.blend),
            MAX_LABEL_CHARS,
        ),
    };
    CreatorJobNeed {
        label,
        gpu: input.render.engine.as_deref() != Some("BLENDER_WORKBENCH"),
        vram_mb: input.vram_mb.filter(|v| v.is_finite() && *v > 0.0),
    }
}

/// A nonsense timeout falls back to the default.
fn timeout_ms(asked: Option<f64>) -> u64 {
    asked
        .filter(|t| t.is_finite() && *t > 0.0)
        .map_or(DEFAULT_TIMEOUT_MS, |t| {
            #[expect(
                clippy::as_conversions,
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "positive, truncated and at most a day"
            )]
            let ms = t.trunc().min(MAX_TIMEOUT_MS) as u64;
            ms
        })
}

/// The two files by name, then the user's Python, which needs exec approval because Blender executes it.
fn preflight(
    exists: &dyn Fn(&str) -> bool,
    input: &BlenderRunInput,
) -> Option<(BlenderStage, String)> {
    let BlenderRenderInput {
        exe,
        blend,
        python_script,
        ..
    } = &input.render;
    if !exists(exe) {
        let error = format!(
            "The Blender executable is not there: {exe}. Point Creator at an installed Blender, then try again."
        );
        Some((BlenderStage::MissingExe, error))
    } else if !exists(blend) {
        let error = format!("That .blend file is not there: {blend}. Nothing was started.");
        Some((BlenderStage::MissingBlend, error))
    } else if let Some(script) = python_script.as_deref().filter(|_| !input.approved) {
        let error = format!(
            "{script} is the user's own code and Blender would execute it. That needs exec approval first: LUCID adds no Blender script of its own and never runs the user's silently."
        );
        Some((BlenderStage::Approval, error))
    } else {
        None
    }
}

/// Run one background render: build the argv, check both files, gate the user's Python, gate on the
/// governor, spawn, classify, and settle the job.
pub fn run_blender_render<S: BlenderSpawn, J: JobIo>(
    deps: &mut BlenderDeps<'_, S, J>,
    base: &str,
    input: &BlenderRunInput,
) -> BlenderRunResult {
    let mut result = BlenderRunResult {
        ok: false,
        error: String::new(),
        job_id: String::new(),
        argv: Vec::new(),
        outcome: None,
        stage: BlenderStage::Argv,
        note: String::new(),
    };
    let built = match blender_render_argv(&input.render) {
        Ok(built) => built,
        Err(error) => {
            result.error = error;
            return result;
        }
    };
    result.argv = built.argv;
    result.note = built.note;
    let refuse = |mut result: BlenderRunResult, stage, error: String| {
        result.stage = stage;
        result.error = error;
        result
    };

    if let Some((stage, error)) = preflight(deps.exists, input) {
        return refuse(result, stage, error);
    }
    let Some(admission) = &input.admission else {
        let error =
            "That render did not consult the resource governor, so it was not started.".to_string();
        return refuse(result, BlenderStage::Admission, error);
    };
    // The ledger records the label the governor was asked about.
    let job = create_job(
        deps.job_io,
        base,
        &CreateJobInput {
            kind: CreatorJobKind::Render,
            label: blender_job_need(input).label,
            provider: Some("blender".to_string()),
            admission: Some(admission.clone()),
        },
    );
    result.job_id.clone_from(&job.id);
    if !admission.ok {
        return refuse(result, BlenderStage::Admission, admission.reason.clone());
    }
    start_job(deps.job_io, base, &job.id, Some(admission));

    let opts = SpawnOptions {
        cwd: input.cwd.as_deref(),
        timeout_ms: timeout_ms(input.timeout_ms),
    };
    let started_at = (deps.now)();
    let out = match deps.spawn.spawn(&result.argv, &opts) {
        Ok(out) => out,
        Err(crash) => {
            let error = if crash.is_empty() {
                "The Blender runner returned nothing, so nothing is known about this render."
                    .to_string()
            } else {
                format!("Blender did not run: {crash}")
            };
            finish_job(deps.job_io, base, &job.id, JobOutcome::Failed, &error);
            return refuse(result, BlenderStage::Spawn, error);
        }
    };

    let outcome = classify_blender_output(out.code, &out.stdout, &out.stderr);
    if !outcome.ok {
        let error = if outcome.failing_line.is_empty() {
            outcome.reason.clone()
        } else {
            format!("{} Blender said: {}", outcome.reason, outcome.failing_line)
        };
        finish_job(deps.job_io, base, &job.id, JobOutcome::Failed, &error);
        result.outcome = Some(outcome);
        return refuse(result, BlenderStage::Classify, error);
    }
    finish_job(deps.job_io, base, &job.id, JobOutcome::Done, "");
    let elapsed = (deps.now)().saturating_sub(started_at).max(0);
    // What Blender reported, not a directory listing LUCID took.
    result.note = format!(
        "{} {} The run took {elapsed}ms, and the saved paths are Blender's own report.",
        result.note, outcome.reason
    );
    result.ok = true;
    result.stage = BlenderStage::Done;
    result.outcome = Some(outcome);
    result
}
