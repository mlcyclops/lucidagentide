// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Lane preview snapshots on a lane card and the Goal panel's scheduled automations.

pub(crate) mod automations;
pub mod lane_shots;
mod strip;

pub(super) use strip::{draw as draw_strip, take_open as take_open_preview};
