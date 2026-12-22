// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The "which repo, and where do commits go" chip: its parts, tooltip and details card.
//!
//! Port of `desktop/renderer/repo_chip.ts` and the label functions of `desktop/repo_identity.ts`
//! (P-REPO.1, ADR-0406). The engine half of `repo_identity.ts` (git config, tool-call paths) stays in the engine.

#![expect(clippy::todo, unused_variables, reason = "packet skeleton")]

use lucid_api::workspace::{GitProvider, RepoContext, RepoPush, RepoView};

/// The host's display name.
pub fn provider_label(provider: GitProvider) -> &'static str {
    todo!()
}

/// `owner/repo`, or just `repo` when the remote has no owner path.
pub fn push_slug(push: &RepoPush) -> String {
    todo!()
}

/// Where commits go, in one line.
pub fn push_label(view: &RepoView) -> String {
    todo!()
}

/// The repo to show: only one that pushes to a hosted remote.
pub fn hosted_repo(context: Option<&RepoContext>) -> Option<&RepoView> {
    todo!()
}

/// How much a chip says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ChipVariant {
    /// Repo, branch, push target.
    Full,
    /// Repo and branch.
    Compact,
    /// Branch and push target.
    Push,
}

/// The texts of one chip, left to right.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChipParts {
    /// The repo name.
    pub name: Option<String>,
    /// The branch, or `@head` when detached.
    pub branch: Option<String>,
    /// The push target after the arrow; painted and hidden as one unit with the arrow.
    pub push: Option<String>,
}

/// The chip's parts for a hosted repo.
pub fn chip_parts(view: &RepoView, variant: ChipVariant) -> ChipParts {
    todo!()
}

/// A title and a body with one fact per line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoTooltip {
    /// The repo name.
    pub title: String,
    /// The facts.
    pub body: String,
}

/// The chip's tooltip.
pub fn repo_tooltip(view: &RepoView, context: &RepoContext) -> RepoTooltip {
    todo!()
}

/// The "Open owner/repo" button.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenLink {
    /// The web page.
    pub url: String,
    /// The button text.
    pub label: String,
}

/// The details card opened by clicking a chip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoDetails {
    /// The repo name.
    pub name: String,
    /// Show the `worktree` tag.
    pub worktree: bool,
    /// Whose repo this is (`Main`, `agent x`).
    pub subject: String,
    /// The repo root; also what "Copy folder path" copies.
    pub folder: String,
    /// The Branch row.
    pub branch: String,
    /// The "Pushes to" row.
    pub pushes_to: String,
    /// The Remote row, only for a hosted push.
    pub remote: Option<String>,
    /// How the repo was learned.
    pub note: String,
    /// The "Also changed" row.
    pub also_changed: Option<String>,
    /// The web page button.
    pub open: Option<OpenLink>,
}

/// The card's rows.
pub fn repo_details(view: &RepoView, context: &RepoContext, subject: &str) -> RepoDetails {
    todo!()
}
