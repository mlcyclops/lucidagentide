// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `knowledge_flat` area. Not ported yet: shows the shared "not ported yet" state.
//!
//! Its port unit replaces [`area`] with its own [`Area`](super::Area) and owns this folder.

use super::{Area, AreaId, NotPorted};

/// Creates this area.
pub fn area() -> Box<dyn Area> {
    Box::new(NotPorted::new(AreaId::KnowledgeFlat))
}
