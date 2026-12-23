// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/creator_dgx_avatar.ts`: the HTTP client for the platform's avatar service.
//!
//! The service runs on a DGX box and is reached through an SSH forward, so only the declared base URL is
//! dialled. Every call has a timeout and a size limit, every answer is shape-checked before anything reads
//! it, and every remote string is bounded untrusted text. Nothing here decides whether to call: the CUI gate
//! and the job ledger are the caller's.

use std::fmt;

use lucid_policy::creator_registry::CreatorCapabilityId;
use serde::Serialize;
use serde_json::Value;

use crate::creator_image::{
    ComfyBody, ComfyMethod, ComfyTransport, FormPart, MAX_JSON_BYTES, MAX_MEDIA_BYTES,
    encode_uri_component,
};
use crate::dgx_client::{
    Call, ClientError, MAX_REMOTE_TEXT, base_url, bounded, finite, has_control, json, send, shown,
};
use crate::jsutil::{js_trim, ser_num, ser_opt_num, slice_utf16, utf16_len};

/// What renders the face.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum AvatarEngine {
    /// `MuseTalk`.
    Musetalk,
    /// `EchoMimic`.
    Echomimic,
}

impl AvatarEngine {
    /// Every engine.
    pub const ALL: [Self; 2] = [Self::Musetalk, Self::Echomimic];

    /// The wire name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Musetalk => "musetalk",
            Self::Echomimic => "echomimic",
        }
    }
}

/// Which video of a job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum AvatarVariant {
    /// The talking head.
    Avatar,
    /// With titles and captions.
    Composed,
}

impl AvatarVariant {
    /// The wire name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Avatar => "avatar",
            Self::Composed => "composed",
        }
    }
}

/// Whether a part of the service is ready.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AvatarReadiness {
    /// Ready.
    pub ready: bool,
    /// The service's reason.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Each engine's readiness.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AvatarEngines {
    /// `MuseTalk`.
    pub musetalk: AvatarReadiness,
    /// `EchoMimic`.
    pub echomimic: AvatarReadiness,
}

/// A checked `/health` reply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AvatarHealth {
    /// Always `true`.
    pub ok: bool,
    /// Always `dgx-avatar`.
    pub service: &'static str,
    /// Its version.
    pub version: String,
    /// The render engines.
    pub engines: AvatarEngines,
    /// The title and caption compose.
    pub compose: AvatarReadiness,
}

/// A template clip on the box.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AvatarTemplate {
    /// Its path on the box.
    pub path: String,
    /// Display name.
    pub name: String,
    /// Its size.
    #[serde(serialize_with = "ser_num")]
    pub size_bytes: f64,
}

/// The templates and the folders they are read from.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AvatarTemplates {
    /// At most 500.
    pub templates: Vec<AvatarTemplate>,
    /// At most 100.
    pub folders: Vec<String>,
}

/// Where a job is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum AvatarJobState {
    /// Waiting.
    Queued,
    /// Rendering.
    Running,
    /// Finished.
    Done,
    /// Failed.
    Failed,
    /// Cancelled.
    Cancelled,
}

/// What a job is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum AvatarStage {
    /// The face.
    Render,
    /// Titles and captions.
    Compose,
    /// Nothing left.
    Done,
}

/// Which videos a job has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct AvatarOutputs {
    /// The talking head.
    pub avatar: bool,
    /// The composed one.
    pub composed: bool,
}

/// A checked job status.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AvatarJobStatus {
    /// The service's job id.
    pub id: String,
    /// Where it is.
    pub state: AvatarJobState,
    /// What it is doing.
    pub stage: AvatarStage,
    /// The service's line.
    pub message: String,
    /// Why it failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Render time.
    #[serde(
        serialize_with = "ser_opt_num",
        skip_serializing_if = "Option::is_none"
    )]
    pub render_ms: Option<f64>,
    /// Compose time.
    #[serde(
        serialize_with = "ser_opt_num",
        skip_serializing_if = "Option::is_none"
    )]
    pub compose_ms: Option<f64>,
    /// Which videos exist.
    pub outputs: AvatarOutputs,
}

/// Render settings; absent ones are the service's defaults. `Debug` shows no prompt.
#[derive(Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AvatarTuning {
    /// `MuseTalk`'s margin below the face.
    #[serde(
        serialize_with = "ser_opt_num",
        skip_serializing_if = "Option::is_none"
    )]
    pub extra_margin: Option<f64>,
    /// Left cheek width.
    #[serde(
        serialize_with = "ser_opt_num",
        skip_serializing_if = "Option::is_none"
    )]
    pub left_cheek_width: Option<f64>,
    /// Right cheek width.
    #[serde(
        serialize_with = "ser_opt_num",
        skip_serializing_if = "Option::is_none"
    )]
    pub right_cheek_width: Option<f64>,
    /// Diffusion steps.
    #[serde(
        serialize_with = "ser_opt_num",
        skip_serializing_if = "Option::is_none"
    )]
    pub steps: Option<f64>,
    /// Guidance.
    #[serde(
        serialize_with = "ser_opt_num",
        skip_serializing_if = "Option::is_none"
    )]
    pub guidance_scale: Option<f64>,
    /// Audio guidance.
    #[serde(
        serialize_with = "ser_opt_num",
        skip_serializing_if = "Option::is_none"
    )]
    pub audio_guidance_scale: Option<f64>,
    /// Face parsing mode.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parsing_mode: Option<String>,
    /// Prompt.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
}

/// Titles and captions to compose on the box. `Debug` shows no text.
#[derive(Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AvatarCompose {
    /// Title.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Subtitle.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    /// Captions.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caption_text: Option<String>,
}

impl fmt::Debug for AvatarTuning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AvatarTuning")
            .field("steps", &self.steps)
            .field("prompt_bytes", &self.prompt.as_ref().map(String::len))
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for AvatarCompose {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AvatarCompose")
            .field(
                "caption_bytes",
                &self.caption_text.as_ref().map(String::len),
            )
            .finish_non_exhaustive()
    }
}

/// The `spec` field of a render.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AvatarJobSpec {
    /// Which engine.
    pub engine: AvatarEngine,
    /// The template clip on the box.
    pub template_path: String,
    /// Render settings.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tuning: Option<AvatarTuning>,
    /// Titles and captions.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compose: Option<AvatarCompose>,
}

fn readiness(value: &Value) -> AvatarReadiness {
    if !(value.is_object() || value.is_array()) {
        return AvatarReadiness {
            ready: false,
            detail: Some("not reported".to_string()),
        };
    }
    let detail = bounded(&value["detail"], MAX_REMOTE_TEXT);
    AvatarReadiness {
        ready: value["ready"] == true,
        detail: (!detail.is_empty()).then_some(detail),
    }
}

/// Shape-check a `/health` reply. Anything that is not the avatar service is `None`, never a guess.
pub fn parse_avatar_health(raw: &Value) -> Option<AvatarHealth> {
    if raw["ok"] != true || raw["service"] != "dgx-avatar" {
        return None;
    }
    Some(AvatarHealth {
        ok: true,
        service: "dgx-avatar",
        version: bounded(&raw["version"], 40),
        engines: AvatarEngines {
            musetalk: readiness(&raw["engines"]["musetalk"]),
            echomimic: readiness(&raw["engines"]["echomimic"]),
        },
        compose: readiness(&raw["compose"]),
    })
}

/// What a health reply proves.
pub fn avatar_health_capabilities(health: &AvatarHealth) -> Vec<CreatorCapabilityId> {
    let mut out = Vec::new();
    if health.engines.musetalk.ready || health.engines.echomimic.ready {
        out.push(CreatorCapabilityId::AvatarVideo);
    }
    if health.compose.ready {
        out.push(CreatorCapabilityId::VideoCompose);
    }
    out
}

/// Shape-check the template list.
pub fn parse_avatar_templates(raw: &Value) -> Option<AvatarTemplates> {
    let templates = raw["templates"]
        .as_array()?
        .iter()
        .take(500)
        .filter_map(|t| {
            let path = t["path"]
                .as_str()
                .filter(|p| !p.is_empty() && !has_control(p))?;
            let name = bounded(&t["name"], 120);
            Some(AvatarTemplate {
                path: slice_utf16(path, 500),
                name: if name.is_empty() {
                    slice_utf16(path, 120)
                } else {
                    name
                },
                size_bytes: finite(&t["sizeBytes"]).unwrap_or(0.0),
            })
        })
        .collect();
    let folders = raw["folders"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|f| !has_control(f))
        .take(100)
        .map(|f| slice_utf16(f, 500))
        .collect();
    Some(AvatarTemplates { templates, folders })
}

/// Shape-check a job status.
pub fn parse_avatar_job(raw: &Value) -> Option<AvatarJobStatus> {
    let id = raw["id"].as_str()?;
    let state = match raw["state"].as_str()? {
        "queued" => AvatarJobState::Queued,
        "running" => AvatarJobState::Running,
        "done" => AvatarJobState::Done,
        "failed" => AvatarJobState::Failed,
        "cancelled" => AvatarJobState::Cancelled,
        _ => return None,
    };
    let doing = match raw["stage"].as_str() {
        Some("compose") => AvatarStage::Compose,
        Some("done") => AvatarStage::Done,
        _ => AvatarStage::Render,
    };
    let error = bounded(&raw["error"], MAX_REMOTE_TEXT);
    Some(AvatarJobStatus {
        id: slice_utf16(id, 80),
        state,
        stage: doing,
        message: bounded(&raw["message"], MAX_REMOTE_TEXT),
        error: (!error.is_empty()).then_some(error),
        render_ms: finite(&raw["renderMs"]),
        compose_ms: finite(&raw["composeMs"]),
        outputs: AvatarOutputs {
            avatar: raw["outputs"]["avatar"] == true,
            composed: raw["outputs"]["composed"] == true,
        },
    })
}

/// A setting that may be left out or `null`, else must be an object.
fn settings<'a>(input: &'a Value, key: &str) -> Result<Option<&'a Value>, String> {
    match input.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) if v.is_object() => Ok(Some(v)),
        Some(_) => Err(format!("{key} must be an object.")),
    }
}

fn tuning(t: &Value) -> Result<AvatarTuning, String> {
    let number = |key: &str| match t.get(key) {
        None => Ok(None),
        Some(v) => finite(v)
            .map(Some)
            .ok_or_else(|| format!("tuning.{key} must be a number.")),
    };
    let mut out = AvatarTuning {
        extra_margin: number("extraMargin")?,
        left_cheek_width: number("leftCheekWidth")?,
        right_cheek_width: number("rightCheekWidth")?,
        steps: number("steps")?,
        guidance_scale: number("guidanceScale")?,
        audio_guidance_scale: number("audioGuidanceScale")?,
        ..AvatarTuning::default()
    };
    if let Some(mode) = t.get("parsingMode") {
        let mode = mode
            .as_str()
            .filter(|m| !has_control(m))
            .ok_or("tuning.parsingMode must be plain text.")?;
        out.parsing_mode = Some(slice_utf16(mode, 40));
    }
    if let Some(prompt) = t.get("prompt") {
        let prompt = prompt.as_str().ok_or("tuning.prompt must be text.")?;
        out.prompt = Some(slice_utf16(prompt, 2000));
    }
    Ok(out)
}

/// Check a caller's render request. An unknown engine, a missing or odd template path or a setting of the
/// wrong type refuses the whole request.
///
/// # Errors
///
/// What is wrong.
pub fn build_avatar_spec(input: &Value) -> Result<AvatarJobSpec, String> {
    let engine = AvatarEngine::ALL
        .into_iter()
        .find(|e| input["engine"] == e.as_str())
        .ok_or("engine must be musetalk or echomimic.")?;
    let path = input["templatePath"]
        .as_str()
        .filter(|p| !js_trim(p).is_empty())
        .ok_or("Pick a template clip on the box (templatePath).")?;
    if has_control(path) || utf16_len(path) > 500 {
        return Err("That template path carries control characters or is too long.".to_string());
    }
    let tuning = settings(input, "tuning")?
        .map(tuning)
        .transpose()?
        .filter(|t| *t != AvatarTuning::default());
    let compose = settings(input, "compose")?
        .map(|c| {
            let line = |key: &str, max| {
                c[key]
                    .as_str()
                    .map(js_trim)
                    .filter(|s| !s.is_empty())
                    .map(|s| slice_utf16(s, max))
            };
            AvatarCompose {
                title: line("title", 200),
                subtitle: line("subtitle", 200),
                caption_text: line("captionText", 8000),
            }
        })
        .filter(|c| *c != AvatarCompose::default());
    Ok(AvatarJobSpec {
        engine,
        template_path: js_trim(path).to_string(),
        tuning,
        compose,
    })
}

/// Per call budgets in ms.
#[derive(Debug, Clone, Copy)]
pub struct AvatarTimeouts {
    /// `/health`.
    pub health: u64,
    /// The template list.
    pub templates: u64,
    /// The upload.
    pub submit: u64,
    /// A status or a cancel.
    pub job: u64,
    /// The video download.
    pub video: u64,
}

impl Default for AvatarTimeouts {
    fn default() -> Self {
        Self {
            health: 8_000,
            templates: 15_000,
            submit: 120_000,
            job: 15_000,
            video: 300_000,
        }
    }
}

/// A downloaded video. `Debug` shows the size only.
#[derive(Clone, PartialEq, Eq)]
pub struct AvatarVideo {
    /// The MP4.
    pub bytes: Vec<u8>,
}

impl AvatarVideo {
    /// The contract pins it.
    pub const MIME: &'static str = "video/mp4";
}

impl fmt::Debug for AvatarVideo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AvatarVideo")
            .field("bytes", &self.bytes.len())
            .finish()
    }
}

/// The client. A dead box is an error value. `Debug` hides the address.
pub struct DgxAvatarClient {
    base: String,
    timeouts: AvatarTimeouts,
}

impl fmt::Debug for DgxAvatarClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DgxAvatarClient")
            .field("timeouts", &self.timeouts)
            .finish_non_exhaustive()
    }
}

/// A job id as one path segment. `.` and `..` would climb.
fn segment(id: &str) -> Result<String, ClientError> {
    if matches!(id, "" | "." | "..") {
        return Err(ClientError::new("That is not an avatar job id."));
    }
    Ok(encode_uri_component(id))
}

impl DgxAvatarClient {
    /// A client for the declared `url`.
    pub fn new(url: &str, timeouts: AvatarTimeouts) -> Self {
        Self {
            base: base_url(url),
            timeouts,
        }
    }

    fn call(
        &self,
        transport: &mut impl ComfyTransport,
        method: ComfyMethod,
        path: &str,
        body: ComfyBody<'_>,
        timeout_ms: u64,
    ) -> Result<Value, ClientError> {
        let url = format!("{}{path}", self.base);
        let call = Call {
            method,
            url: &url,
            content_type: None,
            body,
            timeout_ms,
            max_bytes: MAX_JSON_BYTES,
        };
        json(transport, &call, "avatar", &self.base)
    }

    fn get(
        &self,
        transport: &mut impl ComfyTransport,
        path: &str,
        timeout_ms: u64,
    ) -> Result<Value, ClientError> {
        self.call(
            transport,
            ComfyMethod::Get,
            path,
            ComfyBody::None,
            timeout_ms,
        )
    }

    /// `GET /health`.
    ///
    /// # Errors
    ///
    /// No answer, a failure status, or an answer that is not the avatar service's.
    pub fn health(&self, transport: &mut impl ComfyTransport) -> Result<AvatarHealth, ClientError> {
        let body = self.get(transport, "/health", self.timeouts.health)?;
        parse_avatar_health(&body).ok_or_else(|| {
            ClientError::new(format!(
                "{} answered, but not as the dgx-avatar service.",
                shown(&self.base)
            ))
        })
    }

    /// The template clips an engine can use.
    ///
    /// # Errors
    ///
    /// No answer, a failure status or an odd shape.
    pub fn templates(
        &self,
        transport: &mut impl ComfyTransport,
        engine: AvatarEngine,
    ) -> Result<AvatarTemplates, ClientError> {
        let path = format!("/v1/templates?engine={}", engine.as_str());
        let body = self.get(transport, &path, self.timeouts.templates)?;
        parse_avatar_templates(&body)
            .ok_or_else(|| ClientError::new("the template list was not in the expected shape."))
    }

    /// `POST /v1/jobs`: the WAV as `audio` and the spec as `spec`. The answer is the job id.
    ///
    /// # Errors
    ///
    /// No answer, a failure status (409: the single worker is busy) or no usable job id.
    ///
    /// # Panics
    ///
    /// Not in practice: a spec always serializes.
    pub fn submit(
        &self,
        transport: &mut impl ComfyTransport,
        wav: &[u8],
        spec: &AvatarJobSpec,
    ) -> Result<String, ClientError> {
        let spec = serde_json::to_string(spec).expect("a spec serializes");
        let form = [
            FormPart {
                name: "audio",
                file: Some(("speech.wav", "audio/wav")),
                bytes: wav,
            },
            FormPart {
                name: "spec",
                file: None,
                bytes: spec.as_bytes(),
            },
        ];
        let body = self
            .call(
                transport,
                ComfyMethod::Post,
                "/v1/jobs",
                ComfyBody::Form(&form),
                self.timeouts.submit,
            )
            .map_err(|mut e| {
                if e.status == Some(409) {
                    e.error = format!(
                        "The avatar render queue is full (one GPU render at a time). {}",
                        e.error
                    );
                }
                e
            })?;
        body["jobId"]
            .as_str()
            .filter(|id| segment(id).is_ok() && !has_control(id) && utf16_len(id) <= 80)
            .map(str::to_string)
            .ok_or_else(|| {
                ClientError::new(
                    "the avatar service accepted the job but returned no usable job id.",
                )
            })
    }

    /// A job's status.
    ///
    /// Stricter than the original: a reply that names another job is refused.
    ///
    /// # Errors
    ///
    /// No answer, a failure status, an odd shape or another job's reply.
    pub fn job(
        &self,
        transport: &mut impl ComfyTransport,
        id: &str,
    ) -> Result<AvatarJobStatus, ClientError> {
        let path = format!("/v1/jobs/{}", segment(id)?);
        let body = self.get(transport, &path, self.timeouts.job)?;
        // Compared as sent: the parsed id is cut.
        if body["id"].as_str().is_some_and(|other| other != id) {
            return Err(ClientError::new("the service answered about another job."));
        }
        parse_avatar_job(&body)
            .ok_or_else(|| ClientError::new("the job status was not in the expected shape."))
    }

    /// Ask for a cancel. The answer is whether the service said it did.
    ///
    /// # Errors
    ///
    /// No answer or a failure status.
    pub fn cancel(
        &self,
        transport: &mut impl ComfyTransport,
        id: &str,
    ) -> Result<bool, ClientError> {
        let path = format!("/v1/jobs/{}/cancel", segment(id)?);
        let body = self.call(
            transport,
            ComfyMethod::Post,
            &path,
            ComfyBody::None,
            self.timeouts.job,
        )?;
        Ok(body["ok"] == true)
    }

    /// Download a job's video.
    ///
    /// # Errors
    ///
    /// No answer, a failure status or an empty file.
    pub fn video(
        &self,
        transport: &mut impl ComfyTransport,
        id: &str,
        variant: AvatarVariant,
    ) -> Result<AvatarVideo, ClientError> {
        let variant = variant.as_str();
        let url = format!(
            "{}/v1/jobs/{}/video?variant={variant}",
            self.base,
            segment(id)?
        );
        let call = Call {
            method: ComfyMethod::Get,
            url: &url,
            content_type: None,
            body: ComfyBody::None,
            timeout_ms: self.timeouts.video,
            max_bytes: MAX_MEDIA_BYTES,
        };
        let reply = send(transport, &call).map_err(|_| {
            ClientError::new(format!(
                "{} did not answer the video download.",
                shown(&self.base)
            ))
        })?;
        if !(200..300).contains(&reply.status) {
            return Err(ClientError {
                error: format!(
                    "the avatar service answered {} for the {variant} video.",
                    reply.status
                ),
                status: Some(reply.status),
            });
        }
        if reply.body.is_empty() {
            return Err(ClientError::new(format!(
                "the {variant} video came back empty."
            )));
        }
        Ok(AvatarVideo { bytes: reply.body })
    }
}
