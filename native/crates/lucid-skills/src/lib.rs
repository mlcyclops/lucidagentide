// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid-skills`: skills, a port of engine modules under `desktop/` that do not touch omp; `docs/parity/modules.md` lists which top-level `desktop/*.ts` files it replaces (ADR-R001).
//!
//! Port of desktop/`guides_manifest.ts`, `kgw_assets.ts`, `kgw_url_fetch.ts`, `skill_publish.ts` and
//! plugins/mcp.ts.

pub mod guides_manifest;
mod js;
pub mod kgw_assets;
pub mod kgw_url_fetch;
mod lock;
pub mod mcp;
mod real_file;
mod registry_dir;
pub mod skill_publish;
