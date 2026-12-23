// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid-features`: feature areas built on the other engine-module crates, a port of engine modules under `desktop/` that do not touch omp; `docs/parity/modules.md` lists which top-level `desktop/*.ts` files it replaces (ADR-R001).

pub mod aos;
pub mod ask_lucid_actions;
pub mod ask_lucid_briefing;
pub mod ask_lucid_features;
pub mod ask_lucid_followups;
pub mod ask_lucid_screen;
pub mod attention;
pub mod attention_center;
pub mod browser_control;
pub mod browser_snapshot;
pub mod call_pulse;
pub mod console_host;
pub mod eta_backtest;
pub mod fleet_goal;
mod js;
pub mod lanes;
mod state_file;
pub mod turn_progress;
