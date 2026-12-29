// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Skill Studio's draft (port of `buildSkillMd` and `codifyCandidate` of `desktop/skill_studio.ts`, P-SKILL.5,
//! ADR-0101): one reviewed candidate becomes a `SKILL.md` and goes through the gated import. The analysis of
//! the user's work is not ported.

use std::path::Path;
use std::sync::LazyLock;

use lucid_session::util::{is_js_ws, js_trim};
use regex::Regex;

use crate::gov::bare_name;
use crate::host::SkillsHost;
use crate::import::{Existing, Import, gated_import, slugify, taken};
use crate::lock::Locks;

/// One reviewed candidate (`SkillCandidate`; its rationale is not written). The name is one line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Candidate<'a> {
    name: &'a str,
    description: &'a str,
    body: &'a str,
}

/// What ends a line in JavaScript or YAML.
const LINE_ENDS: [char; 5] = ['\n', '\r', '\u{85}', '\u{2028}', '\u{2029}'];

static FRONTMATTER: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"\A---\r?\n(?s:.)*?\r?\n---\r?\n?").ok());

impl<'a> Candidate<'a> {
    /// The candidate of `name`, what it does and when to use it, and the draft body; `None` when the name is
    /// more than one line.
    #[must_use]
    pub fn new(name: &'a str, description: &'a str, body: &'a str) -> Option<Self> {
        (!name.contains(LINE_ENDS)).then_some(Self {
            name,
            description,
            body,
        })
    }

    /// The whole `SKILL.md`: a frontmatter with the name, as the slug of the one given, and the description on
    /// one line, then the body without frontmatter of its own. The slug is what omp reads as the name and what
    /// the skill's folder is called.
    #[must_use]
    pub fn skill_md(&self) -> String {
        let front = FRONTMATTER.as_ref().and_then(|r| r.find(self.body));
        let body = js_trim(front.map_or(self.body, |m| &self.body[m.end()..]));
        let words: Vec<&str> = self
            .description
            .split(is_js_ws)
            .filter(|w| !w.is_empty())
            .collect();
        let description = words.join(" ").replace('\\', "\\\\").replace('"', "\\\"");
        let name = slugify(self.name);
        format!("---\nname: {name}\ndescription: \"{description}\"\n---\n\n{body}\n")
    }

    /// Saves it under the workspace's `.omp/skills` when the gate passes it. Refused when omp already has a
    /// skill of its name, hidden or not and in any folder, when that cannot be told, or when something is where
    /// its folder would go.
    #[must_use]
    pub fn codify(&self, workspace: &Path, locks: &Locks, host: &dyn SkillsHost) -> Import {
        let slug = slugify(self.name);
        let names = match host.skill_names(workspace) {
            Ok(names) => names,
            Err(why) => {
                return Import {
                    name: slug,
                    reason: Some(format!("cannot tell whether the name is free: {why}")),
                    ..Import::default()
                };
            }
        };
        if names.iter().any(|name| bare_name(name) == slug) {
            return taken(slug);
        }
        gated_import(
            slug,
            &self.skill_md(),
            workspace,
            locks,
            host,
            Existing::Keep,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_one_line() {
        for end in LINE_ENDS {
            assert_eq!(
                Candidate::new(&format!("a{end}b"), "d", "x"),
                None,
                "{end:?}"
            );
        }
        assert!(Candidate::new("a b", "d\nd", "x\ny").is_some());
    }
}
