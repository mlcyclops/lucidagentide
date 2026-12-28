// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The terminal program `lucid` (port of `harness/launcher/lucid_acp.ts`, ADR-R012).
//!
//! [`cli`] decides which mode an argv is. `--help`, `hub` and `stats` are answered here. Every other mode runs
//! the TypeScript launcher on Bun ([`delegate`]) with the same argv, environment, working folder and terminal,
//! so the program is whole while its modes are ported one by one.

pub mod argv;
pub mod attach;
pub mod cli;
pub mod data_root;
pub mod delegate;
pub mod job;
mod loopback;
pub mod omp_launch;
pub mod policy;
pub mod preflight;
pub mod refusal;
pub mod repo;
pub mod sandbox;
pub mod scanner_probe;
pub mod session_args;
pub mod start_folder;
pub mod stats;
