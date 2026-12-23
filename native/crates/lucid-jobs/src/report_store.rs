// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/report_store.ts` (P-REPORT.1, P-REPORT.2): the store of generated Engineering
//! Update briefs, `~/.omp/lucid-briefs/<id>-<role>.md`, with a two-stage lifecycle: archive, then
//! delete from the archive only.

use crate::js;
use lucid_base::atomic_file::write_atomic;
use lucid_base::path_guard::path_within;
use std::fs::{self, OpenOptions};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// The largest brief that is read or listed. A longer file is an error, not a truncated brief.
pub const MAX_BRIEF_BYTES: u64 = 8 * 1024 * 1024;

const TITLE_UNITS: usize = 120;
const SLUG_BYTES: usize = 24;

/// Which folder of the store.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Shelf {
    /// Briefs in use.
    Active,
    /// Soft-deleted briefs.
    Archived,
}

/// One listed brief.
#[derive(Clone, Debug, PartialEq)]
pub struct BriefRecord {
    /// The mint id from the file name, or the whole name when it has no `<id>-<role>` shape.
    pub id: String,
    /// The role slug from the file name, or `""`.
    pub role: String,
    /// The first `# ` heading, at most 120 UTF-16 units.
    pub title: String,
    /// Modification time, epoch ms.
    pub updated_at_ms: f64,
    /// File name inside the shelf, the handle for the other calls.
    pub rel: String,
}

/// The brief store rooted at one folder.
#[derive(Clone, Debug)]
pub struct BriefStore {
    root: PathBuf,
}

impl BriefStore {
    /// The store of the user with home folder `home` (on Windows, `USERPROFILE`).
    pub fn under_home(home: &Path) -> Self {
        Self {
            root: home.join(".omp").join("lucid-briefs"),
        }
    }

    fn dir(&self, which: Shelf) -> PathBuf {
        match which {
            Shelf::Active => self.root.clone(),
            Shelf::Archived => self.root.join("archived"),
        }
    }

    /// `rel` inside `which`, refused when it escapes the folder.
    fn confined(&self, rel: &str, which: Shelf) -> io::Result<PathBuf> {
        let base = self.dir(which);
        // A string join, as Node's `join`: an absolute `rel` stays inside the folder.
        base.to_str()
            .and_then(|base| path_within(base, &format!("{base}/{rel}")))
            .map(PathBuf::from)
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "path escapes the briefs folder",
                )
            })
    }

    /// Save a generated brief and return its file name. The caller mints `id`.
    ///
    /// # Errors
    ///
    /// `id` escapes the folder, or the folder or file cannot be written.
    pub fn save(&self, id: &str, role: &str, markdown: &str) -> io::Result<String> {
        let file = format!("{id}-{}.md", slug(role, SLUG_BYTES, "brief"));
        let target = self.confined(&file, Shelf::Active)?;
        create_parent(&target)?;
        write_atomic(&target, markdown.as_bytes())?;
        Ok(file)
    }

    /// Up to `limit` briefs of `which`, newest first. A missing folder or an unreadable file is
    /// left out.
    pub fn list(&self, limit: usize, which: Shelf) -> Vec<BriefRecord> {
        let Ok(entries) = fs::read_dir(self.dir(which)) else {
            return Vec::new();
        };
        let mut names: Vec<String> = entries
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter(|n| n.strip_suffix(".md").is_some())
            .collect();
        // The TS keeps the filesystem's order between equal times; by name is the same everywhere.
        names.sort_unstable();
        let mut out: Vec<BriefRecord> = names
            .into_iter()
            .filter_map(|rel| {
                let target = self.confined(&rel, which).ok()?;
                let (markdown, modified) = read_bounded(&target).ok()?;
                let (id, role) = id_and_role(&rel);
                Some(BriefRecord {
                    id: id.to_owned(),
                    role: role.to_owned(),
                    title: js::head(
                        title_of(&markdown).unwrap_or("Engineering Update"),
                        TITLE_UNITS,
                    )
                    .to_owned(),
                    updated_at_ms: epoch_ms(modified),
                    rel,
                })
            })
            .collect();
        out.sort_by(|a, b| b.updated_at_ms.total_cmp(&a.updated_at_ms));
        out.truncate(limit);
        out
    }

    /// The markdown of one brief.
    ///
    /// # Errors
    ///
    /// `rel` escapes the folder, or names no regular file of at most [`MAX_BRIEF_BYTES`].
    pub fn read(&self, rel: &str, which: Shelf) -> io::Result<String> {
        read_bounded(&self.confined(rel, which)?).map(|(markdown, _)| markdown)
    }

    fn move_between(&self, rel: &str, from: Shelf, to: Shelf) -> io::Result<()> {
        let src = self.confined(rel, from)?;
        let dst = self.confined(rel, to)?;
        create_parent(&dst)?;
        fs::rename(src, dst)
    }

    /// Soft delete: move an active brief to the archive.
    ///
    /// # Errors
    ///
    /// `rel` escapes the folder or is not an active brief.
    pub fn archive(&self, rel: &str) -> io::Result<()> {
        self.move_between(rel, Shelf::Active, Shelf::Archived)
    }

    /// Move an archived brief back.
    ///
    /// # Errors
    ///
    /// `rel` escapes the folder or is not an archived brief.
    pub fn restore(&self, rel: &str) -> io::Result<()> {
        self.move_between(rel, Shelf::Archived, Shelf::Active)
    }

    /// Delete an archived brief for good. An active brief is never touched.
    ///
    /// # Errors
    ///
    /// `rel` escapes the folder or is not an archived file.
    pub fn delete(&self, rel: &str) -> io::Result<()> {
        fs::remove_file(self.confined(rel, Shelf::Archived)?)
    }
}

pub(crate) fn create_parent(path: &Path) -> io::Result<()> {
    path.parent().map_or(Ok(()), fs::create_dir_all)
}

/// Opening a FIFO with no peer blocks; `O_NONBLOCK` returns at once, and the caller's type check
/// refuses it. No effect on a regular file.
pub(crate) fn no_block(options: &mut OpenOptions) {
    #[cfg(target_os = "linux")]
    std::os::unix::fs::OpenOptionsExt::custom_flags(options, 0o4000);
    #[cfg(target_os = "macos")]
    std::os::unix::fs::OpenOptionsExt::custom_flags(options, 0x4);
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let _ = options;
}

/// The text (lossy UTF-8, as Node) and modification time of a regular file of bounded size.
pub(crate) fn read_bounded(path: &Path) -> io::Result<(String, SystemTime)> {
    let mut options = OpenOptions::new();
    options.read(true);
    no_block(&mut options);
    let file = options.open(path)?;
    let meta = file.metadata()?;
    let refuse = |why| Err(io::Error::new(io::ErrorKind::InvalidData, why));
    if !meta.is_file() {
        return refuse("not a regular file");
    }
    let mut bytes = Vec::new();
    // One byte over the cap, so a file that grows while it is read is refused too.
    file.take(MAX_BRIEF_BYTES + 1).read_to_end(&mut bytes)?;
    if u64::try_from(bytes.len()).map_or(true, |n| n > MAX_BRIEF_BYTES) {
        return refuse("file is too large");
    }
    let markdown = String::from_utf8(bytes)
        .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
    Ok((markdown, meta.modified()?))
}

pub(crate) fn epoch_ms(t: SystemTime) -> f64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64() * 1e3,
        Err(e) => -e.duration().as_secs_f64() * 1e3,
    }
}

/// Lowercase ASCII letters and digits, other runs as one `-`, at most `max_bytes`; `fallback`
/// when nothing is left.
pub(crate) fn slug(text: &str, max_bytes: usize, fallback: &str) -> String {
    let lower = text.to_lowercase();
    let mut out = lower
        .split(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit()))
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    out.truncate(max_bytes); // ASCII only, so every byte is a boundary.
    if out.is_empty() {
        out.push_str(fallback);
    }
    out
}

/// The trimmed capture of the first match of `/^#\s+(.+)$/m`.
fn title_of(markdown: &str) -> Option<&str> {
    for start in js::line_starts(markdown) {
        let Some(rest) = markdown[start..].strip_prefix('#') else {
            continue;
        };
        let after = rest.trim_start_matches(js::is_ws);
        if after.len() == rest.len() {
            continue;
        }
        if !after.is_empty() {
            return after.split(js::is_line_end).next().map(js::trim);
        }
        // `\s+` ran to the end: it gives back one blank for `(.+)` if one past the first is not
        // a line end.
        if rest.chars().skip(1).any(|c| !js::is_line_end(c)) {
            return Some("");
        }
    }
    None
}

/// `/^([a-z0-9]+)-(.+)\.md$/i` on a name ending in `.md`, else the name and `""`.
fn id_and_role(name: &str) -> (&str, &str) {
    name.strip_suffix(".md")
        .and_then(|stem| stem.split_once('-'))
        .filter(|(id, role)| {
            !id.is_empty()
                && id.bytes().all(|b| b.is_ascii_alphanumeric())
                && !role.is_empty()
                && !role.contains(js::is_line_end)
        })
        .unwrap_or((name, ""))
}
