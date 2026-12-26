// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `creator` route family of `bridge.ts`: image, editor, creator jobs and artifacts, mixer, avatar, `OpenFilm`, drift, CAD, design sync and vision.

use std::collections::{BTreeMap, HashMap};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{ApiError, Client};

/// One usable image model (`ImageModelOptionView` in `ask_image_card.ts`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ImageModelOptionView {
    /// Model id sent back as `modelId`.
    pub id: String,
    /// Display label.
    pub label: String,
    /// Provider name.
    pub provider: String,
    /// Why this model is offered.
    pub why: String,
    /// The recommended pick.
    pub recommended: bool,
}

/// `GET /api/image/models`'s `data` (`ImageModelsView`): the usable models, or why none may be used.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ImageModelsView {
    /// Usable models.
    pub options: Vec<ImageModelOptionView>,
    /// Why no model may be used (CUI lockdown), when set.
    #[serde(default)]
    pub blocked: Option<String>,
}

/// The image sent to `imageEdit`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageEditInput {
    /// Base64 image bytes.
    pub data: String,
    /// The image's MIME type.
    pub mime_type: String,
}

/// `POST /api/image/edit`'s body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageEditRequest {
    /// The model id from [`ImageModelsView`].
    pub model_id: String,
    /// The edit instruction.
    pub prompt: String,
    /// The source image.
    pub image: ImageEditInput,
}

/// `POST /api/image/edit`'s `data` (`ImageEditView`), told apart by `ok`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
#[non_exhaustive]
pub enum ImageEditView {
    /// The edit ran.
    #[non_exhaustive]
    Done {
        /// Always `true`.
        ok: OkTrue,
        /// The managed edited-image path.
        path: String,
        /// Its MIME type.
        #[serde(rename = "mimeType")]
        mime_type: String,
        /// The model that ran.
        model: String,
        /// Its provider.
        provider: String,
    },
    /// The edit was refused.
    #[non_exhaustive]
    Failed {
        /// Always `false`.
        ok: OkFalse,
        /// Why.
        error: String,
    },
}

/// The literal `true` of a discriminated `ok` field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OkTrue;

/// The literal `false` of a discriminated `ok` field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OkFalse;

impl<'de> Deserialize<'de> for OkTrue {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        if bool::deserialize(d)? {
            Ok(Self)
        } else {
            Err(serde::de::Error::custom("expected ok: true"))
        }
    }
}

impl<'de> Deserialize<'de> for OkFalse {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        if bool::deserialize(d)? {
            Err(serde::de::Error::custom("expected ok: false"))
        } else {
            Ok(Self)
        }
    }
}

/// `POST /api/figma/import`'s `data`. A refusal rides here as `error` (the engine puts it in `data`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct FigmaImport {
    /// The written board path.
    #[serde(default)]
    pub path: Option<String>,
    /// The Figma file's name.
    #[serde(default)]
    pub file_name: Option<String>,
    /// Frames imported.
    #[serde(default)]
    pub frames: Option<u64>,
    /// A design doc exists.
    #[serde(default)]
    pub has_design: Option<bool>,
    /// Why the import failed.
    #[serde(default)]
    pub error: Option<String>,
}

/// `GET /api/design`'s `data`: the workspace design doc.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct DesignDoc {
    /// The doc exists on disk.
    pub exists: bool,
    /// Its path.
    #[serde(default)]
    pub path: Option<String>,
    /// Its file name.
    #[serde(default)]
    pub name: Option<String>,
    /// Its text (empty when missing or unreadable).
    #[serde(default)]
    pub content: Option<String>,
}

/// `POST /api/editor/file`'s `data` (`EditorReadResult`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct EditorReadResult {
    /// The read succeeded.
    pub ok: bool,
    /// Why it failed.
    #[serde(default)]
    pub error: Option<String>,
    /// The resolved path.
    #[serde(default)]
    pub path: Option<String>,
    /// The file text.
    #[serde(default)]
    pub content: Option<String>,
    /// Modification time (ms since epoch).
    #[serde(default)]
    pub mtime: Option<f64>,
    /// Content hash, the next save's `base_sha`.
    #[serde(default)]
    pub sha256: Option<String>,
}

/// `POST /api/editor/save`'s body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorSave {
    /// File path.
    pub path: String,
    /// New text.
    pub content: String,
    /// The hash the edit started from; a mismatch is a conflict.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_sha: Option<String>,
    /// Save despite a conflict.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub overwrite: Option<bool>,
}

/// `POST /api/editor/save`'s `data` (`EditorSaveResult`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct EditorSaveResult {
    /// The save succeeded.
    pub ok: bool,
    /// Why it failed.
    #[serde(default)]
    pub error: Option<String>,
    /// A policy blocked the write.
    #[serde(default)]
    pub blocked: Option<bool>,
    /// The file changed since `base_sha`.
    #[serde(default)]
    pub conflict: Option<bool>,
    /// The block or conflict reason.
    #[serde(default)]
    pub reason: Option<String>,
    /// The written path.
    #[serde(default)]
    pub path: Option<String>,
    /// New modification time (ms since epoch).
    #[serde(default)]
    pub mtime: Option<f64>,
    /// New content hash.
    #[serde(default)]
    pub sha256: Option<String>,
    /// The on-disk hash at a conflict.
    #[serde(default)]
    pub current_sha: Option<String>,
}

/// `encodeURIComponent`: every byte outside `A-Z a-z 0-9 - _ . ! ~ * ' ( )` as `%XX`.
fn with_query(path: &str, pairs: &[(&str, &str)]) -> String {
    let mut out = path.to_owned();
    for (i, (key, value)) in pairs.iter().enumerate() {
        out.push(if i == 0 { '?' } else { '&' });
        out.push_str(key);
        out.push('=');
        out.push_str(&encode_uri_component(value));
    }
    out
}

fn encode_uri_component(s: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

impl Client {
    /// The usable image models (`imageModels`, `GET /api/image/models`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn image_models(&self) -> Result<Option<ImageModelsView>, ApiError> {
        self.get_data("/api/image/models").await
    }

    /// Edit an image with a model (`imageEdit`, `POST /api/image/edit`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn image_edit(
        &self,
        req: &ImageEditRequest,
    ) -> Result<Option<ImageEditView>, ApiError> {
        self.post_data("/api/image/edit", req).await
    }

    /// The bytes of a managed edited image (`saveEditedImageAs`, browser branch: `GET /api/image/edited?path=`).
    /// The caller writes them where the user chose; the desktop-shell branch has no engine call.
    ///
    /// # Errors
    ///
    /// [`ApiError::Refused`] on a non-2xx answer with the body text (first 200 chars) or
    /// "The image could not be read."; [`ApiError::Transport`] when the engine cannot be reached.
    pub async fn save_edited_image_as(&self, path: &str) -> Result<Vec<u8>, ApiError> {
        let res = self
            .get(&format!(
                "/api/image/edited?path={}",
                encode_uri_component(path)
            ))
            .send()
            .await
            .map_err(ApiError::from_reqwest)?;
        if !res.status().is_success() {
            let text: String = res
                .text()
                .await
                .unwrap_or_default()
                .chars()
                .take(200)
                .collect();
            return Err(ApiError::Refused(if text.is_empty() {
                "The image could not be read.".to_owned()
            } else {
                text
            }));
        }
        Ok(res.bytes().await.map_err(ApiError::from_reqwest)?.to_vec())
    }

    /// Import a Figma file as a board (`figmaImport`, `POST /api/figma/import`). An empty `pat` is not sent.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn figma_import(
        &self,
        file_url: &str,
        pat: Option<&str>,
    ) -> Result<Option<FigmaImport>, ApiError> {
        let body = match pat.filter(|p| !p.is_empty()) {
            Some(pat) => json!({ "fileUrl": file_url, "pat": pat }),
            None => json!({ "fileUrl": file_url }),
        };
        self.post_data("/api/figma/import", &body).await
    }

    /// The workspace design doc (`designDoc`, `GET /api/design`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn design_doc(&self) -> Result<Option<DesignDoc>, ApiError> {
        self.get_data("/api/design").await
    }

    /// Read a file for the editor (`editorRead`, `POST /api/editor/file`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn editor_read(&self, path: &str) -> Result<Option<EditorReadResult>, ApiError> {
        self.post_data("/api/editor/file", &json!({ "path": path }))
            .await
    }

    /// Save an editor buffer (`editorSave`, `POST /api/editor/save`). Unset options are not sent.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn editor_save(
        &self,
        opts: &EditorSave,
    ) -> Result<Option<EditorSaveResult>, ApiError> {
        self.post_data("/api/editor/save", opts).await
    }
}

// ── creator_monitor.ts view types (`/api/creator/resources`) ──

/// One CPU core's reading.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct CoreReadingView {
    /// Core index.
    pub id: u32,
    /// Busy percent, `None` before a second sample.
    pub busy_pct: Option<f64>,
}

/// CPU telemetry of one target.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct CpuTelemetryView {
    /// CPU model name.
    pub model: String,
    /// Core count.
    pub cores: u32,
    /// Clock speed in MHz.
    #[serde(rename = "speedMHz")]
    pub speed_mhz: f64,
    /// Overall busy percent.
    pub busy_pct: Option<f64>,
    /// Per-core readings.
    pub per_core: Vec<CoreReadingView>,
}

/// Memory telemetry of one target.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct MemTelemetryView {
    /// Total MB.
    #[serde(rename = "totalMB")]
    pub total_mb: f64,
    /// Free MB.
    #[serde(rename = "freeMB")]
    pub free_mb: f64,
    /// Used percent.
    #[serde(rename = "usedPct")]
    pub used_pct: Option<f64>,
}

/// One GPU device.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct GpuDeviceView {
    /// Device index.
    pub index: u32,
    /// Device name.
    pub name: String,
    /// Vendor.
    pub vendor: String,
    /// Busy percent.
    pub busy_pct: Option<f64>,
    /// Total VRAM MB.
    #[serde(rename = "memTotalMB")]
    pub mem_total_mb: Option<f64>,
    /// Used VRAM MB.
    #[serde(rename = "memUsedMB")]
    pub mem_used_mb: Option<f64>,
    /// VRAM percent.
    pub mem_pct: Option<f64>,
    /// Temperature in Celsius.
    pub temp_c: Option<f64>,
    /// Power draw in watts.
    pub power_w: Option<f64>,
    /// Power cap in watts.
    pub power_cap_w: Option<f64>,
}

/// GPU telemetry of one target.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct GpuTelemetryView {
    /// A GPU source answered.
    pub available: bool,
    /// The source (`nvidia-smi` and so on).
    pub source: String,
    /// Devices.
    pub devices: Vec<GpuDeviceView>,
    /// Why there is no reading, or empty.
    pub note: String,
}

/// One process group.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ProcGroupView {
    /// Group name.
    pub name: String,
    /// Process count.
    pub count: u32,
    /// Memory MB.
    #[serde(rename = "memMB")]
    pub mem_mb: f64,
    /// CPU seconds.
    pub cpu_sec: Option<f64>,
}

/// One monitored machine's telemetry. `kind` (`local`/`remote`) and `freshness` (`fresh`/`stale`/`blind`)
/// are kept as strings so a newer engine's value still reads.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct TargetTelemetryView {
    /// Target id.
    pub id: String,
    /// Display label.
    pub label: String,
    /// `local` or `remote`.
    pub kind: String,
    /// Sample time, epoch ms.
    pub sampled_at: f64,
    /// Sample age in ms.
    pub age_ms: f64,
    /// `fresh`, `stale` or `blind`.
    pub freshness: String,
    /// CPU, `None` when unread.
    pub cpu: Option<CpuTelemetryView>,
    /// Memory, `None` when unread.
    pub mem: Option<MemTelemetryView>,
    /// GPU.
    pub gpu: GpuTelemetryView,
    /// Process groups.
    pub procs: Vec<ProcGroupView>,
    /// Sampling error, or empty.
    pub error: String,
}

/// One history sample.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct CreatorSampleView {
    /// Epoch ms.
    pub at: f64,
    /// CPU percent.
    pub cpu_pct: Option<f64>,
    /// Memory percent.
    pub mem_pct: Option<f64>,
    /// GPU percent.
    pub gpu_pct: Option<f64>,
    /// VRAM percent.
    pub vram_pct: Option<f64>,
}

/// The admission verdict for heavy work.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct CreatorAdmissionView {
    /// Work may start.
    pub ok: bool,
    /// Why not, or empty.
    pub reason: String,
    /// CPU percent.
    pub cpu_pct: Option<f64>,
    /// Memory percent.
    pub mem_pct: Option<f64>,
    /// GPU percent.
    pub gpu_pct: Option<f64>,
    /// VRAM percent.
    pub vram_pct: Option<f64>,
    /// How long CPU has been hot, ms.
    pub cpu_hot_ms: f64,
    /// How long memory has been hot, ms.
    pub mem_hot_ms: f64,
    /// How long GPU has been hot, ms.
    pub gpu_hot_ms: f64,
    /// Pressure threshold percent.
    pub pressure_pct: f64,
    /// Sustain window, ms.
    pub sustain_ms: f64,
    /// No GPU reading backs the verdict.
    pub gpu_evidence_missing: bool,
}

/// The pressure policy in effect (`CreatorResourcesView.policy`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct CreatorPolicyView {
    /// Hot threshold percent.
    pub pressure_pct: f64,
    /// Warm threshold percent.
    pub warm_pct: f64,
    /// Sustain window, ms.
    pub sustain_ms: f64,
}

/// `GET /api/creator/resources`'s `data`: the CPU/GPU odometer.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct CreatorResourcesView {
    /// Monitored machines.
    pub targets: Vec<TargetTelemetryView>,
    /// Recent samples.
    pub history: Vec<CreatorSampleView>,
    /// Admission verdict.
    pub admission: CreatorAdmissionView,
    /// Policy.
    pub policy: CreatorPolicyView,
}

// ── creator_studio.ts view types (`/api/creator/registry`) ──

/// One provider capability.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct CapabilityView {
    /// Capability id.
    pub id: String,
    /// Status.
    pub status: String,
    /// The surface it serves.
    pub surface: String,
    /// Detail prose.
    pub detail: String,
}

/// CUI lockdown verdict for a provider or endpoint (`cui_policy.ts` `cuiProviderVerdict`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct CuiVerdictView {
    /// Posture name.
    pub posture: String,
    /// The call is allowed.
    pub allowed: bool,
    /// Why.
    pub reason: String,
}

/// One declared endpoint (declarations only, never a secret).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct CreatorEndpointView {
    /// Endpoint id.
    pub id: String,
    /// Label.
    pub label: String,
    /// HTTP base URL.
    pub base_url: Option<String>,
    /// Local command.
    pub command: Option<String>,
    /// Network zone.
    pub zone: String,
    /// Enclave endpoint.
    pub enclave: Option<bool>,
    /// Enabled.
    pub enabled: bool,
    /// CUI verdict.
    pub cui: Option<CuiVerdictView>,
}

/// One provider's status.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ProviderStatusView {
    /// Provider id.
    pub id: String,
    /// Name.
    pub name: String,
    /// Group (`audio`, `video`, ...).
    pub group: String,
    /// State.
    pub state: String,
    /// Transports.
    pub transports: Vec<String>,
    /// Consent is required.
    pub consent_required: bool,
    /// Docs URL.
    pub docs_url: String,
    /// Note.
    pub note: String,
    /// Declared endpoint count.
    pub endpoint_count: u32,
    /// Usable capability ids.
    pub usable: Vec<String>,
    /// Capabilities.
    pub capabilities: Vec<CapabilityView>,
    /// CUI verdict; absent from an older engine ("posture unknown", never allowed).
    pub cui: Option<CuiVerdictView>,
    /// Declared endpoints.
    pub endpoints: Option<Vec<CreatorEndpointView>>,
}

/// One library track.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct TrackView {
    /// Track id.
    pub id: String,
    /// Title.
    pub title: String,
    /// Origin.
    pub origin: String,
    /// MIME type.
    pub mime: String,
    /// Size in bytes.
    pub bytes: u64,
    /// Epoch ms.
    pub created_at: f64,
    /// Epoch ms.
    pub updated_at: f64,
    /// Prompt.
    pub prompt: String,
    /// Lyrics.
    pub lyrics: String,
    /// Tags.
    pub tags: Vec<String>,
    /// Rating, `None` when unrated.
    pub rating: Option<f64>,
    /// Review.
    pub review: String,
    /// Lineage parent.
    pub parent_id: Option<String>,
    /// Kind.
    pub kind: String,
}

/// Library totals.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct LibraryStatsView {
    /// Tracks.
    pub tracks: u64,
    /// Remixes.
    pub remixes: u64,
    /// Reviewed tracks.
    pub reviewed: u64,
    /// Total bytes.
    pub bytes: u64,
    /// Track count per origin.
    pub origins: HashMap<String, u64>,
}

/// The last probe of one provider.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ProbeResultView {
    /// Provider id.
    pub provider_id: String,
    /// State.
    pub state: String,
    /// Epoch ms.
    pub at: f64,
    /// Latency, ms.
    pub latency_ms: f64,
    /// Detail.
    pub detail: String,
    /// What the probe proved.
    pub attested: Vec<String>,
    /// Version reported.
    pub version: String,
}

/// The admission recorded with a job (`JobView.admission`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct JobAdmissionView {
    /// Admitted.
    pub ok: bool,
    /// CPU percent.
    pub cpu_pct: Option<f64>,
    /// Memory percent.
    pub mem_pct: Option<f64>,
    /// GPU percent.
    pub gpu_pct: Option<f64>,
    /// No GPU reading backed it.
    pub gpu_evidence_missing: bool,
    /// Why.
    pub reason: String,
}

/// One recorded job.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct JobView {
    /// Job id.
    pub id: String,
    /// Kind.
    pub kind: String,
    /// State.
    pub state: String,
    /// Label.
    pub label: String,
    /// Provider.
    pub provider: String,
    /// Epoch ms.
    pub created_at: f64,
    /// Epoch ms.
    pub started_at: Option<f64>,
    /// Epoch ms.
    pub ended_at: Option<f64>,
    /// Cancel was asked.
    pub cancel_requested: bool,
    /// Error, or empty.
    pub error: String,
    /// Artifact ids.
    pub artifacts: Vec<String>,
    /// Admission at start.
    pub admission: Option<JobAdmissionView>,
}

/// Job totals.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct JobStatsView {
    /// All jobs.
    pub total: u64,
    /// Running.
    pub active: u64,
    /// Finished.
    pub done: u64,
    /// Failed.
    pub failed: u64,
    /// Refused.
    pub refused: u64,
}

/// The CUI lockdown as the server enforces it (`CreatorStudioView.cui`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct CreatorCuiView {
    /// `asksageLocked` is on.
    pub lockdown: bool,
}

/// `GET /api/creator/registry`'s `data`: providers, the track library and jobs.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct CreatorStudioView {
    /// Providers.
    pub providers: Vec<ProviderStatusView>,
    /// Library tracks.
    pub tracks: Vec<TrackView>,
    /// Library totals.
    pub stats: LibraryStatsView,
    /// Last probes.
    pub probes: Option<Vec<ProbeResultView>>,
    /// Jobs.
    pub jobs: Option<Vec<JobView>>,
    /// Job totals.
    pub job_stats: Option<JobStatsView>,
    /// CUI lockdown.
    pub cui: Option<CreatorCuiView>,
}

// ── bridge.ts types ──

/// The library mutation kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum CreatorLibraryOpKind {
    /// Import a picked file.
    Add,
    /// Edit title, prompt, tags, rating or review.
    Update,
    /// Import with lineage from `id`.
    Remix,
    /// Import with lineage from `id`.
    Reprompt,
    /// Drop the track.
    Remove,
}

/// One library mutation (`POST /api/creator/library`). Only the fields set are sent.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct CreatorLibraryOp {
    /// The mutation.
    pub op: CreatorLibraryOpKind,
    /// Track id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// File to import.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_path: Option<String>,
    /// Title.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Origin.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    /// Prompt.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    /// Lyrics.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lyrics: Option<String>,
    /// Tags.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
    /// Rating: `None` not sent, `Some(None)` sends `null` (clears it).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rating: Option<Option<f64>>,
    /// Review.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review: Option<String>,
}

impl CreatorLibraryOp {
    /// An op of `kind` with no fields set.
    #[must_use]
    pub const fn new(op: CreatorLibraryOpKind) -> Self {
        Self {
            op,
            id: None,
            source_path: None,
            title: None,
            origin: None,
            prompt: None,
            lyrics: None,
            tags: None,
            rating: None,
            review: None,
        }
    }
}

/// One model a live probe found on the image server.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct CreatorModelView {
    /// Model id.
    pub id: String,
    /// Kind.
    pub kind: String,
    /// The node that serves it.
    pub node: String,
}

/// `creatorModels`'s result.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct CreatorModels {
    /// Models found.
    pub models: Vec<CreatorModelView>,
    /// The image server, empty when absent.
    #[serde(default)]
    pub endpoint: String,
    /// Note, empty when absent.
    #[serde(default)]
    pub note: String,
}

/// `creatorTrackAudio`'s result: one track's audio.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct CreatorTrackAudio {
    /// Base64 audio.
    pub audio_b64: String,
    /// MIME type.
    pub mime: String,
    /// Title, empty when absent.
    #[serde(default)]
    pub title: String,
}

/// `{ ok, error }`: the answer of the creator write routes (endpoint, target, jobs).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct CreatorAck {
    /// The engine accepted it (a missing `ok` reads as `false`).
    #[serde(default)]
    pub ok: bool,
    /// The engine's words on refusal.
    pub error: Option<String>,
}

/// `creatorLibrary`'s result.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct CreatorLibraryResult {
    /// The engine accepted it.
    pub ok: bool,
    /// The engine's words on refusal.
    pub error: Option<String>,
    /// The refreshed studio, `None` when `data` is not a [`CreatorStudioView`].
    pub view: Option<CreatorStudioView>,
}

/// `creatorProbe`'s result.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct CreatorProbeResult {
    /// The engine accepted it.
    pub ok: bool,
    /// The engine's words on refusal.
    pub error: Option<String>,
    /// `data.registry`, `None` when it is not a [`CreatorStudioView`].
    pub registry: Option<CreatorStudioView>,
}

// G2 owns CreatorCall, CuiVerdictView, CREATOR_UNREADABLE and Client::creator_call; other groups use them.

/// The refusal words when a creator route answers `ok` with a payload this build cannot read.
pub(crate) const CREATOR_UNREADABLE: &str =
    "The engine answered with a payload this build cannot read.";

/// One Creator free-stack call (`CreatorCall<T>`): the payload on success, the server's own words on
/// refusal, and the CUI verdict when the lockdown is what refused it.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct CreatorCall<T> {
    /// The call succeeded and `data` is set.
    pub ok: bool,
    /// The refusal words (the engine's, or the caller's unreachable text).
    pub error: Option<String>,
    /// The payload on success.
    pub data: Option<T>,
    /// The CUI verdict when the lockdown refused the call.
    pub cui: Option<CuiVerdictView>,
    /// The route wants explicit approval first (`CadQuery` run); resend with `approved: true`.
    pub needs_approval: bool,
}

impl<T> CreatorCall<T> {
    fn refused(error: String) -> Self {
        Self {
            ok: false,
            error: Some(error),
            data: None,
            cui: None,
            needs_approval: false,
        }
    }
}

/// The raw `{ ok, error, data }` reply, read without a status check.
#[derive(Deserialize)]
struct CreatorRawReply {
    #[serde(default)]
    ok: bool,
    error: Option<String>,
    #[serde(default)]
    data: Value,
}

/// `encodeURIComponent`: everything but `A-Z a-z 0-9 - _ . ! ~ * ' ( )` is percent-encoded as UTF-8.
/// A shape-gated value: `None` when `v` does not decode as `T` (the bridge's `isCreatorStudio` gate).
fn gated<T: DeserializeOwned>(v: Value) -> Option<T> {
    serde_json::from_value(v).ok()
}

impl Client {
    /// The bridge's `creatorCall`: send `req`, read `{ ok, data, error }` whatever the status, keep the
    /// refusal words and the CUI verdict, and refuse a `data` that does not decode as `T` or fails `gate`.
    /// Never fails: an unreachable engine or a non-JSON body reads as `ok: false` with `unreachable`.
    pub(crate) async fn creator_call<T: DeserializeOwned>(
        &self,
        req: Result<reqwest::RequestBuilder, ApiError>,
        unreachable: &str,
        gate: impl Fn(&T) -> bool,
    ) -> CreatorCall<T> {
        let reply = async {
            let res = req?.send().await.map_err(ApiError::from_reqwest)?;
            let bytes = res.bytes().await.map_err(ApiError::from_reqwest)?;
            lucid_base::json::from_slice::<Value>(&bytes).map_err(ApiError::from)
        };
        let Ok(body) = reply.await else {
            return CreatorCall::refused(unreachable.to_owned());
        };
        let error = body.get("error").and_then(Value::as_str).map(str::to_owned);
        let data = body.get("data").cloned().unwrap_or(Value::Null);
        if body.get("ok") != Some(&Value::Bool(true)) {
            let cui = data
                .get("cui")
                .filter(|c| {
                    c.get("allowed").is_some()
                        && c.get("reason").is_some()
                        && c.get("posture").is_some()
                })
                .map(|c| CuiVerdictView {
                    posture: js_string(&c["posture"]),
                    allowed: c["allowed"] == Value::Bool(true),
                    reason: js_string(&c["reason"]),
                });
            return CreatorCall {
                ok: false,
                error: Some(error.unwrap_or_else(|| unreachable.to_owned())),
                data: None,
                cui,
                needs_approval: data.get("needsApproval") == Some(&Value::Bool(true)),
            };
        }
        match serde_json::from_value::<T>(data) {
            Ok(d) if gate(&d) => CreatorCall {
                ok: true,
                error: None,
                data: Some(d),
                cui: None,
                needs_approval: false,
            },
            _ => CreatorCall::refused(CREATOR_UNREADABLE.to_owned()),
        }
    }

    /// `POST path` and the whole reply as `{ ok, error, data }`, without a status check (the creator write
    /// routes read `res.json()` whatever the status).
    async fn creator_raw_post(
        &self,
        path: &str,
        body: &impl Serialize,
    ) -> Result<CreatorRawReply, ApiError> {
        let res = self
            .post(path, body)?
            .send()
            .await
            .map_err(ApiError::from_reqwest)?;
        let bytes = res.bytes().await.map_err(ApiError::from_reqwest)?;
        lucid_base::json::from_slice(&bytes).map_err(ApiError::from)
    }

    /// `POST path` read as a [`CreatorAck`].
    async fn creator_ack(&self, path: &str, body: &impl Serialize) -> Result<CreatorAck, ApiError> {
        let r = self.creator_raw_post(path, body).await?;
        Ok(CreatorAck {
            ok: r.ok,
            error: r.error,
        })
    }

    /// `GET /api/creator/resources` (`creatorResources`): the CPU/GPU odometer. `fresh` adds `?fresh=1` to
    /// skip the cached sample.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "mirrors the TS fresh flag; the route takes exactly one bool"
    )]
    pub async fn creator_resources(
        &self,
        fresh: bool,
    ) -> Result<Option<CreatorResourcesView>, ApiError> {
        self.get_data(if fresh {
            "/api/creator/resources?fresh=1"
        } else {
            "/api/creator/resources"
        })
        .await
    }

    /// `GET /api/creator/registry` (`creatorStudio`): providers, the track library and jobs.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn creator_studio(&self) -> Result<Option<CreatorStudioView>, ApiError> {
        self.get_data("/api/creator/registry").await
    }

    /// `POST /api/creator/library` (`creatorLibrary`): one library mutation. The status is not checked; a
    /// `data` that is not a studio view reads as `view: None`.
    ///
    /// # Errors
    ///
    /// [`ApiError::Transport`] when the engine cannot be reached; [`ApiError::Decode`] when the body is not JSON.
    pub async fn creator_library(
        &self,
        op: &CreatorLibraryOp,
    ) -> Result<CreatorLibraryResult, ApiError> {
        let r = self.creator_raw_post("/api/creator/library", op).await?;
        Ok(CreatorLibraryResult {
            ok: r.ok,
            error: r.error,
            view: gated(r.data),
        })
    }

    /// `GET /api/creator/track?id=` (`creatorTrackAudio`): one track's audio as base64.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn creator_track_audio(
        &self,
        id: &str,
    ) -> Result<Option<CreatorTrackAudio>, ApiError> {
        self.get_data(&format!(
            "/api/creator/track?id={}",
            encode_uri_component(id)
        ))
        .await
    }

    /// `POST /api/creator/endpoint` (`creatorEndpoint`): declare or replace an endpoint (`endpoint`, an opaque
    /// declaration object) or remove one by id (`remove`). Fields left `None` are not sent.
    ///
    /// # Errors
    ///
    /// As [`Client::creator_library`].
    pub async fn creator_endpoint(
        &self,
        endpoint: Option<&Map<String, Value>>,
        remove: Option<&str>,
    ) -> Result<CreatorAck, ApiError> {
        self.creator_ack(
            "/api/creator/endpoint",
            &upsert_body("endpoint", endpoint, remove),
        )
        .await
    }

    /// `POST /api/creator/target` (`creatorTarget`): declare or replace a monitor target (`target`, opaque) or
    /// remove one by id (`remove`). Fields left `None` are not sent.
    ///
    /// # Errors
    ///
    /// As [`Client::creator_library`].
    pub async fn creator_target(
        &self,
        target: Option<&Map<String, Value>>,
        remove: Option<&str>,
    ) -> Result<CreatorAck, ApiError> {
        self.creator_ack(
            "/api/creator/target",
            &upsert_body("target", target, remove),
        )
        .await
    }

    /// `POST /api/creator/probe` (`creatorProbe`): probe one provider, or all when `provider_id` is `None` or
    /// empty (sends `{}`).
    ///
    /// # Errors
    ///
    /// As [`Client::creator_library`].
    pub async fn creator_probe(
        &self,
        provider_id: Option<&str>,
    ) -> Result<CreatorProbeResult, ApiError> {
        let body = match provider_id.filter(|p| !p.is_empty()) {
            Some(p) => json!({ "providerId": p }),
            None => json!({}),
        };
        let r = self.creator_raw_post("/api/creator/probe", &body).await?;
        let registry = match r.data {
            Value::Object(mut d) => d.remove("registry").and_then(gated),
            _ => None,
        };
        Ok(CreatorProbeResult {
            ok: r.ok,
            error: r.error,
            registry,
        })
    }

    /// `POST /api/creator/jobs` `{ cancel: id }` (`creatorCancelJob`).
    ///
    /// # Errors
    ///
    /// As [`Client::creator_library`].
    pub async fn creator_cancel_job(&self, id: &str) -> Result<CreatorAck, ApiError> {
        self.creator_ack("/api/creator/jobs", &json!({ "cancel": id }))
            .await
    }

    /// `GET /api/creator/models` (`creatorModels`): the image server's models from a live probe.
    ///
    /// # Errors
    ///
    /// [`ApiError::Refused`] with the engine's words (a CUI lockdown, a non-Creator build), else as
    /// [`Client::get_data`].
    pub async fn creator_models(&self) -> Result<Option<CreatorModels>, ApiError> {
        let res = self
            .get("/api/creator/models")
            .send()
            .await
            .map_err(ApiError::from_reqwest)?;
        let bytes = res.bytes().await.map_err(ApiError::from_reqwest)?;
        let mut body: Value = lucid_base::json::from_slice(&bytes).map_err(ApiError::from)?;
        if body.get("ok") == Some(&Value::Bool(false))
            && let Some(error) = body.get("error").and_then(Value::as_str)
        {
            return Err(ApiError::Refused(error.to_owned()));
        }
        match body.get_mut("data").map(Value::take) {
            None | Some(Value::Null) => Ok(None),
            Some(data) => serde_json::from_value(data)
                .map(Some)
                .map_err(ApiError::Decode),
        }
    }
}

/// JavaScript `String(v)` for the JSON values a CUI verdict carries.
fn js_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// `{ <key>?, remove? }` with only the set fields (`JSON.stringify` drops `undefined`).
fn upsert_body(key: &str, decl: Option<&Map<String, Value>>, remove: Option<&str>) -> Value {
    let mut m = Map::new();
    if let Some(d) = decl {
        m.insert(key.to_owned(), Value::Object(d.clone()));
    }
    if let Some(r) = remove {
        m.insert("remove".to_owned(), Value::String(r.to_owned()));
    }
    Value::Object(m)
}

/// A stored image artifact with the provenance that produced it (`CreatorArtifactView`, CREATOR-IMG).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct CreatorArtifactView {
    /// The artifact id.
    pub id: String,
    /// `image`, `sheet`, `gif`, `meme`, `markup`, or a kind from a newer engine.
    pub kind: String,
    /// The file name inside the artifact directory.
    pub file: String,
    /// The MIME type of the bytes.
    pub mime: String,
    /// The byte size.
    pub bytes: u64,
    /// The SHA-256 of the bytes, hex.
    pub sha256: String,
    /// When it was stored, epoch milliseconds.
    pub created_at: f64,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// What produced it (`local`, a provider name).
    pub source: String,
    /// The prompt, empty when none.
    pub prompt: String,
    /// The model, empty when none.
    pub model: String,
    /// Sidecar files stored beside it.
    #[serde(default)]
    pub sidecars: Vec<String>,
}

/// Raw RGBA on the wire, straight out of a canvas `getImageData()` (`WireFrameView`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct WireFrameView {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// The RGBA bytes, base64.
    pub rgba_b64: String,
}

impl WireFrameView {
    /// One frame of `width` x `height` RGBA pixels, base64 encoded.
    pub fn new(width: u32, height: u32, rgba_b64: impl Into<String>) -> Self {
        Self {
            width,
            height,
            rgba_b64: rgba_b64.into(),
        }
    }
}

/// One named input image of a generation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct CreatorInputImage {
    /// The role the workflow gives the image.
    pub role: String,
    /// The image as a data URL.
    pub data_url: String,
}

impl CreatorInputImage {
    /// An input image for `role`.
    pub fn new(role: impl Into<String>, data_url: impl Into<String>) -> Self {
        Self {
            role: role.into(),
            data_url: data_url.into(),
        }
    }
}

/// A generation request: the prompt pair, the model, the size, and named input images (`CreatorGenerateInput`).
/// Only the fields set are sent.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct CreatorGenerateInput {
    /// The prompt.
    pub prompt: String,
    /// The negative prompt.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub negative: Option<String>,
    /// The model id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Width in pixels.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    /// Height in pixels.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    /// The seed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seed: Option<f64>,
    /// Named input images.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inputs: Option<Vec<CreatorInputImage>>,
}

impl CreatorGenerateInput {
    /// A request for `prompt`, everything else left to the engine.
    pub fn new(prompt: impl Into<String>) -> Self {
        Self {
            prompt: prompt.into(),
            ..Self::default()
        }
    }
}

/// One artifact's record and its bytes as a data URL (`creatorArtifactData`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct CreatorArtifactData {
    /// The artifact record.
    pub artifact: CreatorArtifactView,
    /// `data:<mime>;base64,...`.
    pub data_url: String,
}

/// One `POST /api/creator/artifact`: store an image the renderer made. Optional fields are sent only when set.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct CreatorStoreArtifactInput {
    /// `image`, `sheet`, `gif`, `meme` or `markup`; the engine reads anything else as `image`.
    pub kind: String,
    /// A PNG data URL.
    pub data_url: String,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// What produced it.
    pub source: String,
    /// The prompt.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    /// The model.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

impl CreatorStoreArtifactInput {
    /// Store `data_url` as a `kind` artifact of `width` x `height` from `source`.
    pub fn new(
        kind: impl Into<String>,
        data_url: impl Into<String>,
        width: u32,
        height: u32,
        source: impl Into<String>,
    ) -> Self {
        Self {
            kind: kind.into(),
            data_url: data_url.into(),
            width,
            height,
            source: source.into(),
            prompt: None,
            model: None,
        }
    }
}

/// One `POST /api/creator/sheet`: frames to compose into a sprite sheet. Optional fields are sent only when set.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct CreatorSheetInput {
    /// The frames, in order.
    pub frames: Vec<WireFrameView>,
    /// The sheet name; the engine defaults to `sprite`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Columns in the grid.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub columns: Option<u32>,
    /// The CSS animation duration in milliseconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
}

impl CreatorSheetInput {
    /// A sheet of `frames` with the engine's defaults.
    pub fn new(frames: Vec<WireFrameView>) -> Self {
        Self {
            frames,
            ..Self::default()
        }
    }
}

/// What `creatorBuildSheet` answers on success. Each field is absent when the engine left it out.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct CreatorSheet {
    /// The stored sheet PNG.
    pub artifact: Option<CreatorArtifactView>,
    /// The `steps()` CSS animation.
    pub css: Option<String>,
    /// The frame manifest, as text.
    pub manifest: Option<String>,
}

/// A GIF frame delay: one for every frame, or one per frame (`number | number[]`).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
#[non_exhaustive]
pub enum GifDelay {
    /// Every frame waits this many milliseconds.
    All(u32),
    /// Frame `i` waits `delays[i]` milliseconds.
    Each(Vec<u32>),
}

/// One `POST /api/creator/gif`: frames to encode as an animated GIF. Optional fields are sent only when set.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct CreatorGifInput {
    /// The frames, in order.
    pub frames: Vec<WireFrameView>,
    /// The frame delay; the engine defaults to 100 ms.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delay_ms: Option<GifDelay>,
    /// The loop count, 0 forever (the engine's default).
    #[serde(rename = "loop", skip_serializing_if = "Option::is_none")]
    pub loop_count: Option<u32>,
}

impl CreatorGifInput {
    /// A GIF of `frames` with the engine's defaults.
    pub fn new(frames: Vec<WireFrameView>) -> Self {
        Self {
            frames,
            ..Self::default()
        }
    }
}

/// One library track usable as a replacement source (`EditorSourceView`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct EditorSourceView {
    /// The track id.
    pub id: String,
    /// The track title.
    #[serde(default)]
    pub title: String,
    /// The duration in milliseconds, `None` when unknown.
    #[serde(default)]
    pub duration_ms: Option<f64>,
}

/// Everything one open editing session needs (`EditorSession`): the document, the audio, the measured waveform and
/// the provenance line. `doc` is the opaque `TimelineDoc` JSON, sent back as is to `creator_editor_save`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct EditorSession {
    /// The track id.
    pub track_id: String,
    /// The track title.
    #[serde(default)]
    pub title: String,
    /// The `TimelineDoc`, opaque JSON (checked to carry `items`, `clips` and `sampleRate`).
    pub doc: Value,
    /// The alignment provenance line, shown verbatim.
    pub note: String,
    /// The waveform peaks.
    pub peaks: Vec<f64>,
    /// The audio bytes, base64.
    pub audio_b64: String,
    /// The audio MIME type.
    #[serde(default)]
    pub mime: String,
    /// The duration in milliseconds.
    #[serde(default)]
    pub duration_ms: f64,
    /// Library tracks usable as replacement sources, newest first.
    pub sources: Vec<EditorSourceView>,
}

/// Who measured an alignment (`AlignedBy`, `harness/creator/timeline.ts`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct AlignedBy {
    /// The provider name.
    pub provider: String,
    /// The SHA-256 of the model file.
    pub model_sha256: String,
}

/// What `POST /api/creator/align` answers on success (`EditorAlignData`). `items` are opaque `TimelineItem` JSON
/// that replace the derived items of the open document.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct EditorAlignData {
    /// The track id.
    pub track_id: String,
    /// The measured `TimelineItem`s, opaque JSON.
    pub items: Vec<Value>,
    /// The measured provenance line, printed verbatim.
    pub note: String,
    /// Who measured it.
    pub aligned_by: AlignedBy,
    /// Words matched to the transcript.
    #[serde(default)]
    pub matched: f64,
    /// Words interpolated between matches.
    #[serde(default)]
    pub interpolated: f64,
    /// What the model heard.
    #[serde(default)]
    pub transcript: String,
    /// The language used.
    #[serde(default)]
    pub language: String,
    /// The windows measured.
    #[serde(default)]
    pub windows: f64,
    /// The job ledger id.
    #[serde(default)]
    pub job_id: String,
}

/// A creator `{ ok, error, data }` (or top-level) answer, read before `data` is typed: a refusal's `data` (the job
/// list) is not the success shape.
#[derive(Deserialize)]
struct CreatorOutcome {
    ok: Option<bool>,
    error: Option<String>,
    data: Option<Value>,
}

/// Said when the engine refuses without an `error` (the bridge returns `error: undefined`).
const CREATOR_NO_REASON: &str = "The engine refused without a reason.";

/// `encodeURIComponent`: every byte but `A-Z a-z 0-9 - _ . ! ~ * ' ( )` as `%XX`.
impl CreatorOutcome {
    /// `ok` true: the parsed body; else [`ApiError::Refused`] with `error`, or `fallback` when there is none.
    fn accepted(self, fallback: &str) -> Result<Self, ApiError> {
        if self.ok == Some(true) {
            return Ok(self);
        }
        Err(ApiError::Refused(
            self.error.unwrap_or_else(|| fallback.to_owned()),
        ))
    }

    /// `data` as `T`; `None` when absent or null.
    fn data<T: serde::de::DeserializeOwned>(self) -> Result<Option<T>, ApiError> {
        match self.data {
            None | Some(Value::Null) => Ok(None),
            Some(d) => serde_json::from_value(d)
                .map(Some)
                .map_err(ApiError::Decode),
        }
    }
}

/// `data.artifact`, as `creatorStoreArtifact` and `creatorBuildGif` read it.
#[derive(Deserialize)]
struct ArtifactSlot {
    artifact: Option<CreatorArtifactView>,
}

impl Client {
    /// `POST path` with `body`, then the whole answer read as a creator outcome. The HTTP status is not checked
    /// (the bridge reads the body whatever the status).
    async fn creator_outcome(
        &self,
        path: &str,
        body: &impl Serialize,
    ) -> Result<CreatorOutcome, ApiError> {
        let res = self
            .post(path, body)?
            .send()
            .await
            .map_err(ApiError::from_reqwest)?;
        let bytes = res.bytes().await.map_err(ApiError::from_reqwest)?;
        lucid_base::json::from_slice(&bytes).map_err(ApiError::from)
    }

    /// `POST /api/creator/image`: generate images, admitted by the job governor. The produced artifacts; `None` when
    /// the engine accepted but listed none.
    ///
    /// # Errors
    ///
    /// [`ApiError::Refused`] with the engine's reason (not the Creator build, CUI gate, governor); transport and
    /// decode errors as [`Client::get_data`].
    pub async fn creator_generate_image(
        &self,
        input: &CreatorGenerateInput,
    ) -> Result<Option<Vec<CreatorArtifactView>>, ApiError> {
        #[derive(Deserialize)]
        struct Produced {
            produced: Option<Vec<CreatorArtifactView>>,
        }
        Ok(self
            .creator_outcome("/api/creator/image", input)
            .await?
            .accepted(CREATOR_NO_REASON)?
            .data::<Produced>()?
            .and_then(|d| d.produced))
    }

    /// `GET /api/creator/artifacts`: the stored artifacts. `None` when the engine sent no list (not the Creator
    /// build).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn creator_artifacts(&self) -> Result<Option<Vec<CreatorArtifactView>>, ApiError> {
        #[derive(Deserialize)]
        struct List {
            artifacts: Option<Vec<CreatorArtifactView>>,
        }
        Ok(self
            .get_data::<List>("/api/creator/artifacts")
            .await?
            .and_then(|l| l.artifacts))
    }

    /// `GET /api/creator/artifacts?id=<id>`: one artifact and its bytes as a data URL. `None` when the engine
    /// refused (unknown id, missing file, not the Creator build).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn creator_artifact_data(
        &self,
        id: &str,
    ) -> Result<Option<CreatorArtifactData>, ApiError> {
        self.get_data(&format!(
            "/api/creator/artifacts?id={}",
            encode_uri_component(id)
        ))
        .await
    }

    /// `POST /api/creator/artifact`: store an image the renderer made. The stored record; `None` when the engine
    /// accepted without one.
    ///
    /// # Errors
    ///
    /// As [`Client::creator_generate_image`].
    pub async fn creator_store_artifact(
        &self,
        input: &CreatorStoreArtifactInput,
    ) -> Result<Option<CreatorArtifactView>, ApiError> {
        Ok(self
            .creator_outcome("/api/creator/artifact", input)
            .await?
            .accepted(CREATOR_NO_REASON)?
            .data::<ArtifactSlot>()?
            .and_then(|d| d.artifact))
    }

    /// `POST /api/creator/sheet`: compose frames into a sprite sheet PNG, its manifest and a CSS animation.
    /// `None` when the engine accepted without data.
    ///
    /// # Errors
    ///
    /// As [`Client::creator_generate_image`].
    pub async fn creator_build_sheet(
        &self,
        input: &CreatorSheetInput,
    ) -> Result<Option<CreatorSheet>, ApiError> {
        self.creator_outcome("/api/creator/sheet", input)
            .await?
            .accepted(CREATOR_NO_REASON)?
            .data()
    }

    /// `POST /api/creator/gif`: encode frames into an animated GIF. The stored record; `None` when the engine
    /// accepted without one.
    ///
    /// # Errors
    ///
    /// As [`Client::creator_generate_image`].
    pub async fn creator_build_gif(
        &self,
        input: &CreatorGifInput,
    ) -> Result<Option<CreatorArtifactView>, ApiError> {
        Ok(self
            .creator_outcome("/api/creator/gif", input)
            .await?
            .accepted(CREATOR_NO_REASON)?
            .data::<ArtifactSlot>()?
            .and_then(|d| d.artifact))
    }

    /// `POST /api/creator/editor/open`: open one library track as a follow-along timeline. The session sits at the
    /// top level of the answer, not under `data`. `text` and `buckets` are sent only when set.
    ///
    /// # Errors
    ///
    /// [`ApiError::Refused`] with the engine's reason, or "The editor answered with a session this build cannot
    /// read." when the session fails the `isEditorSession` shape gate; transport and decode errors as
    /// [`Client::get_data`].
    pub async fn creator_editor_open(
        &self,
        track_id: &str,
        text: Option<&str>,
        buckets: Option<u32>,
    ) -> Result<EditorSession, ApiError> {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Open<'a> {
            track_id: &'a str,
            #[serde(skip_serializing_if = "Option::is_none")]
            text: Option<&'a str>,
            #[serde(skip_serializing_if = "Option::is_none")]
            buckets: Option<u32>,
        }
        #[derive(Deserialize)]
        struct Opened {
            ok: Option<bool>,
            error: Option<String>,
            session: Option<Value>,
        }
        const UNREADABLE: &str = "The editor answered with a session this build cannot read.";
        let res = self
            .post(
                "/api/creator/editor/open",
                &Open {
                    track_id,
                    text,
                    buckets,
                },
            )?
            .send()
            .await
            .map_err(ApiError::from_reqwest)?;
        let o: Opened =
            lucid_base::json::from_slice(&res.bytes().await.map_err(ApiError::from_reqwest)?)
                .map_err(ApiError::from)?;
        if o.ok != Some(true) {
            return Err(ApiError::Refused(
                o.error.unwrap_or_else(|| CREATOR_NO_REASON.to_owned()),
            ));
        }
        let session = o
            .session
            .filter(|s| {
                let doc = &s["doc"];
                doc["items"].is_array() && doc["clips"].is_array() && doc["sampleRate"].is_number()
            })
            .ok_or_else(|| ApiError::Refused(UNREADABLE.to_owned()))?;
        serde_json::from_value(session).map_err(|_| ApiError::Refused(UNREADABLE.to_owned()))
    }

    /// `POST /api/creator/editor/save`: render an edited `TimelineDoc` (opaque JSON, as `EditorSession::doc`) and
    /// append it as a remix. The new track id; `None` when the engine accepted without one. `prompt` is sent only
    /// when set.
    ///
    /// # Errors
    ///
    /// As [`Client::creator_generate_image`].
    pub async fn creator_editor_save(
        &self,
        track_id: &str,
        doc: &Value,
        title: &str,
        prompt: Option<&str>,
    ) -> Result<Option<String>, ApiError> {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Save<'a> {
            track_id: &'a str,
            doc: &'a Value,
            title: &'a str,
            #[serde(skip_serializing_if = "Option::is_none")]
            prompt: Option<&'a str>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Saved {
            ok: Option<bool>,
            error: Option<String>,
            track_id: Option<String>,
        }
        let res = self
            .post(
                "/api/creator/editor/save",
                &Save {
                    track_id,
                    doc,
                    title,
                    prompt,
                },
            )?
            .send()
            .await
            .map_err(ApiError::from_reqwest)?;
        let s: Saved =
            lucid_base::json::from_slice(&res.bytes().await.map_err(ApiError::from_reqwest)?)
                .map_err(ApiError::from)?;
        if s.ok != Some(true) {
            return Err(ApiError::Refused(
                s.error.unwrap_or_else(|| CREATOR_NO_REASON.to_owned()),
            ));
        }
        Ok(s.track_id)
    }

    /// `POST /api/creator/align`: measure the word timing of one library track with the on-device model. `text` and
    /// `language` are sent only when set.
    ///
    /// # Errors
    ///
    /// [`ApiError::Refused`] with the engine's reason ("Whistle refused without a reason." when it gave none), or
    /// "Whistle answered with an alignment this build cannot read." when `data` fails the `isEditorAlignData` gate;
    /// transport and decode errors as [`Client::get_data`].
    pub async fn creator_editor_align(
        &self,
        track_id: &str,
        text: Option<&str>,
        language: Option<&str>,
    ) -> Result<EditorAlignData, ApiError> {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Align<'a> {
            track_id: &'a str,
            #[serde(skip_serializing_if = "Option::is_none")]
            text: Option<&'a str>,
            #[serde(skip_serializing_if = "Option::is_none")]
            language: Option<&'a str>,
        }
        const UNREADABLE: &str = "Whistle answered with an alignment this build cannot read.";
        let data = self
            .creator_outcome(
                "/api/creator/align",
                &Align {
                    track_id,
                    text,
                    language,
                },
            )
            .await?
            .accepted("Whistle refused without a reason.")?
            .data
            .ok_or_else(|| ApiError::Refused(UNREADABLE.to_owned()))?;
        serde_json::from_value(data).map_err(|_| ApiError::Refused(UNREADABLE.to_owned()))
    }
}

// G4: mixer, ComfyUI render, dgx-avatar, HyperFrames and OpenFilm.
// uses CreatorCall and Client::creator_call from group G2

/// One library track offered to the mix (`creator_mixer.ts`). `None` numbers mean never measured, never 0.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct MixerTrackView {
    /// Track id.
    pub id: String,
    /// Title.
    pub title: String,
    /// MIME type.
    pub mime: String,
    /// Measured duration in ms.
    pub duration_ms: Option<f64>,
    /// Measured sample rate.
    pub sample_rate: Option<f64>,
    /// Measured channel count.
    pub channels: Option<f64>,
}

/// `GET /api/creator/mixer/tracks`'s `data`: the playable tracks and the shared format, absent when nothing decodes.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct MixerTracksPayload {
    /// Library tracks.
    pub tracks: Vec<MixerTrackView>,
    /// Shared sample rate.
    #[serde(default)]
    pub sample_rate: Option<f64>,
    /// Shared channel count (1 or 2).
    #[serde(default)]
    pub channels: Option<f64>,
}

impl MixerTracksPayload {
    /// `isMixerTracksPayload` past the shape: a present format must be renderable, and never half a format.
    #[expect(
        clippy::float_cmp,
        reason = "channel counts are whole numbers from JSON; exact match is the contract"
    )]
    fn renderable(&self) -> bool {
        let rate_ok = self.sample_rate.is_none_or(|r| r > 0.0);
        let ch_ok = self.channels.is_none_or(|c| c == 1.0 || c == 2.0);
        rate_ok && ch_ok && self.sample_rate.is_none() == self.channels.is_none()
    }
}

/// One track the render left silent, with the core's reason.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct SilentTrack {
    /// Track id.
    pub id: String,
    /// Why it was silent.
    pub reason: String,
}

/// `POST /api/creator/mixer/render`'s top-level answer (`creator_mixer.ts`). Fields past `ok` are measurements.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct RenderMixResult {
    /// The render succeeded.
    #[serde(default)]
    pub ok: bool,
    /// The refusal, in the server's or the bridge's words.
    #[serde(default)]
    pub error: Option<String>,
    /// The saved track's id.
    #[serde(default)]
    pub track_id: Option<String>,
    /// File size in bytes.
    #[serde(default)]
    pub bytes: Option<f64>,
    /// Rendered duration in ms.
    #[serde(default)]
    pub duration_ms: Option<f64>,
    /// True peak (0..1).
    #[serde(default)]
    pub peak: Option<f64>,
    /// Clipped-sample count.
    #[serde(default)]
    pub clipped: Option<f64>,
    /// Tracks that rendered silent.
    #[serde(default)]
    pub silent_tracks: Option<Vec<SilentTrack>>,
    /// Pan was ignored (mono render).
    #[serde(default)]
    pub pan_ignored: Option<bool>,
    /// The exact headroom gain applied, when asked for.
    #[serde(default)]
    pub headroom_applied: Option<f64>,
}

impl RenderMixResult {
    fn refused(error: String) -> Self {
        Self {
            error: Some(error),
            ..Self::default()
        }
    }
}

/// The `creatorMixerRender` request. `graph` is the pure `MixGraph` (`harness/creator/mix.ts`), passed as opaque JSON.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MixerRenderRequest<'a> {
    /// The mix graph, validated server-side by `decodeMixGraph`.
    pub graph: &'a Value,
    /// Title of the saved track.
    pub title: &'a str,
    /// Optional prompt stored with it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt: Option<&'a str>,
    /// The track whose metadata the mix inherits.
    pub primary_track_id: &'a str,
    /// Apply headroom gain.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub apply_headroom: Option<bool>,
}

/// The `creatorRender` request (`ComfyUI` pipeline). `None` fields are omitted.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatorRenderRequest<'a> {
    /// Media kind (`image`, `video`, `model-3d`); anything else renders as video server-side.
    pub kind: &'a str,
    /// Prompt.
    pub prompt: &'a str,
    /// Model.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<&'a str>,
    /// Negative prompt.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub negative: Option<&'a str>,
    /// Seed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seed: Option<i64>,
    /// Width.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    /// Height.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    /// Workflow template JSON text, overriding the endpoint's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workflow: Option<&'a str>,
    /// Artifact cap.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_artifacts: Option<u32>,
}

/// What `creatorRender` resolves to. `run` is the `PipelineRunView` as opaque JSON (a large report).
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct CreatorRenderResult {
    /// `ok` of the reply (false whenever `run` is missing).
    pub ok: bool,
    /// The refusal or the run's error.
    pub error: Option<String>,
    /// The pipeline run, when the reply carried one.
    pub run: Option<Value>,
}

#[derive(Deserialize)]
struct RenderBody {
    #[serde(default)]
    ok: Option<bool>,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    data: Option<RenderData>,
}

#[derive(Deserialize)]
struct RenderData {
    #[serde(default)]
    run: Option<Value>,
}

/// The dgx-avatar engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum AvatarEngine {
    /// `MuseTalk`.
    Musetalk,
    /// `EchoMimic`.
    Echomimic,
}

impl AvatarEngine {
    fn as_str(self) -> &'static str {
        match self {
            Self::Musetalk => "musetalk",
            Self::Echomimic => "echomimic",
        }
    }
}

/// One avatar template on the endpoint.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct AvatarTemplateView {
    /// Template path on the endpoint.
    pub path: String,
    /// Display name.
    pub name: String,
    /// Size in bytes.
    pub size_bytes: f64,
}

/// `GET /api/creator/avatar/templates`'s `data`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct AvatarTemplatesView {
    /// Templates.
    pub templates: Vec<AvatarTemplateView>,
    /// Folders searched.
    pub folders: Vec<String>,
}

/// `GET /api/creator/avatar/job`'s `data`. `state` and `stage` are open strings.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct AvatarJobStatusView {
    /// Job state.
    pub state: String,
    /// Current stage.
    pub stage: String,
    /// Human message.
    pub message: String,
    /// Failure text.
    #[serde(default)]
    pub error: Option<String>,
    /// The stored artifact, once done.
    #[serde(default)]
    pub artifact_id: Option<String>,
}

/// Overlay text composed onto the avatar render.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AvatarCompose {
    /// Title.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Subtitle.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    /// Caption text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caption_text: Option<String>,
}

/// `POST /api/creator/avatar/render` body. `tuning` values are numbers or strings, so they stay JSON.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatorAvatarRenderInput {
    /// Endpoint id.
    pub endpoint_id: String,
    /// Engine.
    pub engine: AvatarEngine,
    /// Template path on the endpoint.
    pub template_path: String,
    /// Text to speak.
    pub text: String,
    /// Voice id.
    pub voice: String,
    /// Engine tuning knobs (`Record<string, number | string>`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tuning: Option<serde_json::Map<String, Value>>,
    /// Overlay text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compose: Option<AvatarCompose>,
}

/// `creatorAvatarRender`'s `data`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct AvatarRenderStarted {
    /// Local job id.
    pub job_id: String,
    /// Job id on the endpoint.
    pub remote_job_id: String,
}

/// `HyperFrames` output container.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum HyperframesFormat {
    /// MP4.
    Mp4,
    /// `WebM`.
    Webm,
    /// MOV.
    Mov,
}

/// `HyperFrames` quality.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum HyperframesQuality {
    /// Draft.
    Draft,
    /// Standard.
    Standard,
    /// High.
    High,
}

/// `creatorHyperframesRender` body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HyperframesRenderInput {
    /// Local project directory.
    pub project_dir: String,
    /// Output container.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<HyperframesFormat>,
    /// Quality.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quality: Option<HyperframesQuality>,
}

/// A started job (`{ jobId }`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct JobStarted {
    /// Job id.
    pub job_id: String,
}

/// `OpenFilm` output container.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum OpenfilmFormat {
    /// MP4.
    Mp4,
    /// `WebM`.
    Webm,
    /// MOV.
    Mov,
}

/// `creatorOpenfilmLook` body.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenfilmLookInput {
    /// Local `film.html` project directory.
    pub project_dir: String,
    /// Endpoint id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub endpoint_id: Option<String>,
    /// One time to look at, in seconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<f64>,
    /// A time range `[from, to]`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub range: Option<[f64; 2]>,
    /// Frame count.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<u32>,
}

/// `creatorOpenfilmRender` body.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenfilmRenderInput {
    /// Local `film.html` project directory.
    pub project_dir: String,
    /// Endpoint id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub endpoint_id: Option<String>,
    /// Output container.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<OpenfilmFormat>,
    /// Frames per second.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fps: Option<f64>,
    /// Render at 4K.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub four_k: Option<bool>,
    /// Motion blur.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blur: Option<bool>,
}

/// An `OpenFilm` look or render job that started (`{ jobId, note }`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct OpenfilmJobStarted {
    /// Job id; settle it with [`Client::creator_openfilm_job`].
    pub job_id: String,
    /// The runner's note.
    pub note: String,
}

/// The `look` verdict of an `OpenFilm` look job.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct OpenfilmLookVerdictView {
    /// The look passed.
    pub ok: bool,
    /// Runner exit code, `None` when it never exited.
    pub exit_code: Option<i64>,
    /// Headline.
    pub head: String,
    /// Errors.
    pub errors: Vec<String>,
    /// Warnings.
    pub warnings: Vec<String>,
    /// Checks passed.
    pub passed: Vec<String>,
    /// Notes.
    pub notes: Vec<String>,
    /// Artifact ids of the stored contact-sheet and frame PNGs.
    pub sheets: Vec<String>,
}

/// `OpenFilm` job state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum OpenfilmJobState {
    /// Queued.
    Queued,
    /// Running.
    Running,
    /// Done.
    Done,
    /// Failed.
    Failed,
    /// Cancelled.
    Cancelled,
    /// Refused.
    Refused,
    /// `unknown` from the engine, or a state this client does not know.
    #[serde(other)]
    Unknown,
}

/// `OpenFilm` job kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum OpenfilmJobKind {
    /// A look (contact sheet) job.
    Look,
    /// A render job.
    Render,
}

/// `GET /api/creator/openfilm/job`'s `data`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct OpenfilmJobView {
    /// Job id.
    pub job_id: String,
    /// Look or render.
    pub kind: OpenfilmJobKind,
    /// State.
    pub state: OpenfilmJobState,
    /// Failure text (empty when none).
    pub error: String,
    /// Stored artifact ids.
    pub artifacts: Vec<String>,
    /// The look verdict (look jobs), else `None`.
    pub look: Option<OpenfilmLookVerdictView>,
}

impl Client {
    /// `creatorMixerTracks`: the library tracks that can play together and their shared format.
    /// `None` when the engine has nothing, or answered a format the mixer cannot render (fail-closed).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn creator_mixer_tracks(&self) -> Result<Option<MixerTracksPayload>, ApiError> {
        Ok(self
            .get_data::<MixerTracksPayload>("/api/creator/mixer/tracks")
            .await?
            .filter(MixerTracksPayload::renderable))
    }

    /// `creatorMixerRender`: render and save a mix. The route answers [`RenderMixResult`] top-level; a refusal
    /// keeps the server's words, and an `ok` report without its measurements becomes a named refusal.
    ///
    /// # Errors
    ///
    /// [`ApiError::Transport`] when the engine cannot be reached; [`ApiError::Decode`] when the body is not JSON.
    pub async fn creator_mixer_render(
        &self,
        req: &MixerRenderRequest<'_>,
    ) -> Result<RenderMixResult, ApiError> {
        let res = self
            .post("/api/creator/mixer/render", req)?
            .send()
            .await
            .map_err(ApiError::from_reqwest)?;
        let body: Value =
            lucid_base::json::from_slice(&res.bytes().await.map_err(ApiError::from_reqwest)?)
                .map_err(ApiError::from)?;
        if body.get("ok").and_then(Value::as_bool) != Some(true) {
            let error = body
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("The mixer refused the render and did not say why.");
            return Ok(RenderMixResult::refused(error.to_owned()));
        }
        Ok(serde_json::from_value::<RenderMixResult>(body)
            .ok()
            .filter(|r| r.track_id.is_some() && r.peak.is_some() && r.clipped.is_some())
            .unwrap_or_else(|| {
                RenderMixResult::refused(
                    "The mixer answered with a report this build cannot read.".to_owned(),
                )
            }))
    }

    /// `creatorRender`: run a `ComfyUI` render pipeline. A reply without a run is `ok: false` with the server's
    /// error (or a named refusal); a reply with a run keeps its own `ok` and `error`.
    ///
    /// # Errors
    ///
    /// [`ApiError::Transport`] when the engine cannot be reached; [`ApiError::Decode`] when the body is not JSON.
    pub async fn creator_render(
        &self,
        req: &CreatorRenderRequest<'_>,
    ) -> Result<CreatorRenderResult, ApiError> {
        let res = self
            .post("/api/creator/render", req)?
            .send()
            .await
            .map_err(ApiError::from_reqwest)?;
        let body: RenderBody =
            lucid_base::json::from_slice(&res.bytes().await.map_err(ApiError::from_reqwest)?)
                .map_err(ApiError::from)?;
        match body.data.and_then(|d| d.run).filter(is_pipeline_run_view) {
            Some(run) => Ok(CreatorRenderResult {
                ok: body.ok == Some(true),
                error: body.error,
                run: Some(run),
            }),
            None => Ok(CreatorRenderResult {
                ok: false,
                error: Some(body.error.unwrap_or_else(|| {
                    "The render service answered with a run this build cannot read.".to_owned()
                })),
                run: None,
            }),
        }
    }
}

/// `isPipelineRunView` (`creator_pipeline.ts`): the fail-closed shape gate for a render run. A malformed run is
/// refused rather than painted.
fn is_pipeline_run_view(v: &Value) -> bool {
    let s = |o: &Value, k: &str| o.get(k).is_some_and(Value::is_string);
    let all = |k: &str, f: &dyn Fn(&Value) -> bool| {
        v.get(k)
            .and_then(Value::as_array)
            .is_some_and(|a| a.iter().all(f))
    };
    let media = |m: &Value| {
        [
            "id", "file", "mime", "sha256", "kind", "prompt", "model", "scanned",
        ]
        .iter()
        .all(|k| s(m, k))
            && m.get("bytes").is_some_and(Value::is_number)
    };
    let refusal = |r: &Value| s(r, "filename") && s(r, "reason");
    v.get("ok").is_some_and(Value::is_boolean)
        && ["error", "jobId", "promptId", "stage", "kind", "note"]
            .iter()
            .all(|k| s(v, k))
        && all("media", &media)
        && all("refused", &refusal)
        && all("unresolved", &Value::is_string)
}

impl Client {
    /// `creatorAvatarTemplates`: the avatar templates on one endpoint for one engine.
    pub async fn creator_avatar_templates(
        &self,
        endpoint_id: &str,
        engine: AvatarEngine,
    ) -> CreatorCall<AvatarTemplatesView> {
        self.creator_call(
            Ok(self.get(&with_query(
                "/api/creator/avatar/templates",
                &[("endpointId", endpoint_id), ("engine", engine.as_str())],
            ))),
            "The avatar endpoint did not answer.",
            |_| true,
        )
        .await
    }

    /// `creatorAvatarRender`: start a dgx-avatar render.
    pub async fn creator_avatar_render(
        &self,
        input: &CreatorAvatarRenderInput,
    ) -> CreatorCall<AvatarRenderStarted> {
        self.creator_call(
            self.post("/api/creator/avatar/render", input),
            "The avatar service did not answer.",
            |_| true,
        )
        .await
    }

    /// `creatorAvatarJob`: one avatar job's status.
    pub async fn creator_avatar_job(&self, job_id: &str) -> CreatorCall<AvatarJobStatusView> {
        self.creator_call(
            Ok(self.get(&with_query("/api/creator/avatar/job", &[("jobId", job_id)]))),
            "The avatar service did not answer.",
            |_| true,
        )
        .await
    }

    /// `creatorHyperframesRender`: render a local `HyperFrames` project.
    pub async fn creator_hyperframes_render(
        &self,
        input: &HyperframesRenderInput,
    ) -> CreatorCall<JobStarted> {
        self.creator_call(
            self.post("/api/creator/hyperframes/render", input),
            "The HyperFrames renderer did not answer.",
            |_| true,
        )
        .await
    }

    /// `creatorOpenfilmLook`: look at a local `film.html` project; settle with [`Client::creator_openfilm_job`].
    pub async fn creator_openfilm_look(
        &self,
        input: &OpenfilmLookInput,
    ) -> CreatorCall<OpenfilmJobStarted> {
        self.creator_call(
            self.post("/api/creator/openfilm/look", input),
            "The OpenFilm runner did not answer.",
            |_| true,
        )
        .await
    }

    /// `creatorOpenfilmRender`: render a local `film.html` project; settle with [`Client::creator_openfilm_job`].
    pub async fn creator_openfilm_render(
        &self,
        input: &OpenfilmRenderInput,
    ) -> CreatorCall<OpenfilmJobStarted> {
        self.creator_call(
            self.post("/api/creator/openfilm/render", input),
            "The OpenFilm runner did not answer.",
            |_| true,
        )
        .await
    }

    /// `creatorOpenfilmJob`: one `OpenFilm` job's state.
    pub async fn creator_openfilm_job(&self, job_id: &str) -> CreatorCall<OpenfilmJobView> {
        self.creator_call(
            Ok(self.get(&with_query(
                "/api/creator/openfilm/job",
                &[("jobId", job_id)],
            ))),
            "The OpenFilm runner did not answer.",
            |_| true,
        )
        .await
    }
}

// uses CreatorCall, CuiVerdictView, ProbeResultView and encode_uri_component from group G2;
// CreatorArtifactView from group G3.
// G2 confirmed: `Client::creator_call(req, unreachable, gate) -> CreatorCall<T>` and CreatorCall fields
// `ok, error, data, cui, needs_approval` (built directly in `creator_cad_artifact`).

const CAD_UNREACHABLE: &str = "The CAD service did not answer.";

/// Who acted in one Drift activity entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum DriftActivitySource {
    /// The agent, through the drift_* tools.
    Agent,
    /// The user, in Drift itself.
    Ui,
    /// A source this client does not know.
    #[serde(other)]
    Unknown,
}

/// One Drift activity entry (`DriftActivityView`, `creator_drift_view.ts`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct DriftActivityView {
    /// Monotonic sequence number.
    pub seq: f64,
    /// When (epoch ms).
    #[serde(default)]
    pub at: f64,
    /// Who acted.
    pub source: DriftActivitySource,
    /// Drift tool name.
    pub tool: String,
    /// The call succeeded.
    #[serde(default)]
    pub ok: bool,
    /// One-line summary.
    pub summary: String,
    /// Can be undone from LUCID.
    #[serde(default)]
    pub undoable: bool,
    /// Drift project revision after the call, if known.
    #[serde(default)]
    pub revision: Option<f64>,
}

/// Where a Drift endpoint was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum DriftEndpointSource {
    /// Drift's own session file.
    Session,
    /// A declared endpoint.
    Declared,
    /// A source this client does not know.
    #[serde(other)]
    Unknown,
}

/// The Drift endpoint in use (`DriftEndpointView`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct DriftEndpointView {
    /// Endpoint id.
    pub id: String,
    /// Label.
    pub label: String,
    /// HTTP base URL.
    pub base_url: String,
    /// Where it came from.
    pub source: DriftEndpointSource,
    /// CUI verdict for it.
    pub cui: CuiVerdictView,
}

/// Drift's session file as the engine read it (`DriftStatusView.session`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct DriftSessionView {
    /// Session file path.
    #[serde(default)]
    pub path: String,
    /// The file exists.
    pub present: bool,
    /// Listening port.
    #[serde(default)]
    pub port: f64,
    /// Drift's pid.
    #[serde(default)]
    pub pid: f64,
    /// Why the file could not be read, or "".
    #[serde(default)]
    pub error: String,
}

/// `GET /api/creator/drift/status` `data` (`DriftStatusView`; never the token).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct DriftStatusView {
    /// drift.exe was found.
    pub installed: bool,
    /// drift.exe path.
    #[serde(default)]
    pub exe_path: String,
    /// The session file.
    pub session: DriftSessionView,
    /// The endpoint in use, if any.
    pub endpoint: Option<DriftEndpointView>,
    /// CUI lockdown is on.
    #[serde(default)]
    pub lockdown: bool,
    /// The last probe, if any.
    #[serde(default)]
    pub probe: Option<ProbeResultView>,
    /// Drift's version.
    #[serde(default)]
    pub version: String,
    /// Activity, newest first.
    pub activity: Vec<DriftActivityView>,
}

/// One image a Drift tool returned.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct DriftImageView {
    /// MIME type.
    pub mime_type: String,
    /// Base64 data.
    pub data: String,
}

/// `POST /api/creator/drift/call` `data` (`DriftCallView`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct DriftCallView {
    /// Tool name.
    pub tool: String,
    /// Drift reported a tool error.
    pub is_error: bool,
    /// Text output.
    #[serde(default)]
    pub text: String,
    /// Drift's structured payload, opaque (tool specific).
    #[serde(default)]
    pub payload: Value,
    /// Images.
    pub images: Vec<DriftImageView>,
    /// The activity entry recorded for this call. Optional here: the TS gate does not check it.
    #[serde(default)]
    pub entry: Option<DriftActivityView>,
}

/// `POST /api/creator/drift/library` `data`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct DriftLibraryImport {
    /// The stored artifact.
    pub artifact: CreatorArtifactView,
    /// The imported file's path.
    pub path: String,
}

/// `creatorDriftLibrary` input.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct DriftLibraryInput {
    /// File to import.
    pub path: String,
    /// Prompt provenance.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    /// Label.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

impl DriftLibraryInput {
    /// An import of `path` with no prompt or label.
    pub fn new(path: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            prompt: None,
            label: None,
        }
    }
}

/// A 2D or 3D extent (`min` and `max` carry 2 or 3 numbers) (`{ min, max }`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct CadBox {
    /// Minimum corner.
    pub min: Vec<f64>,
    /// Maximum corner.
    pub max: Vec<f64>,
}

/// One DXF layer.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct CadLayerView {
    /// Layer name.
    pub name: String,
    /// ACI color.
    #[serde(default)]
    pub color: f64,
    /// Entities on it.
    pub entity_count: f64,
}

/// One IFC storey.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct CadStoreyView {
    /// Storey name.
    pub name: String,
    /// Elevation.
    pub elevation: f64,
}

/// `POST /api/creator/cad/inspect` `data` (`CadInspectView`, tagged by `kind`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
#[non_exhaustive]
pub enum CadInspectView {
    /// A DXF drawing (`CadDxfInspect`), possibly converted from DWG.
    #[serde(rename_all = "camelCase")]
    Dxf {
        /// DXF version.
        version: String,
        /// Units.
        units: String,
        /// Layers.
        layers: Vec<CadLayerView>,
        /// Entity counts by type.
        entity_counts: BTreeMap<String, f64>,
        /// Drawing extents, `None` when empty.
        extents: Option<CadBox>,
        /// SVG preview.
        svg: String,
        /// `Some("dwg")` when converted.
        #[serde(default)]
        converted_from: Option<String>,
        /// The converted DXF's artifact id.
        #[serde(default)]
        dxf_artifact_id: Option<String>,
    },
    /// An IFC model (`CadIfcInspect`).
    #[serde(rename_all = "camelCase")]
    Ifc {
        /// IFC schema.
        schema: String,
        /// Project name.
        project_name: String,
        /// Element counts by type.
        counts: BTreeMap<String, f64>,
        /// Storeys.
        storeys: Vec<CadStoreyView>,
    },
    /// A STEP solid (`CadStepInspect`).
    Step {
        /// Solid count.
        solids: f64,
        /// Bounding box.
        bbox: CadBox,
        /// SVG preview.
        svg: String,
    },
}

/// One CAD artifact (`CadArtifactView`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct CadArtifactView {
    /// Artifact id.
    pub id: String,
    /// File name.
    pub name: String,
    /// Kind. Optional here: the TS gate does not check it.
    #[serde(default)]
    pub kind: String,
    /// Size.
    pub bytes: f64,
}

/// A `CadQuery` run's result (`CadModelResultView`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct CadModelResultView {
    /// The script ran.
    pub ok: bool,
    /// Produced files.
    pub artifacts: Vec<CadArtifactView>,
    /// SVG preview.
    #[serde(default)]
    pub svg: Option<String>,
    /// Run log.
    pub log: String,
    /// Failure text.
    #[serde(default)]
    pub error: Option<String>,
}

/// `POST /api/creator/cad/model` `data`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct CadModelReply {
    /// Job id, when the run became a job.
    #[serde(default)]
    pub job_id: Option<String>,
    /// The result.
    pub result: CadModelResultView,
}

/// A `CadQuery` output format (`CadOutput`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum CadOutput {
    /// STEP.
    Step,
    /// STL.
    Stl,
    /// SVG.
    Svg,
    /// DXF.
    Dxf,
}

/// `creatorCadModel` input. Send `approved: true` only after the user approved the run (the route answers
/// `needsApproval` first).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct CadModelInput {
    /// DGX CAD endpoint id.
    pub endpoint_id: String,
    /// `CadQuery` script.
    pub script: String,
    /// Wanted outputs.
    pub outputs: Vec<CadOutput>,
    /// Approved by the user; omitted when false (TS type is `approved?: true`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub approved: bool,
}

impl CadModelInput {
    /// An unapproved run.
    pub fn new(
        endpoint_id: impl Into<String>,
        script: impl Into<String>,
        outputs: Vec<CadOutput>,
    ) -> Self {
        Self {
            endpoint_id: endpoint_id.into(),
            script: script.into(),
            outputs,
            approved: false,
        }
    }
}

/// A fetched CAD artifact file.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct CadArtifactFile {
    /// File bytes.
    pub bytes: Vec<u8>,
    /// File name from `content-disposition`, else `<id>.bin`.
    pub name: String,
}

/// One mailbox file the engine refused.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct MailboxRejection {
    /// File name.
    pub file: String,
    /// Why.
    pub reason: String,
}

/// `POST /api/creator/endpoint/import-mailbox` `data`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct MailboxImport {
    /// Imported endpoint ids.
    pub imported: Vec<String>,
    /// Refused files.
    pub rejected: Vec<MailboxRejection>,
}

/// `POST /api/creator/design/state` `data` (`DesignStateAck`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct DesignStateAck {
    /// When saved (epoch ms).
    pub saved_at: f64,
    /// Newest queued op batch.
    pub latest_seq: f64,
    /// Batches dropped. Optional here: the TS gate does not check it.
    #[serde(default)]
    pub dropped: f64,
}

/// `designPushState` input. `doc` (`DesignDoc`) and `manifest` (`AgentManifest`) are large harness types kept
/// opaque as JSON.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct DesignStateInput {
    /// The design document, opaque.
    pub doc: Value,
    /// The agent manifest, opaque.
    pub manifest: Value,
    /// Thumbnail PNG, base64.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thumb_b64: Option<String>,
}

impl DesignStateInput {
    /// A push without a thumbnail.
    pub const fn new(doc: Value, manifest: Value) -> Self {
        Self {
            doc,
            manifest,
            thumb_b64: None,
        }
    }
}

/// One queued agent batch (`DesignOpBatch`): applied as one undo step, only to doc `doc_id`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct DesignOpBatch {
    /// Sequence number.
    pub seq: f64,
    /// Queued at (epoch ms).
    pub at: f64,
    /// The ops (`DesignOp[]`), opaque; the editor re-validates each.
    pub ops: Vec<Value>,
    /// Who queued it.
    pub source: String,
    /// Target doc.
    pub doc_id: String,
}

/// `GET /api/creator/design/ops` `data` (`DesignOpsPull`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct DesignOpsPull {
    /// Batches after `since`.
    pub ops: Vec<DesignOpBatch>,
    /// Newest seq.
    pub latest: f64,
}

/// `designAckOps` input.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct DesignOpsAck {
    /// Batch seq.
    pub seq: u64,
    /// Ops applied.
    pub applied: u64,
    /// Per-op errors.
    pub errors: Vec<String>,
}

impl DesignOpsAck {
    /// An ack for `seq`.
    pub const fn new(seq: u64, applied: u64, errors: Vec<String>) -> Self {
        Self {
            seq,
            applied,
            errors,
        }
    }
}

/// A Design export format (`DesignExportKind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum DesignExportKind {
    /// PNG.
    Png,
    /// GIF.
    Gif,
    /// APNG.
    Apng,
    /// SVG.
    Svg,
    /// PSD.
    Psd,
    /// PSB.
    Psb,
    /// Native design file.
    Design,
}

/// One file of a `HyperFrames` project export.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct DesignExportFile {
    /// Relative path.
    pub path: String,
    /// Bytes, base64.
    pub data_b64: String,
}

impl DesignExportFile {
    /// One file.
    pub fn new(path: impl Into<String>, data_b64: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            data_b64: data_b64.into(),
        }
    }
}

/// `designExport` input: one file of `kind`, or a `HyperFrames` project (`kind: "hyperframes"`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum DesignExportInput {
    /// One file.
    File {
        /// Format.
        kind: DesignExportKind,
        /// Name.
        name: String,
        /// Bytes, base64.
        data_b64: String,
    },
    /// A `HyperFrames` project.
    Hyperframes {
        /// Project name.
        name: String,
        /// Files.
        files: Vec<DesignExportFile>,
    },
}

impl DesignExportInput {
    fn body(&self) -> Value {
        match self {
            Self::File {
                kind,
                name,
                data_b64,
            } => json!({ "kind": kind, "name": name, "dataB64": data_b64 }),
            Self::Hyperframes { name, files } => {
                json!({ "kind": "hyperframes", "name": name, "files": files })
            }
        }
    }
}

/// A stored Design artifact (`DesignArtifactView`). Defined here (G5); the vision group's `UpscaleResult` uses it too.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct DesignArtifactView {
    /// Artifact id.
    pub id: String,
    /// Kind.
    #[serde(default)]
    pub kind: Option<String>,
    /// MIME type.
    #[serde(default)]
    pub mime: Option<String>,
    /// Size.
    #[serde(default)]
    pub bytes: Option<f64>,
    /// Title.
    #[serde(default)]
    pub title: Option<String>,
}

/// `POST /api/creator/design/export` `data` (`DesignExportResult`): at least one field is set.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct DesignExportResult {
    /// The stored artifact.
    #[serde(default)]
    pub artifact: Option<DesignArtifactView>,
    /// The written project folder (`HyperFrames`).
    #[serde(default)]
    pub project_dir: Option<String>,
}

/// The file name in a `content-disposition` header, percent-decoded (bridge regex
/// `filename\*?=(?:UTF-8'')?"?([^";]+)"?`, case-insensitive).
fn disposition_name(header: &str) -> Option<String> {
    let lower = header.to_ascii_lowercase();
    let at = lower.find("filename")?;
    let rest = header[at + "filename".len()..]
        .strip_prefix('*')
        .unwrap_or(&header[at + "filename".len()..]);
    let rest = rest.strip_prefix('=')?;
    let rest = if rest.len() >= 7 && rest[..7].eq_ignore_ascii_case("utf-8''") {
        &rest[7..]
    } else {
        rest
    };
    let rest = rest.strip_prefix('"').unwrap_or(rest);
    let raw: &str = rest.split(['"', ';']).next().filter(|s| !s.is_empty())?;
    Some(percent_decode(raw))
}

/// `decodeURIComponent`, lossy on bad UTF-8 (the TS throws, which the bridge turns into "did not answer").
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = b
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match (b[i], hex) {
            (b'%', Some(v)) => {
                out.push(v);
                i += 3;
            }
            (c, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

impl Client {
    /// `creatorDriftStatus`: `GET /api/creator/drift/status[?since=<since>]`. `since` is the highest activity seq
    /// already seen.
    pub async fn creator_drift_status(&self, since: Option<u64>) -> CreatorCall<DriftStatusView> {
        let path = since.map_or_else(
            || "/api/creator/drift/status".to_owned(),
            |s| format!("/api/creator/drift/status?since={s}"),
        );
        self.creator_call(
            Ok(self.get(&path)),
            "The engine did not answer about Drift.",
            |_: &DriftStatusView| true,
        )
        .await
    }

    /// `creatorDriftCall`: `POST /api/creator/drift/call` with `{ tool, args }`; `args` defaults to `{}`.
    pub async fn creator_drift_call(
        &self,
        tool: &str,
        args: Option<&Value>,
    ) -> CreatorCall<DriftCallView> {
        let empty = json!({});
        let body = json!({ "tool": tool, "args": args.unwrap_or(&empty) });
        self.creator_call(
            self.post("/api/creator/drift/call", &body),
            "Drift did not answer. In Drift: Settings -> Agent access -> On, then Refresh.",
            |_: &DriftCallView| true,
        )
        .await
    }

    /// `creatorDriftLibrary`: `POST /api/creator/drift/library`, importing a Drift export into the library.
    pub async fn creator_drift_library(
        &self,
        input: &DriftLibraryInput,
    ) -> CreatorCall<DriftLibraryImport> {
        self.creator_call(
            self.post("/api/creator/drift/library", input),
            "The library import did not answer.",
            |_: &DriftLibraryImport| true,
        )
        .await
    }

    /// `creatorCadInspect`: `POST /api/creator/cad/inspect?endpointId=&name=` with the raw file bytes as the body,
    /// typed `application/json` on purpose (the origin guard admits only that; the route reads bytes).
    pub async fn creator_cad_inspect(
        &self,
        endpoint_id: &str,
        name: &str,
        bytes: Vec<u8>,
    ) -> CreatorCall<CadInspectView> {
        let path = format!(
            "/api/creator/cad/inspect?endpointId={}&name={}",
            encode_uri_component(endpoint_id),
            encode_uri_component(name)
        );
        self.creator_call(
            Ok(self.post_bytes(&path, bytes)),
            CAD_UNREACHABLE,
            |_: &CadInspectView| true,
        )
        .await
    }

    /// `creatorCadModel`: `POST /api/creator/cad/model`, a `CadQuery` run. A first, unapproved call usually answers
    /// `needs_approval`; resend with `approved = true` after the user agrees.
    pub async fn creator_cad_model(&self, input: &CadModelInput) -> CreatorCall<CadModelReply> {
        self.creator_call(
            self.post("/api/creator/cad/model", input),
            CAD_UNREACHABLE,
            |_: &CadModelReply| true,
        )
        .await
    }

    /// `creatorCadArtifact`: `GET /api/creator/cad/artifact?endpointId=&id=`. A JSON answer is a refusal; anything
    /// else is the file. The name comes from `content-disposition`, else `<id>.bin`.
    ///
    /// Never errors: refusals and transport failures fold into [`CreatorCall`].
    pub async fn creator_cad_artifact(
        &self,
        endpoint_id: &str,
        id: &str,
    ) -> CreatorCall<CadArtifactFile> {
        let path = format!(
            "/api/creator/cad/artifact?endpointId={}&id={}",
            encode_uri_component(endpoint_id),
            encode_uri_component(id)
        );
        let refused = |error: String| CreatorCall {
            ok: false,
            error: Some(error),
            data: None,
            cui: None,
            needs_approval: false,
        };
        let Ok(res) = self.get(&path).send().await else {
            return refused(CAD_UNREACHABLE.to_owned());
        };
        let header = |k: reqwest::header::HeaderName| {
            res.headers()
                .get(k)
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default()
                .to_owned()
        };
        if header(reqwest::header::CONTENT_TYPE).contains("application/json") {
            let Some(body) = res
                .bytes()
                .await
                .ok()
                .and_then(|b| lucid_base::json::from_slice::<Value>(&b).ok())
            else {
                return refused(CAD_UNREACHABLE.to_owned());
            };
            return refused(
                body.get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("The CAD artifact was refused.")
                    .to_owned(),
            );
        }
        if !res.status().is_success() {
            return refused(format!(
                "The CAD artifact could not be fetched (HTTP {}).",
                res.status().as_u16()
            ));
        }
        let name = disposition_name(&header(reqwest::header::CONTENT_DISPOSITION))
            .unwrap_or_else(|| format!("{id}.bin"));
        match res.bytes().await {
            Ok(b) => CreatorCall {
                ok: true,
                error: None,
                data: Some(CadArtifactFile {
                    bytes: b.to_vec(),
                    name,
                }),
                cui: None,
                needs_approval: false,
            },
            Err(_) => refused(CAD_UNREACHABLE.to_owned()),
        }
    }

    /// `creatorImportMailbox`: `POST /api/creator/endpoint/import-mailbox` with `{}`, importing endpoint
    /// declarations dropped in the mailbox folder.
    pub async fn creator_import_mailbox(&self) -> CreatorCall<MailboxImport> {
        self.creator_call(
            self.post("/api/creator/endpoint/import-mailbox", &json!({})),
            "The endpoint mailbox did not answer.",
            |_: &MailboxImport| true,
        )
        .await
    }

    /// `designPushState`: `POST /api/creator/design/state`, the editor's doc and agent manifest.
    pub async fn design_push_state(&self, input: &DesignStateInput) -> CreatorCall<DesignStateAck> {
        self.creator_call(
            self.post("/api/creator/design/state", input),
            "The Design state route did not answer.",
            |d: &DesignStateAck| d.saved_at.is_finite() && d.latest_seq.is_finite(),
        )
        .await
    }

    /// `designPullOps`: `GET /api/creator/design/ops?since=<since>`. The gate refuses more than 1000 batches or a
    /// batch of more than 200 ops, like `isDesignOpsPull`.
    pub async fn design_pull_ops(&self, since: u64) -> CreatorCall<DesignOpsPull> {
        self.creator_call(
            Ok(self.get(&format!("/api/creator/design/ops?since={since}"))),
            "The Design ops route did not answer.",
            |d: &DesignOpsPull| d.ops.len() <= 1000 && d.ops.iter().all(|b| b.ops.len() <= 200),
        )
        .await
    }

    /// `designAckOps`: `POST /api/creator/design/ops/ack`. `data` is whatever the engine answered, opaque.
    pub async fn design_ack_ops(&self, input: &DesignOpsAck) -> CreatorCall<Value> {
        self.creator_call(
            self.post("/api/creator/design/ops/ack", input),
            "The Design ops route did not answer.",
            |_: &Value| true,
        )
        .await
    }

    /// `designExport`: `POST /api/creator/design/export`, one file or a `HyperFrames` project. The gate refuses
    /// a result with neither `artifact` nor `projectDir`, an artifact id over 200 chars or a dir over 4096.
    pub async fn design_export(
        &self,
        input: &DesignExportInput,
    ) -> CreatorCall<DesignExportResult> {
        self.creator_call(
            self.post("/api/creator/design/export", &input.body()),
            "The Design export route did not answer.",
            |d: &DesignExportResult| {
                (d.artifact.is_some() || d.project_dir.is_some())
                    && d.project_dir
                        .as_ref()
                        .is_none_or(|p| p.chars().count() <= 4096)
                    && d.artifact
                        .as_ref()
                        .is_none_or(|a| a.id.chars().count() <= 200)
            },
        )
        .await
    }
}

// uses CreatorCall and `Client::creator_call` from group G2 (signature confirmed with G2).

/// The engine's words when a DGX vision route does not answer (bridge.ts `visionCall`/`visionJob`).
const VISION_UNREACHABLE: &str = "The DGX vision route did not answer.";

/// One DGX vision operation (`VisionOp` in `desktop/renderer/design_api.ts`), the last path segment of
/// `POST /api/creator/vision/<op>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum VisionOp {
    /// `segment`: masks for a point or box.
    Segment,
    /// `decompose`: layers; a job on the box (answers `{ jobId }`).
    Decompose,
    /// `matte`: alpha matte.
    Matte,
    /// `inpaint`: fill a masked region.
    Inpaint,
    /// `upscale`: super-resolution; a job on the box (answers `{ jobId }`).
    Upscale,
    /// `depth`: depth map.
    Depth,
    /// `label`: region labels.
    Label,
    /// `vectorize`: raster to vector.
    Vectorize,
}

impl VisionOp {
    /// The wire name, as it appears in the route path.
    pub fn as_str(self) -> &'static str {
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
}

/// A DGX vision job's state (`VisionJobStatus` in `desktop/renderer/design_api.ts`), from
/// `GET /api/creator/vision/job`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct VisionJobStatus {
    /// Job state (open set, e.g. `queued`, `running`, `done`, `error`); at most 32 chars per the gate.
    pub state: String,
    /// Progress. Typed `number` in TS but the gate `isVisionJobStatus` admits it missing, so optional here.
    #[serde(default)]
    pub progress: Option<f64>,
    /// Human-readable status line.
    #[serde(default)]
    pub message: Option<String>,
    /// Failure words when the job failed.
    #[serde(default)]
    pub error: Option<String>,
    /// The op's result (decompose layers, upscaled image); opaque and op-specific, so raw JSON.
    #[serde(default)]
    pub result: Option<Value>,
}

impl Client {
    /// `visionCall`: `POST /api/creator/vision/<op>` with `body` (an object: `image`, optional `endpointId`
    /// and op-specific fields). Creator build only. `decompose` and `upscale` answer `{ jobId }` (poll
    /// [`Client::vision_job`]); the other ops answer their result directly. The payload is opaque, so
    /// `data` is raw JSON; a `null` or missing `data` on `ok: true` is refused as unreadable.
    ///
    /// Engine routes (`desktop/dev.ts`): `GET /api/creator/vision/job?jobId=` and
    /// `POST /api/creator/vision/{segment,decompose,matte,inpaint,upscale,depth,label,vectorize}`.
    ///
    /// Never errors: refusals, transport and decode failures fold into [`CreatorCall`] as in `creatorCall`.
    pub async fn vision_call(&self, op: VisionOp, body: &Value) -> CreatorCall<Value> {
        let path = format!("/api/creator/vision/{}", op.as_str());
        self.creator_call(self.post(&path, body), VISION_UNREACHABLE, |d: &Value| {
            !d.is_null()
        })
        .await
    }

    /// `visionJob`: `GET /api/creator/vision/job?jobId=<jobId>` (jobId form-encoded by reqwest: a space is `+`, not `%20` as `encodeURIComponent`; the engine's `URLSearchParams` decodes both). Creator build only.
    /// The gate refuses a `state` longer than 32 chars, like `isVisionJobStatus`.
    ///
    /// Never errors: refusals, transport and decode failures fold into [`CreatorCall`] as in `creatorCall`.
    pub async fn vision_job(&self, job_id: &str) -> CreatorCall<VisionJobStatus> {
        let req = self.get(&with_query("/api/creator/vision/job", &[("jobId", job_id)]));
        self.creator_call(Ok(req), VISION_UNREACHABLE, |d: &VisionJobStatus| {
            d.state.chars().count() <= 32 && d.progress.is_none_or(f64::is_finite)
        })
        .await
    }
}
