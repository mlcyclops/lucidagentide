// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of desktop/whisper_capability.ts: the hardware-capability gate for on-device Whisper.
//! Pure: callers read machine specs and pass them in.

use serde::{Deserialize, Serialize};

/// Whisper model tier, smallest to largest. Serializes as the TS string ("tiny" .. "large-turbo").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WhisperTier {
    Tiny,
    Base,
    Small,
    Medium,
    LargeTurbo,
}

impl WhisperTier {
    /// The TS string id ("tiny", "base", "small", "medium", "large-turbo").
    pub fn as_str(self) -> &'static str {
        todo!()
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
pub enum Accel {
    Metal,
    Cuda,
    Cpu,
}

/// Machine specs (TS `MachineSpecs`). JSON keys are camelCase (`totalRamGB`, `cpuCores`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MachineSpecs {
    pub arch: String,
    pub platform: String,
    #[serde(rename = "totalRamGB")]
    pub total_ram_gb: f64,
    #[serde(rename = "cpuCores")]
    pub cpu_cores: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accel: Option<Accel>,
}

/// Per-tier verdict (TS `TierCapability`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TierCapability {
    pub tier: WhisperTier,
    pub runnable: bool,
    pub comfortable: bool,
    pub reason: String,
}

/// Whole-machine verdict (TS `WhisperCapability`). `recommended: None` is TS `null`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WhisperCapability {
    pub capable: bool,
    pub recommended: Option<WhisperTier>,
    pub tiers: Vec<TierCapability>,
    pub summary: String,
}

/// Decide the on-device Whisper capability from machine specs. Pure.
pub fn whisper_capability(specs: &MachineSpecs) -> WhisperCapability {
    let _ = specs;
    todo!()
}
