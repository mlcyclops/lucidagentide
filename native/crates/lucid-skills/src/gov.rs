// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The pure governance rules of the skill directory (port of `desktop/skills_gov.ts`, P-SKILL.4, ADR-0097).

use serde::Serialize;

/// The closed set of trust labels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[expect(clippy::exhaustive_enums, reason = "closed set (invariant 7)")]
pub enum TrustLabel {
    /// Clean.
    Trusted,
    /// Not reviewed.
    Untrusted,
    /// Flagged.
    Suspicious,
    /// Blocked.
    Quarantined,
}

impl TrustLabel {
    /// The label of its name, when it is one.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "trusted" => Self::Trusted,
            "untrusted" => Self::Untrusted,
            "suspicious" => Self::Suspicious,
            "quarantined" => Self::Quarantined,
            _ => return None,
        })
    }

    /// Its name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Trusted => "trusted",
            Self::Untrusted => "untrusted",
            Self::Suspicious => "suspicious",
            Self::Quarantined => "quarantined",
        }
    }

    /// Whether this label can ever be enabled: never for flagged content.
    #[must_use]
    pub const fn enableable(self) -> bool {
        matches!(self, Self::Trusted | Self::Untrusted)
    }
}

/// Where a discovered skill comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum SkillRoot {
    /// Shipped on disk with LUCID.
    Builtin,
    /// The workspace's `.omp/skills`.
    Project,
    /// The user's omp skill folders.
    User,
    /// A `.agents/skills` tree.
    Agents,
    /// Another provider's plugin.
    Plugin,
    /// Installed from a registry.
    Registry,
}

impl SkillRoot {
    /// Its name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Builtin => "builtin",
            Self::Project => "project",
            Self::User => "user",
            Self::Agents => "agents",
            Self::Plugin => "plugin",
            Self::Registry => "registry",
        }
    }

    /// Whether the directory may delete a skill of this root.
    #[must_use]
    pub const fn removable(self) -> bool {
        matches!(self, Self::Project | Self::User | Self::Registry)
    }

    /// The trust of a skill of this root with its recorded scan verdict.
    #[must_use]
    pub fn trust(self, scanned: Option<TrustLabel>) -> TrustLabel {
        match self {
            Self::Builtin | Self::Agents => TrustLabel::Trusted,
            _ => scanned.unwrap_or(TrustLabel::Untrusted),
        }
    }

    /// The key of a skill's verdict and switch: `<root>:<name>`. A built-in's name loses the namespace and
    /// `~N` a collision gave it.
    #[must_use]
    pub fn key(self, name: &str) -> String {
        let id = if self == Self::Builtin {
            bare_name(name)
        } else {
            name
        };
        format!("{}:{id}", self.as_str())
    }
}

/// `name` without the namespace and `~N` omp's discovery gives one that collides.
pub(crate) fn bare_name(name: &str) -> &str {
    let id = name.rsplit('/').next().unwrap_or(name);
    match id.rsplit_once('~') {
        Some((head, n)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => head,
        _ => id,
    }
}

/// The marker a registry install leaves in the skill's folder.
pub const REGISTRY_MARKER: &str = ".lucid-registry.json";
