// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid-models`: model and provider records, a port of engine modules under `desktop/` that do not touch omp; `docs/parity/modules.md` lists which top-level `desktop/*.ts` files it replaces (ADR-R001).

pub mod acp_client_caps;
pub mod engine_launch;
mod js;
pub mod lane_review_model;
pub mod local_providers;
pub mod market_config;
pub mod model_pricing;
pub mod model_roles;
