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
mod spokes;
#[cfg(test)]
mod spokes_differential;
mod spokes_model;
pub mod web;

pub use routes::{Config, Plugins};

/// On macOS a socket is made, and closed to the programs this one starts, in two calls: a program started between
/// them keeps the socket, and with it the port. So a plugin's socket is made, and a plugin's program started, one
/// at a time. Held for those calls alone.
fn sockets_and_programs() -> std::sync::MutexGuard<'static, ()> {
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}
