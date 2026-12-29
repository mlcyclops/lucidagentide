// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The gated import of a dropped `SKILL.md` (port of `desktop/skills_import.ts`, P-SKILL.1, ADR-0045):
//! scanned first, and only a clean one is written to `<workspace>/.omp/skills/<slug>/`.

use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use lucid_base::atomic_file::with_retry;
use regex::Regex;
use serde::Serialize;

use crate::gov::TrustLabel;
use crate::host::{Block, SkillsHost};
use crate::lock::Locks;
use crate::real_file;
use crate::registry_install::real_folder;
use crate::skill_publish::{LOCK_WAIT, tag};

/// How one import went (`SkillImportResult`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Import {
    /// Written.
    pub ok: bool,
    /// The slug.
    pub name: String,
    /// Written.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub written: Option<bool>,
    /// The path, from the workspace.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Held for review.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocked: Option<bool>,
    /// Why not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The label.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trust_label: Option<TrustLabel>,
    /// How many findings.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub findings: Option<u64>,
}

/// The skill folder name of a file name or frontmatter `name:`: lower-case letters and digits in words.
#[must_use]
pub fn slugify(raw: &str) -> String {
    let base = match raw.len().checked_sub(3).and_then(|at| raw.get(at..)) {
        Some(ext) if ext.eq_ignore_ascii_case(".md") => &raw[..raw.len() - 3],
        _ => raw,
    };
    let lower = base.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit()))
        .filter(|w| !w.is_empty())
        .collect();
    let mut slug = words.join("-");
    slug.truncate(60); // ASCII only
    if slug.is_empty() {
        "skill".into()
    } else {
        slug
    }
}

/// JS `\s`.
pub(crate) const WS: &str = r"[\t\n\x0b\x0c\r \u{a0}\u{1680}\u{2000}-\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}\u{feff}]";

static FRONTMATTER: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(&format!(r"\A---{WS}*\n((?s:.)*?)\n---")).ok());
static NAME: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(&format!(r"(?m)^{WS}*name{WS}*:{WS}*(.+?){WS}*$")).ok());

/// The `name:` of the frontmatter, when the file has one.
#[must_use]
pub fn frontmatter_name(content: &str) -> Option<String> {
    let block = FRONTMATTER.as_ref()?.captures(content)?.get(1)?.as_str();
    // Every JS line end counts as one.
    let lines = block.replace(['\r', '\u{2028}', '\u{2029}'], "\n");
    let name = NAME.as_ref()?.captures(&lines)?.get(1)?.as_str();
    let quote = |c| matches!(c, '"' | '\'');
    let name = name.strip_prefix(quote).unwrap_or(name);
    let name = name.strip_suffix(quote).unwrap_or(name);
    Some(lucid_session::util::js_trim(name).to_owned())
}

/// Writes `data` to `path` through a new file beside it and a rename.
pub(crate) fn replace_file(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut beside = path.as_os_str().to_owned();
    beside.push(format!(".{}.tmp", tag()?));
    let beside = PathBuf::from(beside);
    let written = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&beside)
        .and_then(|mut f| f.write_all(data))
        .and_then(|()| with_retry(|| fs::rename(&beside, path)));
    if written.is_err() {
        let _ = fs::remove_file(&beside); // never created or already renamed
    }
    written
}

/// What an import does when the skill's folder is already there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Existing {
    /// Writes over its `SKILL.md`.
    Replace,
    /// Refuses and leaves it.
    Keep,
}

/// Writes `<workspace>/.omp/skills/<slug>/SKILL.md`. `false`: the folder is there and `existing` keeps it.
fn write(
    workspace: &Path,
    locks: &Locks,
    slug: &str,
    content: &str,
    existing: Existing,
) -> io::Result<bool> {
    let not_real = |_| io::Error::other("the workspace's .omp/skills is not a real folder");
    fs::create_dir_all(workspace)?;
    let workspace = real_file::real_path(workspace)?;
    let skills = real_folder(&workspace, &[".omp", "skills"]).map_err(not_real)?;
    let _lock = locks.writer(&workspace.join(".omp"), LOCK_WAIT)?;
    let folder = skills.join(slug);
    if existing == Existing::Keep {
        // Making it is the check: whatever is there, a link or a file too, and whoever made it, is kept.
        match fs::create_dir(&folder) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Ok(false),
            made => made?,
        }
    }
    real_folder(&skills, &[slug]).map_err(not_real)?;
    let written = replace_file(&folder.join("SKILL.md"), content.as_bytes());
    if written.is_err() && existing == Existing::Keep {
        let _ = fs::remove_dir(&folder); // made above; left empty it would hold the name
    }
    written.map(|()| true)
}

/// The refusal of a skill name that is in use.
pub(crate) fn taken(slug: String) -> Import {
    let reason = format!("a skill named \"{slug}\" already exists; remove it or rename the draft");
    Import {
        name: slug,
        reason: Some(reason),
        ..Import::default()
    }
}

/// Scans a dropped skill file and writes it when it is clean.
#[must_use]
pub fn import_skill(
    filename: &str,
    content: &str,
    workspace: &Path,
    locks: &Locks,
    host: &dyn SkillsHost,
) -> Import {
    let slug = slugify(&frontmatter_name(content).unwrap_or_else(|| filename.to_owned()));
    gated_import(slug, content, workspace, locks, host, Existing::Replace)
}

/// [`import_skill`] into the folder `slug`, with the choice of what one that is there means.
pub(crate) fn gated_import(
    slug: String,
    content: &str,
    workspace: &Path,
    locks: &Locks,
    host: &dyn SkillsHost,
    existing: Existing,
) -> Import {
    let result = Import {
        name: slug.clone(),
        ..Import::default()
    };
    let record = |severity, findings: String, reason: String| {
        host.record_block(&Block {
            tool: "skill_import",
            severity,
            findings,
            reason,
        });
    };
    let decision = match host.scan(content) {
        Ok(decision) => decision,
        Err(why) => {
            record(
                "high",
                "scanner-unavailable".into(),
                format!("skill \"{slug}\" import blocked: scanner unavailable"),
            );
            return Import {
                blocked: Some(true),
                reason: Some(format!("scanner unavailable: {why}")),
                findings: Some(0),
                ..result
            };
        }
    };
    if decision.block {
        let severity = if decision.trust == TrustLabel::Quarantined {
            "high"
        } else {
            "medium"
        };
        record(
            severity,
            decision.findings.to_string(),
            format!("skill \"{slug}\" import blocked: {}", decision.reason),
        );
        return Import {
            blocked: Some(true),
            reason: Some(decision.reason),
            trust_label: Some(decision.trust),
            findings: Some(decision.findings),
            ..result
        };
    }
    match write(workspace, locks, &slug, content, existing) {
        Ok(true) => {}
        Ok(false) => return taken(slug),
        Err(e) => {
            return Import {
                reason: Some(format!("write failed: {e}")),
                ..result
            };
        }
    }
    let path = Path::new(".omp")
        .join("skills")
        .join(&slug)
        .join("SKILL.md");
    Import {
        ok: true,
        written: Some(true),
        path: Some(path.to_string_lossy().into_owned()),
        trust_label: Some(decision.trust),
        findings: Some(decision.findings),
        ..result
    }
}
