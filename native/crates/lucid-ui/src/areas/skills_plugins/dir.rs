// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Skills directory model: discovered rows from `/api/skills`, composed with the bundled corpus
//! (`skillRowsFrom` in app.ts), grouped by root, and signed for stale-while-revalidate
//! (`skillsDirSig` in `skills_dir.ts`).

use std::collections::HashMap;

use super::bundled::{Flavor, installed_skills};
use super::gov::{ROOT_ORDER, SkillRoot, Trust, effective_enabled, skill_key, trust_enableable};
use super::json::{Value, write_str};

/// One discovered skill as `/api/skills` sends it (`SkillView`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct SkillView {
    /// Skill name, unique across roots.
    pub name: String,
    /// One-line description.
    pub description: String,
    /// Source root.
    pub root: SkillRoot,
    /// Trust the engine decided.
    pub trust: Trust,
    /// How the user invokes it.
    pub invocation: String,
    /// Whether the engine allows Remove.
    pub removable: bool,
    /// Findings of the last re-scan, when there was one.
    pub findings: Option<u32>,
}

impl SkillView {
    /// Reads the `/api/skills` data array. An entry with an unknown root or trust is dropped: the
    /// renderer would draw it with no group (an unknown root matches no `ROOT_ORDER` entry).
    pub(crate) fn list_from(data: &Value) -> Vec<Self> {
        data.as_array()
            .unwrap_or_default()
            .iter()
            .filter_map(|v| {
                Some(Self {
                    name: v.str_or_empty("name"),
                    description: v.str_or_empty("description"),
                    root: SkillRoot::parse(v.get("root")?.as_str()?)?,
                    trust: Trust::parse(v.get("trust")?.as_str()?)?,
                    invocation: v.str_or_empty("invocation"),
                    removable: v.get("removable").and_then(Value::as_bool) == Some(true),
                    findings: v
                        .get("scanned")
                        .and_then(|s| s.get("findings"))
                        .and_then(Value::as_f64)
                        .map(js_count),
                })
            })
            .collect()
    }
}

/// A non-negative whole count from a JSON number (a finding count is never negative or fractional).
fn js_count(n: f64) -> u32 {
    let n = n.clamp(0.0, f64::from(u32::MAX)).trunc();
    // In range and whole after the clamp, so the conversion cannot fail.
    format!("{n}").parse().unwrap_or(0)
}

/// One directory row, bundled or discovered (`SkillDirRow`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "mirrors the TS SkillDirRow: one flag per thing the row draws"
)]
pub struct SkillDirRow {
    /// Governance key.
    pub key: String,
    /// Name shown in bold.
    pub name: String,
    /// Description line.
    pub description: String,
    /// Invocation chip.
    pub invocation: String,
    /// Source root.
    pub root: SkillRoot,
    /// Trust label.
    pub trust: Trust,
    /// Offers Remove.
    pub removable: bool,
    /// Currently on.
    pub enabled: bool,
    /// Trust permits enabling; false draws the locked pill.
    pub enableable: bool,
    /// On disk: Inspect, Re-scan and Remove go to the engine.
    pub file_backed: bool,
    /// Findings of the last re-scan.
    pub findings: Option<u32>,
}

/// The user's explicit enable overrides (`lucid.skill-enabled`): only OFF is stored.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Overrides(HashMap<String, bool>);

impl Overrides {
    pub(crate) fn get(&self, key: &str) -> Option<bool> {
        self.0.get(key).copied()
    }

    pub(crate) fn is_enabled(&self, key: &str, trust: Trust) -> bool {
        effective_enabled(self.get(key), trust)
    }

    /// The toggle position of `key` now.
    pub(crate) fn state(&self, key: &str, trust: Trust) -> Switch {
        if self.is_enabled(key, trust) {
            Switch::On
        } else {
            Switch::Off
        }
    }

    /// `setSkillEnabled(.., true)`: clears the override; a flagged skill is never turned on.
    pub(crate) fn enable(&mut self, key: &str, trust: Trust) -> bool {
        if !trust_enableable(trust) {
            return false;
        }
        self.0.remove(key);
        self.is_enabled(key, trust)
    }

    /// `setSkillEnabled(.., false)`: stores the OFF override.
    pub(crate) fn disable(&mut self, key: &str) {
        self.0.insert(key.to_owned(), false);
    }

    /// Turns `key` to `on`, the way the toggle and its rollback do.
    pub(crate) fn switch(&mut self, key: &str, trust: Trust, on: Switch) {
        match on {
            Switch::On => {
                self.enable(key, trust);
            }
            Switch::Off => self.disable(key),
        }
    }

    /// The `builtin:` overrides the engine stores, as the `{ overrides }` body of `POST /api/skills`,
    /// keys sorted so the signature is stable.
    pub(crate) fn native_body(&self) -> String {
        let mut keys: Vec<&String> = self
            .0
            .keys()
            .filter(|k| k.starts_with("builtin:"))
            .collect();
        keys.sort();
        let mut out = String::from("{\"overrides\":{");
        for (i, k) in keys.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            write_str(&mut out, k);
            out.push_str(if self.0[*k] { ":true" } else { ":false" });
        }
        out.push_str("}}");
        out
    }
}

/// A toggle position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Switch {
    On,
    Off,
}

impl Switch {
    pub(crate) fn flip(self) -> Self {
        match self {
            Self::On => Self::Off,
            Self::Off => Self::On,
        }
    }
}

/// Composes bundled and discovered rows (`skillRowsFrom`).
pub(crate) fn rows_from(
    discovered: &[SkillView],
    flavor: Flavor,
    over: &Overrides,
) -> Vec<SkillDirRow> {
    let bundled = installed_skills(flavor).map(|s| {
        let key = skill_key(SkillRoot::Bundled, s.command);
        SkillDirRow {
            enabled: over.is_enabled(&key, Trust::Trusted),
            key,
            name: s.command.to_owned(),
            description: s.description.to_owned(),
            invocation: s.command.to_owned(),
            root: SkillRoot::Bundled,
            trust: Trust::Trusted,
            removable: false,
            enableable: true,
            file_backed: false,
            findings: None,
        }
    });
    let found = discovered.iter().map(|s| {
        let key = skill_key(s.root, &s.name);
        SkillDirRow {
            enabled: over.is_enabled(&key, s.trust),
            key,
            name: s.name.clone(),
            description: s.description.clone(),
            invocation: s.invocation.clone(),
            root: s.root,
            trust: s.trust,
            removable: s.removable,
            enableable: trust_enableable(s.trust),
            file_backed: true,
            findings: s.findings,
        }
    });
    bundled.chain(found).collect()
}

/// Rows grouped in `ROOT_ORDER`, empty groups left out.
pub(crate) fn groups(rows: &[SkillDirRow]) -> Vec<(SkillRoot, Vec<&SkillDirRow>)> {
    ROOT_ORDER
        .iter()
        .map(|&root| {
            (
                root,
                rows.iter().filter(|r| r.root == root).collect::<Vec<_>>(),
            )
        })
        .filter(|(_, g)| !g.is_empty())
        .collect()
}

/// The header note's counts: `(enabled, total)`.
pub(crate) fn counts(rows: &[SkillDirRow]) -> (usize, usize) {
    (rows.iter().filter(|r| r.enabled).count(), rows.len())
}

/// The findings chip of a re-scanned row: `"N finding(s)"`, `None` for zero or never scanned.
pub(crate) fn findings_text(findings: Option<u32>) -> Option<String> {
    match findings {
        Some(1) => Some("1 finding".to_owned()),
        Some(n) if n > 0 => Some(format!("{n} findings")),
        _ => None,
    }
}

/// `skillsDirSig`: a stable signature of everything the directory draws, byte-equal to the TS.
pub fn dir_sig(rows: &[SkillDirRow]) -> String {
    let mut out = String::from("[");
    for (i, r) in rows.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push('[');
        for s in [&r.key, &r.name, &r.description, &r.invocation] {
            write_str(&mut out, s);
            out.push(',');
        }
        write_str(&mut out, r.root.as_str());
        out.push(',');
        write_str(&mut out, r.trust.as_str());
        for b in [r.enabled, r.enableable, r.removable, r.file_backed] {
            out.push_str(if b { ",true" } else { ",false" });
        }
        out.push(',');
        out.push_str(&r.findings.unwrap_or(0).to_string());
        out.push(']');
    }
    out.push(']');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overrides_store_only_off_and_never_enable_flagged() {
        let mut o = Overrides::default();
        assert!(!o.enable("project:x", Trust::Suspicious));
        assert_eq!(o.get("project:x"), None);
        o.disable("builtin:b");
        assert!(!o.is_enabled("builtin:b", Trust::Trusted));
        assert_eq!(o.native_body(), r#"{"overrides":{"builtin:b":false}}"#);
        assert!(o.enable("builtin:b", Trust::Trusted));
        assert_eq!(o.native_body(), r#"{"overrides":{}}"#);
    }
}
