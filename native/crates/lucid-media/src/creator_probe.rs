// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/creator_probe.ts` (CREATOR-1, ADR-0292): capability probes.
//!
//! A probe asks the thing itself and reports exactly what the answer proves. `ComfyUI` and `ElevenLabs`
//! publish what they can do; a user's own HTTP service only answers "I am here"; a desktop app is attested by
//! its executable. A dead endpoint is a state, not an error. Results are in memory and time-stamped, because
//! an answer goes stale when the user installs a node or a tunnel drops.

use std::ffi::OsString;

use lucid_policy::creator_registry::{CreatorCapabilityId, CreatorEndpointDef, CreatorProviderId};
use serde::Serialize;
use serde_json::{Value, json};

use crate::creator_dgx_avatar::{AvatarEngine, avatar_health_capabilities, parse_avatar_health};
use crate::creator_dgx_cad::{cad_health_capabilities, parse_cad_health};
use crate::creator_dgx_vision::{
    parse_vision_health, vision_health_capabilities, vision_health_detail,
};
use crate::creator_drift::{
    DRIFT_SESSION_ENDPOINT_ID, DriftClient, DriftSessionState, default_drift_exe_paths,
};
use crate::creator_hyperframes::{HyperframesDeclared, hyperframes_version_argv};
use crate::creator_image::{
    ComfyBody, ComfyMethod, ComfyRequest, ComfyTransport, MAX_JSON_BYTES, may_contact,
};
use crate::creator_openfilm::openfilm_version_argv;
use crate::dgx_client::{base_url, shown};
use crate::jsutil::{js_trim, parse_json, slice_utf16};

use CreatorCapabilityId as Cap;
use CreatorProviderId as Id;

/// What a probe found. `Skipped`: nothing to ask.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum ProbeState {
    /// Answered and proved what it lists.
    Ready,
    /// The credential was refused or is missing.
    Unauthorized,
    /// No usable answer.
    Unreachable,
    /// Not on this machine.
    NotInstalled,
    /// Answered, but proves nothing LUCID uses.
    NoCapabilities,
    /// Nothing to probe.
    Skipped,
}

/// One provider's answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeResult {
    /// The provider.
    pub provider_id: CreatorProviderId,
    /// What was found.
    pub state: ProbeState,
    /// When, epoch ms.
    pub at: i64,
    /// How long it took.
    pub latency_ms: i64,
    /// One line for the UI. Never a credential.
    pub detail: String,
    /// What the answer proves.
    pub attested: Vec<CreatorCapabilityId>,
    /// The version, when the tool gave one.
    pub version: String,
}

/// An answer older than this is stale.
pub const PROBE_FRESH_MS: i64 = 120_000;
/// An answer this old is not used.
pub const PROBE_STALE_MS: i64 = 900_000;

/// How old an answer is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum ProbeFreshness {
    /// Recent.
    Fresh,
    /// Old but usable.
    Stale,
    /// Too old.
    Expired,
}

/// The freshness at `now` of an answer from `at`.
pub fn probe_freshness(at: i64, now: i64) -> ProbeFreshness {
    let age = now.saturating_sub(at);
    if at <= 0 || age >= PROBE_STALE_MS {
        ProbeFreshness::Expired
    } else if age >= PROBE_FRESH_MS {
        ProbeFreshness::Stale
    } else {
        ProbeFreshness::Fresh
    }
}

/// What the engine's own Whistle check answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum WhistleState {
    /// Transcribed.
    Ready,
    /// Assets missing.
    NotInstalled,
    /// Assets there, but it did not run.
    Unreachable,
}

/// The engine's check: it verifies the staged assets, starts the worker and transcribes silence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WhistleProbeAnswer {
    /// The outcome.
    pub state: WhistleState,
    /// The reason, or what `Ready` proved.
    pub detail: String,
    /// The model's version.
    pub version: String,
}

/// What a probe needs besides the network ([`ComfyTransport`]).
pub trait ProbeHost: ComfyTransport {
    /// Run a fixed argv without a shell, with a deadline and a bound on the output.
    ///
    /// # Errors
    ///
    /// A missing binary, a timeout or a non-zero exit.
    fn exec(&mut self, argv: &[String]) -> Result<String, String>;
    /// Whether a path exists.
    fn exists(&self, path: &str) -> bool;
    /// Epoch ms.
    fn now(&mut self) -> i64;
    /// The provider's secret from the environment or the vault; empty when there is none. Never logged.
    fn secret(&mut self, provider: CreatorProviderId) -> String;
    /// Drift's session file, read fresh. The token in it only reaches an `authorization` header.
    fn drift_session(&mut self) -> Option<DriftSessionState>;
    /// The engine's Whistle check. `None`: this engine has none, so Whistle is not installed.
    fn whistle(&mut self) -> Option<Result<WhistleProbeAnswer, String>>;
    /// Node's platform name: `win32`, `darwin` or `linux`.
    fn platform(&self) -> &str;
    /// The engine's environment (`std::env::vars_os`).
    fn env(&self) -> &[(OsString, OsString)];
    /// The deadline of one request.
    fn timeout_ms(&self) -> u64 {
        8_000
    }
}

/// An answer in the making.
struct Probe {
    provider_id: CreatorProviderId,
    started_at: i64,
}

impl Probe {
    fn start(host: &mut impl ProbeHost, provider_id: CreatorProviderId) -> Self {
        Self {
            provider_id,
            started_at: host.now(),
        }
    }

    fn end(
        &self,
        host: &mut impl ProbeHost,
        state: ProbeState,
        detail: impl Into<String>,
    ) -> ProbeResult {
        let now = host.now();
        ProbeResult {
            provider_id: self.provider_id,
            state,
            at: now,
            latency_ms: now.saturating_sub(self.started_at).max(0),
            detail: detail.into(),
            attested: Vec::new(),
            version: String::new(),
        }
    }
}

fn skipped(host: &mut impl ProbeHost, provider: CreatorProviderId, detail: &str) -> ProbeResult {
    Probe::start(host, provider).end(host, ProbeState::Skipped, detail)
}

// ── ComfyUI: capability discovery from the installed node set ────────────────

/// Node classes that prove a capability.
const COMFY_CAPABILITY_NODES: [(Cap, &[&str]); 6] = [
    (Cap::Image, &["SaveImage", "PreviewImage"]),
    (
        Cap::Video,
        &[
            "SaveAnimatedWEBP",
            "SaveAnimatedPNG",
            "VHS_VideoCombine",
            "SaveWEBM",
        ],
    ),
    (Cap::Model3d, &["SaveGLB", "Load3D", "Preview3D"]),
    (Cap::AssetImport, &["LoadImage", "LoadImageMask"]),
    (
        Cap::WorkflowRun,
        &["KSampler", "KSamplerAdvanced", "SamplerCustom"],
    ),
    (Cap::RuntimeFeedback, &["PreviewImage", "SaveImage"]),
];

/// Which capabilities an `/object_info` reply proves. An unknown shape proves nothing.
pub fn attest_comfy_capabilities(object_info: &Value) -> Vec<CreatorCapabilityId> {
    let Some(present) = object_info.as_object() else {
        return Vec::new();
    };
    COMFY_CAPABILITY_NODES
        .iter()
        .filter(|(_, nodes)| nodes.iter().any(|n| present.contains_key(*n)))
        .map(|&(capability, _)| capability)
        .collect()
}

// ── ElevenLabs: the documented model flags ───────────────────────────────────

const ELEVEN_FLAG_CAPABILITY: [(&str, Cap); 4] = [
    ("can_do_text_to_speech", Cap::Tts),
    ("can_do_voice_conversion", Cap::Dubbing),
    ("can_use_speaker_boost", Cap::VoiceClone),
    ("can_use_style", Cap::VoiceDesign),
];

/// Which capabilities an `ElevenLabs` `/v1/models` reply proves. A flag nobody set proves nothing.
pub fn attest_eleven_capabilities(models: &Value) -> Vec<CreatorCapabilityId> {
    let mut out = Vec::new();
    for model in models.as_array().into_iter().flatten() {
        for (flag, capability) in ELEVEN_FLAG_CAPABILITY {
            if model[flag] == true && !out.contains(&capability) {
                out.push(capability);
            }
        }
    }
    // Streaming and alignment ride the same synthesis endpoint.
    if out.contains(&Cap::Tts) {
        out.extend([Cap::StreamingAudio, Cap::Alignment]);
    }
    out
}

// ── the adapters ─────────────────────────────────────────────────────────────

/// What a `GET` gave.
enum Read {
    /// No usable answer, or a 2xx that is not JSON.
    Silent,
    /// 401 or 403.
    Refused,
    /// A 2xx with JSON.
    Json(Value),
    /// Any other status.
    Failed(u16),
}

/// A token rides a header, never the URL.
fn get(host: &mut impl ProbeHost, url: &str, provider: CreatorProviderId, secret: &str) -> Read {
    if !may_contact(url) {
        return Read::Silent;
    }
    let headers = if secret.is_empty() {
        Vec::new()
    } else if provider == Id::ElevenLabs {
        vec![("xi-api-key".to_string(), secret.to_string())]
    } else {
        vec![("authorization".to_string(), format!("Bearer {secret}"))]
    };
    let request = ComfyRequest {
        method: ComfyMethod::Get,
        url,
        headers,
        body: ComfyBody::None,
        timeout_ms: host.timeout_ms(),
        max_bytes: MAX_JSON_BYTES,
    };
    let Ok(reply) = host.send(&request) else {
        return Read::Silent;
    };
    match reply.status {
        401 | 403 => Read::Refused,
        200..300 if reply.body.len() <= MAX_JSON_BYTES => {
            parse_json(&reply.body).map_or(Read::Silent, Read::Json)
        }
        200..300 => Read::Silent,
        status => Read::Failed(status),
    }
}

/// `ComfyUI`: `/object_info` proves reachability and lists what this install can do.
pub fn probe_comfyui(host: &mut impl ProbeHost, ep: &CreatorEndpointDef) -> ProbeResult {
    let probe = Probe::start(host, Id::ComfyUi);
    let base = base_url(ep.base_url.as_deref().unwrap_or(""));
    if base.is_empty() {
        return probe.end(
            host,
            ProbeState::Skipped,
            "No base URL is declared for this endpoint.",
        );
    }
    let secret = host.secret(Id::ComfyUi);
    let read = get(host, &format!("{base}/object_info"), Id::ComfyUi, &secret);
    let base = shown(&base);
    let body = match read {
        Read::Refused => {
            let detail = format!("{base} refused the credential.");
            return probe.end(host, ProbeState::Unauthorized, detail);
        }
        Read::Silent => {
            let detail = format!("{base} did not answer.");
            return probe.end(host, ProbeState::Unreachable, detail);
        }
        Read::Failed(status) => {
            let detail = format!("{base} answered {status}.");
            return probe.end(host, ProbeState::Unreachable, detail);
        }
        Read::Json(body) => body,
    };
    let attested = attest_comfy_capabilities(&body);
    // `Object.keys` counts an array's indices too.
    let nodes = body
        .as_object()
        .map(serde_json::Map::len)
        .or_else(|| body.as_array().map(Vec::len))
        .unwrap_or(0);
    // Only an install that can produce something is usable: a sampler with no save node queues a graph that
    // yields nothing.
    if !attested
        .iter()
        .any(|c| matches!(c, Cap::Image | Cap::Video | Cap::Model3d))
    {
        let detail = format!(
            "{base} answered with {nodes} nodes, none of which prove an image, video, or 3D OUTPUT."
        );
        return probe.end(host, ProbeState::NoCapabilities, detail);
    }
    let detail = format!("{nodes} nodes installed; proven: {}.", words(&attested));
    ProbeResult {
        attested,
        ..probe.end(host, ProbeState::Ready, detail)
    }
}

fn words(capabilities: &[CreatorCapabilityId]) -> String {
    let words: Vec<&str> = capabilities.iter().map(|c| c.as_str()).collect();
    words.join(", ")
}

/// `ElevenLabs`: `/v1/models` checks the key and reports what the account's models can do.
pub fn probe_elevenlabs(host: &mut impl ProbeHost) -> ProbeResult {
    let probe = Probe::start(host, Id::ElevenLabs);
    let secret = host.secret(Id::ElevenLabs);
    if secret.is_empty() {
        return probe.end(
            host,
            ProbeState::Skipped,
            "No ElevenLabs API key is present in this build's vault or environment.",
        );
    }
    let url = "https://api.elevenlabs.io/v1/models";
    let body = match get(host, url, Id::ElevenLabs, &secret) {
        Read::Refused => {
            return probe.end(
                host,
                ProbeState::Unauthorized,
                "ElevenLabs refused that API key.",
            );
        }
        Read::Silent => {
            return probe.end(
                host,
                ProbeState::Unreachable,
                "api.elevenlabs.io did not answer.",
            );
        }
        Read::Failed(status) => {
            let detail = format!("api.elevenlabs.io answered {status}.");
            return probe.end(host, ProbeState::Unreachable, detail);
        }
        Read::Json(body) => body,
    };
    let attested = attest_eleven_capabilities(&body);
    if attested.is_empty() {
        return probe.end(
            host,
            ProbeState::NoCapabilities,
            "The key works, but no model on this account declares a capability LUCID uses.",
        );
    }
    let detail = format!("Key accepted; proven: {}.", words(&attested));
    ProbeResult {
        attested,
        ..probe.end(host, ProbeState::Ready, detail)
    }
}

/// A user-run HTTP service (dots.tts, a Suno partner endpoint): the first of `paths` that answers proves it
/// is reachable and attests only `attest_on_ok`.
pub fn probe_http_service(
    host: &mut impl ProbeHost,
    provider: CreatorProviderId,
    ep: &CreatorEndpointDef,
    paths: &[&str],
    attest_on_ok: &[CreatorCapabilityId],
) -> ProbeResult {
    let probe = Probe::start(host, provider);
    let base = base_url(ep.base_url.as_deref().unwrap_or(""));
    if base.is_empty() {
        return probe.end(
            host,
            ProbeState::Skipped,
            "No base URL is declared for this endpoint.",
        );
    }
    let mut last_status = None;
    for path in paths {
        let secret = host.secret(provider);
        match get(host, &format!("{base}{path}"), provider, &secret) {
            Read::Refused => {
                let detail = format!("{} refused the credential.", shown(&base));
                return probe.end(host, ProbeState::Unauthorized, detail);
            }
            Read::Json(_) => {
                let at = format!("{}{path}", shown(&base));
                let detail = if attest_on_ok.is_empty() {
                    format!(
                        "{at} answered. Reachability is all this proves: that service publishes no capability endpoint."
                    )
                } else {
                    format!("{at} answered; proven: {}.", words(attest_on_ok))
                };
                return ProbeResult {
                    attested: attest_on_ok.to_vec(),
                    ..probe.end(host, ProbeState::Ready, detail)
                };
            }
            Read::Failed(status) => last_status = Some(status),
            Read::Silent => {}
        }
    }
    let base = shown(&base);
    let detail = last_status.map_or_else(
        || format!("{base} did not answer."),
        |status| format!("{base} answered {status} on every probe path."),
    );
    probe.end(host, ProbeState::Unreachable, detail)
}

/// The first line of a version reply.
fn first_line(out: &str) -> String {
    slice_utf16(js_trim(out.split('\n').next().unwrap_or("")), 80)
}

/// A desktop app. The declared executable being there is the proof; a version line is a bonus.
pub fn probe_executable(
    host: &mut impl ProbeHost,
    provider: CreatorProviderId,
    ep: &CreatorEndpointDef,
    version_args: Option<&[&str]>,
    attested: &[CreatorCapabilityId],
) -> ProbeResult {
    let probe = Probe::start(host, provider);
    let command = js_trim(ep.command.as_deref().unwrap_or(""));
    if command.is_empty() {
        return probe.end(
            host,
            ProbeState::Skipped,
            "No executable is declared for this endpoint.",
        );
    }
    if !host.exists(command) {
        let detail = format!("{command} is not on disk.");
        return probe.end(host, ProbeState::NotInstalled, detail);
    }
    // A tool that refuses `--version` is still installed.
    let version = version_args.map_or_else(String::new, |args| {
        let argv: Vec<String> = std::iter::once(command)
            .chain(args.iter().copied())
            .map(str::to_string)
            .collect();
        host.exec(&argv)
            .map_or_else(|_| String::new(), |out| first_line(&out))
    });
    let detail = if version.is_empty() {
        format!("{command} is present.")
    } else {
        format!("{version} responded on this machine.")
    };
    ProbeResult {
        attested: attested.to_vec(),
        version,
        ..probe.end(host, ProbeState::Ready, detail)
    }
}

/// A provider that ships in the renderer.
pub fn probe_built_in(
    host: &mut impl ProbeHost,
    provider: CreatorProviderId,
    attested: &[CreatorCapabilityId],
) -> ProbeResult {
    let probe = Probe::start(host, provider);
    let detail = "Built into the renderer: no endpoint, no credential, no network.";
    ProbeResult {
        attested: attested.to_vec(),
        ..probe.end(host, ProbeState::Ready, detail)
    }
}

/// Whistle: only the engine's own check counts.
pub fn probe_whistle(host: &mut impl ProbeHost) -> ProbeResult {
    let probe = Probe::start(host, Id::Whistle);
    let answer = match host.whistle() {
        None => {
            return probe.end(
                host,
                ProbeState::NotInstalled,
                "Whistle assets are not staged on this engine.",
            );
        }
        Some(Err(why)) => return probe.end(host, ProbeState::Unreachable, why),
        Some(Ok(answer)) => answer,
    };
    let state = match answer.state {
        WhistleState::Ready => ProbeState::Ready,
        WhistleState::NotInstalled => ProbeState::NotInstalled,
        WhistleState::Unreachable => ProbeState::Unreachable,
    };
    // One decode proves both.
    let attested = if answer.state == WhistleState::Ready {
        vec![Cap::Stt, Cap::Alignment]
    } else {
        Vec::new()
    };
    ProbeResult {
        attested,
        version: answer.version,
        ..probe.end(host, state, answer.detail)
    }
}

/// The paths a dots.tts server may answer on.
const DOTS_PATHS: [&str; 3] = ["/v1/models", "/health", "/"];
/// The paths a Suno partner endpoint may answer on.
const SUNO_PATHS: [&str; 2] = ["/v1/models", "/"];

/// Probe one provider with the adapter its transports imply, through its first enabled declaration.
pub fn probe_provider(
    host: &mut impl ProbeHost,
    provider: CreatorProviderId,
    endpoints: &[CreatorEndpointDef],
) -> ProbeResult {
    let ep = endpoints
        .iter()
        .find(|e| e.enabled && e.provider_id == provider.as_str());
    match (provider, ep) {
        (Id::ThreeJs, _) => probe_built_in(
            host,
            provider,
            &[
                Cap::ScenePreview,
                Cap::RenderStill,
                Cap::RuntimeFeedback,
                Cap::AssetImport,
                Cap::ImageToModel,
            ],
        ),
        (Id::PdfMarkup, _) => probe_built_in(host, provider, &[Cap::PdfMarkup]),
        (Id::Design, _) => probe_built_in(
            host,
            provider,
            &[
                Cap::Layers,
                Cap::MaskTrace,
                Cap::VectorDraw,
                Cap::Motion,
                Cap::GifExport,
                Cap::SvgExport,
                Cap::PsdExport,
            ],
        ),
        (Id::ElevenLabs, _) => probe_elevenlabs(host),
        (Id::Whistle, _) => probe_whistle(host),
        (Id::Drift, ep) => probe_drift(host, ep),
        (Id::ComfyUi, Some(ep)) => probe_comfyui(host, ep),
        (Id::ComfyUi, None) => skipped(host, provider, "No ComfyUI endpoint is declared yet."),
        (Id::DotsTts, Some(ep)) => probe_http_service(host, provider, ep, &DOTS_PATHS, &[Cap::Tts]),
        (Id::DotsTts, None) => skipped(host, provider, "No dots.tts server is declared yet."),
        (Id::Suno, Some(ep)) => probe_http_service(host, provider, ep, &SUNO_PATHS, &[]),
        (Id::Suno, None) => skipped(
            host,
            provider,
            "No Suno partner endpoint is declared. The local library works without one.",
        ),
        (Id::Blender, Some(ep)) => probe_executable(
            host,
            provider,
            ep,
            Some(&["--version"]),
            &[
                Cap::RenderStill,
                Cap::RenderAnimation,
                Cap::RuntimeFeedback,
                Cap::AssetImport,
            ],
        ),
        (Id::Blender, None) => skipped(host, provider, "No Blender executable is declared yet."),
        (Id::Unreal, Some(ep)) => probe_executable(
            host,
            provider,
            ep,
            None,
            &[Cap::EngineBuild, Cap::EngineTest, Cap::RuntimeFeedback],
        ),
        (Id::Unreal, None) => skipped(host, provider, "No Unreal executable is declared yet."),
        (Id::Hyperframes, Some(ep)) => probe_hyperframes(host, ep),
        (Id::Hyperframes, None) => {
            skipped(host, provider, "No HyperFrames executable is declared yet.")
        }
        (Id::Openfilm, Some(ep)) => probe_openfilm(host, ep),
        (Id::Openfilm, None) => skipped(host, provider, "No OpenFilm executable is declared yet."),
        (Id::DgxAvatar, Some(ep)) => probe_dgx_health(host, DgxService::Avatar, ep),
        (Id::DgxAvatar, None) => skipped(
            host,
            provider,
            "No DGX avatar endpoint is declared yet. Import one from the Private AI Platform mailbox.",
        ),
        (Id::DgxCad, Some(ep)) => probe_dgx_health(host, DgxService::Cad, ep),
        (Id::DgxCad, None) => skipped(
            host,
            provider,
            "No DGX CAD endpoint is declared yet. Import one from the Private AI Platform mailbox.",
        ),
        (Id::DgxVision, Some(ep)) => probe_dgx_health(host, DgxService::Vision, ep),
        (Id::DgxVision, None) => skipped(
            host,
            provider,
            "No DGX vision endpoint is declared yet. Import one from the Private AI Platform mailbox.",
        ),
        (Id::Heygen | Id::AutodeskAps | Id::BluebeamStudio | Id::Classcad, _) => skipped(
            host,
            provider,
            "Cataloged as a declarable paid provider only in this phase: LUCID makes no calls to it, so there is nothing to probe.",
        ),
        (Id::OdaDrawings, _) => skipped(
            host,
            provider,
            "Planned: the ODA Drawings SDK is not wired in this build.",
        ),
        // The id set is open to later providers; an unknown one is not probed.
        _ => skipped(host, provider, "Nothing probes this provider."),
    }
}

/// `--version` on a launcher its own module has accepted, so a probe never runs what a job would not.
fn probe_cli(
    host: &mut impl ProbeHost,
    probe: &Probe,
    word: &str,
    ep: &CreatorEndpointDef,
    version_argv: fn(&HyperframesDeclared<'_>) -> Result<Vec<String>, String>,
) -> ProbeResult {
    let declared_args: Vec<String> = ep.string_args().map(str::to_string).collect();
    // An arg that is not text must not be dropped: a NUL makes the launcher check refuse it.
    let declared_args = if declared_args.len() == ep.args.as_ref().map_or(0, Vec::len) {
        declared_args
    } else {
        vec!["\0".to_string()]
    };
    let declared = HyperframesDeclared {
        exe: ep.command.as_deref().unwrap_or(""),
        prefix_args: &declared_args,
    };
    let argv = match version_argv(&declared) {
        Ok(argv) => argv,
        Err(why) => return probe.end(host, ProbeState::NotInstalled, why),
    };
    let exe = &argv[0];
    if !host.exists(exe) {
        let detail = format!("{exe} is not on disk.");
        return probe.end(host, ProbeState::NotInstalled, detail);
    }
    let Ok(out) = host.exec(&argv) else {
        let detail = format!("{exe} is present but did not answer --version.");
        return probe.end(host, ProbeState::NotInstalled, detail);
    };
    let version = first_line(&out);
    let said = if version.is_empty() {
        "(no version line)"
    } else {
        &version
    };
    let detail = format!("{word} {said} responded on this machine.");
    ProbeResult {
        attested: vec![
            Cap::VideoCompose,
            Cap::RenderAnimation,
            Cap::RuntimeFeedback,
        ],
        version,
        ..probe.end(host, ProbeState::Ready, detail)
    }
}

/// `HyperFrames`: the declared launcher exists and answers `--version`.
pub fn probe_hyperframes(host: &mut impl ProbeHost, ep: &CreatorEndpointDef) -> ProbeResult {
    let probe = Probe::start(host, Id::Hyperframes);
    probe_cli(host, &probe, "hyperframes", ep, hyperframes_version_argv)
}

/// `OpenFilm`: `<exe> [prefix] --version`, which the CLI answers before any network work.
pub fn probe_openfilm(host: &mut impl ProbeHost, ep: &CreatorEndpointDef) -> ProbeResult {
    let probe = Probe::start(host, Id::Openfilm);
    probe_cli(host, &probe, "openfilm", ep, openfilm_version_argv)
}

const DRIFT_ENABLE_HINT: &str = "In Drift: Settings -> Agent access -> On, then probe again.";

/// `CutWire` Drift. A declared headless endpoint wins; else Drift's session file. `initialize` proves the
/// token and names the version; `market_status` adds stock media only when the marketplace is configured.
pub fn probe_drift(host: &mut impl ProbeHost, ep: Option<&CreatorEndpointDef>) -> ProbeResult {
    let probe = Probe::start(host, Id::Drift);
    // The declaration synthesized from the session file means the session is the truth.
    let declared = ep
        .filter(|e| e.id != DRIFT_SESSION_ENDPOINT_ID)
        .map(|e| base_url(e.base_url.as_deref().unwrap_or("")))
        .filter(|b| !b.is_empty());
    let mut session_path = String::new();
    let mut from_session = false;
    let (base, token) = if let Some(base) = declared {
        let token = host.secret(Id::Drift);
        (base, token)
    } else {
        let state = host.drift_session();
        session_path = state.as_ref().map_or_else(String::new, |s| s.path.clone());
        match state.and_then(|s| s.session) {
            Some(session) => {
                from_session = true;
                (format!("http://127.0.0.1:{}", session.port), session.token)
            }
            None => return drift_without_session(host, &probe),
        }
    };
    let at = shown(&base);
    if token.is_empty() {
        let detail = format!(
            "{at} is declared but no Drift token is present: set DRIFT_MCP_TOKEN or store the token in the vault under the declaration's credential name."
        );
        return probe.end(host, ProbeState::Unauthorized, detail);
    }
    let timeout = host.timeout_ms();
    let mut client = DriftClient::new(&base, &token, Some(timeout));
    let init = match client.initialize(host) {
        Ok(init) => init,
        Err(why) => {
            let (state, detail) = match why.status {
                401 | 403 if from_session => (
                    ProbeState::Unauthorized,
                    format!(
                        "{at} refused the token from {session_path}. Turn Agent access off and on in Drift to rewrite the session file."
                    ),
                ),
                401 | 403 => (
                    ProbeState::Unauthorized,
                    format!("{at} refused the declared token."),
                ),
                0 if from_session => (
                    ProbeState::Unreachable,
                    format!(
                        "{at} did not answer; {session_path} may be stale from an earlier Drift run. {DRIFT_ENABLE_HINT}"
                    ),
                ),
                0 => (
                    ProbeState::Unreachable,
                    format!(
                        "{at} did not answer. Start Drift headless (drift --headless --mcp-port <port> --mcp-token <token>) or turn Agent access on in Drift."
                    ),
                ),
                _ => (ProbeState::Unreachable, format!("{at}: {}", why.error)),
            };
            return probe.end(host, state, detail);
        }
    };
    let mut attested = vec![Cap::VideoEdit, Cap::Motion, Cap::TranscriptEdit];
    let market = client.call(host, "market_status", &json!({}), Some(timeout.min(8_000)));
    if market.ok && market.payload["configured"] == true {
        attested.push(Cap::StockMedia);
    }
    let version = if init.version.is_empty() {
        "(unknown version)"
    } else {
        &init.version
    };
    let source = if from_session {
        " (Agent access session)"
    } else {
        " (declared endpoint)"
    };
    let detail = format!(
        "Drift {version} answered at {at}{source}; proven: {}.",
        words(&attested)
    );
    ProbeResult {
        attested,
        version: init.version,
        ..probe.end(host, ProbeState::Ready, detail)
    }
}

/// No endpoint and no session: the executable on disk tells "agent access off" from "not installed".
fn drift_without_session(host: &mut impl ProbeHost, probe: &Probe) -> ProbeResult {
    let paths = default_drift_exe_paths(host.platform(), host.env());
    if let Some(exe) = paths.iter().find(|p| host.exists(p)) {
        let detail =
            format!("Drift is installed ({exe}) but Agent access is off. {DRIFT_ENABLE_HINT}");
        return probe.end(host, ProbeState::Unreachable, detail);
    }
    let looked = paths.join(" or ");
    let detail = format!(
        "Drift was not found at {looked}. Install it from github.com/CutWire-Studios/Drift, or declare a headless endpoint."
    );
    probe.end(host, ProbeState::NotInstalled, detail)
}

/// The platform services with a `/health`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum DgxService {
    /// Talking heads.
    Avatar,
    /// CAD.
    Cad,
    /// Vision.
    Vision,
}

impl DgxService {
    /// Its provider.
    pub const fn provider(self) -> CreatorProviderId {
        match self {
            Self::Avatar => Id::DgxAvatar,
            Self::Cad => Id::DgxCad,
            Self::Vision => Id::DgxVision,
        }
    }
}

/// What a health body proves: the line, the capabilities and the version.
type Health = (String, Vec<CreatorCapabilityId>, String);

fn avatar_answer(body: &Value) -> Option<Health> {
    let h = parse_avatar_health(body)?;
    let engines: Vec<String> = AvatarEngine::ALL
        .into_iter()
        .map(|engine| {
            let e = match engine {
                AvatarEngine::Musetalk => &h.engines.musetalk,
                AvatarEngine::Echomimic => &h.engines.echomimic,
            };
            let name = engine.as_str();
            match &e.detail {
                _ if e.ready => format!("{name} ready"),
                Some(why) => format!("{name} not ready ({why})"),
                None => format!("{name} not ready"),
            }
        })
        .collect();
    let compose = if h.compose.ready {
        "ready"
    } else {
        "not ready"
    };
    let detail = format!(
        "dgx-avatar {}: {}; compose {compose}.",
        h.version,
        engines.join(", ")
    );
    Some((detail, avatar_health_capabilities(&h), h.version))
}

fn cad_answer(body: &Value) -> Option<Health> {
    let h = parse_cad_health(body)?;
    let attested = cad_health_capabilities(&h);
    let c = h.capabilities;
    let missing: Vec<String> = [
        ("model", c.model, &h.detail.model),
        ("dxf", c.dxf, &h.detail.dxf),
        ("ifc", c.ifc, &h.detail.ifc),
        ("dwg", c.dwg, &h.detail.dwg),
    ]
    .into_iter()
    .filter(|(_, can, _)| !can)
    .map(|(name, _, why)| match why {
        Some(why) => format!("{name} ({why})"),
        None => name.to_string(),
    })
    .collect();
    let proven = if attested.is_empty() {
        "nothing".to_string()
    } else {
        words(&attested)
    };
    let absent = if missing.is_empty() {
        String::new()
    } else {
        format!("; absent: {}", missing.join(", "))
    };
    let detail = format!("dgx-cad {}: proven {proven}{absent}.", h.version);
    Some((detail, attested, h.version))
}

fn vision_answer(body: &Value) -> Option<Health> {
    let h = parse_vision_health(body)?;
    Some((
        vision_health_detail(&h),
        vision_health_capabilities(&h),
        h.version,
    ))
}

/// A platform service: `/health` proves reachability and says what the box can do.
pub fn probe_dgx_health(
    host: &mut impl ProbeHost,
    service: DgxService,
    ep: &CreatorEndpointDef,
) -> ProbeResult {
    let provider = service.provider();
    let probe = Probe::start(host, provider);
    let base = base_url(ep.base_url.as_deref().unwrap_or(""));
    if base.is_empty() {
        return probe.end(
            host,
            ProbeState::Skipped,
            "No base URL is declared for this endpoint.",
        );
    }
    let read = get(host, &format!("{base}/health"), provider, "");
    let base = shown(&base);
    let body = match read {
        Read::Refused => {
            let detail = format!("{base} refused the request.");
            return probe.end(host, ProbeState::Unauthorized, detail);
        }
        Read::Silent => {
            let detail = format!(
                "{base} did not answer. Is the SSH forward from the Private AI Platform running?"
            );
            return probe.end(host, ProbeState::Unreachable, detail);
        }
        Read::Failed(status) => {
            let detail = format!("{base} answered {status}.");
            return probe.end(host, ProbeState::Unreachable, detail);
        }
        Read::Json(body) => body,
    };
    let answer = match service {
        DgxService::Avatar => avatar_answer(&body),
        DgxService::Cad => cad_answer(&body),
        DgxService::Vision => vision_answer(&body),
    };
    let Some((detail, attested, version)) = answer else {
        let name = provider.as_str();
        let detail = format!("{base} answered, but not as the {name} service.");
        return probe.end(host, ProbeState::NoCapabilities, detail);
    };
    let state = if attested.is_empty() {
        ProbeState::NoCapabilities
    } else {
        ProbeState::Ready
    };
    ProbeResult {
        attested,
        version,
        ..probe.end(host, state, detail)
    }
}

/// The last answer per provider. In memory by design.
#[derive(Debug, Clone, Default)]
pub struct ProbeCache {
    results: Vec<ProbeResult>,
}

impl ProbeCache {
    /// Keep the answer, in place of the provider's last one.
    pub fn set(&mut self, result: ProbeResult) {
        match self
            .results
            .iter_mut()
            .find(|r| r.provider_id == result.provider_id)
        {
            Some(slot) => *slot = result,
            None => self.results.push(result),
        }
    }

    /// The provider's last answer.
    pub fn get(&self, provider: CreatorProviderId) -> Option<&ProbeResult> {
        self.results.iter().find(|r| r.provider_id == provider)
    }

    /// Every answer, in the order providers were first probed.
    pub fn all(&self) -> &[ProbeResult] {
        &self.results
    }

    /// What to hand the registry fold: attested capabilities of a ready answer that has not expired.
    pub fn discovered(
        &self,
        provider: CreatorProviderId,
        now: i64,
    ) -> Option<&[CreatorCapabilityId]> {
        self.get(provider)
            .filter(|r| {
                r.state == ProbeState::Ready
                    && probe_freshness(r.at, now) != ProbeFreshness::Expired
            })
            .map(|r| r.attested.as_slice())
    }
}
