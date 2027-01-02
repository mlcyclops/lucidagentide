// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid-attach`: attachments, a port of engine modules under `desktop/` that do not touch omp.
//!
//! `docs/parity/modules.md` lists which top-level `desktop/*.ts` files it replaces (ADR-R001).

pub mod attach_kinds;
pub mod fs_browse;
mod js;
pub mod ooxml_text;
pub mod preview_activity;
pub mod preview_inspect_relay;
pub mod preview_paths;
pub mod preview_pick;
pub mod viz_artifact_gate;
