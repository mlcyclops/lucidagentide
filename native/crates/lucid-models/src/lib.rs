// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid-models`: model and provider records, a port of engine modules under `desktop/` that do not touch omp; `docs/parity/modules.md` lists which top-level `desktop/*.ts` files it replaces (ADR-R001).

// For the tests of `acp`, which name it as everyone else does.
#[cfg(test)]
extern crate self as lucid_models;

/// Agent Client Protocol client over an `omp acp` child or a holder (port of `desktop/acp.ts`).
pub mod acp;
/// ACP client capability constants (port of `desktop/acp_client_caps.ts`).
pub mod acp_client_caps;
/// Claude releases LUCID has reviewed: price and context window (port of `desktop/claude_releases.ts`).
pub mod claude_releases;
/// Engine discovery files and the nonce handshake (port of `desktop/engine_discovery.ts`).
pub mod engine_discovery;
/// Engine executable naming and spawn resolution (port of `desktop/engine_launch.ts`).
pub mod engine_launch;
mod fsio;
mod js;
/// Lane review model: unified diff parsing and review rows (port of `desktop/lane_review_model.ts`).
pub mod lane_review_model;
/// The curated catalog of local models.
pub mod local_presets;
/// Local provider records and omp config overlay (port of `desktop/local_providers.ts`).
pub mod local_providers;
/// Delivery of local providers to omp (port of `desktop/local_providers_runtime.ts`).
pub mod local_providers_runtime;
/// Market boot config (port of `desktop/market_config.ts`).
pub mod market_config;
/// The endpoints that another program offers as files.
pub mod model_endpoints;
/// Model price lookup and cache rates (port of `desktop/model_pricing.ts`).
pub mod model_pricing;
/// Model roles overlay (port of `desktop/model_roles.ts`).
pub mod model_roles;
/// Which omp binary to run (port of `desktop/omp_bin.ts`).
pub mod omp_bin;
/// The one way omp is started: its folder, variables, extensions, settings and sandbox (port of parts of `desktop/omp_bin.ts`, `start_folder.ts` and `acp_backend.ts`).
pub mod omp_start;
mod proc;
/// Tool-result window sized to the chat model (port of `desktop/result_window.ts` and its overlay writer).
pub mod result_window;
/// One question, one answer, on an omp process of its own (port of `complete` in `desktop/acp_backend.ts`).
pub mod short_answers;
/// Rate-limit usage per provider from response headers (port of `desktop/usage_meter.ts`).
pub mod usage_meter;
