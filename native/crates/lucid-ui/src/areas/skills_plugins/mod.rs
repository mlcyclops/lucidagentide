// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `skills_plugins` area: the Skills directory overlay (`#skillsDir` in app.ts), its inspect
//! modal and Skill Studio.
//!
//! This layer ports the model: `desktop/skills_gov.ts`, the bundled corpus of
//! `desktop/renderer/skills.ts` and the directory rows of `skills_dir.ts` and app.ts. The area
//! still shows the shared "not ported yet" state; the next PR of the stack draws it. Row ids and
//! the deliberate differences are in `PORTING.md` next to this file.

pub mod bundled;
#[expect(
    dead_code,
    reason = "the area UI that reads these lands in the next PR of the stack"
)]
pub mod dir;
pub mod gov;
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the area UI that reads these lands in the next PR of the stack"
    )
)]
mod json;

use super::{Area, AreaId, NotPorted};

/// Creates this area.
pub fn area() -> Box<dyn Area> {
    Box::new(NotPorted::new(AreaId::SkillsPlugins))
}
