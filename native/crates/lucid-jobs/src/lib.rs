// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid-jobs`: background jobs, a port of engine modules under `desktop/` that do not touch omp; `docs/parity/modules.md` lists which top-level `desktop/*.ts` files it replaces (ADR-R001).
//!
//! Port of `desktop/cron.ts`, `goal_memory.ts`, `goal_verdict.ts`, `loop_budget.ts`, `loop_estimate.ts`, `loop_preflight.ts`, `loop_report.ts`, `loop_runlog.ts` and `report_store.ts`.
//! [`run`] holds goal loops and scheduled runs.

pub mod cron;
pub mod goal_memory;
pub mod goal_verdict;
mod js;
pub mod loop_budget;
pub mod loop_estimate;
pub mod loop_preflight;
pub mod loop_report;
pub mod loop_runlog;
mod plain_dir;
pub mod redact;
pub mod report_store;
pub mod run;
pub mod scheduled;
