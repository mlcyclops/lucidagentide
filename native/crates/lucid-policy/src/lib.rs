// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid-policy`: policy checks, a port of engine modules under `desktop/` that do not touch omp; `docs/parity/modules.md` lists which top-level `desktop/*.ts` files it replaces (ADR-R001). Rust port of the pure policy modules from `desktop/*.ts`.

pub mod account_policy;
pub mod gate_audit;
pub mod incident_report;
pub mod incident_store;
pub mod json;
pub(crate) mod jsutil;
pub mod judgment_policy;
pub mod lockdown_route;
pub mod network_whitelist;
pub mod sandbox_control;
