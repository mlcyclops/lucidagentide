// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `ask_lucid` area: Ask Lucid, the side conversation (`desktop/renderer/ask_lucid_panel.ts`).
//!
//! [`panel`] draws the panel body and talks to the engine through [`wire`]; [`dock`] holds the
//! pure dock geometry the shell places it with.

pub mod attach;
pub mod cards;
pub mod dock;
pub mod image_card;
pub mod panel;
pub mod recs;
pub mod screen;
pub mod window;
pub mod wire;

pub use panel::AskLucid;

use super::Area;

/// Creates this area.
pub fn area() -> Box<dyn Area> {
    Box::new(AskLucid::new())
}
