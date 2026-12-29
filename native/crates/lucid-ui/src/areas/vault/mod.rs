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

use std::sync::{Arc, Mutex};

use super::Area;

/// Whether a card still waits for, or has not yet landed, an engine reply. Every call's callback
/// holds a clone of the card's inbox until it has run or been dropped.
fn in_flight<T>(inbox: &Arc<Mutex<Vec<T>>>) -> bool {
    // Count first: a callback pushes its reply before it lets go of the inbox.
    Arc::strong_count(inbox) > 1 || inbox.lock().is_ok_and(|q| !q.is_empty())
}

/// Creates this area.
pub fn area() -> Box<dyn Area> {
    Box::new(VaultArea::new())
}
