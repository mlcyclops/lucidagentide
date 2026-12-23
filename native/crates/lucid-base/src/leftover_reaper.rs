// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/leftover_reaper.ts` (P-RECOVER.1, ADR-0385): stop what the engine PROVABLY left
//! behind, and say what else may be its own.
//!
//! # How a process is known to be ours
//!
//! While the app that started the engine runs, the system says so ([`crate::owned_child`]): a job object
//! on Windows, a process group on Linux and macOS, whose id nobody else can get because the engine is
//! not reaped until we are done. Parent links add the helpers that left the group: on Linux and macOS
//! they are always current, because an orphan gets a new parent at once. On Windows a parent pid is
//! never cleared and may name a stranger, so there a link counts only inside the job. The app also
//! writes down the engine's helpers while it runs ([`ChildRecord`]), because one that left the group and
//! then lost its parent cannot be found afterwards.
//!
//! The next start has neither job nor group, only the run ledger:
//!
//! 1. The recorded engine is ours if its pid is alive, that process has the recorded image path
//!    (case-insensitive on win32) and it started within 5s of the recorded start.
//! 2. On Linux and macOS its descendants by parent pid are ours too. On Windows they are `unproven`.
//! 3. When that engine is gone, processes that name its pid as parent, and recorded helpers with the
//!    same pid and name, are `unproven`.
//!
//! # What is ended, what is only reported
//!
//! - Ended: the engine; what hangs from the running engine by parent links that count; and what joins
//!   its group or job after the stop began.
//! - Reported, and left running: a member of the group or job that had already lost its parent, and
//!   every unproven process. The engine's tree also opens programs for the user, such as a browser for
//!   a sign-in or an editor, and they can hold unsaved work.
//! - Neither: held lanes ([`held_lanes`]). They outlive the engine by design.
//! - Never: this process, what it started besides the engine, pids 0-4, anything picked by name.
//!
//! Every end is one process at a time, after a check that the pid still is the process that was
//! listed: by its start in clock ticks since boot through a pidfd on Linux, by its creation time
//! through the handle that ends it on Windows, by its start time on macOS. Clock ticks do not move when
//! the clock is set, so on Linux they also decide whether a process is still there; elsewhere a changed
//! start time under the same name counts as "cannot tell".
//!
//! # What "verified" promises
//!
//! Complete listings showed that the engine is gone, twice in a row that everything to be ended is
//! gone, and that no other member of the group or job and no recorded helper is alive. A listing is
//! complete when it holds this very process and every line of it could be read. It does not promise that no
//! helper exists that left the group and lost its parent between two recordings, so no text may say that
//! "nothing" is left, only that nothing known is.
//!
//! # Time
//!
//! Every call here blocks, and every call takes the moment by which the whole job must be over
//! (`end`, on the clock of [`ProcessOps::now`]): a query gets what is left of it, at most
//! [`QUERY_LIMIT`]. The callers' budgets are in `lucid_shell::engine::supervisor`.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;
use std::hash::BuildHasher;
use std::io;
use std::num::NonZeroU32;
use std::process::Command;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::child::run_bounded;
use crate::exe_path::powershell_exe;
use crate::jsnode::{is_js_space, js_trim};
use crate::run_ledger::EngineRecord;

/// One process-table row. `Debug` never prints the command line: arguments can hold tokens.
#[derive(Clone, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS record")]
pub struct ProcRow {
    /// Process id.
    pub pid: u32,
    /// Parent process id.
    pub ppid: u32,
    /// Image name (`lucid-engine.exe`, `bun`).
    pub name: String,
    /// Full image path when the OS reports it (win32 `ExecutablePath`).
    pub exe: Option<String>,
    /// Full command line (POSIX `args`); `None` on win32.
    pub command: Option<String>,
    /// Creation time, epoch ms. POSIX `lstart` has one-second resolution.
    pub started_at: Option<f64>,
    /// Start in clock ticks since boot (Linux only): exact, and not moved by setting the clock.
    pub start_ticks: Option<u64>,
    /// Cumulative CPU time, ms (win32 only).
    pub cpu_ms: Option<f64>,
    /// Cumulative disk and pipe I/O bytes (win32 only); socket traffic is not counted.
    pub io_bytes: Option<f64>,
}

impl fmt::Debug for ProcRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProcRow")
            .field("pid", &self.pid)
            .field("ppid", &self.ppid)
            .field("name", &self.name)
            .field("exe", &self.exe)
            .field("command", &self.command.as_ref().map(|_| "<redacted>"))
            .field("started_at", &self.started_at)
            .field("start_ticks", &self.start_ticks)
            .field("cpu_ms", &self.cpu_ms)
            .field("io_bytes", &self.io_bytes)
            .finish()
    }
}

/// What became of the previous run's engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirrored from the TS union"
)]
pub enum EngineVerdict {
    /// The previous run recorded no engine.
    NoRecord,
    /// Still running, proven ours.
    AliveOurs,
    /// Exited.
    Gone,
    /// Exited, and its pid now belongs to something else.
    PidReused,
}

impl EngineVerdict {
    /// The TS string value.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NoRecord => "no-record",
            Self::AliveOurs => "alive-ours",
            Self::Gone => "gone",
            Self::PidReused => "pid-reused",
        }
    }
}

/// A process of the previous run: proven, or unproven (see [`LeftoverPlan`]).
#[derive(Debug, Clone, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS record")]
pub struct LeftoverTarget {
    /// The process.
    pub row: ProcRow,
    /// What LUCID used it for.
    pub role: &'static str,
    /// What ties it to the previous run, for the incident and `engine.log`.
    pub why: String,
}

/// What to stop.
#[derive(Debug, Clone, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS record")]
pub struct LeftoverPlan {
    /// The previous engine's fate.
    pub engine_verdict: EngineVerdict,
    /// Proven ours, so safe to stop: roots first, then descendants in walk order.
    pub targets: Vec<LeftoverTarget>,
    /// May be ours, in the same order: orphans of an engine that is no longer alive, and what they
    /// started. Never stop one without asking the user.
    pub unproven: Vec<LeftoverTarget>,
}

/// Start-time tolerance of the ownership proof.
pub const START_TOLERANCE_MS: f64 = 5000.0;

/// What LUCID used a process for, guessed from its image name.
pub fn role_of(name: &str) -> &'static str {
    let lower = name.to_lowercase();
    let n = lower.strip_suffix(".exe").unwrap_or(&lower);
    // /^python(?:w|3(?:\.\d+)?)?$/
    let scanner = || match n.strip_prefix("python") {
        Some("" | "w" | "3") => true,
        Some(rest) => rest
            .strip_prefix("3.")
            .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit())),
        None => false,
    };
    match n {
        "lucid-engine" => "engine",
        "omp" | "bun" => "agent (omp)",
        _ if n.starts_with("whisper-server") => "speech (whisper)",
        _ if n.starts_with("headroom") => "context proxy (headroom)",
        _ if scanner() => "scanner",
        _ => "helper",
    }
}

fn same_image(platform: &str, row: &ProcRow, exe: &str) -> bool {
    if platform == "win32" {
        let norm = |p: &str| p.replace('/', "\\").to_lowercase();
        return row.exe.as_deref().is_some_and(|x| norm(x) == norm(exe));
    }
    if let Some(x) = row.exe.as_deref().filter(|x| !x.is_empty()) {
        return x == exe;
    }
    // ps has no image-path column: the recorded exe is the command that was spawned, so the command
    // line must start with it as a whole token.
    row.command.as_deref().is_some_and(|c| {
        c.strip_prefix(exe)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
    })
}

/// Child created no earlier than parent. POSIX start times are second-resolution.
fn not_before(platform: &str, child: f64, parent: f64) -> bool {
    if platform == "win32" {
        child >= parent
    } else {
        (child / 1000.0).floor() >= (parent / 1000.0).floor()
    }
}

/// Every pid reachable from `root` by parent pid, no creation-order filter. Used only to EXCLUDE,
/// where over-reach is the safe direction.
fn loose_subtree(rows: &[ProcRow], root: u32) -> HashSet<u32> {
    let mut out = HashSet::from([root]);
    let mut grew = true;
    while grew {
        grew = false;
        for r in rows {
            if out.contains(&r.ppid) && r.pid != r.ppid {
                grew |= out.insert(r.pid);
            }
        }
    }
    out
}

/// Descendants of `root` whose every edge passes the creation-order check, breadth first. `root`
/// itself is excluded.
pub fn strict_descendants<'a>(
    rows: &'a [ProcRow],
    root: &ProcRow,
    platform: &str,
) -> Vec<&'a ProcRow> {
    engine_tree(rows, root, platform, &HashSet::new()).linked
}

/// What hangs from a process by parent pid.
#[derive(Debug, Clone, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "a plain result record")]
pub struct Tree<'a> {
    /// Every edge passes the creation-order check.
    pub linked: Vec<&'a ProcRow>,
    /// Some edge has an unknown start time, so nothing speaks for or against it.
    pub unsure: Vec<&'a ProcRow>,
}

/// The descendants of `root`, breadth first, without `root`, the processes in `skip` and what only
/// hangs from those.
pub fn engine_tree<'a, S: BuildHasher>(
    rows: &'a [ProcRow],
    root: &ProcRow,
    platform: &str,
    skip: &HashSet<u32, S>,
) -> Tree<'a> {
    let mut tree = Tree {
        linked: Vec::new(),
        unsure: Vec::new(),
    };
    let mut seen = HashSet::from([root.pid]);
    let mut queue = VecDeque::from([(root.pid, root.started_at, true)]);
    while let Some((parent, parent_start, parent_linked)) = queue.pop_front() {
        for r in rows {
            if r.ppid != parent || seen.contains(&r.pid) || skip.contains(&r.pid) {
                continue;
            }
            let linked = match (parent_start, r.started_at) {
                (Some(p), Some(s)) if !not_before(platform, s, p) => continue,
                (Some(_), Some(_)) => parent_linked,
                _ => false,
            };
            seen.insert(r.pid);
            if linked {
                tree.linked.push(r);
            } else {
                tree.unsure.push(r);
            }
            queue.push_back((r.pid, r.started_at, linked));
        }
    }
    tree
}

/// The holders of held lanes (`native/lucid-holder`) and all that runs under them. A holder keeps its
/// lane's agent working while no engine is there, and ends both by itself.
pub fn held_lanes(rows: &[ProcRow]) -> HashSet<u32> {
    let holder = |path: &str| {
        let name = path.rsplit(['\\', '/']).next().unwrap_or(path);
        name.eq_ignore_ascii_case("lucid-holder") || name.eq_ignore_ascii_case("lucid-holder.exe")
    };
    let mut out = HashSet::new();
    for r in rows {
        // The name of a POSIX row ends at the first space of the program's path.
        let mut words = r.command.as_deref().unwrap_or_default().split(' ');
        if holder(&r.name) || words.any(holder) {
            out.extend(loose_subtree(rows, r.pid));
        }
    }
    out
}

/// A helper of the engine as the run ledger names it. `Debug` is safe: a name is no command line.
#[derive(Debug, Clone, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct ChildRecord {
    /// Process id.
    pub pid: u32,
    /// Creation time, epoch ms, when it was known.
    pub started_at: Option<f64>,
    /// Image name.
    pub name: String,
}

/// The recorded helpers that may still run: same pid, same name. Never enough to end one.
pub fn recorded_alive(
    rows: &[ProcRow],
    children: &[ChildRecord],
    self_pid: u32,
) -> Vec<LeftoverTarget> {
    let mut picker = Picker::new(rows, "", self_pid);
    for r in rows {
        if children.iter().any(|c| c.pid == r.pid && c.name == r.name) {
            picker.add(
                r,
                "has the process id and name of a helper of an earlier engine".to_owned(),
                None,
            );
        }
    }
    picker.targets
}

/// The targets picked so far, in walk order.
struct Picker<'a> {
    rows: &'a [ProcRow],
    platform: &'a str,
    excluded: HashSet<u32>,
    seen: HashSet<u32>,
    targets: Vec<LeftoverTarget>,
}

impl<'a> Picker<'a> {
    fn new(rows: &'a [ProcRow], platform: &'a str, self_pid: u32) -> Self {
        let mut excluded = loose_subtree(rows, self_pid);
        excluded.extend(held_lanes(rows));
        Self {
            rows,
            platform,
            excluded,
            seen: HashSet::new(),
            targets: Vec::new(),
        }
    }

    fn add(&mut self, r: &ProcRow, why: String, role: Option<&'static str>) {
        if r.pid <= 4 || self.excluded.contains(&r.pid) || !self.seen.insert(r.pid) {
            return;
        }
        self.targets.push(LeftoverTarget {
            row: r.clone(),
            role: role.unwrap_or_else(|| role_of(&r.name)),
            why,
        });
    }

    /// Adds `root` and what hangs from it, and returns how many of the targets are linked to it.
    fn add_tree(&mut self, root: &ProcRow, why: String, role: Option<&'static str>) -> usize {
        self.add(root, why, role);
        let tree = engine_tree(self.rows, root, self.platform, &HashSet::new());
        for d in tree.linked {
            self.add(d, format!("descendant of pid {}", root.pid), None);
        }
        let linked = self.targets.len();
        for d in tree.unsure {
            let why = format!("names pid {} as its parent, start time unknown", root.pid);
            self.add(d, why, None);
        }
        linked
    }
}

/// Decides which live processes the previous run provably left behind (see the module docs).
/// `rows` is one enumeration of the whole process table; `prev` the previous ledger's engine record.
/// `tolerance_ms` defaults to [`START_TOLERANCE_MS`].
pub fn plan_leftovers(
    rows: &[ProcRow],
    prev: Option<&EngineRecord>,
    self_pid: u32,
    platform: &str,
    tolerance_ms: Option<f64>,
) -> LeftoverPlan {
    let Some(prev) = prev else {
        return LeftoverPlan {
            engine_verdict: EngineVerdict::NoRecord,
            targets: Vec::new(),
            unproven: Vec::new(),
        };
    };
    let tolerance = tolerance_ms.unwrap_or(START_TOLERANCE_MS);
    let is_prev = |pid: u32| u64::from(pid) == prev.pid;
    let holder = rows.iter().find(|r| is_prev(r.pid));
    let ours = holder.filter(|h| {
        h.started_at.is_some_and(|s| {
            same_image(platform, h, &prev.exe) && (s - prev.started_at).abs() <= tolerance
        })
    });
    let engine_verdict = match (ours, holder) {
        (Some(_), _) => EngineVerdict::AliveOurs,
        (None, Some(_)) => EngineVerdict::PidReused,
        (None, None) => EngineVerdict::Gone,
    };
    let mut picker = Picker::new(rows, platform, self_pid);
    let mut proven = 0;
    if let Some(engine) = ours {
        let linked = picker.add_tree(
            engine,
            "the previous run's engine (pid, image path and start time match the run ledger)"
                .to_owned(),
            Some("engine"),
        );
        // A parent pid proves nothing on Windows once the engine's job is gone.
        proven = if platform == "win32" {
            linked.min(1)
        } else {
            linked
        };
    } else {
        if let Some(h) = holder.filter(|h| same_image(platform, h, &prev.exe)) {
            let why = "has the engine's process id and program, but not its start time";
            picker.add(h, why.to_owned(), Some("engine"));
        }
        if let Some(ceiling) = holder.map_or(Some(f64::INFINITY), |h| h.started_at) {
            // Possible orphans of the dead engine: still naming its pid as parent, created after it started,
            // and (when a stranger now holds that pid) before the stranger, whose children the later ones are.
            for r in rows {
                let orphan = is_prev(r.ppid)
                    && !is_prev(r.pid)
                    && r.started_at
                        .is_some_and(|s| not_before(platform, s, prev.started_at) && s < ceiling);
                if orphan {
                    let why = format!(
                        "orphaned child of the previous run's engine (pid {}), created after it started",
                        prev.pid
                    );
                    picker.add_tree(r, why, None);
                }
            }
        }
    }
    let unproven = picker.targets.split_off(proven);
    LeftoverPlan {
        engine_verdict,
        targets: picker.targets,
        unproven,
    }
}

/// The engine record a run writes to its ledger once the spawned engine shows in the process table.
/// win32 records the OS image path; POSIX the spawned command, matched against `args` later. A
/// missing creation time falls back to the spawn time.
pub fn engine_record_from_probe(
    platform: &str,
    pid: u32,
    row: Option<&ProcRow>,
    spawned_cmd: &str,
    spawned_at: f64,
) -> EngineRecord {
    let image = row
        .filter(|_| platform == "win32")
        .and_then(|r| r.exe.as_deref());
    EngineRecord {
        pid: u64::from(pid),
        started_at: row.and_then(|r| r.started_at).unwrap_or(spawned_at),
        exe: image.unwrap_or(spawned_cmd).to_owned(),
    }
}

// ── Enumeration ────────────────────────────────────────────────────────────────────────────────

/// One process-table query.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS record")]
pub struct CommandSpec {
    /// The program.
    pub cmd: String,
    /// Its arguments.
    pub args: Vec<String>,
    /// Variables added to the inherited environment.
    pub env: Vec<(&'static str, &'static str)>,
}

/// The query for the whole table, or one `pid`. `env` is the process environment (`SystemRoot`).
///
/// win32: one `Get-CimInstance` call projecting pid, parent, name, image and creation time as epoch
/// ms. POSIX: `ps` with `LC_ALL=C` so `lstart` parses, and `TZ=UTC0` so it is UTC (the TS reads it as
/// local time, which std cannot).
pub fn process_list_spec<S: BuildHasher>(
    platform: &str,
    pid: Option<NonZeroU32>,
    env: &HashMap<String, String, S>,
) -> CommandSpec {
    if platform == "win32" {
        let filter = pid
            .map(|p| format!(" -Filter 'ProcessId={p}'"))
            .unwrap_or_default();
        let script = format!(
            "$ErrorActionPreference = 'SilentlyContinue'; \
             Get-CimInstance Win32_Process{filter} | ForEach-Object {{ [pscustomobject]@{{ \
             p = $_.ProcessId; pp = $_.ParentProcessId; n = $_.Name; x = $_.ExecutablePath; \
             t = [long](($_.KernelModeTime + $_.UserModeTime) / 10000); b = [long]($_.ReadTransferCount + $_.WriteTransferCount + $_.OtherTransferCount); \
             c = $(if ($_.CreationDate) {{ ([DateTimeOffset]($_.CreationDate)).ToUnixTimeMilliseconds() }} else {{ $null }}) }} }} | ConvertTo-Json -Compress"
        );
        return CommandSpec {
            cmd: powershell_exe(env),
            args: ["-NoProfile", "-NonInteractive", "-Command", &script]
                .map(str::to_owned)
                .into(),
            env: Vec::new(),
        };
    }
    let mut args = match pid {
        Some(p) => vec!["-p".to_owned(), p.to_string()],
        None => vec!["-e".to_owned()],
    };
    args.extend(["-o", "pid=,ppid=,lstart=,args="].map(str::to_owned));
    CommandSpec {
        cmd: "ps".to_owned(),
        args,
        env: vec![("LC_ALL", "C"), ("TZ", "UTC0")],
    }
}

const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];
/// The largest ECMAScript time value.
const MAX_DATE_MS: f64 = 8.64e15;

/// `^\d+$` as a JS number.
fn digits(s: &str) -> Option<f64> {
    (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        .then(|| s.parse().ok())
        .flatten()
}

/// Days from 1970-01-01 to the proleptic Gregorian date (`month` 1..=12). Linear in `day`, so an
/// out-of-range day rolls over as `Date` does.
fn days_from_civil(year: f64, month: f64, day: f64) -> f64 {
    let y = if month <= 2.0 { year - 1.0 } else { year };
    let era = (y / 400.0).floor();
    let year_of_era = y - era * 400.0;
    let shifted = if month > 2.0 {
        month - 3.0
    } else {
        month + 9.0
    };
    let day_of_year = ((153.0 * shifted + 2.0) / 5.0).floor() + day - 1.0;
    let day_of_era = year_of_era * 365.0 + (year_of_era / 4.0).floor()
        - (year_of_era / 100.0).floor()
        + day_of_year;
    era * 146_097.0 + day_of_era - 719_468.0
}

/// A `ps` line: pid, ppid, five `lstart` tokens (weekday month day hh:mm:ss year), then the command.
fn parse_ps_line(line: &str) -> Option<ProcRow> {
    let mut rest = line.trim_start_matches(is_js_space);
    let mut token = || {
        let (token, tail) = rest.split_at(rest.find(is_js_space)?);
        rest = tail.trim_start_matches(is_js_space);
        Some(token)
    };
    let (pid, parent, _weekday, month) = (token()?, token()?, token()?, token()?);
    let (day, time, year) = (token()?, token()?, token()?);
    // The TS regex `(\S.*)$`: `.` stops at a line terminator, so one anywhere drops the row.
    if rest.is_empty() || rest.contains(['\n', '\r', '\u{2028}', '\u{2029}']) || year.len() != 4 {
        return None;
    }
    let (pid, parent) = (whole_pid(digits(pid)?)?, whole_pid(digits(parent)?)?);
    let (day, year) = (digits(day)?, digits(year)?);
    let mut clock = time.split(':').map(digits);
    let (hours, minutes, seconds) = (clock.next()??, clock.next()??, clock.next()??);
    if clock.next().is_some() {
        return None;
    }
    let started_at = MONTHS
        .iter()
        .zip(1u8..)
        .find(|(name, _)| month.eq_ignore_ascii_case(name))
        .map(|(_, month)| {
            // The `Date` constructor reads a year below 100 as 19xx.
            let year = if year < 100.0 { 1900.0 + year } else { year };
            let days = days_from_civil(year, f64::from(month), day);
            (days * 86_400.0 + hours * 3600.0 + minutes * 60.0 + seconds) * 1000.0
        })
        .filter(|ms| ms.abs() <= MAX_DATE_MS);
    let command = js_trim(rest);
    let first = command.split(is_js_space).next().unwrap_or("");
    Some(ProcRow {
        pid,
        ppid: parent,
        name: first.rsplit(['\\', '/']).next().unwrap_or(first).to_owned(),
        exe: None,
        command: Some(command.to_owned()),
        started_at,
        start_ticks: None,
        cpu_ms: None,
        io_bytes: None,
    })
}

/// The process id a JS number names: a whole number in `u32` range.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "guarded to an exact integer in u32 range"
)]
fn whole_pid(n: f64) -> Option<u32> {
    (n.fract() == 0.0 && (0.0..=f64::from(u32::MAX)).contains(&n)).then_some(n as u32)
}

fn parse_win_row(item: &Value) -> Option<ProcRow> {
    let number = |k: &str| item.get(k).and_then(Value::as_f64);
    let string = |k: &str| item.get(k).and_then(Value::as_str);
    Some(ProcRow {
        pid: whole_pid(number("p")?)?,
        ppid: whole_pid(number("pp")?)?,
        name: string("n").unwrap_or("").to_owned(),
        exe: string("x").filter(|x| !x.is_empty()).map(str::to_owned),
        command: None,
        started_at: number("c").filter(|c| c.is_finite() && *c > 0.0),
        start_ticks: None,
        cpu_ms: number("t").filter(|t| t.is_finite() && *t >= 0.0),
        io_bytes: number("b").filter(|b| b.is_finite() && *b >= 0.0),
    })
}

/// Parses the query's output. Unreadable output gives no rows; see [`read_process_list`] for the
/// difference between that and an empty table.
pub fn parse_process_list(platform: &str, stdout: &str) -> Vec<ProcRow> {
    let text = js_trim(stdout);
    if text.is_empty() {
        return Vec::new();
    }
    if platform != "win32" {
        return text.split('\n').filter_map(parse_ps_line).collect();
    }
    match crate::json::parse(text) {
        Ok(Value::Array(items)) => items.iter().filter_map(parse_win_row).collect(),
        Ok(item) => parse_win_row(&item).into_iter().collect(),
        Err(_) => Vec::new(),
    }
}

/// The rows of a finished query (`code` is its exit status). `self_pid` is this process, which a
/// listing of the whole table must show.
///
/// # Errors
///
/// The query failed, a line of its answer could not be read, or the whole table came without this
/// process. A caller must never read that as "nothing is running".
pub fn read_process_list(
    platform: &str,
    pid: Option<NonZeroU32>,
    self_pid: u32,
    code: Option<i32>,
    stdout: &str,
) -> io::Result<Vec<ProcRow>> {
    if code != Some(0) {
        // `ps -p <pid>` exits 1 when the pid is gone: an answer, not a failure.
        if pid.is_some() && platform != "win32" && code == Some(1) {
            return Ok(Vec::new());
        }
        return Err(io::Error::other(format!(
            "process query failed with exit status {code:?}"
        )));
    }
    let text = js_trim(stdout);
    let rows: Option<Vec<ProcRow>> = if text.is_empty() {
        Some(Vec::new())
    } else if platform == "win32" {
        match crate::json::parse(text) {
            Ok(Value::Array(items)) => items.iter().map(parse_win_row).collect(),
            Ok(item) => parse_win_row(&item).map(|r| vec![r]),
            Err(_) => None,
        }
    } else {
        text.split('\n')
            .filter(|line| !js_trim(line).is_empty())
            .map(|line| {
                // A command that is empty or holds a line separator is still a process.
                parse_ps_line(line).or_else(|| {
                    let line = line.replace(['\r', '\u{2028}', '\u{2029}'], " ");
                    parse_ps_line(&format!("{line} ?"))
                })
            })
            .collect()
    };
    let rows =
        rows.ok_or_else(|| io::Error::other("a line of the process list could not be read"))?;
    if pid.is_none() && !rows.iter().any(|r| r.pid == self_pid) {
        return Err(io::Error::other(
            "the process list is incomplete: this process is missing",
        ));
    }
    Ok(rows)
}

// ── Stopping ───────────────────────────────────────────────────────────────────────────────────

/// How a process is asked to end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the two signals the reaper sends")]
pub enum Signal {
    /// SIGTERM. Windows has nothing like it, so it does nothing there.
    Term,
    /// SIGKILL, on Windows `TerminateProcess`.
    Kill,
}

/// The OS side of enumeration and stopping, and its clock.
pub trait ProcessOps {
    /// The whole table, or one pid, asked for at most `limit`.
    ///
    /// # Errors
    ///
    /// The query failed: "could not look", unlike "nothing is running".
    fn list(&mut self, pid: Option<NonZeroU32>, limit: Duration) -> io::Result<Vec<ProcRow>>;
    /// Sends `signal` to exactly the process of `row`, and to nobody when its pid has another owner by
    /// now or that cannot be told. A failure shows up as a survivor.
    fn signal(&mut self, row: &ProcRow, signal: Signal);
    /// Waits `d`.
    fn pause(&mut self, d: Duration);
    /// Monotonic time since some fixed moment.
    fn now(&mut self) -> Duration;
}

/// Longest one process query may take, however much time its caller has left.
pub const QUERY_LIMIT: Duration = Duration::from_secs(5);
/// The most a query may print.
const QUERY_MAX_BYTES: u64 = 16 * 1024 * 1024;

/// Lists the whole table, or one pid, in the time left until `end` ([`QUERY_LIMIT`] at most).
///
/// # Errors
///
/// As [`ProcessOps::list`], and `TimedOut` when no time is left.
pub fn list_until(
    ops: &mut impl ProcessOps,
    pid: Option<NonZeroU32>,
    end: Duration,
) -> io::Result<Vec<ProcRow>> {
    let limit = end.saturating_sub(ops.now()).min(QUERY_LIMIT);
    if limit.is_zero() {
        return Err(io::ErrorKind::TimedOut.into());
    }
    ops.list(pid, limit)
}

/// The real process table: `ps` and signals, or PowerShell and `TerminateProcess`.
#[derive(Debug, Clone)]
pub struct SystemProcesses {
    platform: String,
    env: HashMap<String, String>,
    started: Instant,
}

impl SystemProcesses {
    /// This machine's table, for a `process.platform` string.
    pub fn new(platform: impl Into<String>) -> Self {
        let env = std::env::var_os("SystemRoot")
            .into_iter()
            .map(|root| ("SystemRoot".to_owned(), root.to_string_lossy().into_owned()))
            .collect();
        Self {
            platform: platform.into(),
            env,
            started: Instant::now(),
        }
    }
}

/// The OS floor under every plan: a single process (never a group, never `-1`), not a system pid and
/// not this process.
fn signalable(pid: u32) -> Option<i32> {
    i32::try_from(pid)
        .ok()
        .filter(|_| pid > 4 && pid != std::process::id())
}

/// The one-letter state and the start in clock ticks since boot, from `/proc/<pid>/stat`.
#[cfg(target_os = "linux")]
fn proc_stat(pid: u32) -> io::Result<(u8, u64)> {
    let stat = std::fs::read(format!("/proc/{pid}/stat"))?;
    // The name in field 2 may hold spaces and parentheses; field 3 follows its last ')'.
    let after = stat.iter().rposition(|&b| b == b')').map_or(0, |i| i + 1);
    let fields = String::from_utf8_lossy(stat.get(after..).unwrap_or_default());
    let mut fields = fields.split_ascii_whitespace();
    let state = fields.next().and_then(|s| s.bytes().next());
    let ticks = fields.nth(18).and_then(|t| t.parse().ok());
    state
        .zip(ticks)
        .ok_or_else(|| io::ErrorKind::InvalidData.into())
}

/// Adds the exact start of each process and drops those that ended since `ps` ran, zombies included.
#[cfg(target_os = "linux")]
fn add_start_ticks(rows: &mut Vec<ProcRow>) {
    rows.retain_mut(|r| match proc_stat(r.pid) {
        Ok((b'Z' | b'X', _)) => false,
        Ok((_, ticks)) => {
            r.start_ticks = Some(ticks);
            true
        }
        Err(e) => e.kind() != io::ErrorKind::NotFound && e.raw_os_error() != Some(libc::ESRCH),
    });
}

#[cfg(target_os = "linux")]
fn end_exactly(row: &ProcRow, signal: Signal) {
    use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};
    let Some(pid) = signalable(row.pid) else {
        return;
    };
    // SAFETY: pidfd_open takes no pointers.
    let fd = i32::try_from(unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) })
        .ok()
        .filter(|&fd| fd >= 0)
        // SAFETY: the system just gave us this open descriptor.
        .map(|fd| unsafe { OwnedFd::from_raw_fd(fd) });
    // Read after the pidfd is open: it stays with the process we compare here.
    let same = row.start_ticks.is_some()
        && proc_stat(row.pid).is_ok_and(|(_, ticks)| row.start_ticks == Some(ticks));
    if !same {
        return;
    }
    let signal = posix_signal(signal);
    match fd {
        Some(fd) => {
            // SAFETY: `fd` is an open pidfd, and a null siginfo is allowed.
            unsafe {
                libc::syscall(
                    libc::SYS_pidfd_send_signal,
                    fd.as_raw_fd(),
                    signal,
                    std::ptr::null::<libc::siginfo_t>(),
                    0,
                )
            };
        }
        // A kernel before 5.3 has no pidfd.
        None => {
            // SAFETY: kill takes no pointers, and `pid` is positive, so it names one process.
            unsafe { libc::kill(pid, signal) };
        }
    }
}

#[cfg(target_os = "macos")]
fn end_exactly(row: &ProcRow, signal: Signal) {
    let Some(pid) = signalable(row.pid) else {
        return;
    };
    // SAFETY: a zeroed proc_bsdinfo is a valid value of this plain C struct.
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = i32::try_from(size_of::<libc::proc_bsdinfo>()).unwrap_or(0);
    // SAFETY: `info` is writable for `size` bytes.
    let got =
        unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size) };
    let started = u32::try_from(info.pbi_start_tvsec).map(|s| f64::from(s) * 1000.0);
    if got == size && started.is_ok_and(|s| row.started_at == Some(s)) {
        // SAFETY: kill takes no pointers, and `pid` is positive, so it names one process.
        unsafe { libc::kill(pid, posix_signal(signal)) };
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn posix_signal(signal: Signal) -> i32 {
    match signal {
        Signal::Term => libc::SIGTERM,
        Signal::Kill => libc::SIGKILL,
    }
}

#[cfg(windows)]
fn end_exactly(row: &ProcRow, signal: Signal) {
    use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
        TerminateProcess,
    };
    if signal == Signal::Term || signalable(row.pid).is_none() {
        return;
    }
    let access = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE;
    // SAFETY: takes no pointers.
    let handle = unsafe { OpenProcess(access, 0, row.pid) };
    if handle.is_null() {
        return;
    }
    // SAFETY: the system just gave us this open handle. It keeps the pid from being reused.
    let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
    let [mut created, mut exited, mut kernel, mut user] = [FILETIME::default(); 4];
    // SAFETY: four writable FILETIMEs and an open handle.
    let read = unsafe {
        GetProcessTimes(
            handle.as_raw_handle(),
            &raw mut created,
            &raw mut exited,
            &raw mut kernel,
            &raw mut user,
        )
    };
    // 100 ns ticks since 1601, in the two halves; the listing has epoch ms.
    let ms = (f64::from(created.dwHighDateTime) * 4_294_967_296.0
        + f64::from(created.dwLowDateTime))
        / 10_000.0
        - 11_644_473_600_000.0;
    if read != 0 && row.started_at.is_some_and(|s| (s - ms).abs() <= 1.0) {
        // SAFETY: the handle is open and allows this.
        unsafe { TerminateProcess(handle.as_raw_handle(), 1) };
    }
}

impl ProcessOps for SystemProcesses {
    fn list(&mut self, pid: Option<NonZeroU32>, limit: Duration) -> io::Result<Vec<ProcRow>> {
        let spec = process_list_spec(&self.platform, pid, &self.env);
        let mut command = Command::new(&spec.cmd);
        command.args(&spec.args).envs(spec.env.iter().copied());
        let out = run_bounded(command, limit, QUERY_MAX_BYTES)?;
        let rows = read_process_list(
            &self.platform,
            pid,
            std::process::id(),
            out.code,
            &String::from_utf8_lossy(&out.stdout),
        );
        #[cfg(target_os = "linux")]
        let rows = rows.map(|mut rows| {
            add_start_ticks(&mut rows);
            rows
        });
        rows
    }

    fn signal(&mut self, row: &ProcRow, signal: Signal) {
        end_exactly(row, signal);
    }

    fn pause(&mut self, d: Duration) {
        std::thread::sleep(d);
    }

    fn now(&mut self) -> Duration {
        self.started.elapsed()
    }
}

/// Whether a pid that shows in a later listing is still the same process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the three possible answers")]
pub enum Identity {
    /// The same process.
    Same,
    /// The pid has another owner.
    Other,
    /// The clock was set, or a start time is unknown: it may be either.
    Unsure,
}

/// Compares the process `was` with `now`, a later row of the same pid. Clock ticks since boot decide
/// when both have them. Start times decide when they are equal; when they are not, the clock may have
/// been set in between, so it is another process only if its program is another one too.
pub fn identity(was: &ProcRow, now: &ProcRow) -> Identity {
    if let (Some(a), Some(b)) = (was.start_ticks, now.start_ticks) {
        return if a == b {
            Identity::Same
        } else {
            Identity::Other
        };
    }
    match (was.started_at, now.started_at) {
        #[expect(clippy::float_cmp, reason = "the same source gives the same number")]
        (Some(a), Some(b)) if a == b => Identity::Same,
        (Some(_), Some(_))
            if (&was.name, &was.exe, &was.command) != (&now.name, &now.exe, &now.command) =>
        {
            Identity::Other
        }
        _ => Identity::Unsure,
    }
}

/// The fate of one stop target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirrored from the TS union"
)]
pub enum StopFate {
    /// Two complete listings in a row showed it gone.
    Stopped,
    /// Still there, or not observable.
    StopFailed,
}

impl StopFate {
    /// The TS string value.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stopped => "stopped",
            Self::StopFailed => "stop-failed",
        }
    }
}

/// A stop target that is not known to be gone.
struct Survivor<'a> {
    target: &'a ProcRow,
    /// The last listing showed this very process.
    proven: bool,
    /// The last listing showed it gone; the next one confirms that or not.
    missed: bool,
}

/// Takes one listing and drops from `left` what two in a row showed gone. A listing that failed proves
/// neither that a target is gone nor that its pid is still the same process.
fn look_again(ops: &mut impl ProcessOps, left: &mut Vec<Survivor<'_>>, end: Duration) {
    let rows = list_until(ops, None, end).ok();
    left.retain_mut(|s| {
        let found = rows.as_ref().map(|rows| {
            rows.iter()
                .find(|r| r.pid == s.target.pid)
                .map_or(Identity::Other, |r| identity(s.target, r))
        });
        let gone = found == Some(Identity::Other);
        let confirmed = gone && s.missed;
        s.missed = gone;
        s.proven = found == Some(Identity::Same);
        !confirmed
    });
}

/// Stops exactly `targets` and returns each pid's fate, in target order. win32: ends each at once.
/// POSIX: SIGTERM, up to `grace` (default 3s) for them to go, then SIGKILL for those that a listing
/// still shows as the same process. Over by `end` ([`ProcessOps::now`]'s clock), give or take 300ms.
pub fn stop_processes(
    ops: &mut impl ProcessOps,
    targets: &[ProcRow],
    platform: &str,
    grace: Option<Duration>,
    end: Duration,
) -> Vec<(u32, StopFate)> {
    if targets.is_empty() {
        return Vec::new();
    }
    let windows = platform == "win32";
    for t in targets {
        let signal = if windows { Signal::Kill } else { Signal::Term };
        ops.signal(t, signal);
    }
    let mut left: Vec<Survivor<'_>> = targets
        .iter()
        .map(|target| Survivor {
            target,
            proven: false,
            missed: false,
        })
        .collect();
    look_again(ops, &mut left, end);
    let deadline = (ops.now() + grace.unwrap_or(Duration::from_secs(3))).min(end);
    while !left.is_empty() && ops.now() < deadline {
        // Nothing to wait for when all that is missing is the second look.
        if left.iter().any(|s| !s.missed) {
            ops.pause(Duration::from_millis(250));
        }
        look_again(ops, &mut left, end);
    }
    if !windows && left.iter().any(|s| s.proven) {
        for s in left.iter().filter(|s| s.proven) {
            ops.signal(s.target, Signal::Kill);
        }
        ops.pause(Duration::from_millis(300));
        look_again(ops, &mut left, end);
    }
    if left.iter().any(|s| s.missed) {
        look_again(ops, &mut left, end);
    }
    targets
        .iter()
        .map(|t| {
            let fate = if left.iter().any(|s| s.target.pid == t.pid) {
                StopFate::StopFailed
            } else {
                StopFate::Stopped
            };
            (t.pid, fate)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::signalable;

    #[test]
    fn system_pids_groups_and_this_process_are_never_signalled() {
        for pid in [0, 1, 4, std::process::id(), 1 << 31, u32::MAX] {
            assert_eq!(signalable(pid), None, "{pid}");
        }
        assert_eq!(signalable(5), Some(5));
    }
}
