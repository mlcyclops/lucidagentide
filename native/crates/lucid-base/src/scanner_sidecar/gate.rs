// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The quarantine gate (`harness/security/gate.ts`): a scan's findings become a decision, and no scan
//! becomes a decision that blocks.

use std::panic::{AssertUnwindSafe, catch_unwind};

use serde::Deserialize;

use super::client::{ScanUnavailable, Scanner};

/// How bad a finding is, the lowest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "lowercase")]
#[expect(
    clippy::exhaustive_enums,
    reason = "the fixed set of the scanner contract"
)]
pub enum Severity {
    /// `info`.
    Info,
    /// `low`.
    Low,
    /// `medium`.
    Medium,
    /// `high`.
    High,
    /// `critical`.
    Critical,
}

impl Severity {
    /// The name the contract gives it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Critical => "critical",
        }
    }
}

/// What a finding is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum FindingType {
    /// A character without width.
    ZeroWidth,
    /// A character of the Unicode tag block.
    UnicodeTagBlock,
    /// A direction control.
    BidiControl,
    /// A character of a private use area.
    PrivateUseArea,
    /// A letter of another script that looks like a Latin one, inside a Latin word.
    MixedScriptHomoglyph,
    /// Another format character.
    UnicodeCategoryCf,
}

/// One thing the scanner found (`Finding` of `harness/contracts.ts`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct Finding {
    /// What it is.
    #[serde(rename = "type")]
    pub kind: FindingType,
    /// `U+XXXX`.
    pub codepoint: String,
    /// Where it is, counted in code points.
    pub index: u64,
    /// How bad.
    pub severity: Severity,
    /// The character's Unicode name.
    pub name: Option<String>,
}

/// The label a scanned text earns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "a decision has no fourth label")]
pub enum TrustLabel {
    /// Nothing found.
    Trusted,
    /// Findings below the block threshold.
    Suspicious,
    /// Blocked.
    Quarantined,
}

impl TrustLabel {
    /// The label as the TypeScript spells it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Trusted => "trusted",
            Self::Suspicious => "suspicious",
            Self::Quarantined => "quarantined",
        }
    }
}

/// Which findings block (`GatePolicy`). The default, `DEFAULT_POLICY`, blocks from [`Severity::High`] and
/// sets no type aside.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a plain settings record")]
pub struct GatePolicy<'a> {
    /// Findings of this severity or above block.
    pub block_at_or_above: Severity,
    /// Types that are recorded and do not block on their own (ADR-0019).
    pub non_blocking: &'a [FindingType],
}

impl Default for GatePolicy<'_> {
    fn default() -> Self {
        Self {
            block_at_or_above: Severity::High,
            non_blocking: &[],
        }
    }
}

/// What the gate decided on one text (`GateDecision`). Only [`scan_and_decide`] makes one, so a decision
/// that lets a text through stands for an answer of the scanner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GateDecision {
    block: bool,
    reason: String,
    trust_label: TrustLabel,
    findings: Vec<Finding>,
    fail_closed: bool,
}

impl GateDecision {
    /// True when the text is refused.
    pub fn block(&self) -> bool {
        self.block
    }

    /// Why, for the user.
    pub fn reason(&self) -> &str {
        &self.reason
    }

    /// The label the text earns.
    pub fn trust_label(&self) -> TrustLabel {
        self.trust_label
    }

    /// What the scanner found; nothing when there was no scan.
    pub fn findings(&self) -> &[Finding] {
        &self.findings
    }

    /// True when the decision blocks because there was no scan, not because of findings.
    pub fn fail_closed(&self) -> bool {
        self.fail_closed
    }

    fn unscanned(why: &str) -> Self {
        Self {
            block: true,
            reason: format!("fail-closed: scan unavailable ({why})"),
            trust_label: TrustLabel::Quarantined,
            findings: Vec::new(),
            fail_closed: true,
        }
    }
}

/// The decision on the findings of a scan (`decideFromFindings`).
fn decide_from_findings(findings: Vec<Finding>, policy: &GatePolicy<'_>) -> GateDecision {
    let count = findings.len();
    let top = findings
        .iter()
        .filter(|f| !policy.non_blocking.contains(&f.kind))
        .map(|f| f.severity)
        .max()
        .unwrap_or(Severity::Info);
    let (block, reason, trust_label) = if count == 0 {
        (false, "clean".to_owned(), TrustLabel::Trusted)
    } else if top >= policy.block_at_or_above {
        let at = policy.block_at_or_above.as_str();
        let reason = format!("quarantined: {count} finding(s), max severity exceeds {at}");
        (true, reason, TrustLabel::Quarantined)
    } else {
        let reason = format!("suspicious: {count} sub-threshold finding(s)");
        (false, reason, TrustLabel::Suspicious)
    };
    GateDecision {
        block,
        reason,
        trust_label,
        findings,
        fail_closed: false,
    }
}

/// Scans `text` and decides (`scanAndDecide`). Every failure to get a scan, a panic of the client included,
/// is a decision that blocks. Blocks the calling thread.
pub fn scan_and_decide(scanner: &Scanner, text: &str, policy: &GatePolicy<'_>) -> GateDecision {
    guarded(|| {
        let answer = scanner.scan(text)?;
        Ok(decide_from_findings(answer.into_findings(), policy))
    })
}

fn guarded(decide: impl FnOnce() -> Result<GateDecision, ScanUnavailable>) -> GateDecision {
    // A client that panicked while it held its state panics on every later call, so nothing reads a half
    // changed state as a scan.
    match catch_unwind(AssertUnwindSafe(decide)) {
        Ok(Ok(decision)) => decision,
        Ok(Err(why)) => GateDecision::unscanned(&why.to_string()),
        Err(_) => GateDecision::unscanned("the scanner client panicked"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finding(kind: FindingType, severity: Severity) -> Finding {
        Finding {
            kind,
            codepoint: "U+0430".to_owned(),
            index: 0,
            severity,
            name: None,
        }
    }

    fn decide(findings: &[Finding], policy: &GatePolicy<'_>) -> GateDecision {
        decide_from_findings(findings.to_vec(), policy)
    }

    #[test]
    fn ts_gate_failclosed_decide_from_findings_is_pure_and_severity_gated() {
        let policy = GatePolicy::default();
        assert!(!decide(&[], &policy).block());
        assert!(decide(&[finding(FindingType::ZeroWidth, Severity::High)], &policy).block());
        // Below the threshold: let through, labelled suspicious.
        let sub = decide(
            &[finding(FindingType::PrivateUseArea, Severity::Medium)],
            &policy,
        );
        assert!(!sub.block());
        assert_eq!(sub.trust_label(), TrustLabel::Suspicious);
        assert_eq!(sub.reason(), "suspicious: 1 sub-threshold finding(s)");
    }

    #[test]
    fn ts_gate_failclosed_non_blocking_types_a_homoglyph_only_hit_is_recorded_not_blocked() {
        let policy = GatePolicy {
            non_blocking: &[FindingType::MixedScriptHomoglyph],
            ..GatePolicy::default()
        };
        let homoglyph = finding(FindingType::MixedScriptHomoglyph, Severity::High);
        let demoted = decide(std::slice::from_ref(&homoglyph), &policy);
        assert!(!demoted.block());
        assert_eq!(demoted.trust_label(), TrustLabel::Suspicious);
        assert_eq!(demoted.findings(), std::slice::from_ref(&homoglyph));
        // Another kind beside a demoted one still blocks.
        let mixed = [
            homoglyph.clone(),
            finding(FindingType::ZeroWidth, Severity::High),
        ];
        assert!(decide(&mixed, &policy).block());
        // Without the policy the same homoglyph blocks.
        assert!(decide(&[homoglyph], &GatePolicy::default()).block());
    }

    #[test]
    fn a_threshold_of_info_blocks_even_when_every_type_is_set_aside() {
        let policy = GatePolicy {
            block_at_or_above: Severity::Info,
            non_blocking: &[FindingType::ZeroWidth],
        };
        let decision = decide(&[finding(FindingType::ZeroWidth, Severity::High)], &policy);
        assert_eq!(
            decision.reason(),
            "quarantined: 1 finding(s), max severity exceeds info"
        );
    }

    #[test]
    fn a_panic_is_a_decision_that_blocks() {
        let decision = guarded(|| panic!("a bug in the client"));
        assert!(decision.block() && decision.fail_closed());
        assert_eq!(decision.trust_label(), TrustLabel::Quarantined);
        assert_eq!(
            decision.reason(),
            "fail-closed: scan unavailable (the scanner client panicked)"
        );
    }
}
