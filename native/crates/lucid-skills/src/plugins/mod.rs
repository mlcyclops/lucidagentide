// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `.lplugin` packages and Lucid Agent Worlds: the port of `harness/plugins/package.ts`,
//! `harness/plugins/publisher_key.ts` and `desktop/plugins/{installed,install,ledger,restore,authenticode}.ts`.
//! The runtime that starts plugins is the engine's.

pub mod authenticode;
pub mod install;
pub mod installed;
pub mod ledger;
pub mod manifest;
pub mod package;
pub mod restore;
