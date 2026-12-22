// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `vault` area: the Settings "Credential vault" card (`desktop/renderer/vault_settings.ts`).
//! [`view`] is the pure layer (list shape, parser, texts); [`VaultArea`] draws the card.

mod card;
pub mod dest_card;
pub mod dest_view;
pub mod env_card;
pub mod env_view;
pub mod intake;
pub mod intake_view;
pub mod view;

pub use card::VaultArea;

use super::Area;

/// Creates this area.
pub fn area() -> Box<dyn Area> {
    Box::new(VaultArea::new())
}
