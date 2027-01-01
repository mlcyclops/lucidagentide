// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/whisper_capability.ts`: the hardware-capability gate for on-device Whisper.
//! Pure: callers read machine specs and pass them in.

use serde::{Deserialize, Serialize};

/// Whisper model tier, smallest to largest. Serializes as the TS string ("tiny" .. "large-turbo").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum WhisperTier {
    /// `tiny`.
    Tiny,
    /// `base`.
    Base,
    /// `small`.
    Small,
    /// `medium`.
    Medium,
    /// `large-turbo`.
    LargeTurbo,
}

impl WhisperTier {
    /// The TS string id ("tiny", "base", "small", "medium", "large-turbo").
    pub fn as_str(self) -> &'static str {
        match self {
            WhisperTier::Tiny => "tiny",
            WhisperTier::Base => "base",
            WhisperTier::Small => "small",
            WhisperTier::Medium => "medium",
            WhisperTier::LargeTurbo => "large-turbo",
        }
    }
}

/// Tiers smallest -> largest (TS `WHISPER_TIERS`).
pub const WHISPER_TIERS: [WhisperTier; 5] = [
    WhisperTier::Tiny,
    WhisperTier::Base,
    WhisperTier::Small,
    WhisperTier::Medium,
    WhisperTier::LargeTurbo,
];

/// Acceleration hint; absent is treated as cpu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum Accel {
    /// Apple Metal GPU.
    Metal,
    /// NVIDIA CUDA GPU.
    Cuda,
    /// CPU only.
    Cpu,
}

/// Machine specs (TS `MachineSpecs`). JSON keys are camelCase (`totalRamGB`, `cpuCores`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MachineSpecs {
    /// Node `process.arch` (for example `arm64`).
    pub arch: String,
    /// Node `process.platform` (for example `darwin`).
    pub platform: String,
    /// Total RAM in GB; non-finite counts as unknown.
    #[serde(rename = "totalRamGB")]
    pub total_ram_gb: f64,
    /// Logical CPU core count.
    #[serde(rename = "cpuCores")]
    pub cpu_cores: u32,
    /// Acceleration hint; `None` is treated as cpu.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accel: Option<Accel>,
}

/// Per-tier verdict (TS `TierCapability`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TierCapability {
    /// The tier judged.
    pub tier: WhisperTier,
    /// RAM meets the run floor.
    pub runnable: bool,
    /// RAM meets the comfort floor.
    pub comfortable: bool,
    /// Human-readable explanation of the verdict.
    pub reason: String,
}

/// Whole-machine verdict (TS `WhisperCapability`). `recommended: None` is TS `null`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WhisperCapability {
    /// At least one tier is runnable.
    pub capable: bool,
    /// Largest comfortable tier, else the first runnable one.
    pub recommended: Option<WhisperTier>,
    /// One verdict per tier, smallest to largest.
    pub tiers: Vec<TierCapability>,
    /// One-line summary for the UI.
    pub summary: String,
}

/// Decide the on-device Whisper capability from machine specs. Pure.
pub fn whisper_capability(specs: &MachineSpecs) -> WhisperCapability {
    let ram = if specs.total_ram_gb.is_finite() {
        specs.total_ram_gb
    } else {
        0.0
    };
    let tiers: Vec<TierCapability> = WHISPER_TIERS
        .iter()
        .map(|&tier| {
            let (run, comfort) = ram_floor(tier);
            let runnable = ram >= f64::from(run);
            let comfortable = ram >= f64::from(comfort);
            let reason = if runnable {
                if comfortable {
                    format!("runs comfortably (~{comfort}GB+ RAM)")
                } else {
                    format!("runs, but tight (< ~{comfort}GB RAM)")
                }
            } else {
                let have = if ram == 0.0 {
                    "unknown".to_string()
                } else {
                    format!("{}GB", js_round(ram))
                };
                format!("needs ~{run}GB+ RAM (have {have})")
            };
            TierCapability {
                tier,
                runnable,
                comfortable,
                reason,
            }
        })
        .collect();
    let first_runnable = tiers.iter().find(|t| t.runnable).map(|t| t.tier);
    let capable = first_runnable.is_some();
    let recommended = tiers
        .iter()
        .rev()
        .find(|t| t.comfortable)
        .map(|t| t.tier)
        .or(first_runnable);
    let summary = if capable {
        let ram_part = if ram == 0.0 {
            String::new()
        } else {
            format!("{}GB RAM · ", js_round(ram))
        };
        let accel_part = match specs.accel {
            Some(Accel::Metal) => " · metal",
            Some(Accel::Cuda) => " · cuda",
            _ => "",
        };
        let rec = recommended.map_or("null", WhisperTier::as_str);
        format!(
            "{ram_part}{}{accel_part} - recommended model: {rec}",
            specs.arch
        )
    } else {
        "This machine may be too constrained for on-device Whisper (needs ~2GB+ free RAM)."
            .to_string()
    };
    WhisperCapability {
        capable,
        recommended,
        tiers,
        summary,
    }
}

/// RAM floors (GB): (run, comfort).
fn ram_floor(tier: WhisperTier) -> (u32, u32) {
    match tier {
        WhisperTier::Tiny => (2, 3),
        WhisperTier::Base => (3, 4),
        WhisperTier::Small => (4, 6),
        WhisperTier::Medium => (6, 12),
        WhisperTier::LargeTurbo => (8, 16),
    }
}

/// JS `Math.round` (half toward +infinity), as an integer for printing. `-0` prints as `0` like JS.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "JS Math.round on a finite RAM figure; `as` saturates, far beyond any real RAM size"
)]
fn js_round(x: f64) -> i64 {
    (x + 0.5).floor() as i64
}
