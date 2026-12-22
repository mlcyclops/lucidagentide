// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `fleet` area. The pure rules of the Fleet grid are ported in `model`; the grid itself is
//! not drawn yet, so the area shows the shared "not ported yet" state. The chain of PRs that ports
//! the rest is planned in `PORTING.md` next to this file.

mod model;

use super::{Area, AreaId, NotPorted};

/// Creates this area.
pub fn area() -> Box<dyn Area> {
    Box::new(NotPorted::new(AreaId::Fleet))
}
