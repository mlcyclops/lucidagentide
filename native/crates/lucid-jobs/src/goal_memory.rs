// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/goal_memory.ts` (ADR-0046, ADR-0054, ADR-0055, ADR-0112, ADR-0117, ADR-0845): the loop's
//! files under `<workspace>/.omp/loops/`: its memory, After-Action and Pre-Flight reports, the run
//! log, and resume.
//!
//! Every file is a plain one directly in the real `.omp/loops` folder or its `archived` shelf, reached through
//! `PlainDir`. The workspace path itself may hold links, and a linked `~/.omp` is allowed when the workspace is the
//! home folder ([`GoalStore::with_home`]).

use crate::goal_verdict::GoalVerdict;
use crate::js;
use crate::loop_runlog::{LoopRunRecord, parse_run_log, run_record_line};
use crate::plain_dir::{
    Links, Lock, Missing, PlainDir, READ_CAP, is_file_name, read_whole, refused, text,
};
use crate::report_store::{Shelf, epoch_ms, slug};
use std::fmt;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// How much of the run log is read, from its end: the newest runs.
pub const MAX_RUN_LOG_BYTES: u64 = READ_CAP;

const RUN_LOG: &str = "run-log.jsonl";
const REPORT: &str = ".report.md";
const PREFLIGHT: &str = ".preflight.md";
const SLUG_BYTES: usize = 40;
const SUMMARY_UNITS: usize = 1200;
const TITLE_UNITS: usize = 120;
/// How long a report with a name on both shelves must be left alone before its move counts as stopped. A store that
/// moves with link and unlink has both names for well under a second.
const STOPPED_MOVE: Duration = Duration::from_secs(60);

/// A started loop memory file. `Debug` leaves out both paths: the file name holds the goal.
#[derive(Clone, PartialEq, Eq)]
pub struct GoalMemory {
    /// The file.
    pub path: PathBuf,
    /// The same file relative to the workspace.
    pub rel: String,
    store: GoalStore,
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
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GoalStore {
    workspace: PathBuf,
    home: Option<PathBuf>,
}

/// Splits `.omp/loops/<name>` or `.omp/loops/archived/<name>`; nothing else names a loop file.
fn parse_rel(rel: &str) -> io::Result<(Shelf, &str)> {
    let slash = ['\\', '/'];
    if rel.ends_with(slash) {
        return Err(refused("not a loop file"));
    }
    // A run of separators is one; a leading one leaves an empty first part.
    let mut parts = rel
        .split(slash)
        .enumerate()
        .filter(|(i, part)| *i == 0 || !part.is_empty())
        .map(|(_, part)| part);
    let found = match (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    ) {
        (Some(".omp"), Some("loops"), Some(name), None, None) => (Shelf::Active, name),
        (Some(".omp"), Some("loops"), Some("archived"), Some(name), None) => {
            (Shelf::Archived, name)
        }
        _ => return Err(refused("not a loop file")),
    };
    if is_file_name(found.1) {
        Ok(found)
    } else {
        Err(refused("not a loop file"))
    }
}

fn rel_of(which: Shelf, name: &str) -> String {
    let mut rel = Path::new(".omp").join("loops");
    if which == Shelf::Archived {
        rel.push("archived");
    }
    rel.push(name);
    rel.to_string_lossy().into_owned()
}

/// A goal memory file name: `*.md`, not a report or a preflight.
fn is_memory_name(name: &str) -> bool {
    name.strip_suffix(".md").is_some() && !name.ends_with(REPORT) && !name.ends_with(PREFLIGHT)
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
            home: None,
        }
    }

    /// The user's home folder (on Windows, `USERPROFILE`): a workspace that is this folder may have a linked `.omp`.
    #[must_use]
    pub fn with_home(mut self, home: &Path) -> Self {
        self.home = Some(home.to_path_buf());
        self
    }

    /// The real loops folder or its archive.
    fn dir(&self, which: Shelf, missing: Missing) -> io::Result<PlainDir> {
        let workspace = PlainDir::root(&self.workspace)?;
        let home = self.home.as_ref().and_then(|h| h.canonicalize().ok());
        let links = if home.is_some_and(|h| h == workspace.path()) {
            Links::Follow
        } else {
            Links::Refuse
        };
        let loops =
            workspace
                .child(".omp", missing, links)?
                .child("loops", missing, Links::Refuse)?;
        match which {
            Shelf::Active => Ok(loops),
            Shelf::Archived => loops.child("archived", missing, Links::Refuse),
        }
    }

    /// Write `<id>-<slug of goal><suffix>` whole and return its path and relative path.
    fn write_named(
        &self,
        id: &str,
        goal: &str,
        suffix: &str,
        markdown: &str,
    ) -> io::Result<(PathBuf, String)> {
        let name = format!("{id}-{}{suffix}", slug(goal, SLUG_BYTES, "goal"));
        if !is_file_name(&name) {
            return Err(refused("not a loop file"));
        }
        let dir = self.dir(Shelf::Active, Missing::Create)?;
        // A report may be on its way to the other shelf.
        let _lock = (suffix == REPORT).then(|| dir.lock());
        dir.write(&name, markdown.as_bytes())?;
        Ok((dir.join(&name), rel_of(Shelf::Active, &name)))
    }

    /// Create the memory file of a loop and write its header. The caller mints `id`; the loop runs
    /// without a memory when this fails.
    ///
    /// # Errors
    ///
    /// `id` is not part of one file name, or the file cannot be written.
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
        Ok(GoalMemory {
            path,
            rel,
            store: self.clone(),
        })
    }

    /// Write the After-Action Report next to the memory file and return its relative path.
    ///
    /// # Errors
    ///
    /// `id` is not part of one file name, or the file cannot be written.
    pub fn save_report(&self, id: &str, goal: &str, markdown: &str) -> io::Result<String> {
        self.write_named(id, goal, REPORT, markdown)
            .map(|(_, rel)| rel)
    }

    /// Write a Pre-Flight Audit's Loop Design report and return its relative path.
    ///
    /// # Errors
    ///
    /// `id` is not part of one file name, or the file cannot be written.
    pub fn save_preflight_report(
        &self,
        id: &str,
        goal: &str,
        markdown: &str,
    ) -> io::Result<String> {
        self.write_named(id, goal, PREFLIGHT, markdown)
            .map(|(_, rel)| rel)
    }

    /// What `parse` makes of each file of `which` that `wanted` picks, by name, from its name, text and modification
    /// time. One text is held at a time. A missing folder or an unreadable file is left out.
    fn read_each<T>(
        &self,
        which: Shelf,
        wanted: impl Fn(&str) -> bool,
        parse: impl Fn(&str, &str, SystemTime) -> Option<T>,
    ) -> Vec<T> {
        let Ok(dir) = self.dir(which, Missing::Fail) else {
            return Vec::new();
        };
        let mut names = dir.names().unwrap_or_default();
        names.retain(|name| wanted(name));
        names.sort_unstable();
        names
            .into_iter()
            .filter_map(|name| {
                let (text, modified) = dir.read(&name).ok()?;
                parse(&name, &text, modified)
            })
            .collect()
    }

    /// Up to `limit` After-Action Reports of `which`, newest first (the TS default is 50).
    ///
    /// A report with a name on both shelves is on its way between them and is listed in the archive only. Listing
    /// changes no file.
    pub fn list_reports(&self, limit: usize, which: Shelf) -> Vec<PastReport> {
        let shelves = (which == Shelf::Active)
            .then(|| {
                let active = self.dir(Shelf::Active, Missing::Fail).ok()?;
                let archived = active.child("archived", Missing::Fail, Links::Refuse);
                Some((active, archived.ok()?))
            })
            .flatten();
        let is_report = |name: &str| {
            name.ends_with(REPORT)
                && !shelves
                    .as_ref()
                    .is_some_and(|(active, archived)| active.shares(name, archived))
        };
        let mut out = self.read_each(which, is_report, |name, markdown, modified| {
            let ReportSummary { goal, outcome } = summarize_report(markdown);
            Some(PastReport {
                rel: rel_of(which, name),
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

    /// The markdown of a file on either shelf.
    ///
    /// # Errors
    ///
    /// `rel` names no plain file of bounded size directly on a shelf.
    pub fn read_report(&self, rel: &str) -> io::Result<String> {
        let (which, name) = parse_rel(rel)?;
        Ok(self.dir(which, Missing::Fail)?.read(name)?.0)
    }

    /// The name of the report `rel` on the shelf `which`.
    fn report_on(rel: &str, which: Shelf) -> io::Result<&str> {
        match parse_rel(rel)? {
            (shelf, name) if shelf == which && name.ends_with(REPORT) => Ok(name),
            _ => Err(refused("not a report on that shelf")),
        }
    }

    /// Runs `act` on the report `rel` of the shelf `which` with the active folder, the archive and their lock. A move
    /// of it that stopped at least `quiet` ago is finished first.
    fn change(
        &self,
        rel: &str,
        which: Shelf,
        quiet: Duration,
        act: impl FnOnce(&str, &PlainDir, &PlainDir, &Lock) -> io::Result<()>,
    ) -> io::Result<()> {
        let name = Self::report_on(rel, which)?;
        let missing = match which {
            Shelf::Active => Missing::Create,
            Shelf::Archived => Missing::Fail,
        };
        let active = self.dir(Shelf::Active, Missing::Fail)?;
        let archived = active.child("archived", missing, Links::Refuse)?;
        let lock = active.lock();
        if active.finish_move(name, &archived, &lock, quiet)? && which == Shelf::Active {
            return Ok(()); // finishing it archived the report
        }
        act(name, &active, &archived, &lock)
    }

    /// Soft delete: move a report to the archive.
    ///
    /// # Errors
    ///
    /// `rel` is no active report, the archive has that name, or the move fails.
    pub fn archive_report(&self, rel: &str) -> io::Result<()> {
        self.change(rel, Shelf::Active, STOPPED_MOVE, archive)
    }

    /// Move an archived report back.
    ///
    /// # Errors
    ///
    /// `rel` is no archived report, an active report has that name, or the move fails.
    pub fn restore_report(&self, rel: &str) -> io::Result<()> {
        self.change(rel, Shelf::Archived, STOPPED_MOVE, restore)
    }

    /// Delete an archived report for good. An active report is never touched.
    ///
    /// # Errors
    ///
    /// `rel` is no archived report, it is being moved, or the removal fails.
    pub fn delete_report(&self, rel: &str) -> io::Result<()> {
        self.change(rel, Shelf::Archived, STOPPED_MOVE, delete)
    }

    /// Append one finished loop to the run log.
    ///
    /// # Errors
    ///
    /// The log is not a plain file or cannot be written.
    pub fn append_run_log(&self, record: &LoopRunRecord) -> io::Result<()> {
        self.dir(Shelf::Active, Missing::Create)?.append(
            RUN_LOG,
            &format!("{}\n", run_record_line(record)),
            Missing::Create,
        )
    }

    /// The run log, most recent first; empty when it is missing or unreadable.
    pub fn read_run_log(&self) -> Vec<LoopRunRecord> {
        let text = self
            .dir(Shelf::Active, Missing::Fail)
            .and_then(|dir| dir.read_tail(RUN_LOG));
        let mut records = text.map_or_else(|_| Vec::new(), |t| parse_run_log(&t));
        records.sort_by(|a, b| b.ts.total_cmp(&a.ts));
        records
    }

    /// The loops that did not meet their condition, most recent first.
    pub fn list_resumable(&self) -> Vec<ResumableLoop> {
        let mut out = self.read_each(Shelf::Active, is_memory_name, |name, text, modified| {
            let parsed = parse_goal_memory(text).filter(|p| !p.succeeded)?;
            Some(ResumableLoop {
                rel: rel_of(Shelf::Active, name),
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
    /// `rel` names no goal memory of bounded size directly in the loops folder, or it cannot be written.
    pub fn resume(&self, rel: &str) -> io::Result<(GoalMemory, String)> {
        let name = match parse_rel(rel)? {
            (Shelf::Active, name) if is_memory_name(name) => name,
            _ => return Err(refused("not a goal memory")),
        };
        let dir = self.dir(Shelf::Active, Missing::Fail)?;
        // One handle: read, then append.
        let mut file = dir.open_append(name)?;
        let prior = text(read_whole(&mut file)?);
        if parse_goal_memory(&prior).is_none() {
            return Err(refused("not a goal memory"));
        }
        file.write_all(b"\n## Resumed\n\n")?;
        let memory = GoalMemory {
            path: dir.join(name),
            rel: rel.to_owned(),
            store: self.clone(),
        };
        Ok((memory, prior))
    }
}

fn archive(name: &str, active: &PlainDir, archived: &PlainDir, lock: &Lock) -> io::Result<()> {
    active.move_to(name, archived, lock)
}

fn restore(name: &str, active: &PlainDir, archived: &PlainDir, lock: &Lock) -> io::Result<()> {
    archived.move_to(name, active, lock)
}

fn delete(name: &str, _: &PlainDir, archived: &PlainDir, _: &Lock) -> io::Result<()> {
    archived.delete(name)
}

impl GoalMemory {
    /// Append while the loops folder is still the one the file was made in. Best effort: a failed write never stops
    /// the loop.
    fn append(&self, text: &str) {
        let (Some(folder), Some(name)) = (
            self.path.parent(),
            self.path.file_name().and_then(|n| n.to_str()),
        ) else {
            return;
        };
        if let Ok(dir) = self.store.dir(Shelf::Active, Missing::Fail)
            && dir.path() == folder
        {
            let _ = dir.append(name, text, Missing::Fail);
        }
    }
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
    memory.append(&body);
}

/// Record the loop's final outcome. Best effort; no memory is a no-op.
pub fn finish_goal_memory(memory: Option<&GoalMemory>, result: &str) {
    if let Some(memory) = memory {
        memory.append(&format!("## Result\n{result}\n"));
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

#[cfg(test)]
mod tests {
    use super::{GoalStore, archive, delete, restore};
    use crate::report_store::Shelf;
    use std::fs;
    use std::time::Duration;

    #[test]
    fn a_move_that_stopped_half_way_is_finished_by_the_next_change_of_the_report() {
        let base = std::env::temp_dir().join(format!("lucid-stopped-move-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let loops = base.join(".omp").join("loops");
        let (here, there) = (
            loops.join("a-g.report.md"),
            loops.join("archived/a-g.report.md"),
        );
        fs::create_dir_all(loops.join("archived")).expect("shelves");
        let store = GoalStore::new(&base);
        let (active, archived) = (
            ".omp/loops/a-g.report.md",
            ".omp/loops/archived/a-g.report.md",
        );
        let half = || {
            let _ = fs::remove_file(&here);
            let _ = fs::remove_file(&there);
            fs::write(&here, "x").expect("report");
            fs::hard_link(&here, &there).expect("second name");
        };
        let names = || (here.exists(), there.exists());
        let now = Duration::ZERO;

        half();
        // A clock that ticks slowly may say the file is from the future.
        std::thread::sleep(Duration::from_millis(20));
        store
            .change(active, Shelf::Active, now, archive)
            .expect("archived");
        assert_eq!(names(), (false, true));
        half();
        std::thread::sleep(Duration::from_millis(20));
        store
            .change(archived, Shelf::Archived, now, restore)
            .expect("restored");
        assert_eq!(names(), (true, false));
        half();
        std::thread::sleep(Duration::from_millis(20));
        store
            .change(archived, Shelf::Archived, now, delete)
            .expect("deleted");
        assert_eq!(names(), (false, false));

        // Fresh: it may be the move of another process.
        half();
        assert!(store.archive_report(active).is_err());
        assert!(store.restore_report(archived).is_err());
        assert!(store.delete_report(archived).is_err());
        assert_eq!(names(), (true, true));
        let _ = fs::remove_dir_all(&base);
    }
}
