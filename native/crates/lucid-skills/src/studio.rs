// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Skill Studio's draft (port of `buildSkillMd` and `codifyCandidate` of `desktop/skill_studio.ts`, P-SKILL.5,
//! ADR-0101): one reviewed candidate becomes a `SKILL.md` and goes through the gated import. The analysis of
//! the user's work is not ported.

use std::path::Path;
use std::sync::LazyLock;

use lucid_session::util::{is_js_ws, js_trim};
use regex::Regex;

use crate::host::SkillsHost;
use crate::import::{Import, import_skill};

/// One reviewed candidate (`SkillCandidate`; its rationale is not written).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the three fields of the request")]
pub struct Candidate<'a> {
    /// The skill's name.
    pub name: &'a str,
    /// What it does and when to use it.
    pub description: &'a str,
    /// The draft `SKILL.md` body; frontmatter of its own is dropped.
    pub body: &'a str,
}

static FRONTMATTER: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"\A---\r?\n(?s:.)*?\r?\n---\r?\n?").ok());

impl Candidate<'_> {
    /// The whole `SKILL.md`: a frontmatter with the name and the description on one line, then the body.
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
        format!(
            "---\nname: {}\ndescription: \"{description}\"\n---\n\n{body}\n",
            self.name
        )
    }

    /// Saves it under the workspace's `.omp/skills` when the gate passes it.
    #[must_use]
    pub fn codify(&self, workspace: &Path, host: &dyn SkillsHost) -> Import {
        let file = format!("{}.md", self.name);
        import_skill(&file, &self.skill_md(), workspace, host)
    }
}
