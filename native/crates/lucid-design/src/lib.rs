// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid-design`: the Design editor's pure pixel and document engine, a port of
//! `harness/creator/design/*.ts`. No egui, no file system, no network. Anything read from a file or a
//! model reply is untrusted and an unknown or broken input is refused (AGENTS.md invariant 3).

pub mod agent_view;
pub mod anim;
pub mod blend;
pub mod color;
pub mod doc;
pub mod export;
pub mod geom;
mod jsnum;
pub mod limits;
pub mod sniff;
pub mod svg_check;
pub mod tiles;
pub mod types;
pub mod util;
