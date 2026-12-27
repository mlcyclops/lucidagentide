// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The bundled skill corpus, ported from `desktop/renderer/skills.ts`.
//!
//! The table is generated from `INSTALLED_SKILLS` by `native/fixtures/lucid-ui/skills_plugins/gen.ts`
//! into `bundled_table.rs`; rerun it after editing skills.ts.

#[path = "bundled_table.rs"]
mod table;

use table::INSTALLED_SKILLS;

/// One inline skill that ships with the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct BundledSkill {
    /// Slash-command id, kebab-case.
    pub command: &'static str,
    /// Display label.
    pub name: &'static str,
    /// One-line description.
    pub description: &'static str,
    /// The trusted guidance it injects; the inspect modal shows it as data.
    pub system_prompt: &'static str,
    /// Ships only in the Creator build flavor.
    pub creator_only: bool,
}

/// A build flavor (`BuildFlavor`): packaging identity, which decides what a build offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum Flavor {
    /// The standard Agent build.
    #[default]
    Agent,
    /// The Creator build (`/api/build-info` `creatorBuild`).
    Creator,
}

/// The bundled skills this build ships, in curated order (`installedSkills`).
pub fn installed_skills(flavor: Flavor) -> impl Iterator<Item = &'static BundledSkill> {
    INSTALLED_SKILLS
        .iter()
        .filter(move |s| flavor == Flavor::Creator || !s.creator_only)
}

/// The `/task` subagent template appended to the composer (`taskProforma`).
pub fn task_proforma(lines: usize) -> String {
    let items: Vec<String> = (1..=lines.max(1))
        .map(|i| format!("Subagent {i} task: "))
        .collect();
    format!(
        "/task: delegate these to subagents (omp Task tool), each isolated to its own assignment:\n{}\n",
        items.join("\n")
    )
}
