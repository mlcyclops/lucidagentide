// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `ask_lucid` area: Ask Lucid, the side conversation (`desktop/renderer/ask_lucid_panel.ts`).
//!
//! [`dock`] holds the pure dock geometry the shell places the panel with. The panel itself is
//! not ported yet and shows the shared "not ported yet" state.

pub mod dock;
pub mod json;

use super::{Area, AreaId, NotPorted};

/// Creates this area.
pub fn area() -> Box<dyn Area> {
    Box::new(NotPorted::new(AreaId::AskLucid))
}
