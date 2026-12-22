// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Red-state skeleton: signatures only. Port of desktop/update_progress.ts (clock injected, as in TS).
#![allow(unused_variables)]

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum UpdatePhase {
    Download,
    Verify,
    Ready,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Weights {
    pub download: f64,
    pub verify: f64,
    pub ready: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgressView {
    pub phase: UpdatePhase,
    pub fraction: f64,
    pub eta_ms: Option<f64>,
    pub eta: Option<String>,
}

pub struct UpdateProgress {
    // Impl owns the fields.
}

impl UpdateProgress {
    pub fn new(weights: Weights, start_ms: f64) -> Self {
        unimplemented!()
    }

    /// TS default cpuBusy = 0 becomes an explicit argument.
    pub fn report(
        &mut self,
        phase: UpdatePhase,
        done: f64,
        total: f64,
        now_ms: f64,
        cpu_busy: f64,
    ) -> ProgressView {
        unimplemented!()
    }
}

/// "under a minute" below 60_000 ms, else "about N min" (JS Math.round).
pub fn eta_text(ms: f64) -> String {
    unimplemented!()
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CpuTimes {
    pub user: f64,
    pub nice: f64,
    pub sys: f64,
    pub idle: f64,
    pub irq: f64,
}

/// Mean busy share across the next-list's CPUs, 0..=1; a CPU missing from prev counts 0 busy but still divides.
pub fn cpu_busy(prev: &[CpuTimes], next: &[CpuTimes]) -> f64 {
    unimplemented!()
}
