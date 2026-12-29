// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/report_store.ts` (P-REPORT.1, P-REPORT.2): the store of generated Engineering
//! Update briefs, `~/.omp/lucid-briefs/<id>-<role>.md`, with a two-stage lifecycle: archive, then
//! delete from the archive only.
//!
//! Also the file rules both stores share: they refuse links, and a move never replaces a file.

use crate::js;
use lucid_base::atomic_file::write_atomic_with;
use lucid_base::path_guard::path_within;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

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

/// One listed brief. `Debug` leaves out the title.
#[derive(Clone, PartialEq)]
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

impl fmt::Debug for BriefRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BriefRecord")
            .field("id", &self.id)
            .field("role", &self.role)
            .field("updated_at_ms", &self.updated_at_ms)
            .field("rel", &self.rel)
            .finish_non_exhaustive()
    }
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

    /// `rel` inside `which`, refused when it escapes the folder or a folder on the way is a link.
    fn confined(&self, rel: &str, which: Shelf) -> io::Result<PathBuf> {
        let base = self.dir(which);
        // A string join, as Node's `join`: an absolute `rel` stays inside the folder.
        let escapes = || {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "path escapes the briefs folder",
            )
        };
        let base = base.to_str().ok_or_else(escapes)?;
        let target = path_within(base, &format!("{base}/{rel}"))
            .map(PathBuf::from)
            .ok_or_else(escapes)?;
        // The home folder and `.omp` may be links (dotfiles setups). Resolved as `target` is, so
        // the walk below starts from the same spelling.
        let omp = self
            .root
            .parent()
            .and_then(Path::to_str)
            .ok_or_else(escapes)?;
        let omp = PathBuf::from(path_within(omp, omp).ok_or_else(escapes)?);
        refuse_links(&omp, target.parent().ok_or_else(escapes)?)?;
        Ok(target)
    }

    /// Save a generated brief and return its file name. The caller mints `id`. A brief that is there is never replaced,
    /// whoever else saves at the same moment.
    ///
    /// # Errors
    ///
    /// `AlreadyExists` when something has the name, and only then. Another kind when `id` escapes the folder, or the
    /// folder or file cannot be written.
    pub fn save(&self, id: &str, role: &str, markdown: &str) -> io::Result<String> {
        let file = format!("{id}-{}.md", slug(role, SLUG_BYTES, "brief"));
        let target = self.confined(&file, Shelf::Active)?;
        // A file in the place of the folder is `AlreadyExists` to `create_dir_all`, and no brief.
        create_parent(&target).map_err(io::Error::other)?;
        // Written beside its place, then moved there in one step that replaces nothing.
        write_atomic_with(&target, markdown.as_bytes(), rename_new)?;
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
        rename_new(&src, &dst)
    }

    /// Soft delete: move an active brief to the archive.
    ///
    /// # Errors
    ///
    /// `rel` escapes the folder or is not an active brief, or the archive has that name.
    pub fn archive(&self, rel: &str) -> io::Result<()> {
        self.move_between(rel, Shelf::Active, Shelf::Archived)
    }

    /// Move an archived brief back.
    ///
    /// # Errors
    ///
    /// `rel` escapes the folder or is not an archived brief, or an active brief has that name.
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

fn link_refused() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "links are refused")
}

/// Stores refuse links: no folder below `base` down to `dir` may be one. A missing folder ends the
/// walk.
pub(crate) fn refuse_links(base: &Path, dir: &Path) -> io::Result<()> {
    let mut path = base.to_path_buf();
    for part in dir
        .strip_prefix(base)
        .map_err(|_| link_refused())?
        .components()
    {
        path.push(part);
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_symlink() => return Err(link_refused()),
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => break,
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// `O_NONBLOCK | O_NOFOLLOW`.
#[cfg(target_os = "linux")]
const OPEN_FLAGS: i32 = 0o4000
    | if cfg!(any(
        target_arch = "arm",
        target_arch = "aarch64",
        target_arch = "powerpc64"
    )) {
        0o100_000
    } else {
        0o400_000
    };
#[cfg(target_os = "macos")]
const OPEN_FLAGS: i32 = 0x4 | 0x100;

/// Open `path` unless it is a link. Opening a FIFO with no peer blocks; `O_NONBLOCK` returns at
/// once, and the caller's type check refuses it. No effect on a regular file.
pub(crate) fn open_no_link(options: &mut OpenOptions, path: &Path) -> io::Result<File> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    std::os::unix::fs::OpenOptionsExt::custom_flags(options, OPEN_FLAGS);
    // No such flag in std here: look first.
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    if fs::symlink_metadata(path).is_ok_and(|meta| meta.is_symlink()) {
        return Err(link_refused());
    }
    options.open(path)
}

/// Move the file `src` to `dst`, refused with `AlreadyExists` when another file has that name. A
/// file moved onto its own name stays, as in the TS.
pub(crate) fn rename_new(src: &Path, dst: &Path) -> io::Result<()> {
    if src == dst {
        return fs::symlink_metadata(src).map(drop);
    }
    // One step, so the file never has two names. macOS can go on resolving the old one of two names after its
    // removal, when something looks it up at that moment (a listing), and then refuses the move back.
    #[cfg(unix)]
    if !fs::symlink_metadata(src)?.is_dir() {
        use rustix::fs::{CWD, RenameFlags, renameat_with};
        use rustix::io::Errno;
        match renameat_with(CWD, src, CWD, dst, RenameFlags::NOREPLACE) {
            // A filesystem without this call.
            Err(e)
                if [Errno::INVAL, Errno::NOSYS, Errno::NOTSUP, Errno::OPNOTSUPP].contains(&e) => {}
            moved => return Ok(moved?),
        }
    }
    rename_new_with(src, dst, |from, to| fs::hard_link(from, to))
}

/// [`rename_new`] with an injectable `link`, so a test can stand in a filesystem without links.
fn rename_new_with(
    src: &Path,
    dst: &Path,
    link: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    // A new name for the file cannot replace one; then the old name goes.
    match link(src, dst) {
        Ok(()) => fs::remove_file(src).inspect_err(|_| {
            let _ = fs::remove_file(dst); // back to where it was
        }),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(e),
        // No hard links (FAT, exFAT, some shares): claim the name, then rename over the claim.
        Err(_) => {
            OpenOptions::new().write(true).create_new(true).open(dst)?;
            fs::rename(src, dst).inspect_err(|_| {
                let _ = fs::remove_file(dst); // the empty claim
            })
        }
    }
}

/// The text (lossy UTF-8, as Node) and modification time of a regular file of bounded size.
pub(crate) fn read_bounded(path: &Path) -> io::Result<(String, SystemTime)> {
    let file = open_no_link(OpenOptions::new().read(true), path)?;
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

/// Node's `mtimeMs`: the whole seconds, rounded down, times 1000 plus the nanoseconds after them divided by a million.
pub(crate) fn epoch_ms(t: SystemTime) -> f64 {
    let whole = |secs| Duration::from_secs(secs).as_secs_f64() * 1e3;
    let part = |nanos| f64::from(nanos) / 1e6;
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => whole(d.as_secs()) + part(d.subsec_nanos()),
        Err(e) => {
            let d = e.duration();
            match d.subsec_nanos() {
                0 => -whole(d.as_secs()),
                nanos => part(1_000_000_000 - nanos) - whole(d.as_secs().saturating_add(1)),
            }
        }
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

#[cfg(test)]
mod tests {
    use super::rename_new_with;
    use std::fs;
    use std::io::{self, ErrorKind};

    #[test]
    fn a_move_without_hard_links_still_never_replaces() {
        let dir = std::env::temp_dir().join(format!("lucid-jobs-claim-{}", std::process::id()));
        fs::create_dir_all(&dir).expect("dir");
        let (src, dst) = (dir.join("a"), dir.join("b"));
        let unsupported = |_: &_, _: &_| Err(io::Error::from(ErrorKind::Unsupported));
        fs::write(&src, "new").expect("src");
        fs::write(&dst, "old").expect("dst");
        let taken = rename_new_with(&src, &dst, unsupported).expect_err("taken");
        assert_eq!(taken.kind(), ErrorKind::AlreadyExists);
        assert_eq!(fs::read_to_string(&dst).expect("dst"), "old");
        fs::remove_file(&dst).expect("free the name");
        rename_new_with(&src, &dst, unsupported).expect("moved");
        assert_eq!(fs::read_to_string(&dst).expect("dst"), "new");
        assert!(!src.exists());
        assert!(rename_new_with(&src, &dir.join("c"), unsupported).is_err());
        assert!(!dir.join("c").exists(), "a failed move leaves no claim");
        let _ = fs::remove_dir_all(&dir);
    }
}
