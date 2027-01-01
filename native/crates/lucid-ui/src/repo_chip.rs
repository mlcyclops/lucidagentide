// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The "which repo, and where do commits go" chip: its parts, tooltip and details card.
//!
//! Port of `desktop/renderer/repo_chip.ts` and the label functions of `desktop/repo_identity.ts`
//! (P-REPO.1, ADR-0406). The engine half of `repo_identity.ts` (git config, tool-call paths) stays in the engine.

use lucid_api::workspace::{GitProvider, RepoContext, RepoPush, RepoSource, RepoView};

/// The host's display name.
pub fn provider_label(provider: GitProvider) -> &'static str {
    match provider {
        GitProvider::Github => "GitHub",
        GitProvider::Gitlab => "GitLab",
        GitProvider::Azure => "Azure DevOps",
        GitProvider::Bitbucket => "Bitbucket",
        GitProvider::Other | _ => "Git",
    }
}

/// `owner/repo`, or just `repo` when the remote has no owner path.
pub fn push_slug(push: &RepoPush) -> String {
    if push.owner.is_empty() {
        push.repo.clone()
    } else {
        format!("{}/{}", push.owner, push.repo)
    }
}

/// Where commits go, in one line.
pub fn push_label(view: &RepoView) -> String {
    let Some(push) = view.push.as_ref() else {
        return if view.remotes == 0 {
            "Local only: no remote".to_owned()
        } else {
            "No push target for this branch".to_owned()
        };
    };
    let where_ = if push.host.is_empty() {
        format!("{}, a folder on disk", push.remote)
    } else {
        let label = provider_label(push.provider);
        let host = if label == "Git" {
            push.host.as_str()
        } else {
            label
        };
        format!("{} {}", host, push_slug(push))
    };
    if push.branch.is_empty() {
        where_
    } else {
        format!("{} ({})", where_, push.branch)
    }
}

/// The repo to show: only one that pushes to a hosted remote.
pub fn hosted_repo(context: Option<&RepoContext>) -> Option<&RepoView> {
    context
        .and_then(|ctx| ctx.repo.as_ref())
        .filter(|v| v.push.as_ref().is_some_and(|push| !push.host.is_empty()))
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
    let branch = if !view.branch.is_empty() {
        Some(view.branch.clone())
    } else if !view.head.is_empty() {
        Some(format!("@{}", view.head))
    } else {
        None
    };
    let push = view
        .push
        .as_ref()
        .filter(|push| !push.host.is_empty())
        .map(|push| {
            if push.provider == GitProvider::Other {
                format!("{} {}", push.host, push_slug(push))
            } else {
                push_slug(push)
            }
        });
    match variant {
        ChipVariant::Full => ChipParts {
            name: Some(view.name.clone()),
            branch,
            push,
        },
        ChipVariant::Compact => ChipParts {
            name: Some(view.name.clone()),
            branch,
            push: None,
        },
        ChipVariant::Push => ChipParts {
            name: None,
            branch,
            push,
        },
    }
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
    let mut lines = vec![
        view.root.clone(),
        format!(
            "Branch: {}",
            if !view.branch.is_empty() {
                view.branch.clone()
            } else if !view.head.is_empty() {
                format!("detached at {}", view.head)
            } else {
                "no commits yet".to_owned()
            }
        ),
        format!("Pushes to: {}", push_label(view)),
    ];
    if let Some(push) = &view.push
        && !push.web_url.is_empty()
    {
        lines.push(push.web_url.clone());
    }
    let source_line = if context.source == Some(RepoSource::Activity) {
        "Known from the files this session changed"
    } else {
        "From the session's folder"
    };
    lines.push(source_line.to_owned());
    if !context.cwd.is_empty() && context.cwd != view.root {
        lines.push(format!("Session folder: {}", context.cwd));
    }
    if !context.others.is_empty() {
        let names = context
            .others
            .iter()
            .map(|other| other.name.clone())
            .collect::<Vec<_>>()
            .join(", ");
        lines.push(format!("Also touched: {names}"));
    }
    let title = if view.worktree {
        format!("{} (worktree)", view.name)
    } else {
        view.name.clone()
    };
    RepoTooltip {
        title,
        body: lines.join("\n").replace('|', "/"),
    }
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
    let push = &view.push;
    let remote = push
        .as_ref()
        .filter(|push| !push.host.is_empty())
        .map(|push| {
            let label = provider_label(push.provider);
            let provider = if label == "Git" {
                push.host.as_str()
            } else {
                label
            };
            format!("{} on {}", push.remote, provider)
        });
    let branch = if !view.branch.is_empty() {
        view.branch.clone()
    } else if !view.head.is_empty() {
        format!("detached at {}", view.head)
    } else {
        "no commits yet".to_owned()
    };
    let note = if context.source == Some(RepoSource::Activity) {
        "Known from the files this session changed or ran commands in.".to_owned()
    } else {
        "From the session's folder; it updates once the session changes a file.".to_owned()
    };
    let note = if !context.cwd.is_empty() && context.cwd != view.root {
        format!("{} Session folder: {}.", note, context.cwd)
    } else {
        note
    };
    let also_changed = if context.others.is_empty() {
        None
    } else {
        Some(
            context
                .others
                .iter()
                .map(|other| other.name.clone())
                .collect::<Vec<_>>()
                .join(", "),
        )
    };
    let open = push
        .as_ref()
        .filter(|push| !push.web_url.is_empty())
        .map(|push| OpenLink {
            url: push.web_url.clone(),
            label: format!("Open {}", push_slug(push)),
        });
    RepoDetails {
        name: view.name.clone(),
        worktree: view.worktree,
        subject: subject.to_owned(),
        folder: view.root.clone(),
        branch,
        pushes_to: push_label(view),
        remote,
        note,
        also_changed,
        open,
    }
}
