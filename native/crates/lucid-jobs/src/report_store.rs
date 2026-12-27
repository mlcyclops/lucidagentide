// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/report_store.ts` (P-REPORT.1, ADR-0116; P-REPORT.2, ADR-0117): the saved Engineering Update
//! briefs in `~/.omp/lucid-briefs/`, and their archive in its `archived/` folder.
//!
//! As in the TypeScript, a name is confined to its folder by its text only, links in the store are followed, and a
//! file that cannot be read is left out of the list. Saving stays with the routes that write briefs.

use std::fs;
use std::path::{MAIN_SEPARATOR, Path, PathBuf};

use lucid_base::path_guard::path_within;

use crate::js_text::{JsText, is_line_end, line_starts, mtime_ms, rest_of_line};

/// What the list of saved briefs shows of one.
#[derive(Debug, Clone, PartialEq)]
pub struct BriefRecord {
    /// The time it was made, from its file name.
    pub id: String,
    /// The role it was written for, from its file name.
    pub role: String,
    /// Its first `# ` heading, at most 120 UTF-16 units.
    pub title: JsText,
    /// `mtimeMs` of the file.
    pub updated_at: f64,
    /// Its file name in the store.
    pub rel: String,
}

/// Which folder of a store: the active one or its archive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Shelf {
    /// Saved and not archived.
    Active,
    /// Archived, in `archived/`.
    Archived,
}

/// The brief store of one home folder.
#[derive(Debug, Clone)]
pub struct BriefStore {
    root: String,
    archive: String,
}

impl BriefStore {
    /// The store in `home/.omp/lucid-briefs`.
    pub fn new(home: &Path) -> Self {
        let root = home.join(".omp").join("lucid-briefs");
        let archive = root.join("archived");
        Self {
            root: root.to_string_lossy().into_owned(),
            archive: archive.to_string_lossy().into_owned(),
        }
    }

    fn base(&self, on: Shelf) -> &str {
        match on {
            Shelf::Active => &self.root,
            Shelf::Archived => &self.archive,
        }
    }

    /// The saved briefs, newest first, at most `limit` (`listBriefs`).
    pub fn list(&self, limit: usize, on: Shelf) -> Vec<BriefRecord> {
        let base = self.base(on);
        let Ok(files) = fs::read_dir(base) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for f in files.flatten() {
            let f = f.file_name().to_string_lossy().into_owned();
            #[expect(
                clippy::case_sensitive_file_extension_comparisons,
                reason = "`f.endsWith(\".md\")` in the TypeScript"
            )]
            if !f.ends_with(".md") {
                continue;
            }
            let Some(target) = within(base, &f) else {
                continue;
            };
            let (Ok(md), Ok(meta)) = (read_text(&target), fs::metadata(&target)) else {
                continue;
            };
            let title = heading(&md).map_or("Engineering Update", crate::js::trim);
            let (id, role) = id_and_role(&f).unwrap_or((&f, ""));
            out.push(BriefRecord {
                id: id.to_owned(),
                role: role.to_owned(),
                title: JsText::slice(title, 120),
                updated_at: mtime_ms(&meta),
                rel: f.clone(),
            });
        }
        // Stable, as `Array.prototype.sort` is.
        out.sort_by(|a, b| b.updated_at.total_cmp(&a.updated_at));
        out.truncate(limit);
        out
    }

    /// One saved brief's markdown, or `None` (`readBrief`).
    pub fn read(&self, rel: &str, on: Shelf) -> Option<String> {
        read_text(&within(self.base(on), rel)?).ok()
    }

    /// Moves an active brief into the archive (`archiveBrief`).
    pub fn archive(&self, rel: &str) -> bool {
        move_brief(rel, &self.root, &self.archive)
    }

    /// Moves an archived brief back (`restoreBrief`).
    pub fn restore(&self, rel: &str) -> bool {
        move_brief(rel, &self.archive, &self.root)
    }

    /// Removes an archived brief for good; an active one is never touched (`deleteBrief`).
    pub fn delete(&self, rel: &str) -> bool {
        within(&self.archive, rel).is_some_and(|t| fs::remove_file(t).is_ok())
    }
}

/// `pathWithin(base, join(base, rel))`.
fn within(base: &str, rel: &str) -> Option<PathBuf> {
    path_within(base, &format!("{base}{MAIN_SEPARATOR}{rel}")).map(PathBuf::from)
}

/// `readFileSync(p, "utf8")`.
fn read_text(p: &Path) -> std::io::Result<String> {
    fs::read(p).map(|b| String::from_utf8_lossy(&b).into_owned())
}

fn move_brief(rel: &str, from: &str, to: &str) -> bool {
    let (Some(src), Some(dst)) = (within(from, rel), within(to, rel)) else {
        return false;
    };
    dst.parent().is_none_or(|d| fs::create_dir_all(d).is_ok()) && fs::rename(src, dst).is_ok()
}

/// The capture of `/^#\s+(.+)$/m`.
fn heading(md: &str) -> Option<&str> {
    line_starts(md).find_map(|i| rest_of_line(md[i..].strip_prefix('#')?, 1))
}

/// `/^([a-z0-9]+)-(.+)\.md$/i` on a name that ends in `.md`.
fn id_and_role(f: &str) -> Option<(&str, &str)> {
    let id_end = f.find(|c: char| !c.is_ascii_alphanumeric())?;
    let rest = f[id_end..].strip_prefix('-')?;
    let role = rest.strip_suffix(".md")?;
    (id_end > 0 && !role.is_empty() && !role.contains(is_line_end)).then(|| (&f[..id_end], role))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_gives_id_and_role_only_in_the_saved_shape() {
        assert_eq!(
            id_and_role("lx1a-executive.md"),
            Some(("lx1a", "executive"))
        );
        assert_eq!(
            id_and_role("Upper9-Mixed-Role.md"),
            Some(("Upper9", "Mixed-Role"))
        );
        assert_eq!(id_and_role("abc-.md"), None);
        assert_eq!(id_and_role("-x.md"), None);
        assert_eq!(id_and_role("no_dash.md"), None);
        assert_eq!(id_and_role("a-b\nc.md"), None);
    }

    #[test]
    fn the_title_is_the_first_heading_at_a_line_start() {
        assert_eq!(
            heading("intro\n#   Security brief  \nmore"),
            Some("Security brief  ")
        );
        assert_eq!(
            heading("#\n\n  Title after blank lines\n"),
            Some("Title after blank lines")
        );
        assert_eq!(heading("x # not\n"), None);
        assert_eq!(heading("# \n"), None);
    }
}
