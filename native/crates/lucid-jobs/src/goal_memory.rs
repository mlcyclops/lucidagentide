// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/goal_memory.ts` (ADR-0046, ADR-0054, ADR-0055, ADR-0112, ADR-0117): the loop's
//! files under `<workspace>/.omp/loops/`: its memory, After-Action and Pre-Flight reports, the run
//! log, and resume.
//!
//! Every path is confined to that folder, and links are refused. Every read is of a regular file of
//! bounded size; writes replace a file through a temp file and a rename, or append to it.

use crate::goal_verdict::GoalVerdict;
use crate::js;
use crate::loop_runlog::{LoopRunRecord, parse_run_log, run_record_line};
use crate::report_store::{
    Shelf, create_parent, epoch_ms, open_no_link, read_bounded, refuse_links, rename_new, slug,
};
use lucid_base::atomic_file::write_atomic;
use lucid_base::path_guard::path_within;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// How much of the run log is read, from its end: the newest runs.
pub const MAX_RUN_LOG_BYTES: u64 = 8 * 1024 * 1024;

const RUN_LOG: &str = "run-log.jsonl";
const REPORT: &str = ".report.md";
const SLUG_BYTES: usize = 40;
const SUMMARY_UNITS: usize = 1200;
const TITLE_UNITS: usize = 120;

/// A started loop memory file. `Debug` leaves out both paths: the file name holds the goal.
#[derive(Clone, PartialEq, Eq)]
pub struct GoalMemory {
    /// The file.
    pub path: PathBuf,
    /// The same file relative to the workspace.
    pub rel: String,
}

impl fmt::Debug for GoalMemory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GoalMemory").finish_non_exhaustive()
    }
}

/// The goal and outcome badge of a report. `Debug` leaves out the goal.
#[derive(Clone, PartialEq, Eq)]
pub struct ReportSummary {
    /// The goal title, `loop` without one.
    pub goal: String,
    /// The outcome badge, or `""`.
    pub outcome: String,
}

impl fmt::Debug for ReportSummary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReportSummary")
            .field("outcome", &self.outcome)
            .finish_non_exhaustive()
    }
}

/// One saved After-Action Report. `Debug` leaves out the goal.
#[derive(Clone, PartialEq)]
pub struct PastReport {
    /// Path relative to the workspace, the handle for the other calls.
    pub rel: String,
    /// The loop id.
    pub id: String,
    /// The goal title.
    pub goal: String,
    /// The outcome badge.
    pub outcome: String,
    /// Modification time, epoch ms.
    pub updated_at_ms: f64,
}

impl fmt::Debug for PastReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PastReport")
            .field("id", &self.id)
            .field("outcome", &self.outcome)
            .field("updated_at_ms", &self.updated_at_ms)
            .finish_non_exhaustive()
    }
}

/// What a memory file says. `Debug` leaves out the goal, commands and result.
#[derive(Clone, PartialEq, Eq)]
pub struct ParsedGoalMemory {
    /// The goal.
    pub goal: String,
    /// The stop condition.
    pub condition: String,
    /// The verification command.
    pub command: Option<String>,
    /// Iterations recorded.
    pub iterations: usize,
    /// The result says the goal was met, so there is nothing to resume.
    pub succeeded: bool,
    /// The Result section.
    pub result: Option<String>,
}

impl fmt::Debug for ParsedGoalMemory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ParsedGoalMemory")
            .field("iterations", &self.iterations)
            .field("succeeded", &self.succeeded)
            .finish_non_exhaustive()
    }
}

/// A stopped loop. `Debug` leaves out the goal and commands.
#[derive(Clone, PartialEq)]
pub struct ResumableLoop {
    /// Path relative to the workspace.
    pub rel: String,
    /// The goal.
    pub goal: String,
    /// The stop condition.
    pub condition: String,
    /// The verification command.
    pub command: Option<String>,
    /// Iterations recorded.
    pub iterations: usize,
    /// Modification time, epoch ms.
    pub updated_at_ms: f64,
}

impl fmt::Debug for ResumableLoop {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResumableLoop")
            .field("iterations", &self.iterations)
            .field("updated_at_ms", &self.updated_at_ms)
            .finish_non_exhaustive()
    }
}

/// The loop files of one workspace.
#[derive(Clone, Debug)]
pub struct GoalStore {
    workspace: PathBuf,
}

fn refused() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "path escapes the loops folder")
}

impl GoalStore {
    /// The store of `workspace`; a relative path is taken from the current folder, now.
    pub fn new(workspace: &Path) -> Self {
        let given = if workspace.as_os_str().is_empty() {
            Path::new(".")
        } else {
            workspace
        };
        Self {
            workspace: std::path::absolute(given).unwrap_or_else(|_| given.to_path_buf()),
        }
    }

    /// The workspace and its loops folder as text; a non-UTF-8 workspace refuses everything.
    fn roots(&self) -> io::Result<(&str, String)> {
        let workspace = self.workspace.to_str().ok_or_else(refused)?;
        let root = self.workspace.join(".omp").join("loops");
        let root = root.to_str().ok_or_else(refused)?;
        Ok((workspace, path_within(root, root).ok_or_else(refused)?))
    }

    fn dir(&self, which: Shelf) -> io::Result<PathBuf> {
        let root = PathBuf::from(self.roots()?.1);
        Ok(match which {
            Shelf::Active => root,
            Shelf::Archived => root.join("archived"),
        })
    }

    /// `rel`, relative to the workspace, refused unless it stays in the loops folder through
    /// folders that are not links. A string join, as Node's `join`: an absolute `rel` stays inside
    /// the workspace.
    fn confined(&self, rel: &str) -> io::Result<PathBuf> {
        let (workspace, root) = self.roots()?;
        let target = path_within(&root, &format!("{workspace}/{rel}"))
            .map(PathBuf::from)
            .ok_or_else(refused)?;
        no_links(&root, &target)?;
        Ok(target)
    }

    /// [`Self::confined`], and a report: the archive calls touch nothing else.
    fn report(&self, rel: &str) -> io::Result<PathBuf> {
        let target = self.confined(rel)?;
        if target.to_str().is_some_and(|p| p.ends_with(REPORT)) {
            Ok(target)
        } else {
            Err(refused())
        }
    }

    /// A file named under `dir`, with its path relative to the workspace.
    fn named(&self, dir: &Path, file: &str) -> io::Result<(PathBuf, String)> {
        let root = self.roots()?.1;
        let target = dir
            .to_str()
            .and_then(|dir| path_within(&root, &format!("{dir}/{file}")))
            .map(PathBuf::from)
            .ok_or_else(refused)?;
        no_links(&root, &target)?;
        let under = target.strip_prefix(&root).map_err(|_| refused())?;
        let rel = Path::new(".omp").join("loops").join(under);
        let rel = rel.to_str().ok_or_else(refused)?.to_owned();
        Ok((target, rel))
    }

    /// Replace `<id>-<slug of goal><suffix>` and return its relative path.
    fn write_named(
        &self,
        id: &str,
        goal: &str,
        suffix: &str,
        text: &str,
    ) -> io::Result<(PathBuf, String)> {
        let file = format!("{id}-{}{suffix}", slug(goal, SLUG_BYTES, "goal"));
        let (target, rel) = self.named(&self.dir(Shelf::Active)?, &file)?;
        create_parent(&target)?;
        write_atomic(&target, text.as_bytes())?;
        Ok((target, rel))
    }

    /// Create the memory file of a loop and write its header. The caller mints `id`; the loop runs
    /// without a memory when this fails.
    ///
    /// # Errors
    ///
    /// `id` escapes the folder, or the file cannot be written.
    pub fn start_memory(
        &self,
        id: &str,
        goal: &str,
        condition: &str,
        command: Option<&str>,
    ) -> io::Result<GoalMemory> {
        let verify = command
            .filter(|c| !c.is_empty())
            .map_or_else(String::new, |c| format!("- verify: `{c}`\n"));
        let head = format!(
            "# Goal loop: {goal}\n\n- condition: {condition}\n{verify}- status: running\n\n"
        );
        let (path, rel) = self.write_named(id, goal, ".md", &head)?;
        Ok(GoalMemory { path, rel })
    }

    /// Write the After-Action Report next to the memory file and return its relative path.
    ///
    /// # Errors
    ///
    /// `id` escapes the folder, or the file cannot be written.
    pub fn save_report(&self, id: &str, goal: &str, markdown: &str) -> io::Result<String> {
        self.write_named(id, goal, REPORT, markdown)
            .map(|(_, rel)| rel)
    }

    /// Write a Pre-Flight Audit's Loop Design report and return its relative path.
    ///
    /// # Errors
    ///
    /// `id` escapes the folder, or the file cannot be written.
    pub fn save_preflight_report(
        &self,
        id: &str,
        goal: &str,
        markdown: &str,
    ) -> io::Result<String> {
        self.write_named(id, goal, ".preflight.md", markdown)
            .map(|(_, rel)| rel)
    }

    /// What `parse` makes of each file of `which` ending in `suffix`, by name, from its name,
    /// relative path, text and modification time. One text is held at a time. A missing folder or
    /// an unreadable file is left out.
    fn read_each<T>(
        &self,
        which: Shelf,
        suffix: &str,
        parse: impl Fn(&str, String, &str, SystemTime) -> Option<T>,
    ) -> Vec<T> {
        let Ok(dir) = self.dir(which) else {
            return Vec::new();
        };
        let Ok(entries) = fs::read_dir(&dir) else {
            return Vec::new();
        };
        let mut names: Vec<String> = entries
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter(|n| n.ends_with(suffix))
            .collect();
        names.sort_unstable();
        names
            .into_iter()
            .filter_map(|name| {
                let (target, rel) = self.named(&dir, &name).ok()?;
                let (text, modified) = read_bounded(&target).ok()?;
                parse(&name, rel, &text, modified)
            })
            .collect()
    }

    /// Up to `limit` After-Action Reports of `which`, newest first (the TS default is 50).
    pub fn list_reports(&self, limit: usize, which: Shelf) -> Vec<PastReport> {
        let mut out = self.read_each(which, REPORT, |name, rel, markdown, modified| {
            let ReportSummary { goal, outcome } = summarize_report(markdown);
            Some(PastReport {
                rel,
                id: name.split_once('-').map_or(name, |(id, _)| id).to_owned(),
                goal,
                outcome,
                updated_at_ms: epoch_ms(modified),
            })
        });
        out.sort_by(|a, b| b.updated_at_ms.total_cmp(&a.updated_at_ms));
        out.truncate(limit);
        out
    }

    /// The markdown of a report, active or archived.
    ///
    /// # Errors
    ///
    /// `rel` escapes the loops folder, or names no regular file of bounded size.
    pub fn read_report(&self, rel: &str) -> io::Result<String> {
        read_bounded(&self.confined(rel)?).map(|(markdown, _)| markdown)
    }

    fn move_report(&self, rel: &str, to: Shelf) -> io::Result<()> {
        let src = self.report(rel)?;
        let name = rel
            .trim_end_matches(['\\', '/'])
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or_default();
        let dir = self.dir(to)?;
        let (dst, _) = self.named(&dir, name)?;
        fs::create_dir_all(&dir)?;
        rename_new(&src, &dst)
    }

    /// Soft delete: move a report to the archive.
    ///
    /// # Errors
    ///
    /// `rel` is no report in the loops folder, the archive has that name, or the move fails.
    pub fn archive_report(&self, rel: &str) -> io::Result<()> {
        self.move_report(rel, Shelf::Archived)
    }

    /// Move an archived report back.
    ///
    /// # Errors
    ///
    /// `rel` is no report in the loops folder, an active report has that name, or the move fails.
    pub fn restore_report(&self, rel: &str) -> io::Result<()> {
        self.move_report(rel, Shelf::Active)
    }

    /// Delete an archived report for good. An active report is never touched.
    ///
    /// # Errors
    ///
    /// `rel` does not name a report inside the archive, or the removal fails.
    pub fn delete_report(&self, rel: &str) -> io::Result<()> {
        let parts: Vec<&str> = rel.split(['\\', '/']).collect();
        let spelled = parts
            .get(1..parts.len().saturating_sub(1))
            .is_some_and(|inner| inner.contains(&"archived"));
        let target = self.report(rel)?;
        // The spelled segment is the TS guard; `archived/../x` passes it, so the resolved path
        // must be inside the archive too.
        if !spelled || !target.starts_with(self.dir(Shelf::Archived)?) {
            return Err(refused());
        }
        fs::remove_file(target)
    }

    /// Append one finished loop to the run log.
    ///
    /// # Errors
    ///
    /// The log is not a regular file or cannot be written.
    pub fn append_run_log(&self, record: &LoopRunRecord) -> io::Result<()> {
        let (target, _) = self.named(&self.dir(Shelf::Active)?, RUN_LOG)?;
        create_parent(&target)?;
        append(&target, &format!("{}\n", run_record_line(record)))
    }

    /// The run log, most recent first; empty when it is missing or unreadable.
    pub fn read_run_log(&self) -> Vec<LoopRunRecord> {
        let text = self
            .dir(Shelf::Active)
            .and_then(|dir| read_tail(&self.named(&dir, RUN_LOG)?.0));
        let mut records = text.map_or_else(|_| Vec::new(), |t| parse_run_log(&t));
        records.sort_by(|a, b| b.ts.total_cmp(&a.ts));
        records
    }

    /// The loops that did not meet their condition, most recent first.
    pub fn list_resumable(&self) -> Vec<ResumableLoop> {
        let mut out = self.read_each(Shelf::Active, ".md", |_, rel, text, modified| {
            let parsed = parse_goal_memory(text).filter(|p| !p.succeeded)?;
            Some(ResumableLoop {
                rel,
                goal: parsed.goal,
                condition: parsed.condition,
                command: parsed.command,
                iterations: parsed.iterations,
                updated_at_ms: epoch_ms(modified),
            })
        });
        out.sort_by(|a, b| b.updated_at_ms.total_cmp(&a.updated_at_ms));
        out
    }

    /// Mark a memory file resumed and return it with its earlier content, for the maker's prompt.
    ///
    /// # Errors
    ///
    /// `rel` escapes the loops folder, names no regular file of bounded size, or cannot be written.
    pub fn resume(&self, rel: &str) -> io::Result<(GoalMemory, String)> {
        let path = self.confined(rel)?;
        let (prior, _) = read_bounded(&path)?;
        append(&path, "\n## Resumed\n\n")?;
        Ok((
            GoalMemory {
                path,
                rel: rel.to_owned(),
            },
            prior,
        ))
    }
}

/// Nothing from `.omp` down to the folder of `target` may be a link: the workspace is above it.
fn no_links(root: &str, target: &Path) -> io::Result<()> {
    let workspace = Path::new(root).ancestors().nth(2).ok_or_else(refused)?;
    refuse_links(workspace, target.parent().ok_or_else(refused)?)
}

fn regular(file: &File) -> io::Result<u64> {
    let meta = file.metadata()?;
    if meta.is_file() {
        Ok(meta.len())
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "not a regular file",
        ))
    }
}

/// Append to a regular file, creating it user-only.
fn append(path: &Path, text: &str) -> io::Result<()> {
    let mut options = OpenOptions::new();
    options.append(true).create(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = open_no_link(&mut options, path)?;
    regular(&file)?;
    file.write_all(text.as_bytes())
}

/// The last [`MAX_RUN_LOG_BYTES`] of a regular file as lossy UTF-8, without a cut first line.
fn read_tail(path: &Path) -> io::Result<String> {
    let mut file = open_no_link(OpenOptions::new().read(true), path)?;
    let len = regular(&file)?;
    // One byte before the window says whether the window starts on a line.
    let start = len.checked_sub(MAX_RUN_LOG_BYTES + 1);
    if let Some(start) = start {
        file.seek(SeekFrom::Start(start))?;
    }
    let mut bytes = Vec::new();
    file.take(MAX_RUN_LOG_BYTES + 1).read_to_end(&mut bytes)?;
    if start.is_some() {
        let cut = bytes
            .iter()
            .position(|&b| b == b'\n')
            .map_or(bytes.len(), |i| i + 1);
        bytes.drain(..cut);
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Append one iteration: the maker's summary (at most 1200 UTF-16 units) and the checker's verdict.
/// Best effort; no memory is a no-op.
pub fn append_goal_iteration(
    memory: Option<&GoalMemory>,
    n: u32,
    summary: &str,
    verdict: &GoalVerdict,
) {
    let Some(memory) = memory else {
        return;
    };
    let summary = if summary.is_empty() {
        "(no summary)"
    } else {
        summary
    };
    let body = format!(
        "## Iteration {n}\n{}\n\n**checker:** {} · {}\n\n",
        js::head(js::trim(summary), SUMMARY_UNITS),
        if verdict.done {
            "condition met"
        } else {
            "not yet"
        },
        verdict.reason
    );
    // The memory is a convenience: a failed write never stops the loop.
    let _ = append(&memory.path, &body);
}

/// Record the loop's final outcome. Best effort; no memory is a no-op.
pub fn finish_goal_memory(memory: Option<&GoalMemory>, result: &str) {
    if let Some(memory) = memory {
        // As above: best effort.
        let _ = append(&memory.path, &format!("## Result\n{result}\n"));
    }
}

/// Whether a regex needs whitespace between a line's mark and its label.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Gap {
    /// `\s*`.
    Any,
    /// `\s+`.
    Required,
}

/// For each line matching `/^<mark>\s*<label>/m` (or `\s+`), the text after the label.
fn after_label<'a>(
    text: &'a str,
    mark: char,
    gap: Gap,
    label: &'a str,
) -> impl Iterator<Item = &'a str> {
    js::line_starts(text).filter_map(move |start| {
        let rest = text.get(start..)?.strip_prefix(mark)?;
        let after = rest.trim_start_matches(js::is_ws);
        if gap == Gap::Required && after.len() == rest.len() {
            return None;
        }
        after.strip_prefix(label)
    })
}

/// `\s*(.+)$` with the `m` flag, trimmed: the next non-blank line, or `""` for blanks only.
fn line_capture(rest: &str) -> Option<&str> {
    let after = rest.trim_start_matches(js::is_ws);
    if !after.is_empty() {
        return after.split(js::is_line_end).next().map(js::trim);
    }
    rest.chars().any(|c| !js::is_line_end(c)).then_some("")
}

fn title<'a>(text: &'a str, label: &'a str) -> Option<&'a str> {
    after_label(text, '#', Gap::Required, label).find_map(line_capture)
}

/// The first `**<badge> ...**` of a report.
fn outcome_badge(markdown: &str) -> Option<&str> {
    markdown.char_indices().find_map(|(i, _)| {
        let inner = markdown.get(i..)?.strip_prefix("**")?;
        let body = ["✅", "⏹️", "🛑", "❗"]
            .iter()
            .find_map(|badge| inner.strip_prefix(badge))?;
        let end = body.find('*').filter(|&end| end > 0)?;
        body.get(end..)?.starts_with("**").then_some(())?;
        inner.get(..inner.len() - body.len() + end).map(js::trim)
    })
}

/// The goal title and outcome badge of a report.
pub fn summarize_report(markdown: &str) -> ReportSummary {
    ReportSummary {
        goal: js::head(
            title(markdown, "After-Action Report:").unwrap_or("loop"),
            TITLE_UNITS,
        )
        .to_owned(),
        outcome: outcome_badge(markdown).unwrap_or_default().to_owned(),
    }
}

/// `/##\s+Result\s*\n([\s\S]*?)\s*$/`, trimmed.
fn result_section(content: &str) -> Option<&str> {
    content.char_indices().find_map(|(i, _)| {
        let rest = content.get(i..)?.strip_prefix("##")?;
        let after = rest.trim_start_matches(js::is_ws);
        if after.len() == rest.len() {
            return None;
        }
        let tail = after.strip_prefix("Result")?;
        let body = tail.trim_start_matches(js::is_ws);
        tail.get(..tail.len() - body.len())?
            .contains('\n')
            .then(|| js::trim(body))
    })
}

/// `/\bgoal met\b/i` with ASCII word boundaries.
fn says_goal_met(result: &str) -> bool {
    let lower = result.to_ascii_lowercase();
    let word = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
    lower.match_indices("goal met").any(|(i, found)| {
        !word(lower.get(..i).and_then(|s| s.chars().next_back()))
            && !word(lower.get(i + found.len()..).and_then(|s| s.chars().next()))
    })
}

/// The parameters and progress of a memory file, or `None` when it is not one.
pub fn parse_goal_memory(content: &str) -> Option<ParsedGoalMemory> {
    let goal = title(content, "Goal loop:").filter(|g| !g.is_empty())?;
    let condition = after_label(content, '-', Gap::Any, "condition:")
        .find_map(line_capture)
        .unwrap_or_default();
    let command = after_label(content, '-', Gap::Any, "verify:").find_map(|rest| {
        let quoted = rest.trim_start_matches(js::is_ws).strip_prefix('`')?;
        let (command, _) = quoted.split_once('`').filter(|(c, _)| !c.is_empty())?;
        Some(js::trim(command).to_owned())
    });
    let iterations = js::line_starts(content)
        .filter(|&start| {
            content
                .get(start..)
                .and_then(|line| line.strip_prefix("##"))
                .and_then(|rest| {
                    let word = rest.trim_start_matches(js::is_ws);
                    let number = word.strip_prefix("Iteration")?;
                    let digits = number.trim_start_matches(js::is_ws);
                    let spaced = word.len() < rest.len() && digits.len() < number.len();
                    (spaced && digits.starts_with(|c: char| c.is_ascii_digit())).then_some(())
                })
                .is_some()
        })
        .count();
    let result = result_section(content);
    Some(ParsedGoalMemory {
        goal: goal.to_owned(),
        condition: condition.to_owned(),
        command,
        iterations,
        succeeded: result.is_some_and(says_goal_met),
        result: result.map(str::to_owned),
    })
}
