// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid-policy`: policy checks, a port of engine modules under `desktop/` that do not touch omp (and `promotion_gate`, from `harness/`); `docs/parity/modules.md` lists which top-level `desktop/*.ts` files it replaces (ADR-R001).

pub mod account_policy;
pub mod address;
mod command_words;
pub mod creator_registry;
pub mod egress_policy;
pub mod egress_proxy;
pub mod env_names;
pub mod exec_policy;
mod fsread;
pub mod gate_audit;
pub mod hidden;
pub mod incident_report;
pub mod incident_store;
pub mod json;
pub(crate) mod jsutil;
pub mod judgment_policy;
pub mod lockdown_route;
pub mod managed_config;
pub mod network_whitelist;
pub mod promotion_gate;
pub mod resolved;
pub mod sandbox_control;
mod store_lock;
