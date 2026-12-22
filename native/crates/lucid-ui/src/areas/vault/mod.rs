// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `vault` area. [`view`] is the pure layer of the Settings "Credential vault" card
//! (`desktop/renderer/vault_settings_view.ts`): list shape, parser and texts. The card itself is not
//! drawn yet, so [`area`] still shows the shared "not ported yet" state.

mod json;
pub mod view;

use super::{Area, AreaId, NotPorted};

/// Creates this area.
pub fn area() -> Box<dyn Area> {
    Box::new(NotPorted::new(AreaId::Vault))
}
