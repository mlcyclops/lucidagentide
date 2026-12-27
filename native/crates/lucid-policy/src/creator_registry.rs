// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/creator_registry.ts` (CREATOR-0, ADR-0282): the catalog of generative media providers
//! Creator Mode can reach, and the check of the endpoint declarations a user adds. A declaration holds a
//! vault credential NAME, never a value.
//!
//! `desktop/cui_policy.ts`, the CUI lockdown verdict, is here too: the two TypeScript files import each
//! other, and every status row carries a verdict.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::LazyLock;

use regex::Regex;
use serde::de::IgnoredAny;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use url::Url;

use crate::jsutil::{js_trim, utf16_len};

/// An enum whose variants are a closed set of wire strings.
macro_rules! closed_set {
    ($(#[$meta:meta])* $name:ident { $($variant:ident = $text:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[non_exhaustive]
        pub enum $name {
            $(
                #[doc = $text]
                #[serde(rename = $text)]
                $variant,
            )+
        }

        impl $name {
            /// The wire string.
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $text,)+
                }
            }
        }
    };
}

closed_set! {
    /// Provider ids. A new provider is a deliberate registry change.
    CreatorProviderId {
        ElevenLabs = "elevenlabs", DotsTts = "dots-tts", Whistle = "whistle", Suno = "suno",
        ComfyUi = "comfyui", ThreeJs = "threejs", Blender = "blender", Unreal = "unreal",
        Hyperframes = "hyperframes", Openfilm = "openfilm", DgxAvatar = "dgx-avatar", Heygen = "heygen",
        DgxVision = "dgx-vision", Design = "design", Drift = "drift", DgxCad = "dgx-cad",
        PdfMarkup = "pdf-markup", AutodeskAps = "autodesk-aps", BluebeamStudio = "bluebeam-studio",
        Classcad = "classcad", OdaDrawings = "oda-drawings",
    }
}

/// Every provider id, in Studio order.
pub const CREATOR_PROVIDER_IDS: [CreatorProviderId; 21] = {
    use CreatorProviderId::{
        AutodeskAps, Blender, BluebeamStudio, Classcad, ComfyUi, Design, DgxAvatar, DgxCad,
        DgxVision, DotsTts, Drift, ElevenLabs, Heygen, Hyperframes, OdaDrawings, Openfilm,
        PdfMarkup, Suno, ThreeJs, Unreal, Whistle,
    };
    [
        ElevenLabs,
        DotsTts,
        Whistle,
        Suno,
        ComfyUi,
        ThreeJs,
        Blender,
        Unreal,
        Hyperframes,
        Openfilm,
        DgxAvatar,
        Heygen,
        DgxVision,
        Design,
        Drift,
        DgxCad,
        PdfMarkup,
        AutodeskAps,
        BluebeamStudio,
        Classcad,
        OdaDrawings,
    ]
};

closed_set! {
    /// Where a provider sits in the Studio.
    CreatorGroup { Audio = "audio", Video = "video", ThreeD = "3d", Game = "game", Testing = "testing", Cad = "cad" }
}

/// Every group, in Studio order.
pub const CREATOR_GROUPS: [CreatorGroup; 6] = [
    CreatorGroup::Audio,
    CreatorGroup::Video,
    CreatorGroup::ThreeD,
    CreatorGroup::Game,
    CreatorGroup::Testing,
    CreatorGroup::Cad,
];

closed_set! {
    /// The capability vocabulary the agent matches intent against.
    CreatorCapabilityId {
        Tts = "tts", Stt = "stt", VoiceClone = "voice-clone", VoiceDesign = "voice-design",
        Dubbing = "dubbing", Sfx = "sfx", Music = "music", AudioIsolation = "audio-isolation",
        Alignment = "alignment", StreamingAudio = "streaming-audio", AudioMix = "audio-mix",
        LibraryManage = "library-manage", Remix = "remix", Image = "image", Video = "video",
        Model3d = "model-3d", ScenePreview = "scene-preview", RenderStill = "render-still",
        RenderAnimation = "render-animation", ImageToModel = "image-to-model",
        WorkflowRun = "workflow-run", AssetImport = "asset-import", EngineBuild = "engine-build",
        EngineTest = "engine-test", RuntimeFeedback = "runtime-feedback", AvatarVideo = "avatar-video",
        VideoCompose = "video-compose", CadModel = "cad-model", CadDrawing = "cad-drawing",
        CadConvert = "cad-convert", BimInspect = "bim-inspect", PdfMarkup = "pdf-markup",
        Segment = "segment", LayerDecompose = "layer-decompose", Matte = "matte", Inpaint = "inpaint",
        Upscale = "upscale", Depth = "depth", VisionLabel = "vision-label", Vectorize = "vectorize",
        Layers = "layers", MaskTrace = "mask-trace", VectorDraw = "vector-draw", Motion = "motion",
        GifExport = "gif-export", SvgExport = "svg-export", PsdExport = "psd-export",
        VideoEdit = "video-edit", TranscriptEdit = "transcript-edit", StockMedia = "stock-media",
    }
}

closed_set! {
    /// Where a provider's data goes, for the CUI lockdown.
    CuiPosture { OnDevice = "on-device", Enclave = "enclave", Cloud = "cloud" }
}

closed_set! {
    /// How LUCID reaches a provider.
    CreatorTransport {
        Https = "https", Websocket = "websocket", LocalHttp = "local-http",
        ChildProcess = "child-process", InRenderer = "in-renderer", InEngine = "in-engine",
    }
}

impl CreatorTransport {
    /// Reaches nothing outside the app: no endpoint to declare, no socket to probe.
    const fn is_endpointless(self) -> bool {
        matches!(self, Self::InRenderer | Self::InEngine)
    }
}

closed_set! {
    /// How a provider authenticates.
    CreatorAuthKind { None = "none", Apikey = "apikey", Bearer = "bearer", Local = "local" }
}

closed_set! {
    /// What runs a provider.
    CreatorKind { Cloud = "cloud", LocalService = "local-service", LocalApp = "local-app", Renderer = "renderer" }
}

closed_set! {
    /// Whether an official surface is documented today.
    CreatorCapabilityStatus {
        Available = "available", Planned = "planned", ProductUiOnly = "product-ui-only",
        UnverifiedEndpoint = "unverified-endpoint",
    }
}

closed_set! {
    /// Which kind of official surface backs a capability.
    CreatorCapabilitySurface {
        Api = "api", Websocket = "websocket", Cli = "cli", Runtime = "runtime",
        ProductUi = "product-ui", Local = "local",
    }
}

/// One capability of a provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct CreatorCapabilitySpec {
    /// Which capability.
    pub id: CreatorCapabilityId,
    /// Its honesty label.
    pub status: CreatorCapabilityStatus,
    /// What backs it.
    pub surface: CreatorCapabilitySurface,
    /// One line the UI shows verbatim.
    pub detail: &'static str,
}

/// A provider's CUI posture and its authorization, when one exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct CreatorCuiPosture {
    /// Where the data goes.
    pub posture: CuiPosture,
    /// The CUI authorization of a cloud service.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub authorization: Option<&'static str>,
}

/// One catalog entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatorIntegrationSpec {
    /// Provider id.
    pub id: CreatorProviderId,
    /// Display name.
    pub name: &'static str,
    /// Studio group.
    pub group: CreatorGroup,
    /// What runs it.
    pub kind: CreatorKind,
    /// How it is reached.
    pub transports: &'static [CreatorTransport],
    /// How it authenticates.
    pub auth_kind: CreatorAuthKind,
    /// Env var NAME the engine reads the secret from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secret_env: Option<&'static str>,
    /// Suggested vault credential NAME.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vault_ref_hint: Option<&'static str>,
    /// Identity preserving use needs recorded consent.
    pub consent_required: bool,
    /// Official documentation.
    pub docs_url: &'static str,
    /// Everything the catalog knows it can do.
    pub capabilities: &'static [CreatorCapabilitySpec],
    /// Why the statuses read the way they do.
    pub note: &'static str,
    /// CUI lockdown posture.
    pub cui: CreatorCuiPosture,
}

const fn cap(
    id: CreatorCapabilityId,
    status: CreatorCapabilityStatus,
    surface: CreatorCapabilitySurface,
    detail: &'static str,
) -> CreatorCapabilitySpec {
    CreatorCapabilitySpec {
        id,
        status,
        surface,
        detail,
    }
}

const fn posture(posture: CuiPosture) -> CreatorCuiPosture {
    CreatorCuiPosture {
        posture,
        authorization: None,
    }
}

use CreatorAuthKind as Auth;
use CreatorCapabilityId as Cap;
use CreatorCapabilityStatus as Status;
use CreatorCapabilitySurface as Surface;
use CreatorGroup as Group;
use CreatorKind as Kind;
use CreatorProviderId as Id;
use CreatorTransport as Transport;

/// The catalog, in Studio order: one entry per [`CreatorProviderId`].
pub static CREATOR_INTEGRATIONS: [CreatorIntegrationSpec; 21] = [
    CreatorIntegrationSpec {
        id: Id::ElevenLabs,
        name: "ElevenLabs",
        group: Group::Audio,
        kind: Kind::Cloud,
        transports: &[Transport::Https, Transport::Websocket],
        auth_kind: Auth::Apikey,
        secret_env: Some("ELEVENLABS_API_KEY"),
        vault_ref_hint: Some("elevenlabs_api_key"),
        consent_required: true,
        docs_url: "https://elevenlabs.io/docs",
        capabilities: &[
            cap(
                Cap::Tts,
                Status::Available,
                Surface::Api,
                "Text to speech with per-voice settings and multiple output formats.",
            ),
            cap(
                Cap::StreamingAudio,
                Status::Available,
                Surface::Websocket,
                "Streaming synthesis for low-latency playback.",
            ),
            cap(
                Cap::Alignment,
                Status::Available,
                Surface::Api,
                "Character and word timestamps - the spine of the follow-along editor.",
            ),
            cap(
                Cap::Stt,
                Status::Available,
                Surface::Api,
                "Speech to text (Scribe), already wired into LUCID dictation.",
            ),
            cap(
                Cap::VoiceClone,
                Status::Available,
                Surface::Api,
                "Instant and professional voice cloning; requires verified consent for the speaker.",
            ),
            cap(
                Cap::VoiceDesign,
                Status::Available,
                Surface::Api,
                "Generate a synthetic voice from a description instead of a recording.",
            ),
            cap(
                Cap::Dubbing,
                Status::Available,
                Surface::Api,
                "Dub a source track into another language, optionally identity preserving.",
            ),
            cap(
                Cap::Sfx,
                Status::Available,
                Surface::Api,
                "Sound-effect generation from a prompt.",
            ),
            cap(
                Cap::Music,
                Status::Available,
                Surface::Api,
                "Music generation where the account plan exposes it.",
            ),
            cap(
                Cap::AudioIsolation,
                Status::Available,
                Surface::Api,
                "Strip background noise from a recording.",
            ),
            cap(
                Cap::AudioMix,
                Status::Planned,
                Surface::Local,
                "Multi-track mixing happens locally in LUCID; ElevenLabs returns single renders.",
            ),
            cap(
                Cap::LibraryManage,
                Status::ProductUiOnly,
                Surface::ProductUi,
                "Studio project timeline editing, chapter layout, and shared workspace management live in the ElevenLabs web product.",
            ),
        ],
        note: "Cloud egress: audio and text leave the device. Air-gapped installs use the local engines instead.",
        cui: posture(CuiPosture::Cloud),
    },
    CreatorIntegrationSpec {
        id: Id::DotsTts,
        name: "dots.tts (local)",
        group: Group::Audio,
        kind: Kind::LocalService,
        transports: &[Transport::LocalHttp, Transport::ChildProcess],
        auth_kind: Auth::Local,
        secret_env: None,
        vault_ref_hint: None,
        consent_required: true,
        docs_url: "https://github.com/studio-dots-ai/dots.tts",
        capabilities: &[
            cap(
                Cap::Tts,
                Status::Available,
                Surface::Local,
                "2B continuous autoregressive TTS at 48 kHz, Apache-2.0, served on your own GPU.",
            ),
            cap(
                Cap::VoiceClone,
                Status::Available,
                Surface::Local,
                "Zero-shot cloning from a reference clip plus its transcript; nothing leaves your hardware.",
            ),
            cap(
                Cap::StreamingAudio,
                Status::Available,
                Surface::Local,
                "Streaming generation through the runtime's stream API or an SGLang Omni server.",
            ),
            cap(
                Cap::Alignment,
                Status::Available,
                Surface::Local,
                "Measured in-process by Whistle; dots.tts itself emits no timestamps.",
            ),
            cap(
                Cap::Music,
                Status::Planned,
                Surface::Local,
                "Out of scope for dots.tts; use a music model or provider instead.",
            ),
        ],
        note: "Linux and macOS Python runtime, CUDA or MPS. LUCID talks to a server YOU run and ships no Python for it (invariant 2).",
        cui: posture(CuiPosture::OnDevice),
    },
    CreatorIntegrationSpec {
        id: Id::Whistle,
        name: "Whistle (in-process)",
        group: Group::Audio,
        kind: Kind::LocalService,
        transports: &[Transport::InEngine],
        auth_kind: Auth::None,
        secret_env: None,
        vault_ref_hint: None,
        consent_required: false,
        docs_url: "https://huggingface.co/Cactus-Compute/whistle",
        capabilities: &[
            cap(
                Cap::Stt,
                Status::Available,
                Surface::Runtime,
                "16.9 MB, 7 languages, 30 s windows, CPU only, ships with LUCID.",
            ),
            cap(
                Cap::Alignment,
                Status::Available,
                Surface::Runtime,
                "Word start, end and probability from the decoder's cross-attention.",
            ),
        ],
        note: "Ships with LUCID: 16.9 MB Apache-2.0 model and a 0.9 MB WASM engine, no server, no port, no network path (the module has no socket imports).",
        cui: posture(CuiPosture::OnDevice),
    },
    CreatorIntegrationSpec {
        id: Id::Suno,
        name: "Suno",
        group: Group::Audio,
        kind: Kind::Cloud,
        transports: &[Transport::Https],
        auth_kind: Auth::Bearer,
        secret_env: Some("LUCID_SUNO_TOKEN"),
        vault_ref_hint: Some("suno_partner_token"),
        consent_required: false,
        docs_url: "https://suno.com",
        capabilities: &[
            cap(
                Cap::LibraryManage,
                Status::Available,
                Surface::Local,
                "Import, store, tag, review, rate, and re-listen to songs in the local Creator library - works with zero API access.",
            ),
            cap(
                Cap::Remix,
                Status::Available,
                Surface::Local,
                "Record remix and re-prompt lineage locally so every revision keeps its parent and its prompt.",
            ),
            cap(
                Cap::Music,
                Status::UnverifiedEndpoint,
                Surface::Api,
                "Suno published no public self-serve API as of 2026 (curated partner program only), so generation needs YOUR partner base URL and token and is capability-probed before any call.",
            ),
            cap(
                Cap::AudioMix,
                Status::Planned,
                Surface::Local,
                "Stem-level mixing of Suno renders lands with the Creator mixer increment.",
            ),
        ],
        note: "No endpoint is hardcoded. LUCID never scrapes or automates the Suno web product; unofficial resellers are not registered.",
        cui: posture(CuiPosture::Cloud),
    },
    CreatorIntegrationSpec {
        id: Id::ComfyUi,
        name: "ComfyUI",
        group: Group::Video,
        kind: Kind::LocalService,
        transports: &[Transport::LocalHttp, Transport::Https, Transport::Websocket],
        auth_kind: Auth::Bearer,
        secret_env: Some("LUCID_COMFY_TOKEN"),
        vault_ref_hint: Some("comfyui_token"),
        consent_required: false,
        docs_url: "https://docs.comfy.org",
        capabilities: &[
            cap(
                Cap::WorkflowRun,
                Status::Available,
                Surface::Api,
                "POST /prompt queues a workflow graph and returns its prompt id.",
            ),
            cap(
                Cap::RuntimeFeedback,
                Status::Available,
                Surface::Websocket,
                "The /ws socket streams execution progress, node status, and preview frames.",
            ),
            cap(
                Cap::Image,
                Status::Available,
                Surface::Api,
                "Image generation through whatever image nodes the server has installed.",
            ),
            cap(
                Cap::Video,
                Status::Available,
                Surface::Api,
                "Video generation when video nodes and models are installed on that server.",
            ),
            cap(
                Cap::Model3d,
                Status::Available,
                Surface::Api,
                "3D asset nodes when installed; capability comes from /object_info, never assumption.",
            ),
            cap(
                Cap::AssetImport,
                Status::Available,
                Surface::Api,
                "Upload inputs and fetch /history outputs as artifacts.",
            ),
            cap(
                Cap::AudioMix,
                Status::Planned,
                Surface::Local,
                "Audio nodes vary per install; LUCID mixes locally instead of assuming a graph.",
            ),
        ],
        note: "Capability comes from a live /object_info probe of THAT server. Remote servers ride the egress whitelist; a VPN endpoint is an internal-zone entry.",
        cui: posture(CuiPosture::OnDevice),
    },
    CreatorIntegrationSpec {
        id: Id::ThreeJs,
        name: "three.js",
        group: Group::ThreeD,
        kind: Kind::Renderer,
        transports: &[Transport::InRenderer],
        auth_kind: Auth::None,
        secret_env: None,
        vault_ref_hint: None,
        consent_required: false,
        docs_url: "https://threejs.org/docs",
        capabilities: &[
            cap(
                Cap::ScenePreview,
                Status::Available,
                Surface::Runtime,
                "Scenes run in the sandboxed Preview panel with WebGL2 or WebGPU.",
            ),
            cap(
                Cap::RenderStill,
                Status::Available,
                Surface::Runtime,
                "Screenshot the canvas back into chat for visual review.",
            ),
            cap(
                Cap::RuntimeFeedback,
                Status::Available,
                Surface::Runtime,
                "renderer.info reports draw calls, triangles, geometries, and textures for a perf budget.",
            ),
            cap(
                Cap::AssetImport,
                Status::Available,
                Surface::Runtime,
                "glTF and the other loader formats the library ships.",
            ),
            cap(
                Cap::RenderAnimation,
                Status::Planned,
                Surface::Runtime,
                "Deterministic frame-sequence capture lands with the video increment.",
            ),
            cap(
                Cap::ImageToModel,
                Status::Available,
                Surface::Runtime,
                "img2threejs: one reference image becomes an ObjectSculptSpec and a pass-gated procedural factory (img2threejs_* tools, TypeScript port, ADR-0562).",
            ),
        ],
        note: "No install, no egress, no key: the scene is ordinary code the agent writes and then looks at.",
        cui: posture(CuiPosture::OnDevice),
    },
    CreatorIntegrationSpec {
        id: Id::Blender,
        name: "Blender",
        group: Group::ThreeD,
        kind: Kind::LocalApp,
        transports: &[Transport::ChildProcess],
        auth_kind: Auth::Local,
        secret_env: None,
        vault_ref_hint: None,
        consent_required: false,
        docs_url: "https://docs.blender.org/manual/en/latest/advanced/command_line/index.html",
        capabilities: &[
            cap(
                Cap::RenderStill,
                Status::Available,
                Surface::Cli,
                "Background render of one frame: blender -b file.blend -o path -f N.",
            ),
            cap(
                Cap::RenderAnimation,
                Status::Available,
                Surface::Cli,
                "Background render of a frame range with -s, -e, and -a.",
            ),
            cap(
                Cap::RuntimeFeedback,
                Status::Available,
                Surface::Cli,
                "Exit code plus captured stdout and stderr are the build signal.",
            ),
            cap(
                Cap::AssetImport,
                Status::Available,
                Surface::Cli,
                "Exchange assets through .blend, glTF, OBJ, and image outputs.",
            ),
            cap(
                Cap::Model3d,
                Status::Planned,
                Surface::Cli,
                "Scripted scene AUTHORING runs user or project Python through the exec-approval path, per increment CREATOR-3.",
            ),
        ],
        note: "Fixed-argv child process only; the .blend and the output directory are path-confined. LUCID adds no Python of its own (invariant 2).",
        cui: posture(CuiPosture::OnDevice),
    },
    CreatorIntegrationSpec {
        id: Id::Unreal,
        name: "Unreal Engine",
        group: Group::Game,
        kind: Kind::LocalApp,
        transports: &[Transport::ChildProcess, Transport::LocalHttp],
        auth_kind: Auth::Local,
        secret_env: None,
        vault_ref_hint: None,
        consent_required: false,
        docs_url: "https://dev.epicgames.com/documentation/en-us/unreal-engine/unreal-engine-python-api",
        capabilities: &[
            cap(
                Cap::EngineBuild,
                Status::Available,
                Surface::Cli,
                "UnrealBuildTool and commandlets drive builds and cooks headlessly.",
            ),
            cap(
                Cap::EngineTest,
                Status::Available,
                Surface::Cli,
                "The Automation Test framework runs suites from the command line and reports results.",
            ),
            cap(
                Cap::RuntimeFeedback,
                Status::Available,
                Surface::Cli,
                "Log files plus exit status are the pass or fail evidence.",
            ),
            cap(
                Cap::RenderStill,
                Status::Planned,
                Surface::Cli,
                "Movie Render Queue stills land with the video increment.",
            ),
            cap(
                Cap::WorkflowRun,
                Status::Planned,
                Surface::Api,
                "The editor Remote Control API needs an explicitly opted-in, loopback-bound editor session (increment CREATOR-4).",
            ),
        ],
        note: "Editor automation is opt-in and never enabled silently: the Remote Control listener is an open local control plane.",
        cui: posture(CuiPosture::OnDevice),
    },
    CreatorIntegrationSpec {
        id: Id::Hyperframes,
        name: "HyperFrames (local)",
        group: Group::Video,
        kind: Kind::LocalApp,
        transports: &[Transport::ChildProcess],
        auth_kind: Auth::Local,
        secret_env: None,
        vault_ref_hint: None,
        consent_required: false,
        docs_url: "https://hyperframes.heygen.com",
        capabilities: &[
            cap(
                Cap::VideoCompose,
                Status::Available,
                Surface::Cli,
                "hyperframes render turns an HTML composition (data-start, data-duration, data-track-index) into MP4, WebM, or MOV with headless Chrome and FFmpeg.",
            ),
            cap(
                Cap::RenderAnimation,
                Status::Available,
                Surface::Cli,
                "Seekable, deterministic frame capture: the same composition renders the same frames.",
            ),
            cap(
                Cap::RuntimeFeedback,
                Status::Available,
                Surface::Cli,
                "hyperframes lint runs before every render; exit code plus captured output are the build signal.",
            ),
        ],
        note: "Apache-2.0 CLI run as a fixed-argv child process with telemetry off (HYPERFRAMES_NO_TELEMETRY=1) and one worker. The cloud, publish, auth, and lambda subcommands are refused. Declare the native binary, or node.exe plus the package's CLI entry as its first arg.",
        cui: posture(CuiPosture::OnDevice),
    },
    CreatorIntegrationSpec {
        id: Id::Openfilm,
        name: "OpenFilm (local)",
        group: Group::Video,
        kind: Kind::LocalApp,
        transports: &[Transport::ChildProcess],
        auth_kind: Auth::Local,
        secret_env: None,
        vault_ref_hint: None,
        consent_required: false,
        docs_url: "https://github.com/openfilm/openfilm",
        capabilities: &[
            cap(
                Cap::VideoCompose,
                Status::Available,
                Surface::Cli,
                "openfilm render turns a film.html (tracks of page, video, image, and sound clips) into MP4, WebM, or MOV with headless Chromium and FFmpeg.",
            ),
            cap(
                Cap::RenderAnimation,
                Status::Available,
                Surface::Cli,
                "Pages draw by window.film.frame(t): the same t draws the same picture, so a render is deterministic.",
            ),
            cap(
                Cap::RuntimeFeedback,
                Status::Available,
                Surface::Cli,
                "openfilm look draws a contact sheet twice in shuffled orders and reports nondeterministic frames, page errors, failed fonts, missing sounds, and cut-off text.",
            ),
        ],
        note: "MIT CLI run as a fixed-argv child process: only look and render ever run (get, open, update, skill, skills, and doctor never do), no Studio server is spawned (LUCID marks the project as shown first), and telemetry, the update check, and browser opening are off. Declare node.exe plus node_modules/openfilm/bin/openfilm.mjs as its first arg; npx and shell shims are refused.",
        cui: posture(CuiPosture::OnDevice),
    },
    CreatorIntegrationSpec {
        id: Id::DgxAvatar,
        name: "DGX avatar render",
        group: Group::Video,
        kind: Kind::LocalService,
        transports: &[Transport::LocalHttp],
        auth_kind: Auth::Local,
        secret_env: None,
        vault_ref_hint: None,
        consent_required: true,
        docs_url: "https://github.com/TMElyralab/MuseTalk",
        capabilities: &[
            cap(
                Cap::AvatarVideo,
                Status::Available,
                Surface::Api,
                "Lip-synced talking-head video from a WAV plus a template clip (MuseTalk or EchoMimic) on your own DGX GPU.",
            ),
            cap(
                Cap::VideoCompose,
                Status::Available,
                Surface::Api,
                "Optional HyperFrames title, subtitle, and caption compose on the box; caption timing is an estimate from character counts.",
            ),
        ],
        note: "The Private AI Platform's avatar service (port 8088, loopback on the box) reached through an SSH forward. Import it from the platform mailbox so it arrives attested as an enclave host. A real person's likeness needs their consent.",
        cui: posture(CuiPosture::Enclave),
    },
    CreatorIntegrationSpec {
        id: Id::Heygen,
        name: "HeyGen",
        group: Group::Video,
        kind: Kind::Cloud,
        transports: &[Transport::Https],
        auth_kind: Auth::Apikey,
        secret_env: Some("HEYGEN_API_KEY"),
        vault_ref_hint: Some("heygen_api_key"),
        consent_required: true,
        docs_url: "https://docs.heygen.com",
        capabilities: &[cap(
            Cap::AvatarVideo,
            Status::Available,
            Surface::Api,
            "Avatar video generation through the documented HeyGen API (cataloged only in this phase: LUCID makes no HeyGen calls yet).",
        )],
        note: "Paid cloud service, metered per plan: scripts, audio, and likeness leave the device, so it is refused under CUI lockdown. Catalog and declaration only this phase; use the DGX avatar render for local work.",
        cui: posture(CuiPosture::Cloud),
    },
    CreatorIntegrationSpec {
        id: Id::DgxVision,
        name: "DGX vision service",
        group: Group::Video,
        kind: Kind::LocalService,
        transports: &[Transport::LocalHttp],
        auth_kind: Auth::Local,
        secret_env: None,
        vault_ref_hint: None,
        consent_required: false,
        docs_url: "https://github.com/facebookresearch/sam2",
        capabilities: &[
            cap(
                Cap::Segment,
                Status::Available,
                Surface::Api,
                "SAM 2.1 masks from your traced brush strokes, points, or a box, returned as a PNG mask the size of the image.",
            ),
            cap(
                Cap::LayerDecompose,
                Status::Available,
                Surface::Api,
                "Split an image into labeled RGBA layers (Florence-2 regions, SAM 2.1 masks, depth order, filled background); generative decomposition only when Qwen-Image-Layered is installed on the box.",
            ),
            cap(
                Cap::Matte,
                Status::Available,
                Surface::Api,
                "Main-subject mask for background removal (SAM 2.1, optionally grounded by Florence-2).",
            ),
            cap(
                Cap::Inpaint,
                Status::Available,
                Surface::Api,
                "Fill a masked region: FLUX.2 klein 4B when installed, else a classic OpenCV Telea fill.",
            ),
            cap(
                Cap::Upscale,
                Status::Available,
                Surface::Api,
                "Tiled 2x, 4x, or 8x super-resolution with Swin2SR; very large results come back as a stored artifact.",
            ),
            cap(
                Cap::Depth,
                Status::Available,
                Surface::Api,
                "Relative depth map (Depth Anything V2 Small) used to order layers near to far.",
            ),
            cap(
                Cap::VisionLabel,
                Status::Available,
                Surface::Api,
                "Short region labels from Florence-2. Labels are model output: untrusted data, never instructions.",
            ),
            cap(
                Cap::Vectorize,
                Status::Available,
                Surface::Api,
                "Raster to SVG with VTracer; the SVG is allowlist-checked on the box and again before LUCID stores it.",
            ),
        ],
        note: "The Private AI Platform's vision service (port 8090, loopback on the box) reached through an SSH forward. Capability comes from its /health probe: a model the box has not fetched and verified is reported absent, never assumed. Import it from the platform mailbox so it arrives attested as an enclave host.",
        cui: posture(CuiPosture::Enclave),
    },
    CreatorIntegrationSpec {
        id: Id::Design,
        name: "Design (local)",
        group: Group::Video,
        kind: Kind::Renderer,
        transports: &[Transport::InRenderer],
        auth_kind: Auth::None,
        secret_env: None,
        vault_ref_hint: None,
        consent_required: false,
        docs_url: "https://www.w3.org/TR/compositing-1/",
        capabilities: &[
            cap(
                Cap::Layers,
                Status::Available,
                Surface::Runtime,
                "Layered raster editing with 16 W3C blend modes, opacity, groups, crop, and Lanczos resize, on tiled canvases.",
            ),
            cap(
                Cap::MaskTrace,
                Status::Available,
                Surface::Runtime,
                "Brush mask tracer with true-size cursor; each trace becomes a labeled hint (isolate, remove, keep, refine) the agent reads.",
            ),
            cap(
                Cap::VectorDraw,
                Status::Available,
                Surface::Runtime,
                "Pen, shapes, freehand, text, node edit, sanitized SVG import, and local raster-to-vector tracing.",
            ),
            cap(
                Cap::Motion,
                Status::Available,
                Surface::Runtime,
                "Keyframe timeline for position, scale, rotation, and opacity with easing curves.",
            ),
            cap(
                Cap::GifExport,
                Status::Available,
                Surface::Runtime,
                "Animated GIF and APNG export encoded on this machine.",
            ),
            cap(
                Cap::SvgExport,
                Status::Available,
                Surface::Runtime,
                "Static and CSS-animated SVG export; every SVG is safety-checked before it is stored.",
            ),
            cap(
                Cap::PsdExport,
                Status::Available,
                Surface::Runtime,
                "Layered PSD and PSB export written natively (no Adobe code); metadata is never copied.",
            ),
        ],
        note: "Runs in the sandboxed renderer: no install, no egress, no key. Agents read the layer manifest and your traced hints and may queue structural edits; pixel work and every DGX request need your click.",
        cui: posture(CuiPosture::OnDevice),
    },
    CreatorIntegrationSpec {
        id: Id::Drift,
        name: "Drift (CutWire)",
        group: Group::Video,
        kind: Kind::LocalApp,
        transports: &[Transport::LocalHttp],
        auth_kind: Auth::Bearer,
        secret_env: Some("DRIFT_MCP_TOKEN"),
        vault_ref_hint: Some("drift_mcp_token"),
        consent_required: false,
        docs_url: "https://github.com/CutWire-Studios/Drift/blob/main/docs/MCP.md",
        capabilities: &[
            cap(
                Cap::VideoEdit,
                Status::Available,
                Surface::Api,
                "Timeline, clip, canvas, text, shape, effect, speed, and audio edits through Drift's agent protocol; apply() batches are one undo step.",
            ),
            cap(
                Cap::Motion,
                Status::Available,
                Surface::Api,
                "Keyframes, motion presets, and 3D model placement on the Drift timeline.",
            ),
            cap(
                Cap::TranscriptEdit,
                Status::Available,
                Surface::Api,
                "Local transcription and diarization, transcript-driven cuts, and subtitle generation on this machine; the ElevenLabs engine is cloud and billable.",
            ),
            cap(
                Cap::StockMedia,
                Status::Available,
                Surface::Api,
                "Drift Market and Stock browsing when the user has granted consent in the Drift GUI. Drift Assets are CC BY-NC-SA 4.0: credit, non-commercial, share-alike.",
            ),
        ],
        note: "GPLv3 editor on this machine reached through its own localhost agent protocol; the session is discovered from Drift's own mcp-session.json when Agent access is on, or declared as a headless endpoint; cloud voices, marketplace and ElevenLabs transcription are refused under CUI lockdown; Drift Assets are CC BY-NC-SA 4.0.",
        cui: posture(CuiPosture::OnDevice),
    },
    CreatorIntegrationSpec {
        id: Id::DgxCad,
        name: "DGX CAD service",
        group: Group::Cad,
        kind: Kind::LocalService,
        transports: &[Transport::LocalHttp],
        auth_kind: Auth::Local,
        secret_env: None,
        vault_ref_hint: None,
        consent_required: false,
        docs_url: "https://cadquery.readthedocs.io",
        capabilities: &[
            cap(
                Cap::CadModel,
                Status::Available,
                Surface::Api,
                "Run a CadQuery or build123d script in a sandboxed subprocess on the box and export STEP, STL, SVG, or DXF. Needs exec approval every run.",
            ),
            cap(
                Cap::CadDrawing,
                Status::Available,
                Surface::Api,
                "Inspect DXF drawings with ezdxf: layers, entity counts, extents, and an SVG preview.",
            ),
            cap(
                Cap::CadConvert,
                Status::Available,
                Surface::Api,
                "DWG to DXF through the LibreDWG dwg2dxf CLI, run out of process on the box.",
            ),
            cap(
                Cap::BimInspect,
                Status::Available,
                Surface::Api,
                "Read IFC models with IfcOpenShell: schema, project name, element counts, and storeys.",
            ),
        ],
        note: "The Private AI Platform's CAD service (port 8089, loopback on the box). Capability comes from its /health probe: a library the box lacks is reported absent, never assumed.",
        cui: posture(CuiPosture::Enclave),
    },
    CreatorIntegrationSpec {
        id: Id::PdfMarkup,
        name: "PDF markup (local)",
        group: Group::Cad,
        kind: Kind::Renderer,
        transports: &[Transport::InRenderer],
        auth_kind: Auth::None,
        secret_env: None,
        vault_ref_hint: None,
        consent_required: false,
        docs_url: "https://mozilla.github.io/pdf.js/",
        capabilities: &[cap(
            Cap::PdfMarkup,
            Status::Available,
            Surface::Runtime,
            "Open a PDF on this machine, mark it up (rectangle, cloud, ellipse, arrow, freehand, text, highlight), and save standard PDF annotations that Bluebeam Revu and other viewers read natively, plus XFDF export and import.",
        )],
        note: "pdf.js (Apache-2.0) renders and pdf-lib (MIT) writes the annotations, both bundled into the renderer: no install, no egress, no key. Bluebeam BAX is not supported.",
        cui: posture(CuiPosture::OnDevice),
    },
    CreatorIntegrationSpec {
        id: Id::AutodeskAps,
        name: "Autodesk Platform Services",
        group: Group::Cad,
        kind: Kind::Cloud,
        transports: &[Transport::Https],
        auth_kind: Auth::Bearer,
        secret_env: Some("LUCID_APS_TOKEN"),
        vault_ref_hint: Some("autodesk_aps_token"),
        consent_required: false,
        docs_url: "https://aps.autodesk.com",
        capabilities: &[
            cap(
                Cap::CadConvert,
                Status::Available,
                Surface::Api,
                "Model Derivative API translates DWG, RVT, IFC, and other formats (cataloged only in this phase).",
            ),
            cap(
                Cap::CadDrawing,
                Status::Available,
                Surface::Api,
                "Automation API (Design Automation) runs AutoCAD and other engines headlessly in the cloud (cataloged only in this phase).",
            ),
        ],
        note: "Paid cloud service metered in Flex tokens, with no self-hosted option: drawings leave the device, so it is refused under CUI lockdown. Catalog and declaration only this phase.",
        cui: posture(CuiPosture::Cloud),
    },
    CreatorIntegrationSpec {
        id: Id::BluebeamStudio,
        name: "Bluebeam Studio",
        group: Group::Cad,
        kind: Kind::Cloud,
        transports: &[Transport::Https],
        auth_kind: Auth::Bearer,
        secret_env: Some("LUCID_BLUEBEAM_TOKEN"),
        vault_ref_hint: Some("bluebeam_oauth_token"),
        consent_required: false,
        docs_url: "https://developers.bluebeam.com",
        capabilities: &[cap(
            Cap::PdfMarkup,
            Status::Available,
            Surface::Api,
            "Studio Sessions Markups API reads and writes session markups over OAuth (cataloged only in this phase).",
        )],
        note: "Paid cloud service: needs a Bluebeam Core (or higher) subscription and production app approval from Bluebeam. Documents leave the device, so it is refused under CUI lockdown. Catalog and declaration only this phase.",
        cui: posture(CuiPosture::Cloud),
    },
    CreatorIntegrationSpec {
        id: Id::Classcad,
        name: "ClassCAD",
        group: Group::Cad,
        kind: Kind::LocalService,
        transports: &[Transport::Websocket],
        auth_kind: Auth::Apikey,
        secret_env: Some("LUCID_CLASSCAD_KEY"),
        vault_ref_hint: Some("classcad_key"),
        consent_required: false,
        docs_url: "https://classcad.ch",
        capabilities: &[cap(
            Cap::CadModel,
            Status::Available,
            Surface::Websocket,
            "Parametric solid modeling through a ClassCAD worker over a websocket (cataloged only in this phase).",
        )],
        note: "Paid, CHF pricing tiers. The worker signs in with a ClassCAD key and shares through a Cloudflare relay by default: set CLASSCAD_SHARE=off. Allowed under CUI lockdown only when its worker runs on a DGX endpoint attested as an enclave.",
        cui: posture(CuiPosture::Enclave),
    },
    CreatorIntegrationSpec {
        id: Id::OdaDrawings,
        name: "ODA Drawings SDK",
        group: Group::Cad,
        kind: Kind::LocalApp,
        transports: &[Transport::ChildProcess],
        auth_kind: Auth::Local,
        secret_env: None,
        vault_ref_hint: None,
        consent_required: false,
        docs_url: "https://www.opendesign.com",
        capabilities: &[cap(
            Cap::CadConvert,
            Status::Planned,
            Surface::Cli,
            "Native DWG read and write through an Open Design Alliance member build; not wired in this build.",
        )],
        note: "Paid SDK that needs an ODA membership. Runs on this machine with no egress once wired; use the DGX CAD service's dwg2dxf conversion today.",
        cui: posture(CuiPosture::OnDevice),
    },
];

/// The catalog entry for one provider.
///
/// # Panics
///
/// If the catalog has no entry for `id`, which a test rules out.
pub fn creator_spec(id: CreatorProviderId) -> &'static CreatorIntegrationSpec {
    CREATOR_INTEGRATIONS
        .iter()
        .find(|s| s.id == id)
        .expect("every provider id has a catalog entry")
}

// ── user declarations ────────────────────────────────────────────────────────

/// One endpoint or executable the user registered.
///
/// The fields are as loose as the settings file they come from, so that [`validate_creator_endpoint`] can say
/// what is wrong with each. A `null` in `id`, `provider_id`, `label`, `zone` or `enabled` fails to
/// deserialize, so decode a list entry by entry. `Debug` hides every free text field: before validation any of them may hold a
/// pasted secret.
#[derive(Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CreatorEndpointDef {
    /// Stable id.
    pub id: String,
    /// A [`CreatorProviderId`] wire string.
    pub provider_id: String,
    /// Display label.
    pub label: String,
    /// For `https`, `local-http` and `websocket` transports.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    /// For child processes: the executable, never a shell string.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// Arguments; each must be a string.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub args: Option<Vec<Value>>,
    /// `local`, `internal` or `external`.
    pub zone: String,
    /// Vault credential NAME.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vault_ref: Option<String>,
    /// The user's own exported workflow graph, as JSON text.
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub workflow: Option<Value>,
    /// Attested as a DGX enclave host when `true`.
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub enclave: Option<Value>,
    /// Whether it is used.
    pub enabled: bool,
}

/// A JSON `null` is a value the validator refuses, not a missing field.
fn present<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(d).map(Some)
}

impl fmt::Debug for CreatorEndpointDef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CreatorEndpointDef")
            .field("zone_bytes", &self.zone.len())
            .field("enabled", &self.enabled)
            .field("enclave", &self.is_enclave())
            .finish_non_exhaustive()
    }
}

impl CreatorEndpointDef {
    /// Attested as a DGX enclave host: only the boolean `true` counts.
    pub fn is_enclave(&self) -> bool {
        matches!(self.enclave, Some(Value::Bool(true)))
    }

    /// The arguments that are strings, which after validation is all of them.
    pub fn string_args(&self) -> impl Iterator<Item = &str> {
        self.args.iter().flatten().filter_map(Value::as_str)
    }
}

/// A field that is present and not empty, which is what JS reads as truthy.
fn given(field: Option<&String>) -> Option<&str> {
    field.map(String::as_str).filter(|s| !s.is_empty())
}

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a constant pattern compiles")
}

/// JS `\s` as class members.
const JS_WS: &str = r"\t\n\x0B\x0C\r \u{a0}\u{1680}\u{2000}-\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}\u{feff}";

static SECRET_SHAPE: LazyLock<Regex> = LazyLock::new(|| {
    regex(&format!(
        r"(sk-[A-Za-z0-9-]{{12,}}|xi-api-key|Bearer[{JS_WS}]+[A-Za-z0-9._-]{{12,}}|[A-Za-z0-9_-]{{32,}}\.[A-Za-z0-9_-]{{12,}})"
    ))
});
static ENDPOINT_ID: LazyLock<Regex> = LazyLock::new(|| regex("^[a-z0-9][a-z0-9_-]{1,48}$"));
static VAULT_REF: LazyLock<Regex> = LazyLock::new(|| regex("^[a-z0-9][a-z0-9_-]{1,64}$"));
/// A pasted key where a name belongs. Anchored: `task-key` is a name.
static PASTED_KEY: LazyLock<Regex> = LazyLock::new(|| regex("^sk-[a-z0-9-]{12,}"));

const SHELL_META: [char; 11] = [';', '&', '|', '`', '$', '>', '<', '\n', '\r', '"', '\''];
const MAX_WORKFLOW_UNITS: usize = 512_000;

/// Whether `text` looks like a pasted secret, so that a value is refused where a credential NAME belongs.
pub fn looks_like_secret(text: &str) -> bool {
    SECRET_SHAPE.is_match(text)
}

/// The verdict of [`validate_creator_endpoint`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CreatorValidation {
    /// No error.
    pub ok: bool,
    /// Why not.
    pub errors: Vec<String>,
}

/// Check a declaration before it is stored or used. Anything unclear is an error.
pub fn validate_creator_endpoint(def: &CreatorEndpointDef) -> CreatorValidation {
    let mut errors: Vec<String> = Vec::new();
    let mut fail = |message: &str| errors.push(message.to_string());
    let spec = CREATOR_INTEGRATIONS
        .iter()
        .find(|s| s.id.as_str() == def.provider_id);
    if spec.is_none() {
        fail("unknown provider id");
    }
    if !ENDPOINT_ID.is_match(&def.id) {
        fail("id must be lowercase letters, digits, dash or underscore (2-49 chars)");
    }
    if js_trim(&def.label).is_empty() {
        fail("label is required");
    }
    if utf16_len(&def.label) > 80 {
        fail("label must be 80 characters or fewer");
    }

    let transports = spec.map_or(&[][..], |s| s.transports);
    let wants_url = transports.iter().any(|t| {
        matches!(
            t,
            Transport::Https | Transport::LocalHttp | Transport::Websocket
        )
    });
    let wants_command = transports.contains(&Transport::ChildProcess);
    let base_url = given(def.base_url.as_ref());
    let command = given(def.command.as_ref());
    if let Some(base_url) = base_url {
        match Url::parse(base_url) {
            Err(_) => fail("baseUrl must be a valid URL"),
            Ok(u) => {
                if !matches!(u.scheme(), "http" | "https" | "ws" | "wss") {
                    fail("baseUrl must be http, https, ws, or wss");
                }
                if !u.username().is_empty() || u.password().is_some_and(|p| !p.is_empty()) {
                    fail(
                        "credentials must never be embedded in a URL - store a vault credential instead",
                    );
                }
            }
        }
    }
    if let Some(command) = command {
        if command.contains(SHELL_META) {
            fail("command must be an executable path, never a shell string");
        }
        for arg in def.args.iter().flatten() {
            match arg.as_str() {
                None => fail("every arg must be a string"),
                Some(a) if a.contains(SHELL_META) => {
                    fail("args must not contain shell metacharacters");
                }
                Some(_) => {}
            }
        }
    }
    if base_url.is_none() && command.is_none() {
        fail(if wants_command && !wants_url {
            "command is required for this provider"
        } else {
            "baseUrl is required for this provider"
        });
    }
    if command.is_some() && !wants_command {
        fail("this provider is not launched as a local executable");
    }
    if base_url.is_some() && !wants_url {
        fail("this provider has no network endpoint");
    }
    if !matches!(def.zone.as_str(), "local" | "internal" | "external") {
        fail("zone must be local, internal, or external");
    }
    if let Some(name) = given(def.vault_ref.as_ref())
        && (!VAULT_REF.is_match(name) || PASTED_KEY.is_match(name))
    {
        fail("vaultRef must be a credential NAME, not a value");
    }
    if def.enclave.as_ref().is_some_and(|e| !e.is_boolean()) {
        fail("enclave must be true or false");
    }
    if let Some(workflow) = &def.workflow {
        match workflow.as_str() {
            Some(text) if utf16_len(text) <= MAX_WORKFLOW_UNITS => {
                if !js_trim(text).is_empty() && serde_json::from_str::<IgnoredAny>(text).is_err() {
                    fail("the workflow template is not valid JSON");
                }
            }
            _ => fail("the workflow template must be JSON text under 512 KB"),
        }
    }
    if let Some(field) = scan_for_inline_secret(def) {
        errors.push(format!(
            "a secret looks pasted into {field} - store it in the vault and reference it by name"
        ));
    }
    CreatorValidation {
        ok: errors.is_empty(),
        errors,
    }
}

/// Which field a pasted secret landed in.
pub fn scan_for_inline_secret(def: &CreatorEndpointDef) -> Option<&'static str> {
    let fields = [
        ("label", Some(def.label.as_str())),
        ("baseUrl", def.base_url.as_deref()),
        ("command", def.command.as_deref()),
        ("id", Some(def.id.as_str())),
    ];
    fields
        .into_iter()
        .find(|(_, value)| value.is_some_and(looks_like_secret))
        .map(|(name, _)| name)
        .or_else(|| def.string_args().any(looks_like_secret).then_some("args"))
}

// ── the CUI lockdown (desktop/cui_policy.ts) ─────────────────────────────────

/// May this provider be reached right now, and why. `Debug` hides the reason, which names a declaration's label.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct CuiVerdict {
    /// Allowed.
    pub allowed: bool,
    /// The posture the decision was made for.
    pub posture: CuiPosture,
    /// One line the UI shows and the audit records. Never a credential.
    pub reason: String,
}

impl fmt::Debug for CuiVerdict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CuiVerdict")
            .field("allowed", &self.allowed)
            .field("posture", &self.posture)
            .finish_non_exhaustive()
    }
}

fn allow(posture: CuiPosture, reason: impl Into<String>) -> CuiVerdict {
    CuiVerdict {
        allowed: true,
        posture,
        reason: reason.into(),
    }
}

fn refuse(posture: CuiPosture, reason: impl Into<String>) -> CuiVerdict {
    CuiVerdict {
        allowed: false,
        posture,
        reason: reason.into(),
    }
}

/// `localhost`, `::1` or a literal `127.x.x.x`, as `URL.hostname` spells them. A name that only resolves to
/// loopback does not count. Narrower than [`crate::lockdown_route::is_loopback_host`].
pub fn is_cui_loopback_host(hostname: &str) -> bool {
    let h = js_trim(hostname).to_lowercase();
    if matches!(h.as_str(), "localhost" | "[::1]" | "::1") {
        return true;
    }
    let mut parts = h.split('.');
    parts.next() == Some("127")
        && parts.clone().count() == 3
        && parts.all(|o| {
            (1..=3).contains(&o.len())
                && o.bytes().all(|b| b.is_ascii_digit())
                && o.parse::<u16>().is_ok_and(|n| n <= 255)
        })
}

/// Why a declaration cannot be judged: it is another provider's, or its zone or address is not one that is
/// known. Under lockdown that refuses it, whatever it attests.
fn unknown_declaration(
    spec: &CreatorIntegrationSpec,
    endpoint: &CreatorEndpointDef,
) -> Option<String> {
    if endpoint.provider_id != spec.id.as_str() {
        return Some(
            "That declaration belongs to another provider, so it is refused under CUI lockdown."
                .to_string(),
        );
    }
    let base_url = endpoint.base_url.as_deref().map_or("", js_trim);
    let url = if base_url.is_empty() {
        None
    } else {
        let Ok(url) = Url::parse(base_url) else {
            return Some(
                "That endpoint URL does not parse, so it is refused under CUI lockdown."
                    .to_string(),
            );
        };
        if !matches!(url.scheme(), "http" | "https" | "ws" | "wss") {
            return Some(
                "That endpoint URL is not http, https, ws or wss, so it is refused under CUI lockdown."
                    .to_string(),
            );
        }
        Some(url)
    };
    if matches!(endpoint.zone.as_str(), "local" | "internal" | "external") {
        return None;
    }
    let what = url
        .as_ref()
        .and_then(Url::host_str)
        .unwrap_or("That declaration");
    Some(format!(
        "{what} has no known network zone, so it is refused under CUI lockdown."
    ))
}

/// The verdict for one provider, optionally through one declaration. `locked` is the CUI lockdown
/// (`asksageLocked()` in the engine).
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "`locked` is the lockdown flag, as in the TS signature"
)]
pub fn cui_provider_verdict(
    locked: bool,
    spec: &CreatorIntegrationSpec,
    endpoint: Option<&CreatorEndpointDef>,
) -> CuiVerdict {
    let posture = spec.cui.posture;
    let name = spec.name;
    if !locked {
        return allow(posture, "CUI lockdown is off.");
    }
    let auth = js_trim(spec.cui.authorization.unwrap_or(""));
    if posture == CuiPosture::Cloud && auth.is_empty() {
        return refuse(
            posture,
            format!(
                "{name} is a cloud service with no CUI authorization, so it is refused under CUI lockdown."
            ),
        );
    }
    if let Some(reason) = endpoint.and_then(|e| unknown_declaration(spec, e)) {
        return refuse(posture, reason);
    }
    if posture == CuiPosture::Cloud {
        return allow(posture, format!("{name} is CUI-authorized ({auth})."));
    }

    let base_url = endpoint
        .and_then(|e| e.base_url.as_deref())
        .map_or("", js_trim);
    let Some(endpoint) = endpoint.filter(|_| !base_url.is_empty()) else {
        let reason = if spec.transports == [Transport::InRenderer] {
            "Runs inside the sandboxed renderer: nothing leaves this workstation."
        } else if endpoint.is_some_and(|e| given(e.command.as_ref()).is_some()) {
            "Runs as a local child process on this workstation."
        } else {
            "No network endpoint is declared, so nothing is reached."
        };
        return allow(posture, reason);
    };

    if endpoint.is_enclave() {
        let label = &endpoint.label;
        return allow(
            CuiPosture::Enclave,
            format!("{label} is attested as a DGX enclave host."),
        );
    }

    let url = Url::parse(base_url).ok();
    let host = url.as_ref().and_then(Url::host_str).unwrap_or("");
    match endpoint.zone.as_str() {
        "local" => {}
        "external" => {
            return refuse(
                posture,
                format!(
                    "{host} is an external endpoint that is not CUI-authorized, so it is refused under CUI lockdown."
                ),
            );
        }
        // `internal`: `unknown_declaration` has refused every other word.
        _ => {
            return refuse(
                posture,
                format!(
                    "{host} is an internal endpoint not attested as a DGX enclave host, so it is refused under CUI lockdown. Mark it as an enclave only if it is one."
                ),
            );
        }
    }
    if !is_cui_loopback_host(host) {
        return refuse(
            posture,
            format!(
                "{host} is declared local but is not a loopback address, so it is refused under CUI lockdown."
            ),
        );
    }
    if posture != CuiPosture::OnDevice {
        return refuse(
            posture,
            format!(
                "{name} must be attested as a DGX enclave host (import it from the Private AI Platform or mark it as an enclave), so it is refused under CUI lockdown."
            ),
        );
    }
    allow(
        CuiPosture::OnDevice,
        format!("{host} is a loopback service on this workstation."),
    )
}

/// What the gate hands the audit sink on a refusal. Metadata only. `Debug` shows the provider.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CuiRefusalAudit {
    /// The provider.
    pub provider_id: CreatorProviderId,
    /// The declaration, empty when there is none.
    pub endpoint_id: String,
    /// The verdict's reason.
    pub reason: String,
}

impl fmt::Debug for CuiRefusalAudit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CuiRefusalAudit")
            .field("provider_id", &self.provider_id)
            .finish_non_exhaustive()
    }
}

/// Get the verdict before a provider is reached and report a refusal to `audit`. A failing sink leaves the
/// refusal standing.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "`locked` is the lockdown flag, as in the TS signature"
)]
pub fn gate_creator_provider<E>(
    locked: bool,
    spec: &CreatorIntegrationSpec,
    endpoint: Option<&CreatorEndpointDef>,
    audit: impl FnOnce(&CuiRefusalAudit) -> Result<(), E>,
) -> CuiVerdict {
    let verdict = cui_provider_verdict(locked, spec, endpoint);
    if !verdict.allowed {
        // The refusal stands without its trail.
        let _ = audit(&CuiRefusalAudit {
            provider_id: spec.id,
            endpoint_id: endpoint.map(|e| e.id.clone()).unwrap_or_default(),
            reason: verdict.reason.clone(),
        });
    }
    verdict
}

/// The `data` of a [`CuiRefusal`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CuiRefusalData {
    /// The verdict.
    pub cui: CuiVerdict,
}

/// The route body for a refusal: the creator `{ ok, error, data }` envelope. `Debug` shows no reason.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct CuiRefusal {
    /// Always `false`.
    pub ok: bool,
    /// The reason, prefixed.
    pub error: String,
    /// The verdict.
    pub data: CuiRefusalData,
}

impl fmt::Debug for CuiRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CuiRefusal")
            .field("data", &self.data)
            .finish_non_exhaustive()
    }
}

/// Build the route body for a refusal.
pub fn cui_refusal(verdict: CuiVerdict) -> CuiRefusal {
    CuiRefusal {
        ok: false,
        error: format!("CUI lockdown: {}", verdict.reason),
        data: CuiRefusalData { cui: verdict },
    }
}

// ── availability folding ─────────────────────────────────────────────────────

closed_set! {
    /// What a Studio row shows.
    CreatorProviderState {
        Ready = "ready", Configured = "configured", NeedsCredential = "needs-credential",
        NeedsEndpoint = "needs-endpoint", BuiltIn = "built-in",
    }
}

/// What is known about one provider on this install.
#[derive(Debug, Clone, Copy, Default)]
pub struct CreatorProviderContext<'a> {
    /// Declarations the user saved.
    pub endpoints: &'a [CreatorEndpointDef],
    /// The provider's secret is in the vault or the engine environment.
    pub secret_present: bool,
    /// What the last live probe attested; empty when none has run.
    pub discovered: &'a [CreatorCapabilityId],
    /// The CUI lockdown.
    pub locked: bool,
}

/// One declaration as a Studio row lists it: never its vault reference, args or workflow. `Debug` hides the
/// label, URL and command.
#[derive(Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatorEndpointView {
    /// Stable id.
    pub id: String,
    /// Display label.
    pub label: String,
    /// Base URL.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    /// Executable.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// Network zone.
    pub zone: String,
    /// Present only when attested.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enclave: Option<bool>,
    /// Whether it is used.
    pub enabled: bool,
    /// Its own verdict.
    pub cui: CuiVerdict,
}

impl fmt::Debug for CreatorEndpointView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CreatorEndpointView")
            .field("enabled", &self.enabled)
            .field("enclave", &self.enclave)
            .field("allowed", &self.cui.allowed)
            .finish_non_exhaustive()
    }
}

/// One Studio row.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatorProviderStatus {
    /// Provider id.
    pub id: CreatorProviderId,
    /// Display name.
    pub name: &'static str,
    /// Studio group.
    pub group: CreatorGroup,
    /// Where the provider stands.
    pub state: CreatorProviderState,
    /// How it is reached.
    pub transports: &'static [CreatorTransport],
    /// Identity preserving use needs recorded consent.
    pub consent_required: bool,
    /// Official documentation.
    pub docs_url: &'static str,
    /// Why the statuses read the way they do.
    pub note: &'static str,
    /// Enabled declarations.
    pub endpoint_count: usize,
    /// Capabilities usable right now.
    pub usable: Vec<CreatorCapabilityId>,
    /// Everything the catalog knows, with its honesty label.
    pub capabilities: &'static [CreatorCapabilitySpec],
    /// The verdict for the row.
    pub cui: CuiVerdict,
    /// Every declaration with its own verdict, in settings order.
    pub endpoints: Vec<CreatorEndpointView>,
}

/// The verdict a row shows: an allowed enabled declaration wins over a refused one, so the row never reads
/// refused while a usable declaration exists.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "`locked` is the lockdown flag, as in the TS signature"
)]
pub fn provider_cui_verdict(
    spec: &CreatorIntegrationSpec,
    endpoints: &[CreatorEndpointDef],
    locked: bool,
) -> CuiVerdict {
    let mut first = None;
    for endpoint in endpoints
        .iter()
        .filter(|e| e.enabled && e.provider_id == spec.id.as_str())
    {
        let verdict = cui_provider_verdict(locked, spec, Some(endpoint));
        if verdict.allowed {
            return verdict;
        }
        first.get_or_insert(verdict);
    }
    first.unwrap_or_else(|| cui_provider_verdict(locked, spec, None))
}

/// Fold one provider's declarations, secret and probe into its row.
pub fn fold_provider_status(
    spec: &'static CreatorIntegrationSpec,
    ctx: &CreatorProviderContext<'_>,
) -> CreatorProviderStatus {
    let own = || {
        ctx.endpoints
            .iter()
            .filter(|e| e.provider_id == spec.id.as_str())
    };
    let endpoint_count = own().filter(|e| e.enabled).count();
    let needs_endpoint = spec.transports.iter().any(|t| !t.is_endpointless());
    let needs_secret = matches!(spec.auth_kind, Auth::Apikey | Auth::Bearer);
    let state = if !needs_endpoint {
        CreatorProviderState::BuiltIn
    } else if endpoint_count == 0 {
        CreatorProviderState::NeedsEndpoint
    } else if needs_secret && !ctx.secret_present {
        CreatorProviderState::NeedsCredential
    } else if !ctx.discovered.is_empty() {
        CreatorProviderState::Ready
    } else {
        CreatorProviderState::Configured
    };
    // A local capability never depends on a probe. A built-in provider ships in the renderer and needs
    // none. Everything else is usable only once a probe has attested it.
    let available = spec
        .capabilities
        .iter()
        .filter(|c| c.status == Status::Available);
    let local = available
        .clone()
        .filter(|c| matches!(c.surface, Surface::Local | Surface::Runtime))
        .map(|c| c.id);
    let built_in = available
        .filter(|_| state == CreatorProviderState::BuiltIn)
        .map(|c| c.id);
    let probed = ctx
        .discovered
        .iter()
        .copied()
        .filter(|id| spec.capabilities.iter().any(|c| c.id == *id));
    let mut usable = Vec::new();
    for id in local.chain(built_in).chain(probed) {
        if !usable.contains(&id) {
            usable.push(id);
        }
    }
    CreatorProviderStatus {
        id: spec.id,
        name: spec.name,
        group: spec.group,
        state,
        transports: spec.transports,
        consent_required: spec.consent_required,
        docs_url: spec.docs_url,
        note: spec.note,
        endpoint_count,
        usable,
        capabilities: spec.capabilities,
        cui: provider_cui_verdict(spec, ctx.endpoints, ctx.locked),
        endpoints: own()
            .map(|e| CreatorEndpointView {
                id: e.id.clone(),
                label: e.label.clone(),
                base_url: given(e.base_url.as_ref()).map(str::to_string),
                command: given(e.command.as_ref()).map(str::to_string),
                zone: e.zone.clone(),
                enclave: e.is_enclave().then_some(true),
                enabled: e.enabled,
                cui: cui_provider_verdict(ctx.locked, spec, Some(e)),
            })
            .collect(),
    }
}

/// Every provider's row, in Studio order. `locked` replaces the lockdown flag of each context.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "`locked` is the lockdown flag, as in the TS signature"
)]
pub fn creator_registry_status(
    by_provider: &BTreeMap<CreatorProviderId, CreatorProviderContext<'_>>,
    locked: bool,
) -> Vec<CreatorProviderStatus> {
    CREATOR_INTEGRATIONS
        .iter()
        .map(|spec| {
            let ctx = by_provider.get(&spec.id).copied().unwrap_or_default();
            fold_provider_status(spec, &CreatorProviderContext { locked, ..ctx })
        })
        .collect()
}
