// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Red-state skeleton: signatures only. Port of desktop/workspace_setup.ts.
// Deviation from TS: the scaffold date is injected (today, "YYYY-MM-DD") instead of read from the clock.
#![allow(unused_variables)]

use serde::Serialize;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum WorkspacePurpose {
    App,
    Docs,
    Analysis,
    Other,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceProfile {
    pub path: String,
    pub is_git: bool,
    pub is_empty: bool,
    pub has_agents_framework: bool,
    pub has_code: bool,
    pub stack: Vec<String>,
    pub file_count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AgentsInitResult {
    pub ok: bool,
    pub created: Vec<String>,
    pub skipped: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy)]
pub struct ScaffoldOpts {
    pub purpose: WorkspacePurpose,
    pub scan: bool,
}

pub fn profile_workspace(path: &Path) -> WorkspaceProfile {
    unimplemented!()
}

/// Never overwrites (create_new); existing files land in `skipped`. Result paths are workspace-relative, '/'-separated.
pub fn scaffold_agents_framework(path: &Path, opts: ScaffoldOpts, today: &str) -> AgentsInitResult {
    unimplemented!()
}
