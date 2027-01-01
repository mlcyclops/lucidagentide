// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The lanes of the Fleet in the Rust engine: open, prompt, watch, stop, close, promote and demote,
//! and hold through a restart of the app. The design is in `PORTING.md`, section "lanes".

pub mod channel;
pub mod holder;
pub mod manager;
pub mod remote_policy;
pub mod review;
pub mod update;
pub mod view;
pub mod worktree;
