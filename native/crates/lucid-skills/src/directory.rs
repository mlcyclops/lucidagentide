// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The skill directory (port of `desktop/skills_data.ts`, P-SKILL.4, ADR-0097): every skill omp discovers,
//! classified to a root with its trust, and the inspect, re-scan and remove actions. omp stays the authority on
//! which skills exist ([`SkillsHost::discover`]).

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use lucid_base::path_guard::path_within;
use lucid_policy::json::Value;
use lucid_session::util::{js_trim, slice_utf16};
use serde::Serialize;

use crate::gov::{REGISTRY_MARKER, SkillRoot, TrustLabel};
use crate::host::{Block, DiscoveredSkill, SkillsHost};
use crate::lock::Locks;
use crate::real_file;
use crate::registry_install::{left_out_note, replaced_note};
use crate::scan_log::{ScanLog, ScanVerdict};
use crate::skill_publish::{LOCK_WAIT, MAX_TEXT_BYTES};

/// Inspect shows this many UTF-16 units of a `SKILL.md`.
const BODY_CAP: usize = 20_000;
/// The bytes that hold them.
const BODY_BYTES: u64 = 80 * 1024;
/// The largest `SKILL.md` a re-scan reads.
const MAX_SCANNED_BYTES: u64 = 16 * 1024 * 1024;
const RES_DIRS: [&str; 3] = ["scripts", "references", "assets"];
const MAX_NOTE_BYTES: u64 = 1024 * 1024;

/// The folders the directory classifies by and the ledger it reads.
#[derive(Debug, Clone, Copy)]
#[expect(clippy::exhaustive_structs, reason = "the routes fill it")]
pub struct Directory<'a> {
    /// The session's workspace.
    pub workspace: &'a Path,
    /// The user's home folder.
    pub home: &'a Path,
    /// LUCID's `skills/builtin`.
    pub builtin_dir: &'a Path,
    /// Recorded scan verdicts.
    pub verdicts: &'a ScanLog,
}

/// A row of the directory (`SkillInfo`).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct SkillInfo {
    /// The skill.
    pub name: String,
    /// Its description.
    pub description: String,
    /// omp's `provider:level`.
    pub source: String,
    /// Its root.
    pub root: SkillRoot,
    /// Its label.
    pub trust: TrustLabel,
    /// How it is invoked.
    pub invocation: String,
    /// Whether the directory may delete it.
    pub removable: bool,
    /// Whether a switch is drawn for it.
    pub enableable: bool,
    /// The recorded verdict.
    pub scanned: Option<ScanVerdict>,
    /// It has a `trusted` verdict that does not count: the verdict names no content, as those of the TypeScript
    /// engine, or other content than the skill has now.
    #[serde(rename = "scanAgain", skip_serializing_if = "std::ops::Not::not")]
    pub scan_again: bool,
}

/// A folder of files a skill ships with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct ResourceDir {
    /// `scripts`, `references` or `assets`.
    pub dir: &'static str,
    /// Up to 40 file names.
    pub files: Vec<String>,
}

/// What inspecting a skill gives (`SkillInspect`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Inspect {
    /// Found.
    pub ok: bool,
    /// The skill.
    pub name: String,
    /// Its root.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root: Option<SkillRoot>,
    /// Its label.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trust: Option<TrustLabel>,
    /// The start of its `SKILL.md`, as data.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    /// What it ships with.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resources: Option<Vec<ResourceDir>>,
    /// Where it came from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provenance: Option<String>,
    /// As [`SkillInfo::scan_again`].
    #[serde(rename = "scanAgain", skip_serializing_if = "std::ops::Not::not")]
    pub scan_again: bool,
    /// Why not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// How a re-scan went (`SkillRescanResult`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Rescan {
    /// Ran.
    pub ok: bool,
    /// The skill.
    pub name: String,
    /// Found.
    pub found: bool,
    /// The new label.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trust: Option<TrustLabel>,
    /// How many findings.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub findings: Option<u64>,
    /// Flagged.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocked: Option<bool>,
    /// Why.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// How a removal went (`SkillRemoveResult`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Removal {
    /// Removed.
    pub ok: bool,
    /// The skill.
    pub name: String,
    /// Removed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub removed: Option<bool>,
    /// Its root.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root: Option<SkillRoot>,
    /// Why not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

fn text_of(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// `path` when it is `root` or below it.
fn within(root: &Path, path: &Path) -> Option<PathBuf> {
    path_within(&text_of(root), &text_of(path)).map(PathBuf::from)
}

fn capped(path: &Path, max: u64) -> Option<Vec<u8>> {
    real_file::open(path)
        .and_then(|f| real_file::read_capped(f, max))
        .ok()
}

/// The `SKILL.md` of `skill` as the gate reads it, whole.
fn scanned_content(skill: &DiscoveredSkill) -> Option<Vec<u8>> {
    let file = within(&skill.base_dir, &skill.file_path)?;
    capped(&real_file::real_path(&file).ok()?, MAX_SCANNED_BYTES)
}

/// The first `max` bytes of the regular file at `path`.
fn first_bytes(path: &Path, max: u64) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(
        &mut std::io::Read::take(real_file::open(path).ok()?, max),
        &mut bytes,
    )
    .ok()?;
    Some(bytes)
}

/// The first `max` bytes of the regular file at `path`, decoded lossily.
fn head(path: &Path, max: u64) -> Option<String> {
    first_bytes(path, max).map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

impl Directory<'_> {
    /// Where a discovered skill's folder puts it.
    fn root_of(&self, base: &Path) -> SkillRoot {
        let under = |root: &Path| within(root, base).is_some();
        let omp = self.home.join(".omp");
        let root = if under(self.builtin_dir) {
            SkillRoot::Builtin
        } else if under(&self.workspace.join(".omp").join("skills")) {
            SkillRoot::Project
        } else if under(&omp.join("agent").join("skills")) || under(&omp.join("skills")) {
            SkillRoot::User
        } else if std::path::absolute(base)
            .is_ok_and(|p| text_of(&p).replace('\\', "/").contains("/.agents/skills/"))
        {
            SkillRoot::Agents
        } else {
            SkillRoot::Plugin
        };
        let marked = || fs::metadata(base.join(REGISTRY_MARKER)).is_ok_and(|m| m.is_file());
        if root == SkillRoot::Project && marked() {
            SkillRoot::Registry
        } else {
            root
        }
    }

    /// The lock a registry install swaps a workspace skill under, so a read never sees the swap half done.
    /// When it cannot be had the skill is read without it.
    ///
    /// Taken after omp's discovery, which may take long and must not hold up a write; what is read of the skill's
    /// folder, its marker included, is read under it.
    fn reading(&self) -> Option<lucid_base::common_lock::FileLock> {
        let omp = self.workspace.join(".omp");
        omp.is_dir()
            .then(|| Locks::of_home(self.home).writer(&omp, LOCK_WAIT).ok())
            .flatten()
    }

    fn find(&self, name: &str, host: &dyn SkillsHost) -> Option<DiscoveredSkill> {
        host.discover(self.workspace)
            .into_iter()
            .find(|s| s.name == name)
    }

    /// Every discovered skill.
    #[must_use]
    pub fn list(&self, host: &dyn SkillsHost) -> Vec<SkillInfo> {
        let verdicts = self.verdicts.verdicts();
        host.discover(self.workspace)
            .into_iter()
            .map(|s| {
                let root = self.root_of(&s.base_dir);
                let recorded = verdicts.get(&root.key(&s.name));
                let scanned = recorded
                    .filter(|v| v.holds_for(|| scanned_content(&s)))
                    .cloned();
                let trust = root.trust(scanned.as_ref().map(|v| v.trust));
                // Where a verdict decides the label.
                let scan_again = recorded.is_some()
                    && scanned.is_none()
                    && root.trust(None) == TrustLabel::Untrusted;
                SkillInfo {
                    invocation: s
                        .native_invocation
                        .unwrap_or_else(|| format!("/skill:{}", s.name)),
                    name: s.name,
                    description: s.description,
                    source: s.source,
                    root,
                    trust,
                    removable: root.removable(),
                    enableable: trust.enableable(),
                    scanned,
                    scan_again,
                }
            })
            .collect()
    }

    /// The `SKILL.md` and file listing of one skill, confined to its folder.
    #[must_use]
    pub fn inspect(&self, name: &str, host: &dyn SkillsHost) -> Inspect {
        let failed = |reason: &str| Inspect {
            name: name.to_owned(),
            reason: Some(reason.to_owned()),
            ..Inspect::default()
        };
        let Some(skill) = self.find(name, host) else {
            return failed("skill not found");
        };
        let reading = self.reading();
        let root = self.root_of(&skill.base_dir);
        let Some(file) = within(&skill.base_dir, &skill.file_path) else {
            return failed("unsafe skill path");
        };
        // A linked `SKILL.md` is read through its link, as omp reads it. One read: the text shown and the
        // content the verdict is held against are the same bytes. A byte past the scanned size says that it is
        // not all of it.
        let read = real_file::real_path(&file)
            .ok()
            .and_then(|f| first_bytes(&f, MAX_SCANNED_BYTES + 1))
            .unwrap_or_default();
        let shown = usize::try_from(BODY_BYTES).unwrap_or(usize::MAX);
        let body = String::from_utf8_lossy(&read[..read.len().min(shown)]);
        let body = slice_utf16(&body, BODY_CAP).to_owned();
        let resources = RES_DIRS
            .iter()
            .filter_map(|&dir| {
                let at = within(&skill.base_dir, &skill.base_dir.join(dir))?;
                let files: Vec<String> = fs::read_dir(at)
                    .ok()?
                    .filter_map(Result::ok)
                    .filter(|e| fs::metadata(e.path()).is_ok_and(|m| m.is_file()))
                    .take(40)
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect();
                (!files.is_empty()).then_some(ResourceDir { dir, files })
            })
            .collect();
        drop(reading);
        let verdicts = self.verdicts.verdicts();
        let recorded = verdicts.get(&root.key(name));
        let verdict = recorded
            .filter(|v| {
                v.holds_for(|| {
                    let whole = u64::try_from(read.len()).is_ok_and(|n| n <= MAX_SCANNED_BYTES);
                    whole.then_some(read)
                })
            })
            .map(|v| v.trust);
        Inspect {
            ok: true,
            name: name.to_owned(),
            root: Some(root),
            trust: Some(root.trust(verdict)),
            body: Some(body),
            resources: Some(resources),
            provenance: self.provenance(root, name, &skill.base_dir),
            scan_again: recorded.is_some()
                && verdict.is_none()
                && root.trust(None) == TrustLabel::Untrusted,
            reason: None,
        }
    }

    /// The name and the whole `SKILL.md` of one skill for publishing, never the capped body.
    ///
    /// # Errors
    /// Why there is nothing to publish, in the words of [`Directory::inspect`] when that says no.
    pub fn file_for_publish(
        &self,
        name: &str,
        host: &dyn SkillsHost,
    ) -> Result<(String, String), &'static str> {
        let skill = self.find(name, host).ok_or("skill not found")?;
        let _reading = self.reading();
        let file = within(&skill.base_dir, &skill.file_path).ok_or("unsafe skill path")?;
        let max = u64::try_from(MAX_TEXT_BYTES).unwrap_or(u64::MAX);
        real_file::real_path(&file)
            .ok()
            .and_then(|f| capped(&f, max))
            .filter(|bytes| !bytes.is_empty())
            .map(|bytes| (skill.name, String::from_utf8_lossy(&bytes).into_owned()))
            .ok_or("skill not found or empty")
    }

    fn provenance(&self, root: SkillRoot, name: &str, base: &Path) -> Option<String> {
        match root {
            SkillRoot::Registry => Some(registry_provenance(base)),
            SkillRoot::Builtin => Some(
                if within(&self.builtin_dir.join("design"), base).is_some() {
                    "Original first-party LUCID design skill v1.0.0, BUSL-1.1: LUCID Sketch, drawn by LUCID's own engine (tools/sketch), nothing downloaded."
                } else {
                    "Original first-party LUCID comparison-shopping skills v1.0.0, BUSL-1.1. Upstream unavailable; see skills/builtin/comparison-shopping/SOURCES.md."
                }
                .to_owned(),
            ),
            SkillRoot::Agents => {
                let folder = base.parent()?;
                let sources = head(&within(folder, &folder.join("SOURCES.md"))?, MAX_NOTE_BYTES)?;
                let ticked = format!("`{name}`");
                let row = sources.split('\n').find(|l| l.contains(&ticked))?;
                Some(js_trim(row).to_owned())
            }
            _ => None,
        }
    }

    /// Runs the gate over the skill and records the verdict.
    #[must_use]
    pub fn rescan(&self, name: &str, host: &dyn SkillsHost) -> Rescan {
        let Some(skill) = self.find(name, host) else {
            return Rescan {
                name: name.to_owned(),
                reason: Some("skill not found".into()),
                ..Rescan::default()
            };
        };
        let reading = self.reading();
        let root = self.root_of(&skill.base_dir);
        let key = root.key(name);
        let done = |trust, findings, blocked, reason| Rescan {
            ok: true,
            name: name.to_owned(),
            found: true,
            trust: Some(trust),
            findings: Some(findings),
            blocked: Some(blocked),
            reason: Some(reason),
        };
        let quarantine = |why: &str, findings: &str| {
            self.verdicts.record(&key, TrustLabel::Quarantined, 0, None);
            host.record_block(&Block {
                tool: "skill_rescan",
                severity: "high",
                findings: findings.to_owned(),
                reason: format!("skill \"{name}\" re-scan blocked: {why}"),
            });
        };
        // Stricter than the original: a `SKILL.md` that cannot be read whole is recorded quarantined.
        let content = scanned_content(&skill);
        drop(reading); // the verdict goes to a ledger with a lock of its own
        let Some(content) = content else {
            quarantine("the skill could not be read", "unreadable");
            return done(
                TrustLabel::Quarantined,
                0,
                true,
                "the skill could not be read".into(),
            );
        };
        let decision = match host.scan(&String::from_utf8_lossy(&content)) {
            Ok(decision) => decision,
            Err(why) => {
                quarantine("scanner unavailable", "scanner-unavailable");
                let why = format!("scanner unavailable: {why}");
                return done(TrustLabel::Quarantined, 0, true, why);
            }
        };
        self.verdicts
            .record(&key, decision.trust, decision.findings, Some(&content));
        if decision.block {
            host.record_block(&Block {
                tool: "skill_rescan",
                severity: if decision.trust == TrustLabel::Quarantined {
                    "high"
                } else {
                    "medium"
                },
                findings: decision.findings.to_string(),
                reason: format!("skill \"{name}\" re-scan flagged: {}", decision.reason),
            });
        }
        done(
            decision.trust,
            decision.findings,
            decision.block,
            decision.reason,
        )
    }

    /// Deletes the folder of a project, user or registry skill, never outside its own tree.
    #[must_use]
    pub fn remove(&self, name: &str, host: &dyn SkillsHost) -> Removal {
        let failed = |root, reason: String| Removal {
            name: name.to_owned(),
            root,
            reason: Some(reason),
            ..Removal::default()
        };
        let Some(skill) = self.find(name, host) else {
            return failed(None, "skill not found".into());
        };
        let root = self.root_of(&skill.base_dir);
        if !root.removable() {
            return failed(
                Some(root),
                format!("{} skills are immutable", root.as_str()),
            );
        }
        let (confine, locked) = if root == SkillRoot::User {
            (self.home.join(".omp"), self.home.join(".omp"))
        } else {
            let omp = self.workspace.join(".omp");
            (omp.join("skills"), omp)
        };
        let target = within(&confine, &skill.base_dir).filter(|t| {
            t.file_name().is_some_and(|n| n != "skills") && within(t, &confine).is_none()
        });
        let Some(target) = target else {
            return failed(Some(root), "unsafe skill path".into());
        };
        // Without the lock when it cannot be had: it lies where an agent can write, and the user's way to delete a
        // skill such an agent planted must not depend on it.
        let _lock = Locks::of_home(self.home).writer(&locked, LOCK_WAIT).ok();
        let removed = match fs::remove_dir_all(&target) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            removed => removed,
        };
        match removed {
            Ok(()) => Removal {
                ok: true,
                name: name.to_owned(),
                removed: Some(true),
                root: Some(root),
                reason: None,
            },
            Err(e) => failed(Some(root), format!("remove failed: {e}")),
        }
    }
}

/// The card's line for a registry install, from its marker.
fn registry_provenance(base: &Path) -> String {
    let marker = capped(&base.join(REGISTRY_MARKER), MAX_NOTE_BYTES)
        .and_then(|bytes| Value::parse(&String::from_utf8_lossy(&bytes)).ok())
        .filter(|m| !matches!(m, Value::Null));
    let Some(marker) = marker else {
        return "from the enterprise skills registry".into();
    };
    let field = |key| {
        marker
            .get(key)
            .and_then(Value::as_str)
            .filter(|v| !v.is_empty())
    };
    let version = field("version").map_or(String::new(), |v| format!("@{v}"));
    let mut line = format!(
        "from registry {}{version}",
        field("registryRef").unwrap_or("registry")
    );
    if let Some(key) = field("keyId") {
        let _ = write!(line, " · signed by {key}");
    }
    if let Some(at) = field("installedAt") {
        let _ = write!(line, " · installed {at}");
    }
    if let Some(left) = marker.get("filesLeftOut").and_then(Value::as_f64)
        && left >= 1.0
        && left.fract() == 0.0
    {
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a whole number at least 1"
        )]
        let left = left as usize;
        let _ = write!(line, " · {}", left_out_note(left));
    }
    // The marker is in the workspace: only a short plain path is shown.
    let plain = |f: &&str| {
        f.len() <= 200
            && f.chars()
                .all(|c| c.is_ascii_alphanumeric() || "_./\\-".contains(c))
    };
    if let Some(folder) = field("replacedFolder").filter(plain) {
        let _ = write!(line, " · {}", replaced_note(folder));
    }
    line
}
