// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Golden vectors from the TypeScript spec (native/fixtures/lucid-ui/skills_plugins/gen.ts).

use gov::{SkillRoot, Trust};
use lucid_ui::areas::skills_plugins::{bundled, dir, gov};

/// One directory row as the generator writes it (root and trust as their TS strings).
#[expect(
    clippy::struct_excessive_bools,
    reason = "mirrors the SkillDirRow test vector shape"
)]
struct R {
    key: &'static str,
    name: &'static str,
    description: &'static str,
    invocation: &'static str,
    root: &'static str,
    trust: &'static str,
    removable: bool,
    enabled: bool,
    enableable: bool,
    file_backed: bool,
    findings: Option<u32>,
}

include!("skills_plugins_golden/data.rs");

fn trust(s: &str) -> Trust {
    let t = Trust::parse(s).unwrap_or_else(|| panic!("Trust::parse({s:?})"));
    assert_eq!(t.as_str(), s, "Trust::as_str round trip");
    t
}

fn root(s: &str) -> SkillRoot {
    let r = SkillRoot::parse(s).unwrap_or_else(|| panic!("SkillRoot::parse({s:?})"));
    assert_eq!(r.as_str(), s, "SkillRoot::as_str round trip");
    r
}

#[test]
fn readiness_checklist() {
    for &(name, description, t, body, want) in READINESS {
        let got: Vec<(&str, bool)> = gov::readiness_checklist(name, description, trust(t), body)
            .iter()
            .map(|i| (i.label, i.ok))
            .collect();
        assert_eq!(
            got, want,
            "readiness_checklist({name:?}, {description:?}, {t}, {body:?})"
        );
    }
}

#[test]
fn skill_key() {
    for &(r, name, want) in SKILL_KEYS {
        assert_eq!(
            gov::skill_key(root(r), name),
            want,
            "skill_key({r}, {name:?})"
        );
    }
}

#[test]
fn root_trust() {
    for &(r, scanned, want) in ROOT_TRUST {
        assert_eq!(
            gov::root_trust(root(r), scanned.map(trust)),
            trust(want),
            "root_trust({r}, {scanned:?})"
        );
    }
}

#[test]
fn effective_enabled() {
    for &(over, t, want) in EFFECTIVE_ENABLED {
        assert_eq!(
            gov::effective_enabled(over, trust(t)),
            want,
            "effective_enabled({over:?}, {t})"
        );
    }
}

#[test]
fn roots_and_trusts() {
    for &(r, want) in ROOT_REMOVABLE {
        assert_eq!(gov::root_removable(root(r)), want, "root_removable({r})");
    }
    for &(t, want) in TRUST_ENABLEABLE {
        assert_eq!(
            gov::trust_enableable(trust(t)),
            want,
            "trust_enableable({t})"
        );
    }
    let order: Vec<&str> = gov::ROOT_ORDER.iter().map(|r| r.as_str()).collect();
    let want: Vec<&str> = ROOT_ORDER_LABELS.iter().map(|&(r, _)| r).collect();
    assert_eq!(order, want);
    for &(r, label) in ROOT_ORDER_LABELS {
        assert_eq!(root(r).label(), label, "label({r})");
    }
}

#[test]
fn installed_skills() {
    for (flavor, want) in [
        (bundled::Flavor::Creator, INSTALLED_CREATOR),
        (bundled::Flavor::Agent, INSTALLED_AGENT),
    ] {
        let got: Vec<&str> = bundled::installed_skills(flavor)
            .map(|s| s.command)
            .collect();
        assert_eq!(got, want, "installed_skills({flavor:?})");
    }
}

#[test]
fn task_proforma() {
    for &(n, want) in TASK_PROFORMA {
        assert_eq!(bundled::task_proforma(n), want, "task_proforma({n})");
    }
}

#[test]
fn dir_sig() {
    for &(rows, want) in DIR_SIG {
        let rows: Vec<dir::SkillDirRow> = rows
            .iter()
            .map(|r| dir::SkillDirRow {
                key: r.key.into(),
                name: r.name.into(),
                description: r.description.into(),
                invocation: r.invocation.into(),
                root: root(r.root),
                trust: trust(r.trust),
                removable: r.removable,
                enabled: r.enabled,
                enableable: r.enableable,
                file_backed: r.file_backed,
                findings: r.findings,
            })
            .collect();
        assert_eq!(dir::dir_sig(&rows), want);
    }
}
