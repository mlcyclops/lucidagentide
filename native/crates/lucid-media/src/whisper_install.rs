// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/whisper_install.ts`: the model catalog + install/serve plan for on-device Whisper. Pure.

use std::collections::HashSet;

use serde::Serialize;

pub use crate::whisper_capability::WhisperTier;
use crate::whisper_capability::{MachineSpecs, WhisperCapability};

/// One catalog entry (TS `WhisperModel`). JSON keys camelCase (`fileName`, `approxMB`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WhisperModel {
    /// Tier this entry serves.
    pub tier: WhisperTier,
    /// Display label.
    pub label: &'static str,
    /// ggml weights file name.
    #[serde(rename = "fileName")]
    pub file_name: &'static str,
    /// Download URL.
    pub url: &'static str,
    /// Approximate download size in MB.
    #[serde(rename = "approxMB")]
    pub approx_mb: u32,
    /// Supports languages other than English.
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
///
/// # Panics
///
/// Never in practice: `WHISPER_MODELS` has an entry for every tier.
pub fn whisper_model(tier: WhisperTier) -> &'static WhisperModel {
    WHISPER_MODELS
        .iter()
        .find(|m| m.tier == tier)
        .expect("catalog covers every tier")
}

/// Whether `tier` is in [`OFFERED_TIERS`].
pub fn is_offered_tier(tier: WhisperTier) -> bool {
    OFFERED_TIERS.contains(&tier)
}

/// The capability recommendation clamped to the offered set.
pub fn offered_recommendation(caps: &WhisperCapability) -> Option<WhisperTier> {
    let offered = || caps.tiers.iter().filter(|t| is_offered_tier(t.tier));
    if let Some(t) = offered().rfind(|t| t.comfortable) {
        return Some(t.tier);
    }
    offered().find(|t| t.runnable).map(|t| t.tier)
}

/// TS `InstallPlan` (the `ok: true` arm). Serializes without the `ok` tag.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InstallPlan {
    /// Tier to install.
    pub tier: WhisperTier,
    /// Catalog entry for the tier.
    pub model: &'static WhisperModel,
    /// The weights file is already present.
    #[serde(rename = "alreadyInstalled")]
    pub already_installed: bool,
}

/// TS `InstallBlocked` (the `ok: false` arm).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InstallBlocked {
    /// Why the install is refused.
    pub reason: String,
}

/// TS `{ tier?, presentModels? }` options. `present_models: None` is TS `undefined`.
#[derive(Debug, Clone, Copy, Default)]
pub struct InstallOpts<'a> {
    /// Requested tier; `None` means [`DEFAULT_WHISPER_TIER`].
    pub tier: Option<WhisperTier>,
    /// Model file names already on disk.
    pub present_models: Option<&'a HashSet<String>>,
}

/// Decide what to install. Fail-closed: `Err` when the machine or the tier is not allowed.
///
/// # Errors
///
/// [`InstallBlocked`] when the machine is not capable, the tier is not offered, or the tier is not runnable here.
pub fn plan_whisper_install(
    caps: &WhisperCapability,
    opts: &InstallOpts<'_>,
) -> Result<InstallPlan, InstallBlocked> {
    if !caps.capable {
        return Err(InstallBlocked {
            reason: "This machine can't run on-device Whisper (needs ~2GB+ free RAM).".to_string(),
        });
    }
    let tier = opts.tier.unwrap_or(DEFAULT_WHISPER_TIER);
    let name = tier.as_str();
    if !is_offered_tier(tier) {
        return Err(InstallBlocked {
            reason: format!(
                "The {name} model is no longer offered (slow and unstable through the local whisper server) - use tiny, base, or small."
            ),
        });
    }
    let cap = caps.tiers.iter().find(|t| t.tier == tier);
    match cap {
        Some(c) if c.runnable => {}
        _ => {
            let why = cap.map_or("insufficient resources", |c| c.reason.as_str());
            return Err(InstallBlocked {
                reason: format!("The {name} model won't run here: {why}."),
            });
        }
    }
    let model = whisper_model(tier);
    Ok(InstallPlan {
        tier,
        model,
        already_installed: opts
            .present_models
            .is_some_and(|s| s.contains(model.file_name)),
    })
}

/// Capability + plan in one call.
///
/// # Errors
///
/// Same as [`plan_whisper_install`].
pub fn plan_from_specs(
    specs: &MachineSpecs,
    opts: &InstallOpts<'_>,
) -> Result<InstallPlan, InstallBlocked> {
    plan_whisper_install(&crate::whisper_capability::whisper_capability(specs), opts)
}

/// OpenAI-compatible base URL of the managed server (no trailing `/v1`).
pub fn whisper_serve_url(port: u16) -> String {
    format!("http://127.0.0.1:{port}")
}

/// Spawn argv for whisper-server (binary path prepended by the manager).
pub fn whisper_server_args(model_path: &str, port: u16) -> Vec<String> {
    vec![
        "-m".to_string(),
        model_path.to_string(),
        "--host".to_string(),
        "127.0.0.1".to_string(),
        "--port".to_string(),
        port.to_string(),
    ]
}

/// Result of [`looks_like_whisper_model`] (TS `{ ok, reason? }`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModelCheck {
    /// The file passes the shape and size gate.
    pub ok: bool,
    /// Why it failed; `None` when `ok`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<&'static str>,
}

/// Fail-closed integrity check for a downloaded weights file: shape + size gate, not a checksum.
pub fn looks_like_whisper_model(head: &[u8], size_bytes: u64, expected_mb: f64) -> ModelCheck {
    let floor = f64::max(1_000_000.0, (expected_mb * 1024.0 * 1024.0 * 0.5).floor());
    #[expect(
        clippy::as_conversions,
        clippy::cast_precision_loss,
        reason = "TS compares the size as a JS number (f64)"
    )]
    let size = size_bytes as f64;
    if size < floor {
        return ModelCheck {
            ok: false,
            reason: Some("download is far smaller than expected (incomplete or an error page)"),
        };
    }
    if matches!(head.first(), Some(0x3c | 0x7b)) {
        return ModelCheck {
            ok: false,
            reason: Some("the download looks like an HTML/JSON error page, not model weights"),
        };
    }
    ModelCheck {
        ok: true,
        reason: None,
    }
}

/// Every model filename in the catalog, in tier order.
pub fn whisper_model_file_names() -> Vec<&'static str> {
    WHISPER_MODELS.iter().map(|m| m.file_name).collect()
}
