// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of the reading side of `desktop/goal_memory.ts` (P-GOAL.14, ADR-0112; P-GOAL.15, ADR-0845): the
//! After-Action Reports in `<workspace>/.omp/loops/` and its `archived/` shelf.
//!
//! Writing, moving and deleting them stays with the engine that owns `.omp/loops` (the group `center` in
//! `docs/parity/engine-owners.json`). A report is read only as a plain file directly in the real loops folder: a link
//! at `.omp`, `loops`, `archived` or the file is refused, a FIFO never blocks, and a file over [`READ_CAP`] is left
//! out. The workspace path itself may hold links, and a linked `.omp` is allowed when the workspace is the home
//! folder.

use std::fs::{self, File};
use std::io::Read as _;
use std::path::{MAIN_SEPARATOR_STR, Path, PathBuf};

use crate::js_text::{JsText, is_line_end, line_starts, mtime_ms, rest_of_line};
use crate::report_store::Shelf;

/// The most of a report that is read.
pub const READ_CAP: u64 = 8 * 1024 * 1024;

/// What the list of past reports shows of one.
#[derive(Debug, Clone, PartialEq)]
pub struct PastReport {
    /// `.omp/loops/<name>` or `.omp/loops/archived/<name>`, with the system's separator.
    pub rel: String,
    /// The loop id, the file name up to its first `-`.
    pub id: String,
    /// The goal from the title, at most 120 UTF-16 units.
    pub goal: JsText,
    /// The outcome badge, or empty.
    pub outcome: String,
    /// `mtimeMs` of the file.
    pub updated_at: f64,
}

/// The goal title and outcome badge of a report (`summarizeReport`).
pub fn summarize_report(markdown: &str) -> (JsText, String) {
    const TITLE: &str = "After-Action Report:";
    let goal = line_starts(markdown)
        .find_map(|i| {
            let rest = markdown[i..].strip_prefix('#')?;
            // `\s+` before the title has to take every space: the title starts with a letter.
            let ws = rest.len() - rest.trim_start_matches(crate::js::is_ws).len();
            let after = rest[ws..].strip_prefix(TITLE).filter(|_| ws > 0)?;
            rest_of_line(after, 0)
        })
        .map_or("loop", crate::js::trim);
    (
        JsText::slice(goal, 120),
        outcome(markdown).unwrap_or_default(),
    )
}

/// The capture of `/\*\*(✅[^*]+|⏹️[^*]+|🛑[^*]+|❗[^*]+)\*\*/`, trimmed.
fn outcome(md: &str) -> Option<String> {
    const BADGES: [&str; 4] = ["\u{2705}", "\u{23f9}\u{fe0f}", "\u{1f6d1}", "\u{2757}"];
    // Every start of `**`, overlapping ones included: `***✅ x**` matches from the second star.
    (0..md.len())
        .filter(|&i| md.as_bytes()[i..].starts_with(b"**"))
        .find_map(|i| {
            let rest = &md[i + 2..];
            BADGES.iter().find_map(|badge| {
                let after = rest.strip_prefix(badge)?;
                let run = after.find('*').unwrap_or(after.len());
                (run > 0 && after[run..].starts_with("**"))
                    .then(|| crate::js::trim(&rest[..badge.len() + run]).to_owned())
            })
        })
}

/// The workspace's saved reports, newest first, at most `limit` (`listGoalReports`). `home` is the user's home
/// folder.
pub fn list_goal_reports(
    workspace: &Path,
    home: &Path,
    limit: usize,
    on: Shelf,
) -> Vec<PastReport> {
    let Some(dir) = loops_dir(workspace, home, on) else {
        return Vec::new();
    };
    let Ok(files) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for f in files.flatten() {
        let f = f.file_name().to_string_lossy().into_owned();
        if !f.ends_with(".report.md") {
            continue;
        }
        let Some((text, updated_at)) = read_in(&dir, &f) else {
            continue;
        };
        let (goal, outcome) = summarize_report(&text);
        let rel = match on {
            Shelf::Active => [".omp", "loops", &f].join(MAIN_SEPARATOR_STR),
            Shelf::Archived => [".omp", "loops", "archived", &f].join(MAIN_SEPARATOR_STR),
        };
        out.push(PastReport {
            rel,
            id: loop_id(&f).to_owned(),
            goal,
            outcome,
            updated_at,
        });
    }
    out.sort_by(|a, b| b.updated_at.total_cmp(&a.updated_at));
    out.truncate(limit);
    out
}

/// One saved report's markdown, from `.omp/loops/<name>` or `.omp/loops/archived/<name>` (`readGoalReport`).
pub fn read_goal_report(workspace: &Path, home: &Path, rel: &str) -> Option<String> {
    let (shelf, name) = parse_rel(rel)?;
    let dir = loops_dir(workspace, home, shelf)?;
    read_in(&dir, name).map(|(text, _)| text)
}

/// `f.replace(/-.*$/, "")`.
fn loop_id(f: &str) -> &str {
    f.char_indices()
        .find(|&(i, c)| c == '-' && !f[i..].contains(is_line_end))
        .map_or(f, |(i, _)| &f[..i])
}

/// Only `.omp/loops/<name>` or `.omp/loops/archived/<name>`, split on runs of `/` and `\`.
fn parse_rel(rel: &str) -> Option<(Shelf, &str)> {
    let parts: Vec<&str> = rel.split(['/', '\\']).filter(|p| !p.is_empty()).collect();
    // `split(/[\\/]+/)` keeps an empty first and last part; a rel with either has the wrong shape anyway.
    if rel.starts_with(['/', '\\']) || rel.ends_with(['/', '\\']) {
        return None;
    }
    if parts.first() != Some(&".omp") || parts.get(1) != Some(&"loops") {
        return None;
    }
    let archived = parts.len() == 4 && parts[2] == "archived";
    if parts.len() != 3 && !archived {
        return None;
    }
    let name = parts[parts.len() - 1];
    let shelf = if archived {
        Shelf::Archived
    } else {
        Shelf::Active
    };
    (name != "." && name != "..").then_some((shelf, name))
}

/// The real `.omp/loops` folder of `workspace`, or its `archived` shelf.
fn loops_dir(workspace: &Path, home: &Path, on: Shelf) -> Option<PathBuf> {
    let ws = fs::canonicalize(workspace).ok()?;
    let omp = ws.join(".omp");
    let omp = if fs::symlink_metadata(&omp).ok()?.is_symlink() {
        // Only the home folder's `.omp` may be a link, to a real folder.
        let real = fs::canonicalize(&omp).ok()?;
        let at_home = fs::canonicalize(home).is_ok_and(|h| h == ws);
        (at_home && fs::symlink_metadata(&real).is_ok_and(|m| m.is_dir())).then_some(real)?
    } else {
        real_dir(&ws, ".omp")?
    };
    let loops = real_dir(&omp, "loops")?;
    match on {
        Shelf::Active => Some(loops),
        Shelf::Archived => real_dir(&loops, "archived"),
    }
}

/// A folder `name` in `parent` that is no link.
fn real_dir(parent: &Path, name: &str) -> Option<PathBuf> {
    let dir = parent.join(name);
    fs::symlink_metadata(&dir).ok()?.is_dir().then_some(dir)
}

/// The text and `mtimeMs` of a plain file `name` in `dir`, opened without following a link; `None` past the cap.
fn read_in(dir: &Path, name: &str) -> Option<(String, f64)> {
    // `join(dir, name)` as text: `Path::join` would let a name such as `C:x` on Windows replace `dir`.
    let mut path = dir.as_os_str().to_owned();
    path.push(MAIN_SEPARATOR_STR);
    path.push(name);
    let mut file = open_plain(Path::new(&path))?;
    let meta = file.metadata().ok()?;
    if meta.len() > READ_CAP {
        return None;
    }
    let mut bytes = Vec::new();
    file.by_ref().take(READ_CAP).read_to_end(&mut bytes).ok()?;
    Some((
        String::from_utf8_lossy(&bytes).into_owned(),
        mtime_ms(&meta),
    ))
}

/// Opens a regular file to read; never a link, and a FIFO without waiting for a writer.
#[cfg(unix)]
fn open_plain(path: &Path) -> Option<File> {
    use std::os::unix::fs::OpenOptionsExt as _;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(
            (rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK)
                .bits()
                .cast_signed(),
        )
        .open(path)
        .ok()?;
    file.metadata().is_ok_and(|m| m.is_file()).then_some(file)
}

/// Opens a regular file to read; never a link or junction, which is opened as itself and then refused.
#[cfg(windows)]
fn open_plain(path: &Path) -> Option<File> {
    use std::os::windows::fs::OpenOptionsExt as _;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .ok()?;
    file.metadata()
        .is_ok_and(|m| m.is_file() && !m.is_symlink())
        .then_some(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rel_names_a_file_directly_on_a_shelf() {
        assert_eq!(
            parse_rel(".omp/loops/a.report.md"),
            Some((Shelf::Active, "a.report.md"))
        );
        assert_eq!(
            parse_rel(".omp\\loops\\archived\\a.md"),
            Some((Shelf::Archived, "a.md"))
        );
        assert_eq!(parse_rel(".omp//loops///a"), Some((Shelf::Active, "a")));
        assert_eq!(
            parse_rel(".omp/loops/archived"),
            Some((Shelf::Active, "archived"))
        );
        assert_eq!(parse_rel(".omp/loops/x/a"), None);
        assert_eq!(parse_rel(".omp/loops/.."), None);
        assert_eq!(parse_rel(".omp/loops/"), None);
        assert_eq!(parse_rel("/.omp/loops/a"), None);
        assert_eq!(parse_rel(""), None);
    }

    #[cfg(windows)]
    #[test]
    fn a_name_with_a_drive_stays_in_the_loops_folder() {
        let dir = std::env::temp_dir().join(format!("lucid-goal-drive-{}", std::process::id()));
        let loops = dir.join(".omp").join("loops");
        fs::create_dir_all(&loops).expect("folders");
        let cwd = std::env::current_dir().expect("cwd");
        fs::write(cwd.join("drive-probe.report.md"), "outside").expect("probe");
        let read = read_goal_report(&dir, &dir, ".omp/loops/C:drive-probe.report.md");
        let _ = fs::remove_file(cwd.join("drive-probe.report.md"));
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(read, None);
    }

    #[test]
    fn the_loop_id_ends_at_the_first_dash() {
        assert_eq!(loop_id("aaa-first.report.md"), "aaa");
        assert_eq!(loop_id("q-r-s.report.md"), "q");
        assert_eq!(loop_id("eee.report.md"), "eee.report.md");
        assert_eq!(loop_id("a-b\nc-d"), "a-b\nc");
    }
}
