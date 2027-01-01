// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Skills directory model: discovered rows from `/api/skills`, composed with the bundled corpus
//! (`skillRowsFrom` in app.ts), grouped by root, and signed for stale-while-revalidate
//! (`skillsDirSig` in `skills_dir.ts`).

use std::collections::{BTreeMap, HashMap};

use super::bundled::{Flavor, installed_skills};
use super::gov::{ROOT_ORDER, SCAN_AGAIN_TIP, SkillRoot, Trust, skill_key, trust_tip};
use super::json::{Value, str_or_empty};
use crate::areas::{PrefsWriteError, UiPrefs};
use serde_json::json;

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
    /// Whether the engine allows enabling. Only an explicit `true` counts: a missing or non-boolean
    /// field is not enableable (fail closed).
    pub enableable: bool,
    /// Findings of the last re-scan, when there was one.
    pub findings: Option<u32>,
    /// It was scanned before, but the verdict does not count for what it is now.
    pub scan_again: bool,
}

impl SkillView {
    /// Reads the `/api/skills` data array. An entry with an unknown root or trust is dropped: the
    /// renderer would draw it with no group (an unknown root matches no `ROOT_ORDER` entry).
    pub(crate) fn list_from(data: &Value) -> Vec<Self> {
        data.as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .filter_map(|v| {
                Some(Self {
                    name: str_or_empty(v, "name"),
                    description: str_or_empty(v, "description"),
                    root: SkillRoot::parse(v.get("root")?.as_str()?)?,
                    trust: Trust::parse(v.get("trust")?.as_str()?)?,
                    invocation: str_or_empty(v, "invocation"),
                    removable: v.get("removable").and_then(Value::as_bool) == Some(true),
                    enableable: v.get("enableable").and_then(Value::as_bool) == Some(true),
                    findings: v
                        .get("scanned")
                        .and_then(|s| s.get("findings"))
                        .and_then(Value::as_f64)
                        .map(js_count),
                    scan_again: v.get("scanAgain").and_then(Value::as_bool) == Some(true),
                })
            })
            .collect()
    }
}

/// A non-negative whole count from a JSON number (a finding count is never negative or fractional).
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::as_conversions,
    reason = "clamped to the u32 range first; NaN casts to 0"
)]
fn js_count(n: f64) -> u32 {
    n.clamp(0.0, f64::from(u32::MAX)) as u32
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
    /// The engine permits enabling; false draws the locked pill.
    pub enableable: bool,
    /// On disk: Inspect, Re-scan and Remove go to the engine.
    pub file_backed: bool,
    /// Findings of the last re-scan.
    pub findings: Option<u32>,
    /// As [`SkillView::scan_again`].
    pub scan_again: bool,
}

impl SkillDirRow {
    /// What the row's trust label means.
    pub(crate) fn tip(&self) -> &'static str {
        if self.scan_again {
            SCAN_AGAIN_TIP
        } else {
            trust_tip(self.trust)
        }
    }
}

/// Where the switches are kept, for the Skills directory and the "/" list.
const ENABLED_KEY: &str = "lucid.skill-enabled";

/// The user's explicit enable overrides (`lucid.skill-enabled`): only OFF is stored.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Overrides(HashMap<String, bool>);

impl Overrides {
    /// The switches as they were last kept; `None` when there are none to read.
    pub(crate) fn stored(prefs: &dyn UiPrefs) -> Option<Self> {
        serde_json::from_str(&prefs.get(ENABLED_KEY)?)
            .ok()
            .map(Self)
    }

    /// Keeps the switches (`localStorage.setItem`).
    pub(crate) fn keep(&self, prefs: &dyn UiPrefs) -> Result<(), PrefsWriteError> {
        // In key order, so the kept text does not change with the map's.
        let sorted: BTreeMap<&String, &bool> = self.0.iter().collect();
        prefs.set(ENABLED_KEY, &json!(sorted).to_string())
    }
    pub(crate) fn get(&self, key: &str) -> Option<bool> {
        self.0.get(key).copied()
    }

    /// On when the engine allows it and the user has not turned it off.
    pub(crate) fn is_enabled(&self, key: &str, gate: Gate) -> bool {
        gate == Gate::Allowed && self.get(key).unwrap_or(true)
    }

    /// The toggle position of `key` now.
    pub(crate) fn state(&self, key: &str, gate: Gate) -> Switch {
        if self.is_enabled(key, gate) {
            Switch::On
        } else {
            Switch::Off
        }
    }

    /// `setSkillEnabled(.., true)`: clears the override; a skill the engine does not allow is never
    /// turned on.
    pub(crate) fn enable(&mut self, key: &str, gate: Gate) -> bool {
        if gate != Gate::Allowed {
            return false;
        }
        self.0.remove(key);
        self.is_enabled(key, gate)
    }

    /// `setSkillEnabled(.., false)`: stores the OFF override.
    pub(crate) fn disable(&mut self, key: &str) {
        self.0.insert(key.to_owned(), false);
    }

    /// Turns `key` to `on`, the way the toggle does.
    pub(crate) fn switch(&mut self, key: &str, gate: Gate, on: Switch) {
        match on {
            Switch::On => {
                self.enable(key, gate);
            }
            Switch::Off => self.disable(key),
        }
    }
}

/// The engine's answer to "may this skill be enabled", as carried on a row's `enableable`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Gate {
    Allowed,
    Refused,
}

impl From<bool> for Gate {
    fn from(enableable: bool) -> Self {
        if enableable {
            Self::Allowed
        } else {
            Self::Refused
        }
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
    // The bundled corpus is compiled in, not discovered: no engine reply covers it, and it is
    // trusted and enableable by construction, as in the renderer.
    let bundled = installed_skills(flavor).map(|s| {
        let key = skill_key(SkillRoot::Bundled, s.command);
        SkillDirRow {
            enabled: over.is_enabled(&key, Gate::Allowed),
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
            scan_again: false,
        }
    });
    let found = discovered.iter().map(|s| {
        let key = skill_key(s.root, &s.name);
        SkillDirRow {
            enabled: over.is_enabled(&key, s.enableable.into()),
            key,
            name: s.name.clone(),
            description: s.description.clone(),
            invocation: s.invocation.clone(),
            root: s.root,
            trust: s.trust,
            removable: s.removable,
            enableable: s.enableable,
            file_backed: true,
            findings: s.findings,
            scan_again: s.scan_again,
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
    let sig: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!([
                r.key,
                r.name,
                r.description,
                r.invocation,
                r.root.as_str(),
                r.trust.as_str(),
                r.enabled,
                r.enableable,
                r.removable,
                r.file_backed,
                r.findings.unwrap_or(0)
            ])
        })
        .collect();
    Value::Array(sig).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overrides_store_only_off_and_never_enable_refused() {
        let mut o = Overrides::default();
        assert!(!o.enable("project:x", Gate::Refused));
        assert_eq!(o.get("project:x"), None);
        assert!(!o.is_enabled("project:x", Gate::Refused));
        o.disable("project:b");
        assert!(!o.is_enabled("project:b", Gate::Allowed));
        assert_eq!(o.get("project:b"), Some(false));
        assert!(o.enable("project:b", Gate::Allowed));
        assert_eq!(o.get("project:b"), None);
    }

    #[test]
    fn enableable_is_read_from_the_engine_and_fails_closed() {
        let data: Value = serde_json::from_str(
            r#"[{"name":"a","root":"project","trust":"trusted","enableable":true},
                {"name":"b","root":"project","trust":"trusted"},
                {"name":"c","root":"project","trust":"trusted","enableable":"yes"},
                {"name":"d","root":"project","trust":"quarantined","enableable":true}]"#,
        )
        .unwrap();
        let got: Vec<bool> = SkillView::list_from(&data)
            .iter()
            .map(|s| s.enableable)
            .collect();
        assert_eq!(got, [true, false, false, true]);
    }
}
