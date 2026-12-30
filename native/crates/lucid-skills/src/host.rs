// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the skill and command routes need from the engine around them: the gate, omp's skill discovery
//! (`discoverRaw` of `desktop/skills_data.ts`) and the engine's logs. None of these is this crate's to decide.

use std::path::{Path, PathBuf};

use crate::gov::TrustLabel;

/// The gate's decision on one text (`GateDecision` of `harness/security/gate.ts`). A scan that could not run
/// is a decision that blocks: quarantined, no findings, with why.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the host builds it")]
pub struct GateDecision {
    /// Refused.
    pub block: bool,
    /// Why, for the logs and the user.
    pub reason: String,
    /// The label the text earns.
    pub trust: TrustLabel,
    /// How many findings.
    pub findings: u64,
}

/// A refused install, import or command, for the Security panel.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the TS argument shape")]
pub struct Block {
    /// What refused.
    pub tool: &'static str,
    /// `high` or `medium`.
    pub severity: &'static str,
    /// Count or kind.
    pub findings: String,
    /// Why.
    pub reason: String,
}

/// One skill omp discovers for a workspace, as `discoverRaw` of `desktop/skills_data.ts` gives it: hidden and
/// nameless ones left out.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[expect(clippy::exhaustive_structs, reason = "the host builds it")]
pub struct DiscoveredSkill {
    /// Unique across roots.
    pub name: String,
    /// From its frontmatter, "" when it has none.
    pub description: String,
    /// omp's `provider:level`.
    pub source: String,
    /// The `SKILL.md`.
    pub file_path: PathBuf,
    /// Its folder.
    pub base_dir: PathBuf,
    /// `/skill:<name>` as the running session knows it, when that differs.
    pub native_invocation: Option<String>,
}

/// The engine around the routes.
pub trait SkillsHost: Send + Sync {
    /// The gate over `text`, failing closed: a dead or slow scanner is a blocking decision. `Err` only when
    /// there is no gate to ask.
    ///
    /// # Errors
    /// There is no scanner at all.
    fn scan(&self, text: &str) -> Result<GateDecision, String>;
    /// Records a refusal.
    fn record_block(&self, block: &Block);
    /// Writes one telemetry event (metadata only), best effort.
    fn emit(&self, event: &'static str, fields: &[(&'static str, &str)]);
    /// omp's discovery for `workspace`, empty when it fails.
    fn discover(&self, workspace: &Path) -> Vec<DiscoveredSkill>;
    /// Every name omp has a skill under in `workspace`, those of hidden skills included, which
    /// [`SkillsHost::discover`] leaves out. An empty list says that there is no skill.
    ///
    /// # Errors
    /// omp cannot be asked.
    fn skill_names(&self, workspace: &Path) -> Result<Vec<String>, String>;
    /// A turn is running.
    fn turn_running(&self) -> bool;
    /// Restarts the agent so the next spawn reads the skills again.
    fn restart_backend(&self);
}
