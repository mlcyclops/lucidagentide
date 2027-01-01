// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid-features`: feature areas built on the other engine-module crates, a port of engine modules under `desktop/` that do not touch omp; `docs/parity/modules.md` lists which top-level `desktop/*.ts` files it replaces (ADR-R001).

pub mod agent_buddy;
pub mod aos;
pub mod ask_lucid;
pub mod ask_lucid_actions;
pub mod ask_lucid_briefing;
pub mod ask_lucid_features;
pub mod ask_lucid_followups;
pub mod ask_lucid_screen;
pub mod ask_lucid_service;
pub mod ask_lucid_shot;
pub mod attention;
pub mod attention_center;
pub mod brief;
pub mod browser_control;
pub mod browser_snapshot;
pub mod call_pulse;
pub mod call_pulse_proc;
pub mod console_host;
pub mod controller;
pub mod eta_backtest;
pub mod evals;
pub mod fleet_goal;
pub mod image_edit;
mod js;
pub mod lanes;
pub mod remote_agents;
pub mod session_metrics;
pub mod settings_vault;
mod state_file;
pub mod turn_progress;
pub mod update_lanes;
pub mod vault_destinations;
pub mod vault_env;
pub mod vault_env_import;
pub mod vault_lifecycle;

/// One line for the engine's log, which is its standard error. Never a secret.
#[expect(clippy::print_stderr, reason = "the engine's log")]
fn note(line: std::fmt::Arguments<'_>) {
    eprintln!("{line}");
}
