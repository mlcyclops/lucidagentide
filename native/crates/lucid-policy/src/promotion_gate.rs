// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The promotion gate, port of `harness/memory/promotion_gate.ts` (correctness keystone 2): a fact from a suspicious or
//! quarantined source does not become durable semantic memory without a recorded approval of that source. With it the
//! closed set of trust labels and the label rule of `harness/security/trust_propagation.ts`.
//!
//! The knowledge database stays with whoever calls: [`Provenance`] reads it, and the caller writes what
//! [`Verdict::Promote`] names. Both languages run `harness/memory/promotion_gate_cases.json`.

use serde::Serialize;

/// The closed set of trust labels, from the least to the most severe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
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

    /// Whether this label may never become durable memory on its own (`BLOCKED_TRUST`).
    #[must_use]
    pub const fn blocked(self) -> bool {
        matches!(self, Self::Suspicious | Self::Quarantined)
    }

    /// Whether this label can ever be enabled: never for flagged content.
    #[must_use]
    pub const fn enableable(self) -> bool {
        !self.blocked()
    }
}

/// The label of something derived from `inputs`: the most severe among them and `floor`. An input that is not one of
/// the four labels (`None`, misspelled) counts as quarantined.
#[must_use]
pub fn most_severe<'a>(
    inputs: impl IntoIterator<Item = Option<&'a str>>,
    floor: TrustLabel,
) -> TrustLabel {
    inputs
        .into_iter()
        .map(|raw| {
            raw.and_then(TrustLabel::parse)
                .unwrap_or(TrustLabel::Quarantined)
        })
        .fold(floor, Ord::max)
}

/// Whether a write with this label must wait for human review: a blocked label, or anything that is not a label.
#[must_use]
pub fn needs_review(label: Option<&str>) -> bool {
    label
        .and_then(TrustLabel::parse)
        .is_none_or(TrustLabel::blocked)
}

/// The actions of an approval event that clear a source.
const APPROVING_ACTIONS: [&str; 3] = ["approve", "quarantine_release", "promotion_approve"];

/// What the gate reads from the knowledge database. An error ends the gate and nothing may be written.
pub trait Provenance {
    /// Why it could not be read.
    type Error;

    /// The stored trust label of an artifact, `None` when there is no such artifact. Any text that is not one of the
    /// four labels counts as quarantined.
    ///
    /// # Errors
    /// The database cannot be read.
    fn label(&mut self, artifact: &str) -> Result<Option<String>, Self::Error>;

    /// The actions of the approval events recorded for an artifact.
    ///
    /// # Errors
    /// The database cannot be read.
    fn actions(&mut self, artifact: &str) -> Result<Vec<String>, Self::Error>;
}

/// A fact that asks to become durable memory.
#[derive(Debug, Clone, Copy)]
#[expect(clippy::exhaustive_structs, reason = "the gate's whole input")]
pub struct Promotion<'a> {
    /// What the caller says the fact is. It counts only when no source is named, and anything but one of the four
    /// labels counts as quarantined.
    pub trust: Option<&'a str>,
    /// The artifact the fact comes from. An empty id names none.
    pub source: Option<&'a str>,
    /// Every artifact the fact was derived from, besides `source`.
    pub derived_from: &'a [&'a str],
}

/// What the gate decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "a caller must handle every decision"
)]
pub enum Verdict<'a> {
    /// Write the fact, with this label and this recorded source.
    Promote {
        /// The label from the sources, or the caller's without any.
        trust: TrustLabel,
        /// The named source, else the first derived one.
        source: Option<&'a str>,
    },
    /// A named source is not there, so its provenance cannot be verified. Nothing may be written.
    UnknownSource {
        /// The first source that was not found.
        artifact: &'a str,
    },
    /// A source needs a human review that it has not had. Nothing may be written.
    NeedsReview {
        /// The most severe such source, the first of equals; `None` when only the caller's label blocks.
        artifact: Option<&'a str>,
        /// Its label.
        blocking: TrustLabel,
        /// The label the fact would have had.
        trust: TrustLabel,
        /// Whether the fact has more than one source.
        several: bool,
    },
}

impl<'a> Verdict<'a> {
    /// The text of the TypeScript outcome's `reason`.
    #[must_use]
    pub fn reason(&self) -> String {
        match *self {
            Self::Promote { trust, .. } => format!("promoted (source {})", trust.as_str()),
            Self::UnknownSource { .. } => {
                "fail-closed: source artifact not found (provenance unverifiable)".to_owned()
            }
            Self::NeedsReview {
                blocking, several, ..
            } => {
                let what = if several {
                    "a source this fact derives from"
                } else {
                    "source"
                };
                format!(
                    "blocked: {what} is {} (human review required before promotion)",
                    blocking.as_str()
                )
            }
        }
    }

    /// The TypeScript outcome's `sourceTrust`: none when a source was not found.
    #[must_use]
    pub const fn source_trust(&self) -> Option<TrustLabel> {
        match *self {
            Self::Promote { trust, .. } | Self::NeedsReview { trust, .. } => Some(trust),
            Self::UnknownSource { .. } => None,
        }
    }

    /// The `artifact_id` and `reason` of the `memory_promotion_blocked` event the caller records, `None` for a
    /// promotion.
    #[must_use]
    pub const fn blocked_event(&self) -> Option<(Option<&'a str>, &'static str)> {
        match *self {
            Self::Promote { .. } => None,
            Self::UnknownSource { artifact } => Some((Some(artifact), "unknown-source")),
            Self::NeedsReview {
                artifact, blocking, ..
            } => Some((artifact, blocking.as_str())),
        }
    }
}

/// Decides a promotion from the provenance of its sources, not from what the caller says. In this order: every source
/// is looked up and the first unknown one blocks; the label is the most severe among them; each blocked source needs an
/// approval of its own.
///
/// # Errors
/// [`Provenance`] could not be read. Nothing may be written then.
pub fn gate<'a, P: Provenance>(
    promotion: &Promotion<'a>,
    provenance: &mut P,
) -> Result<Verdict<'a>, P::Error> {
    let named = promotion
        .source
        .filter(|id| !id.is_empty())
        .into_iter()
        .chain(promotion.derived_from.iter().copied());
    let mut sources: Vec<(&'a str, TrustLabel)> = Vec::new();
    for id in named {
        if sources.iter().any(|&(seen, _)| seen == id) {
            continue;
        }
        let Some(stored) = provenance.label(id)? else {
            return Ok(Verdict::UnknownSource { artifact: id });
        };
        sources.push((
            id,
            most_severe([Some(stored.as_str())], TrustLabel::Trusted),
        ));
    }
    let trust = sources
        .iter()
        .map(|&(_, label)| label)
        .max()
        .unwrap_or_else(|| most_severe([promotion.trust], TrustLabel::Trusted));

    if trust.blocked() {
        // With no source at all, the caller's own label is blocked and nothing can approve it.
        let mut unapproved = sources.is_empty().then_some((None, trust));
        for &(id, label) in &sources {
            if !label.blocked()
                || provenance
                    .actions(id)?
                    .iter()
                    .any(|action| APPROVING_ACTIONS.contains(&action.as_str()))
            {
                continue;
            }
            if unapproved.is_none_or(|(_, worst)| label > worst) {
                unapproved = Some((Some(id), label));
            }
        }
        if let Some((artifact, blocking)) = unapproved {
            return Ok(Verdict::NeedsReview {
                artifact,
                blocking,
                trust,
                several: sources.len() > 1,
            });
        }
    }

    Ok(Verdict::Promote {
        trust,
        source: promotion
            .source
            .or_else(|| sources.first().map(|&(id, _)| id)),
    })
}
