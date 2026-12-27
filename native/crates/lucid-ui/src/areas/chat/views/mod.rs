// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! egui views over the pure chat models: the staged-prompt stack, the tool step window, the
//! failed-tool badge, the stall notice, settled answer sections and chips, the delegation card, the
//! judgment window and tool images.

pub mod answer;
pub(super) mod common;
pub mod images;
pub mod judgment;
pub mod queue;
pub mod steps;
pub mod subagent;
pub mod toolfail;
