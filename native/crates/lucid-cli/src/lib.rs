// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The terminal program `lucid` (port of `harness/launcher/lucid_acp.ts`, ADR-R012).
//!
//! [`cli`] decides which mode an argv is. `--help`, `hub`, `stats`, `check` and `job` are answered here, and
//! on Linux and macOS the session, `acp` and `--mode rpc` start omp from here (`run`). The other modes, and
//! those three on Windows, run the TypeScript launcher on Bun ([`delegate`]) with the same argv, environment,
//! working folder and terminal.

pub mod argv;
pub mod attach;
pub mod cli;
pub mod data_root;
pub mod delegate;
#[cfg(unix)]
pub mod egress;
mod environment;
pub mod job;
mod loopback;
pub mod omp_launch;
pub mod policy;
pub mod preflight;
pub mod refusal;
pub mod repo;
#[cfg(unix)]
pub mod run;
pub mod sandbox;
pub mod scanner_probe;
pub mod session_args;
#[cfg(unix)]
pub mod signals;
pub mod start_folder;
pub mod stats;
