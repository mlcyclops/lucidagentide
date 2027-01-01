// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid-skills`: skills, a port of engine modules under `desktop/` and `harness/`; `docs/parity/modules.md`
//! lists which files it replaces (ADR-R001).
//!
//! Port of desktop/`guides_manifest.ts`, `kgw_assets.ts`, `kgw_url_fetch.ts`, `skill_publish.ts` and
//! plugins/mcp.ts, the `.lplugin` packages and installs ([`plugins`]), and the `skills` routes ([`routes`]): the directory, import, registry install, publish,
//! user commands and Skill Studio's draft ([`studio`]). The gate and omp's skill discovery are the host's
//! ([`host::SkillsHost`]).

pub mod builtin_skills;
pub mod commands;
pub mod directory;
pub mod gov;
pub mod guides_manifest;
pub mod host;
pub mod import;
mod js;
pub mod kgw_assets;
pub mod kgw_url_fetch;
pub mod lock;
pub mod mcp;
pub mod plugins;
mod real_file;
mod registry_dir;
pub mod registry_install;
pub mod routes;
pub mod scan_log;
pub mod skill_publish;
pub mod studio;
mod values;
