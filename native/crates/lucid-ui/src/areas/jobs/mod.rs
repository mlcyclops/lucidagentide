// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `jobs` area. The pure half of the scheduled jobs screen (`desktop/renderer/jobs_view.ts`)
//! is ported in [`view`]; the area itself still shows the shared "not ported yet" state until the
//! next PR of the chain draws the sheet.

pub mod cron;
pub mod json;
pub mod view;

use super::{Area, AreaId, NotPorted};

/// Creates this area.
pub fn area() -> Box<dyn Area> {
    Box::new(NotPorted::new(AreaId::Jobs))
}

#[cfg(test)]
mod tests;
