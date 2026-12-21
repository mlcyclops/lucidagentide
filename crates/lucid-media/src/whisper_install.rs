// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of desktop/whisper_install.ts: the model catalog + install/serve plan for on-device Whisper. Pure.

use std::collections::HashSet;

use serde::Serialize;

pub use crate::whisper_capability::WhisperTier;
use crate::whisper_capability::{MachineSpecs, WhisperCapability};

/// One catalog entry (TS `WhisperModel`). JSON keys camelCase (`fileName`, `approxMB`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WhisperModel {
    pub tier: WhisperTier,
    pub label: &'static str,
    #[serde(rename = "fileName")]
    pub file_name: &'static str,
    pub url: &'static str,
    #[serde(rename = "approxMB")]
    pub approx_mb: u32,
    pub multilingual: bool,
}

/// Hugging Face base for the official whisper.cpp ggml weights.
pub const HF: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main";

/// The tier used when the caller picks none.
pub const DEFAULT_WHISPER_TIER: WhisperTier = WhisperTier::Tiny;

/// The catalog, in `WHISPER_TIERS` order (TS `WHISPER_MODELS` record). Look up with [`whisper_model`].
pub const WHISPER_MODELS: [WhisperModel; 5] = [
    WhisperModel {
        tier: WhisperTier::Tiny,
        label: "Tiny - the default (fastest)",
        file_name: "ggml-tiny.en.bin",
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-tiny.en.bin",
        approx_mb: 78,
        multilingual: false,
    },
    WhisperModel {
        tier: WhisperTier::Base,
        label: "Base (fast, good)",
        file_name: "ggml-base.en.bin",
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base.en.bin",
        approx_mb: 148,
        multilingual: false,
    },
    WhisperModel {
        tier: WhisperTier::Small,
        label: "Small (accurate, still light)",
        file_name: "ggml-small.en.bin",
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.en.bin",
        approx_mb: 488,
        multilingual: false,
    },
    WhisperModel {
        tier: WhisperTier::Medium,
        label: "Medium (very accurate)",
        file_name: "ggml-medium.en.bin",
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-medium.en.bin",
        approx_mb: 1533,
        multilingual: false,
    },
    WhisperModel {
        tier: WhisperTier::LargeTurbo,
        label: "Large v3 Turbo (best, multilingual)",
        file_name: "ggml-large-v3-turbo.bin",
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo.bin",
        approx_mb: 1620,
        multilingual: true,
    },
];

/// Tiers offered for install/serve (ADR-0267).
pub const OFFERED_TIERS: [WhisperTier; 3] =
    [WhisperTier::Tiny, WhisperTier::Base, WhisperTier::Small];

/// TS `WHISPER_MODELS[tier]`.
pub fn whisper_model(tier: WhisperTier) -> &'static WhisperModel {
    let _ = tier;
    todo!()
}

pub fn is_offered_tier(tier: WhisperTier) -> bool {
    let _ = tier;
    todo!()
}

/// The capability recommendation clamped to the offered set.
pub fn offered_recommendation(caps: &WhisperCapability) -> Option<WhisperTier> {
    let _ = caps;
    todo!()
}

/// TS `InstallPlan` (the `ok: true` arm). Serializes without the `ok` tag.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InstallPlan {
    pub tier: WhisperTier,
    pub model: &'static WhisperModel,
    #[serde(rename = "alreadyInstalled")]
    pub already_installed: bool,
}

/// TS `InstallBlocked` (the `ok: false` arm).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InstallBlocked {
    pub reason: String,
}

/// TS `{ tier?, presentModels? }` options. `present_models: None` is TS `undefined`.
#[derive(Debug, Clone, Copy, Default)]
pub struct InstallOpts<'a> {
    pub tier: Option<WhisperTier>,
    pub present_models: Option<&'a HashSet<String>>,
}

/// Decide what to install. Fail-closed: `Err` when the machine or the tier is not allowed.
pub fn plan_whisper_install(
    caps: &WhisperCapability,
    opts: &InstallOpts<'_>,
) -> Result<InstallPlan, InstallBlocked> {
    let _ = (caps, opts);
    todo!()
}

/// Capability + plan in one call.
pub fn plan_from_specs(
    specs: &MachineSpecs,
    opts: &InstallOpts<'_>,
) -> Result<InstallPlan, InstallBlocked> {
    let _ = (specs, opts);
    todo!()
}

/// OpenAI-compatible base URL of the managed server (no trailing `/v1`).
pub fn whisper_serve_url(port: u16) -> String {
    let _ = port;
    todo!()
}

/// Spawn argv for whisper-server (binary path prepended by the manager).
pub fn whisper_server_args(model_path: &str, port: u16) -> Vec<String> {
    let _ = (model_path, port);
    todo!()
}

/// Result of [`looks_like_whisper_model`] (TS `{ ok, reason? }`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModelCheck {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<&'static str>,
}

/// Fail-closed integrity check for a downloaded weights file: shape + size gate, not a checksum.
pub fn looks_like_whisper_model(head: &[u8], size_bytes: u64, expected_mb: f64) -> ModelCheck {
    let _ = (head, size_bytes, expected_mb);
    todo!()
}

/// Every model filename in the catalog, in tier order.
pub fn whisper_model_file_names() -> Vec<&'static str> {
    todo!()
}
