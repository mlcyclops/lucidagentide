// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid-jobs`: background jobs, a port of engine modules under `desktop/` that do not touch omp; `docs/parity/modules.md` lists which top-level `desktop/*.ts` files it replaces (ADR-R001).
//!
//! Port of `desktop/cron.ts`, `goal_verdict.ts`, `loop_budget.ts`, `loop_estimate.ts`, `report_store.ts` and the
//! reading side of `goal_memory.ts`.

pub mod cron;
pub mod goal_memory;
pub mod goal_verdict;
mod js;
pub mod js_text;
pub mod loop_budget;
pub mod loop_estimate;
pub mod report_store;
