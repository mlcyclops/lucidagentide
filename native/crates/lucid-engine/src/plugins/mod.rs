// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Installed plugins at run time: the port of `desktop/plugins/{runtime,intent,ports,mcp}.ts`. The packages
//! themselves are `lucid_skills::plugins`.

mod host;
pub mod intent;
mod leftovers;
pub mod ports;
mod probe;
mod process;
mod routes;
pub mod runtime;
pub mod web;

pub use routes::{Config, Plugins};
